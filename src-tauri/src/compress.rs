//! 压缩核心：递归扫描 + TinyPNG 后端（免费爬虫 / 官方 API）+ 进度事件。
//! 所有网络与文件 IO 都在 Rust 侧，前端只负责 UI。

use rayon::prelude::*;
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::time::Duration;
use tauri::{AppHandle, Emitter};
use walkdir::WalkDir;

use crate::local;

const IMAGE_EXTS: [&str; 4] = ["jpg", "jpeg", "png", "webp"];
const IGNORE_DIRS: [&str; 4] = ["node_modules", ".git", "dist", "out"];

/// 全局取消标志，供「停止」按钮设置，压缩循环轮询。
pub struct CancelState(pub Arc<AtomicBool>);

// ————————————————————————— 工具函数 —————————————————————————

fn is_image(p: &Path) -> bool {
    p.extension()
        .and_then(|e| e.to_str())
        .map(|e| IMAGE_EXTS.contains(&e.to_lowercase().as_str()))
        .unwrap_or(false)
}

fn base_dir(root: &Path) -> PathBuf {
    if root.is_dir() {
        root.to_path_buf()
    } else {
        root.parent().map(|p| p.to_path_buf()).unwrap_or_else(|| PathBuf::from("."))
    }
}

/// 收集 root 下所有图片，跳过隐藏目录、依赖/构建目录与输出目录。
fn collect(root: &Path, output_folder: &str) -> Vec<PathBuf> {
    if root.is_file() {
        return if is_image(root) { vec![root.to_path_buf()] } else { vec![] };
    }
    WalkDir::new(root)
        .into_iter()
        .filter_entry(|e| {
            if e.file_type().is_dir() {
                let name = e.file_name().to_string_lossy();
                if name.starts_with('.')
                    || IGNORE_DIRS.contains(&name.as_ref())
                    || name == output_folder
                {
                    return false;
                }
            }
            true
        })
        .filter_map(|e| e.ok())
        .filter(|e| e.file_type().is_file() && is_image(e.path()))
        .map(|e| e.path().to_path_buf())
        .collect()
}

fn mime_for(ext: &str) -> &'static str {
    match ext.to_lowercase().as_str() {
        "png" => "image/png",
        "webp" => "image/webp",
        _ => "image/jpeg",
    }
}

/// 目标格式对应的转换 MIME（original 返回 None，表示不转换）
fn convert_type(fmt: &str) -> Option<&'static str> {
    match fmt {
        "webp" => Some("image/webp"),
        "png" => Some("image/png"),
        "jpeg" => Some("image/jpeg"),
        _ => None,
    }
}

/// 输出扩展名（不带点）
fn out_ext(fmt: &str, original: &Path) -> String {
    match fmt {
        "webp" => "webp".into(),
        "png" => "png".into(),
        "jpeg" => "jpg".into(),
        _ => original
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_string(),
    }
}

fn random_ua() -> &'static str {
    const UAS: [&str; 4] = [
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/122.0.0.0 Safari/537.36",
        "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/121.0.0.0 Safari/537.36",
        "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
        "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.3 Safari/605.1.15",
    ];
    let n = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos())
        .unwrap_or(0) as usize;
    UAS[n % UAS.len()]
}

// ————————————————————————— TinyPNG 后端 —————————————————————————

/// 免费模式：模拟网页接口 store → process → download
async fn crawler(
    client: &reqwest::Client,
    data: Vec<u8>,
    original_type: &str,
    conv: Option<&str>,
) -> Result<Vec<u8>, String> {
    let store = client
        .post("https://tinypng.com/backend/opt/store")
        .header("Content-Type", "application/octet-stream")
        .header("User-Agent", random_ua())
        .header("Referer", "https://tinypng.com/")
        .header("Origin", "https://tinypng.com")
        .body(data.clone())
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !store.status().is_success() {
        return Err(format!("store HTTP {}", store.status()));
    }
    let location = store
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .ok_or("服务器未返回文件位置")?
        .to_string();
    let key = location.rsplit('/').next().unwrap_or("").to_string();

    let mut payload =
        serde_json::json!({ "key": key, "originalSize": data.len(), "originalType": original_type });
    if let Some(ct) = conv {
        payload["convert"] = serde_json::json!({ "type": ct });
    }
    let process = client
        .post("https://tinypng.com/backend/opt/process")
        .header("Content-Type", "application/json")
        .header("User-Agent", random_ua())
        .header("Referer", "https://tinypng.com/")
        .header("Origin", "https://tinypng.com")
        .json(&payload)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !process.status().is_success() {
        return Err(format!("process HTTP {}", process.status()));
    }
    let pv: serde_json::Value = process.json().await.map_err(|e| e.to_string())?;
    let url = pv["url"].as_str().ok_or("process 未返回下载地址")?;
    let bytes = client
        .get(url)
        .send()
        .await
        .map_err(|e| e.to_string())?
        .bytes()
        .await
        .map_err(|e| e.to_string())?;
    Ok(bytes.to_vec())
}

/// 官方 API：POST /shrink → Location → 下载（可带格式转换）
async fn api(
    client: &reqwest::Client,
    key: &str,
    data: Vec<u8>,
    conv: Option<&str>,
) -> Result<Vec<u8>, String> {
    let shrink = client
        .post("https://api.tinify.com/shrink")
        .basic_auth("api", Some(key))
        .body(data)
        .send()
        .await
        .map_err(|e| e.to_string())?;
    if !shrink.status().is_success() {
        return Err(format!("API HTTP {}", shrink.status().as_u16()));
    }
    let loc = shrink
        .headers()
        .get("location")
        .and_then(|v| v.to_str().ok())
        .ok_or("API 未返回结果地址")?
        .to_string();
    let resp = if let Some(ct) = conv {
        client
            .post(&loc)
            .basic_auth("api", Some(key))
            .json(&serde_json::json!({ "convert": { "type": ct } }))
            .send()
            .await
    } else {
        client.get(&loc).basic_auth("api", Some(key)).send().await
    }
    .map_err(|e| e.to_string())?;
    let bytes = resp.bytes().await.map_err(|e| e.to_string())?;
    Ok(bytes.to_vec())
}

/// 有可用 Key 走 API（逐个尝试，配额用尽自动换下一个）；否则走免费模式。
async fn tinypng_compress(
    client: &reqwest::Client,
    keys: &[String],
    data: Vec<u8>,
    original_type: &str,
    conv: Option<&str>,
) -> Result<Vec<u8>, String> {
    let real_keys: Vec<&String> = keys.iter().filter(|k| !k.trim().is_empty()).collect();
    if real_keys.is_empty() {
        return crawler(client, data, original_type, conv).await;
    }
    for k in real_keys {
        if let Ok(b) = api(client, k.trim(), data.clone(), conv).await {
            return Ok(b);
        }
    }
    // 所有密钥都失败（通常是额度用尽/429）→ 自动回退免费通道，不中断
    crawler(client, data, original_type, conv).await
}

/// 可被取消打断的等待：按 100ms 分片睡眠，收到停止信号立即返回。
async fn cancellable_sleep(secs: u64, cancel: &Arc<AtomicBool>) {
    let total = secs * 1000;
    let mut elapsed = 0u64;
    while elapsed < total {
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
        elapsed += 100;
    }
}

/// 带退避重试：免费模式易触发 429，失败后等待再试（最多 3 次，429 退避更久）。
/// 退避等待期间若收到停止信号，立即中止不再重试。
async fn tinypng_with_retry(
    client: &reqwest::Client,
    keys: &[String],
    data: Vec<u8>,
    original_type: &str,
    conv: Option<&str>,
    cancel: &Arc<AtomicBool>,
) -> Result<Vec<u8>, String> {
    let max_attempts = 3u32;
    let mut attempt = 0u32;
    loop {
        if cancel.load(Ordering::SeqCst) {
            return Err("已停止".into());
        }
        match tinypng_compress(client, keys, data.clone(), original_type, conv).await {
            Ok(b) => return Ok(b),
            Err(e) => {
                attempt += 1;
                if attempt >= max_attempts || cancel.load(Ordering::SeqCst) {
                    return Err(e);
                }
                let base = attempt as u64;
                let secs = if e.contains("429") { base * 2 } else { base };
                cancellable_sleep(secs, cancel).await;
            }
        }
    }
}

// ————————————————————————— 命令与类型 —————————————————————————

#[derive(Serialize)]
pub struct ScanItem {
    path: String,
    name: String,
}

#[derive(Deserialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct CompressSettings {
    #[serde(default = "default_backend")]
    backend: String, // tinypng | local
    api_keys: Vec<String>,
    replace_original: bool,
    output_folder: String,
    output_format: String, // original | webp | png | jpeg
    #[serde(default)]
    quality: String, // high | standard | small（仅本地）
    #[serde(default)]
    skip_threshold_percent: f64, // 收益不足此百分比则跳过（默认 0=仅当不更小才跳过）
}

fn default_backend() -> String {
    "tinypng".into()
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Progress {
    index: usize,
    total: usize,
    path: String,
    name: String,
    status: String, // start | ok | skip | fail
    original_size: u64,
    compressed_size: u64,
    saved_percent: f64,
    error: Option<String>,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Summary {
    success: usize,
    skipped: usize,
    failed: usize,
    total_original: u64,
    total_compressed: u64,
}

/// 扫描待压缩图片（用于前端展示清单与计数）
#[tauri::command]
pub fn scan_images(roots: Vec<String>) -> Vec<ScanItem> {
    let mut items = Vec::new();
    let mut seen = HashSet::new();
    for r in &roots {
        for f in collect(&PathBuf::from(r), "compressed") {
            let s = f.to_string_lossy().to_string();
            if seen.insert(s.clone()) {
                let name = f
                    .file_name()
                    .map(|n| n.to_string_lossy().to_string())
                    .unwrap_or_default();
                items.push(ScanItem { path: s, name });
            }
        }
    }
    items
}

// ————————————————————————— 共享逻辑（两后端复用） —————————————————————————

/// 汇总待处理文件（file, base），去重；only 非空时只保留指定文件（重试用）。
fn build_jobs(
    roots: &[String],
    exclude_folder: &str,
    only: &Option<Vec<String>>,
) -> Vec<(PathBuf, PathBuf)> {
    let only_set: Option<HashSet<String>> = only.as_ref().map(|v| v.iter().cloned().collect());
    let mut jobs = Vec::new();
    let mut seen = HashSet::new();
    for r in roots {
        let root = PathBuf::from(r);
        let base = base_dir(&root);
        for f in collect(&root, exclude_folder) {
            if let Some(set) = &only_set {
                if !set.contains(&f.to_string_lossy().to_string()) {
                    continue;
                }
            }
            if seen.insert(f.clone()) {
                jobs.push((f, base.clone()));
            }
        }
    }
    jobs
}

/// 拿到压缩后字节后：判断收益 → 写盘。两后端共用。返回 (状态, 原大小, 压后大小)。
fn write_result(
    file: &Path,
    base: &Path,
    s: &CompressSettings,
    original: &[u8],
    compressed: &[u8],
) -> Result<(String, u64, u64), String> {
    let original_size = original.len() as u64;
    let comp_size = compressed.len() as u64;
    let new_ext = out_ext(&s.output_format, file);

    // 收益不足（含压后更大）则视为跳过，保留原文件
    let min_ratio = 1.0 - (s.skip_threshold_percent.max(0.0) / 100.0);
    let insufficient = (comp_size as f64) >= (original_size as f64) * min_ratio;

    if s.replace_original {
        if insufficient {
            return Ok(("skip".into(), original_size, original_size));
        }
        let final_path = file.with_extension(&new_ext);
        std::fs::write(&final_path, compressed).map_err(|e| e.to_string())?;
        if final_path != file {
            let _ = std::fs::remove_file(file);
        }
        Ok(("ok".into(), original_size, comp_size))
    } else {
        let rel = file.strip_prefix(base).unwrap_or(file);
        let out_root = base.join(&s.output_folder);
        if insufficient {
            let orig_out = out_root.join(rel);
            if let Some(dir) = orig_out.parent() {
                std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
            }
            std::fs::write(&orig_out, original).map_err(|e| e.to_string())?;
            return Ok(("skip".into(), original_size, original_size));
        }
        let mut out_path = out_root.join(rel);
        out_path.set_extension(&new_ext);
        if let Some(dir) = out_path.parent() {
            std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        std::fs::write(&out_path, compressed).map_err(|e| e.to_string())?;
        Ok(("ok".into(), original_size, comp_size))
    }
}

fn start_progress(index: usize, total: usize, path: &str, name: &str) -> Progress {
    Progress {
        index,
        total,
        path: path.into(),
        name: name.into(),
        status: "start".into(),
        original_size: 0,
        compressed_size: 0,
        saved_percent: 0.0,
        error: None,
    }
}

/// 由处理结果构造最终进度事件（两后端复用）。
fn build_progress(
    index: usize,
    total: usize,
    path: String,
    name: String,
    outcome: &Result<(String, u64, u64), String>,
) -> Progress {
    match outcome {
        Ok((status, orig, comp)) => {
            let saved = if *orig > 0 {
                (orig.saturating_sub(*comp) as f64) / (*orig as f64) * 100.0
            } else {
                0.0
            };
            Progress {
                index,
                total,
                path,
                name,
                status: status.clone(),
                original_size: *orig,
                compressed_size: *comp,
                saved_percent: (saved * 10.0).round() / 10.0,
                error: None,
            }
        }
        Err(e) => Progress {
            index,
            total,
            path,
            name,
            status: "fail".into(),
            original_size: 0,
            compressed_size: 0,
            saved_percent: 0.0,
            error: Some(e.clone()),
        },
    }
}

/// 累加汇总（两后端复用）。
fn accumulate(sum: &mut Summary, outcome: &Result<(String, u64, u64), String>) {
    match outcome {
        Ok((status, orig, comp)) => match status.as_str() {
            "ok" => {
                sum.success += 1;
                sum.total_original += orig;
                sum.total_compressed += comp;
            }
            "skip" => {
                sum.skipped += 1;
                sum.total_original += orig;
                sum.total_compressed += orig;
            }
            _ => {}
        },
        Err(_) => sum.failed += 1,
    }
}

// ————————————————————————— 各后端的单文件处理 —————————————————————————

/// TinyPNG 后端：网络压缩（带 429 退避）。
async fn process_one_tinypng(
    client: &reqwest::Client,
    file: &Path,
    base: &Path,
    s: &CompressSettings,
    cancel: &Arc<AtomicBool>,
) -> Result<(String, u64, u64), String> {
    let data = std::fs::read(file).map_err(|e| e.to_string())?;
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    let original_type = mime_for(ext);
    let conv = convert_type(&s.output_format);
    let compressed =
        tinypng_with_retry(client, &s.api_keys, data.clone(), original_type, conv, cancel).await?;
    write_result(file, base, s, &data, &compressed)
}

/// 本地后端：CPU 压缩（oxipng / mozjpeg / libwebp）。
fn process_one_local(
    file: &Path,
    base: &Path,
    s: &CompressSettings,
    q: &local::Quality,
) -> Result<(String, u64, u64), String> {
    let data = std::fs::read(file).map_err(|e| e.to_string())?;
    let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");
    let compressed = local::compress(&data, ext, &s.output_format, q)?;
    write_result(file, base, s, &data, &compressed)
}

/// 本地批量：rayon 并行（并发封顶，防大图 decode 撑爆内存）。
fn run_local_batch(
    app: AppHandle,
    jobs: Vec<(PathBuf, PathBuf)>,
    s: CompressSettings,
    cancel: Arc<AtomicBool>,
) -> Summary {
    let total = jobs.len();
    let q = local::Quality::from_preset(&s.quality);
    let summary = std::sync::Mutex::new(Summary::default());
    let threads = std::thread::available_parallelism()
        .map(|n| n.get())
        .unwrap_or(4)
        .clamp(1, 8);

    let run = |(index, job): (usize, &(PathBuf, PathBuf))| {
        let (file, base) = job;
        if cancel.load(Ordering::SeqCst) {
            return;
        }
        let path = file.to_string_lossy().to_string();
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let _ = app.emit("compress:progress", start_progress(index, total, &path, &name));
        let outcome = process_one_local(file, base, &s, &q);
        accumulate(&mut summary.lock().unwrap(), &outcome);
        let _ = app.emit("compress:progress", build_progress(index, total, path, name, &outcome));
    };

    match rayon::ThreadPoolBuilder::new().num_threads(threads).build() {
        Ok(pool) => pool.install(|| jobs.par_iter().enumerate().for_each(run)),
        Err(_) => jobs.iter().enumerate().for_each(run),
    }
    summary.into_inner().unwrap()
}

/// 批量压缩：按后端分流，逐个处理并通过 `compress:progress` 事件上报，返回汇总。
#[tauri::command]
pub async fn compress(
    app: AppHandle,
    state: tauri::State<'_, CancelState>,
    roots: Vec<String>,
    settings: CompressSettings,
    only: Option<Vec<String>>,
) -> Result<Summary, String> {
    state.0.store(false, Ordering::SeqCst);
    let jobs = build_jobs(&roots, &settings.output_folder, &only);

    // 本地后端：CPU 密集 → spawn_blocking 内用 rayon 并行
    if settings.backend == "local" {
        let app2 = app.clone();
        let cancel = state.0.clone();
        return tokio::task::spawn_blocking(move || run_local_batch(app2, jobs, settings, cancel))
            .await
            .map_err(|e| e.to_string());
    }

    // TinyPNG 后端：网络受限 → 顺序异步 + 文件间退避
    let client = reqwest::Client::builder()
        .build()
        .map_err(|e| e.to_string())?;
    let total = jobs.len();
    let mut summary = Summary::default();

    for (index, (file, base)) in jobs.iter().enumerate() {
        // 「停止」：文件之间轮询取消标志
        if state.0.load(Ordering::SeqCst) {
            break;
        }
        let path = file.to_string_lossy().to_string();
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();

        let _ = app.emit("compress:progress", start_progress(index, total, &path, &name));
        let outcome = process_one_tinypng(&client, file, base, &settings, &state.0).await;
        accumulate(&mut summary, &outcome);
        let _ = app.emit("compress:progress", build_progress(index, total, path, name, &outcome));

        // 文件间轻微间隔，降低免费模式触发 429 的概率
        tokio::time::sleep(Duration::from_millis(250)).await;
    }

    Ok(summary)
}

/// 请求停止当前压缩（在下一个文件边界生效）。
#[tauri::command]
pub fn cancel_compress(state: tauri::State<'_, CancelState>) {
    state.0.store(true, Ordering::SeqCst);
}

// ————————————————————————— 独立功能：修改拍摄信息（不压缩） —————————————————————————

/// 就地把模板写入 JPEG 的 EXIF（无损，不重新编码）。复用同一进度事件。
#[tauri::command]
pub async fn apply_metadata(
    app: AppHandle,
    state: tauri::State<'_, CancelState>,
    roots: Vec<String>,
    template: crate::metadata::MetaTemplate,
    only: Option<Vec<String>>,
) -> Result<Summary, String> {
    state.0.store(false, Ordering::SeqCst);
    let jobs = build_jobs(&roots, "", &only);
    let app2 = app.clone();
    let cancel = state.0.clone();
    tokio::task::spawn_blocking(move || run_metadata_batch(app2, jobs, template, cancel))
        .await
        .map_err(|e| e.to_string())
}

fn run_metadata_batch(
    app: AppHandle,
    jobs: Vec<(PathBuf, PathBuf)>,
    tpl: crate::metadata::MetaTemplate,
    cancel: Arc<AtomicBool>,
) -> Summary {
    let total = jobs.len();
    let mut summary = Summary::default();

    for (index, (file, _base)) in jobs.iter().enumerate() {
        if cancel.load(Ordering::SeqCst) {
            break;
        }
        let path = file.to_string_lossy().to_string();
        let name = file
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_default();
        let _ = app.emit("compress:progress", start_progress(index, total, &path, &name));

        let ext = file.extension().and_then(|e| e.to_str()).unwrap_or("");
        let is_jpeg = ext.eq_ignore_ascii_case("jpg") || ext.eq_ignore_ascii_case("jpeg");
        let (status, error) = if !is_jpeg {
            ("skip".to_string(), None) // 仅 JPEG 支持写入
        } else {
            match crate::metadata::write_to_jpeg(file, &tpl) {
                Ok(()) => ("ok".to_string(), None),
                Err(e) => ("fail".to_string(), Some(e)),
            }
        };
        match status.as_str() {
            "ok" => summary.success += 1,
            "skip" => summary.skipped += 1,
            _ => summary.failed += 1,
        }
        let size = std::fs::metadata(file).map(|m| m.len()).unwrap_or(0);
        let _ = app.emit(
            "compress:progress",
            Progress {
                index,
                total,
                path,
                name,
                status,
                original_size: size,
                compressed_size: size,
                saved_percent: 0.0,
                error,
            },
        );
    }
    summary
}
