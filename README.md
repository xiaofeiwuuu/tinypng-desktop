# TinyPNG Desktop

一个拖拽式的跨平台图片压缩桌面应用。把文件夹或图片拖进来即可批量压缩，支持**在线 TinyPNG** 与**本地压缩**两种方式。基于 Tauri 2 + Vue 3 + TypeScript，成品体积小、启动快。

## 功能特性

- **拖拽即压**：拖入文件夹（递归扫描子目录）或图片，一键批量压缩
- **两种压缩方式**
  - **在线 TinyPNG**：压缩率高、质量好（尤其 PNG）
    - 免费通道（默认，无需密钥）：不限张数，只是慢一些
    - 密钥通道（填 API Key）：更稳定更快，每密钥每月 500 张，**额度用完自动回退免费通道**，多密钥自动切换
  - **本地压缩**：`oxipng`（无损 PNG）/ `mozjpeg`（JPEG）/ `libwebp`（WebP）
    - 图片**不上传**、离线可用、不限量、并行处理、更快更隐私
- **格式转换**：原格式 / WebP / PNG / JPEG
- **输出策略**：压缩后覆盖原图，或输出到新文件夹（保持目录结构）
- **过程可控**：实时进度条、单文件状态、停止、续压、失败重试（单个/一键）
- **结果统计**：原总大小 → 压后总大小、节省体积与百分比、耗时
- **收益不足自动跳过**：压缩后不更小则保留原图
- **设置持久化**：所有设置本地保存，重启保留
- **术语帮助**：每个设置项旁有「?」说明

## 技术栈

| 层 | 技术 |
|----|------|
| 桌面壳 | Tauri 2 |
| 前端 | Vue 3 + TypeScript + Vite |
| 后端 | Rust |
| 在线压缩 | reqwest（TinyPNG 官方 API + 免费网页接口） |
| 本地压缩 | oxipng / mozjpeg / libwebp（image 解码，rayon 并行） |

## 开发环境准备

### 1. 基础工具
- [Node.js](https://nodejs.org/)（建议 18+）与 [pnpm](https://pnpm.io/)
- [Rust](https://www.rust-lang.org/tools/install)（`rustup` 安装）

### 2. 本地压缩的 C 依赖（重要）
本地压缩用到 `mozjpeg`（需 **nasm**）和 `libwebp`（需 **cmake**），编译前需先安装：

**macOS**
```bash
brew install nasm cmake pkg-config
```

**Windows**
```powershell
choco install nasm cmake
```

**Linux (Debian/Ubuntu)**
```bash
sudo apt install nasm cmake pkg-config
```

> 缺少 nasm/cmake 会导致 `mozjpeg-sys` / `libwebp-sys` 编译失败。

## 运行与打包

```bash
# 安装前端依赖
pnpm install

# 开发运行（首次会编译 Rust 依赖，稍慢）
pnpm tauri dev

# 打包当前平台的安装包
pnpm tauri build
```

打包产物在 `src-tauri/target/release/bundle/` 下（macOS `.dmg`/`.app`，Windows `.msi`/`.exe`）。

### 跨平台打包
Tauri 无法一台机器交叉编译所有平台：**Mac 版在 macOS 打、Windows 版在 Windows 打**。推荐用 GitHub Actions 矩阵构建（各用对应系统的 runner 原生编译）。

## 项目结构

```
tinypng-desktop/
├── src/                    # Vue 前端
│   ├── App.vue             # 主界面（拖拽、设置、进度、结果）
│   └── styles/tokens.css   # 设计 token（黑绿终端风）
├── src-tauri/              # Rust 后端
│   └── src/
│       ├── lib.rs          # Tauri 入口，注册命令
│       ├── compress.rs     # 扫描、批处理、进度事件、后端分流
│       ├── local.rs        # 本地压缩（oxipng/mozjpeg/libwebp）
│       └── metadata.rs     # 元数据写入（EXIF，功能暂隐藏）
└── 需求文档.md / 本地压缩与元数据需求.md
```

### 架构要点
压缩流水线（扫描去重、跳过判断、输出写盘、进度上报）在两种后端间**完全复用**，只有「字节 → 压缩字节」和执行模型（在线=顺序异步防限流 / 本地=rayon 并行）不同。

## 说明

- 免费通道基于 TinyPNG 网页接口，属非公开调用，接口变动可能失效；本地压缩为更稳定的长期方案。
- 在线模式会把图片上传到 TinyPNG 服务器；在意隐私请用本地压缩。
- 本地 PNG 采用无损优化（oxipng），压缩率通常略低于 TinyPNG 的有损方案，但零画质损失且无网络。

## 许可

MIT
