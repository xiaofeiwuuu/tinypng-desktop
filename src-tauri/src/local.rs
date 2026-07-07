//! 本地压缩后端：PNG(oxipng 无损) / JPEG(mozjpeg) / WebP(libwebp)。
//! 只负责「字节 → 压缩字节」，不碰文件 IO / 跳过判断（那些在 compress.rs 复用）。

use image::DynamicImage;
use std::io::Cursor;

/// 各格式的质量参数（PNG 无损无需质量）。
pub struct Quality {
    pub jpeg: f32,
    pub webp: f32,
}

impl Quality {
    /// 预设 → 各格式数值（每格式独立映射，不共用一个数字）
    pub fn from_preset(preset: &str) -> Self {
        match preset {
            "high" => Quality { jpeg: 90.0, webp: 90.0 },
            "small" => Quality { jpeg: 70.0, webp: 72.0 },
            _ => Quality { jpeg: 80.0, webp: 80.0 }, // standard / 默认
        }
    }
}

enum Target {
    Png,
    Jpeg,
    Webp,
}

/// 目标格式：output_format 为 original 时沿用源扩展名。
fn resolve_target(src_ext: &str, output_format: &str) -> Target {
    match output_format {
        "webp" => Target::Webp,
        "png" => Target::Png,
        "jpeg" => Target::Jpeg,
        _ => match src_ext.to_lowercase().as_str() {
            "png" => Target::Png,
            "webp" => Target::Webp,
            _ => Target::Jpeg,
        },
    }
}

/// 本地压缩入口。
pub fn compress(
    data: &[u8],
    src_ext: &str,
    output_format: &str,
    q: &Quality,
) -> Result<Vec<u8>, String> {
    let target = resolve_target(src_ext, output_format);
    let src_is_png = src_ext.eq_ignore_ascii_case("png");

    // PNG→PNG 保持原格式：无需解码，直接 oxipng 无损优化（保留元数据块）
    if matches!(target, Target::Png) && src_is_png && output_format == "original" {
        return oxipng_optimize(data);
    }

    // 其余情况：解码到像素再按目标编码
    let img = image::load_from_memory(data).map_err(|e| format!("解码失败: {e}"))?;
    match target {
        Target::Png => {
            let mut buf = Vec::new();
            img.write_to(&mut Cursor::new(&mut buf), image::ImageFormat::Png)
                .map_err(|e| e.to_string())?;
            oxipng_optimize(&buf)
        }
        Target::Jpeg => encode_jpeg(&img, q.jpeg),
        Target::Webp => encode_webp(&img, q.webp),
    }
}

fn oxipng_optimize(png: &[u8]) -> Result<Vec<u8>, String> {
    let opts = oxipng::Options::from_preset(2);
    oxipng::optimize_from_memory(png, &opts).map_err(|e| e.to_string())
}

fn encode_jpeg(img: &DynamicImage, quality: f32) -> Result<Vec<u8>, String> {
    let (w, h) = (img.width() as usize, img.height() as usize);
    let rgb = flatten_to_rgb(img); // JPEG 无 alpha：透明处白底合成

    let mut comp = mozjpeg::Compress::new(mozjpeg::ColorSpace::JCS_RGB);
    comp.set_size(w, h);
    comp.set_quality(quality);
    let mut started = comp.start_compress(Vec::new()).map_err(|e| e.to_string())?;
    started.write_scanlines(&rgb).map_err(|e| e.to_string())?;
    started.finish().map_err(|e| e.to_string())
}

fn encode_webp(img: &DynamicImage, quality: f32) -> Result<Vec<u8>, String> {
    let rgba = img.to_rgba8();
    let (w, h) = (rgba.width(), rgba.height());
    let encoder = webp::Encoder::from_rgba(&rgba, w, h);
    Ok(encoder.encode(quality).to_vec())
}

/// 带 alpha 时合成到白底，得到无 alpha 的 RGB 数据。
fn flatten_to_rgb(img: &DynamicImage) -> Vec<u8> {
    let rgba = img.to_rgba8();
    let mut out = Vec::with_capacity((rgba.width() * rgba.height() * 3) as usize);
    for px in rgba.pixels() {
        let [r, g, b, a] = px.0;
        let af = a as f32 / 255.0;
        let blend = |c: u8| ((c as f32 * af) + 255.0 * (1.0 - af)).round() as u8;
        out.push(blend(r));
        out.push(blend(g));
        out.push(blend(b));
    }
    out
}
