<script setup lang="ts">
import { ref, computed, watch, onMounted, onUnmounted } from "vue";
import { invoke } from "@tauri-apps/api/core";

type Status = "pending" | "compressing" | "ok" | "skip" | "fail";
type Backend = "tinypng" | "local";
type OutputFormat = "original" | "webp" | "png" | "jpeg";

interface FileEntry {
  path: string;
  name: string;
  status: Status;
  savedPercent?: number;
  error?: string;
  originalSize?: number;
  compressedSize?: number;
}

interface ProgressPayload {
  index: number;
  total: number;
  path: string;
  name: string;
  status: string;
  originalSize: number;
  compressedSize: number;
  savedPercent: number;
  error: string | null;
}

const FORMATS: { value: OutputFormat; label: string }[] = [
  { value: "original", label: "原格式" },
  { value: "webp", label: "WebP" },
  { value: "png", label: "PNG" },
  { value: "jpeg", label: "JPEG" },
];

type Quality = "high" | "standard" | "small";
const QUALITIES: { value: Quality; label: string }[] = [
  { value: "high", label: "高质量" },
  { value: "standard", label: "标准" },
  { value: "small", label: "高压缩" },
];

// 拍摄信息模板（可写入 JPEG，手机相册可识别）
interface MetaTemplate {
  id: string;
  name: string;
  builtin?: boolean;
  make?: string;
  model?: string;
  software?: string;
  lensMake?: string;
  lensModel?: string;
  artist?: string;
  copyright?: string;
  description?: string;
  datetime?: string;
}

const BUILTIN_TEMPLATES: MetaTemplate[] = [
  { id: "iphone15promax", name: "iPhone 15 Pro Max", builtin: true, make: "Apple", model: "iPhone 15 Pro Max", software: "17.5.1", lensMake: "Apple", lensModel: "iPhone 15 Pro Max back triple camera 6.765mm f/1.78" },
  { id: "iphone15pro", name: "iPhone 15 Pro", builtin: true, make: "Apple", model: "iPhone 15 Pro", software: "17.5.1", lensMake: "Apple", lensModel: "iPhone 15 Pro back triple camera 6.765mm f/1.78" },
  { id: "iphone14pro", name: "iPhone 14 Pro", builtin: true, make: "Apple", model: "iPhone 14 Pro", software: "16.6", lensMake: "Apple", lensModel: "iPhone 14 Pro back triple camera 6.86mm f/1.78" },
  { id: "iphone13", name: "iPhone 13", builtin: true, make: "Apple", model: "iPhone 13", software: "15.5", lensMake: "Apple", lensModel: "iPhone 13 back dual camera 5.1mm f/1.6" },
];

// macOS 用 Overlay 标题栏，交通灯浮在左上角，需给 header 留出空间
const isMac = navigator.userAgent.includes("Macintosh");

// —— 状态 ——
const roots = ref<string[]>([]);
const entries = ref<FileEntry[]>([]);
const isDragging = ref(false);
const showSettings = ref(false);
const running = ref(false);

// 名词解释（点「?」弹出）
const helpOpen = ref<string | null>(null);
function toggleHelp(key: string) {
  helpOpen.value = helpOpen.value === key ? null : key;
}
const HELP: Record<string, string> = {
  method:
    "选择用什么方式压缩图片。\n\n【在线 TinyPNG】把图片传到 TinyPNG 服务器压缩再传回。\n优点：压得更小、质量好（尤其 PNG），业界最强之一。\n缺点：要联网、速度较慢、图片会经过第三方服务器。\n它有两种通道：\n· 免费通道（默认，无需密钥）：不限张数，只是慢一些，压缩效果一样好。\n· 密钥通道（填了密钥）：更稳定、更快，每月限 500 张，额度用完会自动转回免费通道。\n\n【本地压缩】在你自己电脑上用算法压缩。\n优点：快、不用联网、图片不上传、不限量、更隐私。\n缺点：压缩率通常略低于 TinyPNG。",
  format:
    "输出成什么图片格式：\n\n· 原格式：和原图保持一致。\n· WebP：体积通常最小，现代设备都支持。\n· PNG / JPEG：转换成对应格式。",
  quality:
    "压缩的力度（仅「本地压缩」、且不是 PNG 时生效）：\n\n· 高质量：更清晰，文件略大。\n· 标准：清晰度和体积平衡。\n· 高压缩：文件更小，画质略降。\n\nPNG 是无损压缩，不受此项影响。",
  replace:
    "开：压缩后直接覆盖原图，省事，但会改动你的原文件。\n\n关：把压缩结果放到一个新文件夹里，原图保持不动，更安全。",
  key:
    "TinyPNG 官方密钥（API Key），选填。\n\n· 留空：走免费通道，不限张数、压缩效果一样好，只是速度较慢（默认）。\n· 填写：走官方密钥通道，更稳定、更快，每个密钥每月 500 张。\n\n填多个可自动切换下一个（一行一个）；额度全部用完后会自动回退到免费通道，不会中断。\n\n可点右侧「获取密钥」到官网免费申请。",
};
const stopping = ref(false);

// —— 计时（累计已用时间，停止即冻结，继续压缩接着累加）——
const elapsedMs = ref(0);
const runStart = ref(0);
const nowTick = ref(0);
let timer: ReturnType<typeof setInterval> | undefined;

// —— 设置（持久化到 localStorage，重启保留）——
const backend = ref<Backend>("tinypng");
const outputFormat = ref<OutputFormat>("original");
const quality = ref<Quality>("standard");
const replaceOriginal = ref(true);
const outputFolder = ref("compressed");
const apiKeys = ref("");

// 功能模式：压缩 / 改拍摄信息
const mode = ref<"compress" | "metadata">("compress");

// 拍摄信息模板
const selectedTemplateId = ref("iphone15pro");
const userTemplates = ref<MetaTemplate[]>([]);
const showNewTpl = ref(false);
const blankTpl = (): MetaTemplate => ({ id: "", name: "", make: "Apple", model: "", software: "", lensModel: "" });
const newTpl = ref<MetaTemplate>(blankTpl());

const allTemplates = computed(() => [...BUILTIN_TEMPLATES, ...userTemplates.value]);
const selectedTemplate = computed(
  () => allTemplates.value.find((t) => t.id === selectedTemplateId.value) || null
);

function saveNewTemplate() {
  const t = newTpl.value;
  if (!t.name.trim()) return;
  const id = "u" + Date.now();
  userTemplates.value.push({ ...t, id, builtin: false });
  selectedTemplateId.value = id;
  showNewTpl.value = false;
  newTpl.value = blankTpl();
}

function deleteTemplate(id: string) {
  userTemplates.value = userTemplates.value.filter((t) => t.id !== id);
  if (selectedTemplateId.value === id) selectedTemplateId.value = "iphone15pro";
}

const SETTINGS_KEY = "tinypng.settings";
const TEMPLATES_KEY = "tinypng.metaTemplates";

function loadSettings() {
  try {
    const rawTpl = localStorage.getItem(TEMPLATES_KEY);
    if (rawTpl) {
      const arr = JSON.parse(rawTpl);
      if (Array.isArray(arr)) userTemplates.value = arr;
    }
    const raw = localStorage.getItem(SETTINGS_KEY);
    if (!raw) return;
    const s = JSON.parse(raw);
    if (s.backend === "tinypng" || s.backend === "local") backend.value = s.backend;
    if (["original", "webp", "png", "jpeg"].includes(s.outputFormat)) outputFormat.value = s.outputFormat;
    if (["high", "standard", "small"].includes(s.quality)) quality.value = s.quality;
    if (typeof s.replaceOriginal === "boolean") replaceOriginal.value = s.replaceOriginal;
    if (typeof s.outputFolder === "string") outputFolder.value = s.outputFolder;
    if (typeof s.apiKeys === "string") apiKeys.value = s.apiKeys;
    // 改信息入口隐藏期间，强制压缩模式（恢复功能时取消下一行注释）
    // if (s.mode === "compress" || s.mode === "metadata") mode.value = s.mode;
    if (typeof s.selectedTemplateId === "string") selectedTemplateId.value = s.selectedTemplateId;
  } catch {
    /* 忽略损坏的配置 */
  }
}

loadSettings();

function saveSettings() {
  try {
    localStorage.setItem(
      SETTINGS_KEY,
      JSON.stringify({
        backend: backend.value,
        outputFormat: outputFormat.value,
        quality: quality.value,
        replaceOriginal: replaceOriginal.value,
        outputFolder: outputFolder.value,
        apiKeys: apiKeys.value,
        mode: mode.value,
        selectedTemplateId: selectedTemplateId.value,
      })
    );
  } catch {
    /* 忽略写入失败 */
  }
}

watch(
  [backend, outputFormat, quality, replaceOriginal, outputFolder, apiKeys, mode, selectedTemplateId],
  saveSettings
);
watch(
  userTemplates,
  () => {
    try {
      localStorage.setItem(TEMPLATES_KEY, JSON.stringify(userTemplates.value));
    } catch {
      /* 忽略写入失败 */
    }
  },
  { deep: true }
);

const hasEntries = computed(() => entries.value.length > 0);
const failedEntries = computed(() => entries.value.filter((e) => e.status === "fail"));
// 尚未压缩成功的（续压目标）：从未处理的 pending，不含已 ok/skip
const pendingEntries = computed(() => entries.value.filter((e) => e.status === "pending"));
const stats = computed(() => {
  const okCount = entries.value.filter((e) => e.status === "ok").length;
  const skipped = entries.value.filter((e) => e.status === "skip").length;
  const failed = failedEntries.value.length;
  // 原/压后总大小：统计所有已处理项（ok + skip；skip 的压后=原大小）
  const processed = entries.value.filter(
    (e) => e.status === "ok" || e.status === "skip"
  );
  const totalOriginal = processed.reduce((s, e) => s + (e.originalSize || 0), 0);
  const totalCompressed = processed.reduce((s, e) => s + (e.compressedSize || 0), 0);
  const saved = totalOriginal - totalCompressed;
  const savedPercent = totalOriginal > 0 ? Math.round((saved / totalOriginal) * 100) : 0;
  return {
    ok: okCount,
    skipped,
    failed,
    totalOriginal,
    totalCompressed,
    saved,
    savedPercent,
    done: okCount + skipped + failed,
  };
});

const percent = computed(() =>
  entries.value.length ? Math.round((stats.value.done / entries.value.length) * 100) : 0
);
// 运行中实时累计，停止后显示冻结值
const displayMs = computed(() =>
  running.value ? elapsedMs.value + (nowTick.value - runStart.value) : elapsedMs.value
);

function basename(p: string): string {
  return p.split(/[/\\]/).pop() || p;
}

function formatBytes(bytes: number): string {
  if (bytes <= 0) return "0 B";
  const k = 1024;
  const sizes = ["B", "KB", "MB", "GB"];
  const i = Math.floor(Math.log(bytes) / Math.log(k));
  return `${parseFloat((bytes / Math.pow(k, i)).toFixed(2))} ${sizes[i]}`;
}

function formatDuration(ms: number): string {
  const s = Math.floor(ms / 1000);
  if (s < 60) return `${(ms / 1000).toFixed(1)}s`;
  const m = Math.floor(s / 60);
  return `${m}:${(s % 60).toString().padStart(2, "0")}`;
}

async function addRoots(paths: string[]) {
  if (entries.value.length === 0) elapsedMs.value = 0; // 全新批次重置计时
  const set = new Set(roots.value);
  for (const p of paths) set.add(p);
  roots.value = [...set];
  await refreshScan();
}

async function refreshScan() {
  try {
    const items = await invoke<{ path: string; name: string }[]>("scan_images", {
      roots: roots.value,
    });
    entries.value = items.map((i) => ({ ...i, status: "pending" as Status }));
  } catch {
    entries.value = roots.value.map((p) => ({
      path: p,
      name: basename(p),
      status: "pending" as Status,
    }));
  }
}

function clearAll() {
  roots.value = [];
  entries.value = [];
  elapsedMs.value = 0;
}

// 共享批处理骨架：重置状态 → 计时 → 监听进度 → 调后端命令 → 收尾。
// 两个功能（压缩 / 改信息）只在传入的 invoker 上不同。
async function runBatch(
  only: string[] | undefined,
  invoker: (roots: string[], only: string[] | null) => Promise<unknown>
) {
  if (running.value) return;
  const targets = only && only.length ? only : entries.value.map((e) => e.path);
  if (!targets.length) return;

  running.value = true;
  const targetSet = new Set(targets);
  entries.value.forEach((e) => {
    if (targetSet.has(e.path)) {
      e.status = "pending";
      e.savedPercent = undefined;
      e.error = undefined;
      e.originalSize = undefined;
      e.compressedSize = undefined;
    }
  });

  // 计时（在已有累计基础上继续）
  runStart.value = performance.now();
  nowTick.value = runStart.value;
  if (timer) clearInterval(timer);
  timer = setInterval(() => {
    nowTick.value = performance.now();
  }, 100);

  const byPath = new Map(entries.value.map((e, i) => [e.path, i]));
  let unlistenProg: (() => void) | undefined;
  try {
    const { listen } = await import("@tauri-apps/api/event");
    unlistenProg = await listen<ProgressPayload>("compress:progress", (ev) => {
      const p = ev.payload;
      const idx = byPath.get(p.path);
      if (idx === undefined) return;
      const e = entries.value[idx];
      if (p.status === "start") {
        e.status = "compressing";
      } else {
        e.status = p.status as Status;
        e.savedPercent = p.savedPercent;
        e.error = p.error ?? undefined;
        e.originalSize = p.originalSize;
        e.compressedSize = p.compressedSize;
      }
    });
    await invoker(roots.value, only ?? null);
  } catch (err) {
    console.error(err);
  } finally {
    if (timer) {
      clearInterval(timer);
      timer = undefined;
    }
    elapsedMs.value += performance.now() - runStart.value; // 冻结本次用时
    unlistenProg?.();
    running.value = false;
    stopping.value = false;
  }
}

// 功能一：压缩
function startCompress(only?: string[]) {
  const settings = {
    backend: backend.value,
    apiKeys: apiKeys.value
      .split("\n")
      .map((s) => s.trim())
      .filter(Boolean),
    replaceOriginal: replaceOriginal.value,
    outputFolder: outputFolder.value,
    outputFormat: outputFormat.value,
    quality: quality.value,
  };
  return runBatch(only, (rts, o) => invoke("compress", { roots: rts, settings, only: o }));
}

// 功能二：改拍摄信息（就地写入 EXIF，仅 JPEG，不压缩）
function startMetadata(only?: string[]) {
  const t = selectedTemplate.value;
  if (!t) return;
  const template = {
    make: t.make || undefined,
    model: t.model || undefined,
    software: t.software || undefined,
    lensMake: t.lensMake || undefined,
    lensModel: t.lensModel || undefined,
    artist: t.artist || undefined,
    copyright: t.copyright || undefined,
    description: t.description || undefined,
    datetime: t.datetime || undefined,
  };
  return runBatch(only, (rts, o) => invoke("apply_metadata", { roots: rts, template, only: o }));
}

// 主操作/重试按模式分派
function startAction(only?: string[]) {
  return mode.value === "metadata" ? startMetadata(only) : startCompress(only);
}

async function stop() {
  if (stopping.value) return;
  stopping.value = true; // 立即反馈，等待当前文件到边界后真正停止
  try {
    await invoke("cancel_compress");
  } catch {
    /* 忽略 */
  }
}

function retryFailed() {
  startAction(failedEntries.value.map((e) => e.path));
}
function retryOne(path: string) {
  startAction([path]);
}

// 跳转到 TinyPNG 开发者页获取 API Key（系统浏览器打开）
async function openApiKeyPage() {
  try {
    const { openUrl } = await import("@tauri-apps/plugin-opener");
    await openUrl("https://tinypng.com/developers");
  } catch (e) {
    console.error(e);
  }
}

// —— Tauri 原生拖拽 ——
let unlisten: (() => void) | undefined;
onMounted(async () => {
  try {
    const { getCurrentWebview } = await import("@tauri-apps/api/webview");
    unlisten = await getCurrentWebview().onDragDropEvent((event) => {
      const p = event.payload;
      if (p.type === "enter" || p.type === "over") {
        isDragging.value = true;
      } else if (p.type === "leave") {
        isDragging.value = false;
      } else if (p.type === "drop") {
        isDragging.value = false;
        addRoots(p.paths);
      }
    });
  } catch {
    /* 非 Tauri 环境 */
  }
});
onUnmounted(() => {
  unlisten?.();
  if (timer) clearInterval(timer);
});

// —— HTML5 拖拽：仅浏览器预览 ——
function onDragOver(e: DragEvent) {
  e.preventDefault();
  isDragging.value = true;
}
function onDragLeave() {
  isDragging.value = false;
}
function onDrop(e: DragEvent) {
  e.preventDefault();
  isDragging.value = false;
  const names = Array.from(e.dataTransfer?.files ?? []).map((f) => f.name);
  addRoots(names);
}
</script>

<template>
  <div class="app">
    <!-- 标题栏：可拖动窗口，双击最大化 -->
    <header class="titlebar" :class="{ mac: isMac }" data-tauri-drag-region>
      <div class="status-chip mono">
        <i class="dot" /> {{ backend === "tinypng" ? "TINYPNG" : "LOCAL" }}
      </div>
      <button class="icon-btn" title="设置" @click="showSettings = !showSettings">
        <svg viewBox="0 0 24 24" width="18" height="18" fill="none"
          stroke="currentColor" stroke-width="1.6">
          <circle cx="12" cy="12" r="3.2" />
          <path d="M12 2v3M12 19v3M2 12h3M19 12h3M4.9 4.9l2.1 2.1M17 17l2.1 2.1M19.1 4.9L17 7M7 17l-2.1 2.1" />
        </svg>
      </button>
    </header>

    <!-- 功能模式切换（改拍摄信息入口暂时隐藏，代码保留）
    <div class="modebar">
      <button :class="{ on: mode === 'compress' }" @click="mode = 'compress'">压缩图片</button>
      <button :class="{ on: mode === 'metadata' }" @click="mode = 'metadata'">改拍摄信息</button>
    </div>
    -->

    <!-- 主区 -->
    <main class="stage">
      <section
        v-if="!hasEntries"
        class="dropzone"
        :class="{ active: isDragging }"
        @dragover="onDragOver"
        @dragleave="onDragLeave"
        @drop="onDrop"
      >
        <div class="dz-glow" />
        <svg class="dz-icon" viewBox="0 0 24 24" width="46" height="46"
          fill="none" stroke="currentColor" stroke-width="1.4">
          <path d="M3 7.5A1.5 1.5 0 0 1 4.5 6h5l2 2.5h8A1.5 1.5 0 0 1 21 10v8.5A1.5 1.5 0 0 1 19.5 20h-15A1.5 1.5 0 0 1 3 18.5z" />
          <path d="M12 16v-5M9.5 13l2.5-2.5 2.5 2.5" />
        </svg>
        <p class="dz-title">拖拽<span>文件夹</span>或<span>图片</span>到此处</p>
        <p class="dz-sub mono">
          {{ mode === "metadata" ? "JPG — 写入拍摄信息（仅 JPEG）" : "JPG · PNG · WebP — 递归压缩整个目录" }}
        </p>
      </section>

      <section
        v-else
        class="list-wrap"
        @dragover="onDragOver"
        @dragleave="onDragLeave"
        @drop="onDrop"
      >
        <div class="list-head">
          <span class="mono">{{ entries.length }} 项 · 已处理 {{ stats.done }}</span>
          <button class="ghost-btn mono" :disabled="running" @click="clearAll">清空</button>
        </div>
        <ul class="list">
          <li v-for="e in entries" :key="e.path" class="row" :class="e.status">
            <span class="row-dot" :class="e.status" />
            <span class="row-name">{{ e.name }}</span>
            <span class="row-path mono">{{ e.path }}</span>
            <span class="row-tag mono">
              <template v-if="e.status === 'compressing'">{{ mode === "metadata" ? "写入中…" : "压缩中…" }}</template>
              <template v-else-if="e.status === 'ok'">{{ mode === "metadata" ? "已写入" : `-${e.savedPercent}%` }}</template>
              <template v-else-if="e.status === 'skip'">{{ mode === "metadata" ? "非 JPEG" : "已是最优" }}</template>
              <template v-else-if="e.status === 'fail'">{{ e.error || "失败" }}</template>
            </span>
            <button
              v-if="e.status === 'fail' && !running"
              class="row-retry"
              title="重试此项"
              @click="retryOne(e.path)"
            >↻</button>
          </li>
        </ul>
      </section>
    </main>

    <!-- 整体进度条 -->
    <div v-if="hasEntries" class="progressbar">
      <div class="fill" :style="{ width: percent + '%' }" />
    </div>

    <!-- 底部操作栏 -->
    <footer class="actionbar">
      <span v-if="running" class="hint mono">
        {{ stopping ? "停止中，等当前文件结束…" : `${mode === "metadata" ? "写入中" : "压缩中"} ${stats.done}/${entries.length}` }}
        · {{ formatDuration(displayMs) }}
      </span>
      <span v-else-if="stats.done" class="hint mono">
        <b class="ok">✓ {{ stats.ok }}</b>
        <b v-if="stats.skipped"> · {{ mode === "metadata" ? "非JPEG " : "跳过 " }}{{ stats.skipped }}</b>
        <b v-if="stats.failed" class="fail"> · 失败 {{ stats.failed }}</b>
        <template v-if="mode === 'compress'">
          · {{ formatBytes(stats.totalOriginal) }} → {{ formatBytes(stats.totalCompressed) }}
          · 省 {{ formatBytes(stats.saved) }} ({{ stats.savedPercent }}%)
        </template>
        · 耗时 {{ formatDuration(displayMs) }}
      </span>
      <span v-else class="hint mono">
        {{ hasEntries ? `就绪 · ${entries.length} 项` : "等待拖入…" }}
      </span>

      <div class="actions">
        <button v-if="stats.failed && !running" class="retry-btn mono" @click="retryFailed">
          ↻ 重试失败 {{ stats.failed }}
        </button>
        <button v-if="running" class="stop-btn" :disabled="stopping" @click="stop">
          {{ stopping ? "停止中…" : "停止" }}
        </button>
        <button
          v-else-if="pendingEntries.length"
          class="primary"
          @click="startAction(pendingEntries.map((e) => e.path))"
        >
          {{
            mode === "metadata"
              ? stats.done
                ? "继续写入"
                : "写入信息"
              : stats.done
                ? "继续压缩"
                : "开始压缩"
          }}
        </button>
      </div>
    </footer>

    <!-- 设置抽屉 -->
    <transition name="slide">
      <aside v-if="showSettings" class="drawer">
        <div class="drawer-head">
          <span class="mono">SETTINGS</span>
          <button class="icon-btn" @click="showSettings = false">✕</button>
        </div>

        <template v-if="mode === 'compress'">
        <div class="field">
          <div class="lbl-row">
            <label class="mono">压缩方式</label>
            <button class="help-dot" @click="toggleHelp('method')">?</button>
          </div>
          <div v-if="helpOpen === 'method'" class="help-box">{{ HELP.method }}</div>
          <div class="segment">
            <button :class="{ on: backend === 'tinypng' }" @click="backend = 'tinypng'">在线 TinyPNG</button>
            <button :class="{ on: backend === 'local' }" @click="backend = 'local'">本地压缩</button>
          </div>
        </div>

        <div class="field">
          <div class="lbl-row">
            <label class="mono">输出格式</label>
            <button class="help-dot" @click="toggleHelp('format')">?</button>
          </div>
          <div v-if="helpOpen === 'format'" class="help-box">{{ HELP.format }}</div>
          <div class="segment">
            <button
              v-for="f in FORMATS"
              :key="f.value"
              :class="{ on: outputFormat === f.value }"
              @click="outputFormat = f.value"
            >{{ f.label }}</button>
          </div>
        </div>

        <div v-if="backend === 'local'" class="field">
          <div class="lbl-row">
            <label class="mono">压缩强度</label>
            <button class="help-dot" @click="toggleHelp('quality')">?</button>
          </div>
          <div v-if="helpOpen === 'quality'" class="help-box">{{ HELP.quality }}</div>
          <div class="segment">
            <button
              v-for="qp in QUALITIES"
              :key="qp.value"
              :class="{ on: quality === qp.value }"
              @click="quality = qp.value"
            >{{ qp.label }}</button>
          </div>
        </div>

        <div class="field">
          <div class="field-head">
            <div class="lbl-row">
              <label class="mono">压缩后覆盖原图</label>
              <button class="help-dot" @click="toggleHelp('replace')">?</button>
            </div>
            <button class="switch" :class="{ on: replaceOriginal }" @click="replaceOriginal = !replaceOriginal">
              <span />
            </button>
          </div>
          <div v-if="helpOpen === 'replace'" class="help-box">{{ HELP.replace }}</div>
        </div>

        <div v-if="!replaceOriginal" class="field">
          <label class="mono">输出文件夹名</label>
          <input v-model="outputFolder" class="text mono" placeholder="compressed" />
        </div>

        <div v-if="backend === 'tinypng'" class="field">
          <div class="field-head">
            <div class="lbl-row">
              <label class="mono">TinyPNG 密钥</label>
              <button class="help-dot" @click="toggleHelp('key')">?</button>
            </div>
            <button class="link-btn mono" @click="openApiKeyPage">获取密钥 ↗</button>
          </div>
          <div v-if="helpOpen === 'key'" class="help-box">{{ HELP.key }}</div>
          <textarea v-model="apiKeys" class="text mono area" rows="3"
            placeholder="留空走免费通道；多个密钥一行一个" />
        </div>
        </template>

        <template v-if="mode === 'metadata'">
        <div class="field">
          <label class="mono">设备模板<span class="opt"> · 就地写入原图</span></label>
          <select v-model="selectedTemplateId" class="text mono">
            <option v-for="t in allTemplates" :key="t.id" :value="t.id">
              {{ t.name }}{{ t.builtin ? "" : " · 自定义" }}
            </option>
          </select>
          <div v-if="selectedTemplate" class="meta-preview mono">
            {{ selectedTemplate.make }} {{ selectedTemplate.model }}
            <span v-if="selectedTemplate.software">· iOS {{ selectedTemplate.software }}</span>
          </div>
          <div class="meta-actions">
            <button class="link-btn mono" @click="showNewTpl = !showNewTpl">＋ 新增模板</button>
            <button
              v-if="selectedTemplate && !selectedTemplate.builtin"
              class="link-btn danger mono"
              @click="deleteTemplate(selectedTemplateId)"
            >删除此模板</button>
          </div>

          <div v-if="showNewTpl" class="new-tpl">
            <input v-model="newTpl.name" class="text mono" placeholder="模板名（必填，如 我的 iPhone）" />
            <input v-model="newTpl.make" class="text mono" placeholder="Make 制造商（如 Apple）" />
            <input v-model="newTpl.model" class="text mono" placeholder="Model 型号（如 iPhone 15 Pro）" />
            <input v-model="newTpl.software" class="text mono" placeholder="Software 系统（如 17.5.1，可选）" />
            <input v-model="newTpl.lensModel" class="text mono" placeholder="镜头 LensModel（可选）" />
            <button class="save-tpl mono" @click="saveNewTemplate">保存模板</button>
          </div>
        </div>
        <p class="meta-note mono">⚠️ 就地改原图 EXIF（无损，不重压）。仅 JPEG 生效。</p>
        </template>
      </aside>
    </transition>
    <div v-if="showSettings" class="scrim" @click="showSettings = false" />
  </div>
</template>

<style scoped>
.app {
  display: flex;
  flex-direction: column;
  height: 100%;
  background: radial-gradient(120% 80% at 50% -10%, var(--bg-elev), var(--bg) 60%);
}

/* —— 标题栏 —— */
.titlebar {
  display: flex;
  align-items: center;
  gap: 12px;
  height: 30px;
  padding: 0 12px;
  border-bottom: 1px solid var(--line);
}
/* macOS Overlay 标题栏：给左上角交通灯让位 */
.titlebar.mac { padding-left: 76px; }
/* 胶囊点击穿透到 header，使拖在它上面也能移动窗口；按钮保持可点 */
.status-chip { pointer-events: none; }

.status-chip {
  margin-left: auto;
  display: flex; align-items: center; gap: 6px;
  font-size: 11px; letter-spacing: 1px;
  color: var(--text-muted);
  padding: 3px 9px;
  border: 1px solid var(--line);
  border-radius: 999px;
}
.status-chip .dot {
  width: 6px; height: 6px; border-radius: 50%;
  background: var(--green);
  box-shadow: 0 0 8px var(--green);
}
.icon-btn {
  display: grid; place-items: center;
  width: 26px; height: 26px;
  color: var(--text-muted);
  background: transparent; border: none; border-radius: var(--radius-sm);
  transition: all 0.15s;
}
.icon-btn:hover { color: var(--green); background: var(--green-wash); }

/* —— 模式切换 —— */
.modebar { display: flex; justify-content: center; gap: 6px; padding: 10px 12px 0; }
.modebar button {
  padding: 5px 16px; font-size: 12px;
  color: var(--text-muted); background: transparent;
  border: 1px solid var(--line); border-radius: 999px;
  transition: all 0.15s;
}
.modebar button:hover:not(.on) { color: var(--text); }
.modebar button.on {
  color: #06120c; background: var(--green);
  border-color: var(--green); font-weight: 600;
}
.meta-note { font-size: 11px; color: var(--warn); line-height: 1.5; }

/* —— 主区 —— */
.stage { flex: 1; overflow: hidden; padding: 16px; display: flex; }

.dropzone {
  position: relative;
  flex: 1;
  display: flex; flex-direction: column; align-items: center; justify-content: center;
  gap: 12px;
  border: 1.5px dashed var(--line-strong);
  border-radius: 14px;
  color: var(--text-muted);
  transition: all 0.2s ease;
  overflow: hidden;
}
.dropzone.active {
  border-color: var(--green);
  border-style: solid;
  color: var(--green);
  background: var(--green-wash);
}
.dz-glow {
  position: absolute; inset: 0;
  background: radial-gradient(50% 50% at 50% 50%, var(--green-glow), transparent 70%);
  opacity: 0; transition: opacity 0.25s;
}
.dropzone.active .dz-glow { opacity: 1; }
.dz-icon { position: relative; }
.dz-title { position: relative; font-size: 15px; color: var(--text); }
.dz-title span { color: var(--green); margin: 0 3px; }
.dz-sub { position: relative; font-size: 12px; color: var(--text-faint); }

/* 列表 */
.list-wrap { flex: 1; display: flex; flex-direction: column; min-height: 0; }
.list-head {
  display: flex; align-items: center; justify-content: space-between;
  font-size: 12px; color: var(--text-muted); padding: 0 4px 10px;
}
.ghost-btn {
  background: transparent; border: 1px solid var(--line);
  color: var(--text-muted); font-size: 11px;
  padding: 3px 10px; border-radius: 999px; transition: all 0.15s;
}
.ghost-btn:hover:not(:disabled) { color: var(--danger); border-color: var(--danger); }
.ghost-btn:disabled { opacity: 0.4; cursor: not-allowed; }
.list { flex: 1; overflow-y: auto; list-style: none; display: flex; flex-direction: column; gap: 2px; }
.row {
  display: flex; align-items: center; gap: 10px;
  padding: 9px 12px; border-radius: var(--radius-sm);
  border: 1px solid transparent;
  transition: background 0.15s;
}
.row:hover { background: var(--surface); border-color: var(--line); }
.row-dot { width: 6px; height: 6px; border-radius: 50%; background: var(--text-faint); flex: none; transition: all 0.2s; }
.row-dot.compressing { background: var(--warn); box-shadow: 0 0 8px var(--warn); animation: pulse 0.9s infinite; }
.row-dot.ok { background: var(--green); box-shadow: 0 0 8px var(--green); }
.row-dot.skip { background: var(--text-muted); }
.row-dot.fail { background: var(--danger); box-shadow: 0 0 8px var(--danger); }
@keyframes pulse { 50% { opacity: 0.35; } }
.row-name { color: var(--text); font-size: 13px; flex: none; max-width: 40%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.row-path { color: var(--text-faint); font-size: 11px; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; flex: 1; }
.row-tag { flex: none; font-size: 11px; color: var(--text-muted); }
.row.ok .row-tag { color: var(--green); }
.row.fail .row-tag { color: var(--danger); max-width: 36%; overflow: hidden; text-overflow: ellipsis; white-space: nowrap; }
.row-retry {
  flex: none; width: 22px; height: 22px;
  display: grid; place-items: center;
  color: var(--text-muted); background: transparent;
  border: 1px solid var(--line); border-radius: 6px;
  font-size: 13px; transition: all 0.15s;
}
.row-retry:hover { color: var(--green); border-color: var(--green); }

/* —— 进度条 —— */
.progressbar {
  height: 2px;
  background: var(--line);
  overflow: hidden;
}
.progressbar .fill {
  height: 100%;
  background: var(--green);
  box-shadow: 0 0 8px var(--green);
  transition: width 0.3s ease;
}

/* —— 底部操作栏 —— */
.actionbar {
  display: flex; align-items: center; gap: 12px;
  height: 58px; padding: 0 16px;
  border-top: 1px solid var(--line);
}
.hint { font-size: 12px; color: var(--text-muted); }
.hint b { font-weight: 500; }
.hint .ok { color: var(--green); }
.hint .fail { color: var(--danger); }
.actions { margin-left: auto; display: flex; align-items: center; gap: 10px; }
.primary {
  padding: 9px 22px;
  font-size: 13px; font-weight: 600;
  color: #06120C;
  background: var(--green);
  border: none; border-radius: var(--radius);
  box-shadow: 0 0 18px var(--green-glow);
  transition: all 0.15s;
}
.primary:hover:not(:disabled) { background: var(--green-hi); transform: translateY(-1px); }
.primary:disabled { background: var(--line-strong); color: var(--text-faint); box-shadow: none; cursor: not-allowed; }
.stop-btn {
  padding: 9px 22px; font-size: 13px; font-weight: 600;
  color: #fff; background: var(--danger);
  border: none; border-radius: var(--radius); transition: all 0.15s;
}
.stop-btn:hover:not(:disabled) { filter: brightness(1.1); }
.stop-btn:disabled { opacity: 0.55; cursor: default; }
.retry-btn {
  padding: 8px 14px; font-size: 12px;
  color: var(--warn); background: transparent;
  border: 1px solid var(--warn); border-radius: var(--radius);
  transition: all 0.15s;
}
.retry-btn:hover { background: rgba(255, 194, 75, 0.1); }

/* —— 设置抽屉 —— */
.scrim { position: fixed; inset: 0; background: rgba(0, 0, 0, 0.5); z-index: 10; }
.drawer {
  position: fixed; top: 0; right: 0; bottom: 0; z-index: 11;
  width: 320px; padding: 16px;
  background: var(--bg-elev);
  border-left: 1px solid var(--line-strong);
  display: flex; flex-direction: column; gap: 20px;
  overflow-y: auto;
}
.drawer-head {
  display: flex; align-items: center; justify-content: space-between;
  font-size: 12px; letter-spacing: 2px; color: var(--text-muted);
  padding-bottom: 12px; border-bottom: 1px solid var(--line);
}
.field { display: flex; flex-direction: column; gap: 8px; }
.field > label,
.field-label-row label { font-size: 11px; letter-spacing: 0.5px; color: var(--text-muted); }
.field .opt { color: var(--text-faint); letter-spacing: 0; }
.field-label-row { display: flex; align-items: center; justify-content: space-between; }
.field-head { display: flex; align-items: center; justify-content: space-between; }
.lbl-row { display: flex; align-items: center; gap: 6px; }
.lbl-row label { font-size: 11px; letter-spacing: 0.5px; color: var(--text-muted); }
.help-dot {
  width: 15px; height: 15px; flex: none;
  display: grid; place-items: center;
  font-size: 10px; line-height: 1; font-weight: 700;
  color: var(--text-muted); background: transparent;
  border: 1px solid var(--line-strong); border-radius: 50%;
  transition: all 0.15s;
}
.help-dot:hover { color: var(--green); border-color: var(--green); }
.help-box {
  font-size: 11px; line-height: 1.6; color: var(--text-muted);
  white-space: pre-line;
  padding: 9px 11px;
  background: var(--surface); border: 1px solid var(--line);
  border-left: 2px solid var(--green);
  border-radius: var(--radius-sm);
}
.link-btn {
  background: transparent; border: none; padding: 0;
  color: var(--green); font-size: 11px; cursor: pointer;
  transition: color 0.15s;
}
.link-btn:hover { color: var(--green-hi); text-decoration: underline; }
.link-btn.danger { color: var(--danger); }
.link-btn.danger:hover { color: var(--danger); }

select.text { appearance: none; -webkit-appearance: none; }
.meta-preview { font-size: 11px; color: var(--green); padding: 6px 2px 0; }
.meta-actions { display: flex; gap: 14px; padding-top: 4px; }
.new-tpl {
  display: flex; flex-direction: column; gap: 6px;
  padding: 10px; margin-top: 6px;
  background: var(--surface); border: 1px solid var(--line);
  border-radius: var(--radius-sm);
}
.save-tpl {
  margin-top: 2px; padding: 7px;
  font-size: 12px; font-weight: 600;
  color: #06120c; background: var(--green);
  border: none; border-radius: var(--radius-sm);
  transition: all 0.15s;
}
.save-tpl:hover { background: var(--green-hi); }
.row-field { flex-direction: row; align-items: center; justify-content: space-between; }

.segment { display: flex; gap: 4px; background: var(--surface); padding: 3px; border-radius: var(--radius-sm); border: 1px solid var(--line); }
.segment button {
  flex: 1; padding: 6px 4px; font-size: 12px;
  color: var(--text-muted); background: transparent;
  border: none; border-radius: 5px; transition: all 0.15s;
}
.segment button:hover:not(:disabled):not(.on) { color: var(--text); }
.segment button.on { color: #06120C; background: var(--green); font-weight: 600; }
.segment button.soon { color: var(--text-faint); font-size: 11px; cursor: not-allowed; }

.switch {
  width: 40px; height: 22px; padding: 2px;
  background: var(--surface); border: 1px solid var(--line-strong);
  border-radius: 999px; transition: all 0.2s;
}
.switch span { display: block; width: 16px; height: 16px; border-radius: 50%; background: var(--text-faint); transition: all 0.2s; }
.switch.on { background: var(--green-wash); border-color: var(--green); }
.switch.on span { background: var(--green); transform: translateX(18px); box-shadow: 0 0 8px var(--green); }

.text {
  width: 100%; padding: 9px 11px; font-size: 12px;
  color: var(--text); background: var(--surface);
  border: 1px solid var(--line-strong); border-radius: var(--radius-sm);
  outline: none; transition: border 0.15s; resize: none;
}
.text:focus { border-color: var(--green); }
.text::placeholder { color: var(--text-faint); }
.area { line-height: 1.6; }

.slide-enter-active, .slide-leave-active { transition: transform 0.22s ease; }
.slide-enter-from, .slide-leave-to { transform: translateX(100%); }
</style>
