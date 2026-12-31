# PotRust 播放器

基于 Rust (`eframe` / `egui` OpenGL 后端) + 动态加载 `libmpv-2.dll` 构建的轻量级 **PotPlayer 风格**本地音视频播放器。

## 已实现功能（MVP + 硬件解码）

- **暗黑 PotPlayer 风界面**：黑曜石底色 + 经典琥珀金强调色，自动加载 Windows 中文字体（微软雅黑 / 黑体 / 宋体）。
- **OpenGL FBO 嵌入渲染**：通过 `libmpv` Render API (`opengl`) 渲染到离屏 FBO，再 `glBlitFramebuffer` 精准合成至主视口，确保 OSD、右键菜单、播放列表和控制栏均可无遮挡叠加在视频画面上。
- **硬件解码支持**：默认启用 `auto-copy` 自动硬解，支持一键切换：
  - `自动硬解 (auto-copy)`
  - `D3D11VA 硬解 (d3d11va-copy)`
  - `DXVA2 硬解 (dxva2-copy)`
  - `NVDEC 硬解 (nvdec-copy)`
  - `纯软解 (CPU)`
  - 顶栏实时显示当前视频分辨率、帧率与实际生效的硬解状态（`HW: D3D11VA-COPY` / `SW (CPU)`）。
- **核心播放控制**：播放 / 暂停 / 停止 / 进度条拖拽与悬停时间预览 / 音量（0%–150%）与静音 / 倍速（0.5x–3.0x）/ 逐帧步进。
- **全屏与置顶**：双击画面或 `Enter` 切换全屏，全屏下鼠标静止 2 秒后自动隐藏悬浮控制条；支持窗口置顶（`Ctrl+T`）。
- **播放列表**：右侧可折叠 / 可调节宽度面板，支持添加文件、递归添加文件夹、拖拽导入并播放、文件名筛选、上下移动、移除、清空、循环模式（列表循环 / 单曲循环 / 顺序播放）。
- **配置持久化**：自动保存音量、静音、倍速、硬解模式、循环模式、置顶、列表显隐、上次目录及播放列表至 `%APPDATA%\PotRust\config.json`。
- **命令行打开**：支持 `pot-rust.exe "video.mp4"` 直接启动并播放。

## 快捷键一览（对齐 PotPlayer）

| 快捷键 | 功能 |
| --- | --- |
| `Space` / 单击画面 | 播放 / 暂停 |
| `Enter` / 双击画面 | 进入 / 退出全屏 |
| `Esc` | 退出全屏 |
| `←` / `→` | 后退 / 快进 5 秒 |
| `Shift + ←` / `→` | 后退 / 快进 30 秒 |
| `Ctrl + ←` / `→` | 后退 / 快进 60 秒 |
| `D` / `F` | 上一帧 / 下一帧 |
| `↑` / `↓` / 滚轮 | 音量 ±5% |
| `M` | 静音切换 |
| `Z` / `X` / `C` | 倍速重置 / -0.1x / +0.1x |
| `PageUp` / `PageDown` | 上一个 / 下一个文件 |
| `F4` | 停止播放 |
| `F6` / `L` | 展开 / 收起播放列表 |
| `Ctrl + O` | 打开文件 |
| `Ctrl + D` | 打开文件夹 |
| `Ctrl + T` | 窗口置顶 |
| `Ctrl + H` | 循环切换硬解模式 |

## 目录结构

- `src/main.rs` — 启动入口、`eframe` (`glow`) 配置、命令行参数解析
- `src/app.rs` — PotPlayer 风格 UI、进度条、OSD 提示、右键菜单、全屏自动隐藏控制条
- `src/engine.rs` — `MpvEngine` 播放控制、硬解切换、遥测轮询、OpenGL FBO 渲染
- `src/mpv_ffi.rs` — `libloading` 动态加载 `libmpv-2.dll` 与 Win32 `wglGetProcAddress` 适配
- `src/playlist.rs` — 播放列表模型与递归媒体扫描
- `src/config.rs` — JSON 配置持久化
- `src/shortcuts.rs` — PotPlayer 快捷键映射
- `third_party/libmpv/` — 运行时 `libmpv-2.dll` 与 C 头文件

## 构建与运行

### 1. 准备 `libmpv-2.dll`

仓库不包含预编译的 `libmpv-2.dll`（体积约 116 MB）。请从 [shinchiro/mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake/releases)（或 [SourceForge 镜像](https://sourceforge.net/projects/mpv-player-windows/files/libmpv/)）下载 `mpv-dev-x86_64-*.7z`，解压其中的 `libmpv-2.dll` 放到以下任一位置：

- `third_party/libmpv/libmpv-2.dll`（推荐用于 `cargo run`）
- 与 `pot-rust.exe` 同级目录（推荐用于发布运行）
- 系统 `PATH` 环境变量目录

### 2. 编译与启动

```powershell
# 运行单元测试
cargo test

# 开发运行
cargo run

# 发布构建
cargo build --release
Copy-Item third_party\libmpv\libmpv-2.dll target\release\libmpv-2.dll -Force
.\target\release\pot-rust.exe
```

## 许可协议

本项目源代码基于 [MIT License](LICENSE) 开源；运行时动态加载的 `libmpv-2.dll` 遵循其自身许可证（GPLv2+ / LGPLv2+）。

