# PotRust 播放器 v0.2

基于 Rust (`eframe` / `egui`) + 动态加载 `libmpv-2.dll` 构建的轻量级 **PotPlayer 风格**本地音视频播放器，支持 **D3D11 零拷贝 `gpu-next` + HDR 直通/映射** 与 **OpenGL 透明叠加** 双渲染后端。

## 可以做什么

### 双渲染后端与 HDR（默认 D3D11 gpu-next）
- **D3D11 `gpu-next` 零拷贝模式（默认）**：原生 Win32 子窗口 `HWND` + `vo=gpu-next,gpu` + `gpu-api=d3d11` + `d3d11-flip=yes` + `hwdec=auto-safe / d3d11va`，解码帧全程留在显存不回传内存，大幅降低 4K/8K 播放功耗与 CPU 占用。
- **OpenGL 叠加模式**：离屏 FBO + `glBlitFramebuffer` 合成，OSD、右键菜单、半透明悬浮全屏控制条直接叠在画面上方，支持 `auto-copy / d3d11va-copy / dxva2-copy / nvdec-copy / CPU`。
- **实时无缝切换**：可在右侧「画面/HDR」面板一键切换渲染后端，自动保留当前文件、播放时间点、暂停状态、A-B 循环与画面变换。
- **HDR 与色调映射**：支持 `自动 (HDR直通/SDR映射)`、`强制 HDR 直通`、`BT.2446a`、`Spline`、`Reinhard`，顶栏自动识别并显示 HDR 标签（如 `HDR PQ 1000nit`）及实际生效的硬解管线（`HW: D3D11VA` / `SW (CPU)`）。

### 音轨 / 字幕
- 实时列出所有内嵌音轨与字幕轨，一键切换或关闭。
- **外挂字幕**：支持 `Alt+O` / 按钮选择，或直接将 `.srt` / `.ass` / `.ssa` / `.sub` / `.vtt` / `.sup` / `.idx` 拖入窗口无中断挂载。
- **字幕控制**：显隐开关（`V`）、延迟微调（`,` / `.` ±0.1s、`/` 重置、按钮 ±0.5s）。

### 播放增强
- **断点续播**：自动每 3 秒及退出/切集时保存进度（`%APPDATA%\PotRust\config.json`），仅记录有效区间（总长 ≥ 30s、距首尾 ≥ 5s），播放结束自动清除。
- **A-B 循环**：`[` 设 A 点、`]` 设 B 点、`\` 清除；进度条实时高亮青色循环区间与 A/B 竖线标记。
- **一键截图**：`Ctrl+E` / `Ctrl+S` 或底栏「截图」按钮保存含字幕 PNG 至 `图片/PotRust_Screenshots/`。
- **画面变换**：比例（默认 / `16:9` / `4:3` / `21:9` / `16:10` / `1:1`）、旋转（`0° / 90° / 180° / 270°`，`Ctrl+R`）、水平镜像 / 垂直翻转。

### 基础体验
- 暗黑琥珀金 PotPlayer 风 UI，自动加载 Windows 中文字体。
- 右侧可折叠多标签面板：**列表 | 音轨/字幕 | 画面/HDR | 快捷键**（与 D3D11 子窗口严格分区，无弹窗/菜单遮挡）。
- 播放列表支持递归目录扫描、拖放导入、筛选、上下移动、移除、清空、循环模式（列表 / 单曲 / 顺序）。
- 支持命令行参数启动：`pot-rust.exe "video.mkv"`。

## 快捷键一览

| 快捷键 | 功能 |
| --- | --- |
| `Space` / 单击画面 | 播放 / 暂停 |
| `Enter` / `Alt+Enter` / 双击画面 | 进入 / 退出全屏 |
| `Esc` | 退出全屏 |
| `←` / `→` | 后退 / 快进 5 秒 |
| `Shift + ←` / `→` | 后退 / 快进 30 秒 |
| `Ctrl + ←` / `→` | 后退 / 快进 60 秒 |
| `D` / `F` | 上一帧 / 下一帧 |
| `↑` / `↓` / 滚轮 | 音量 ±5% |
| `M` | 静音切换 |
| `Z` / `X` / `C` | 倍速重置 / -0.1x / +0.1x |
| `Alt + A` | 切换音轨 |
| `S` / `V` | 切换字幕轨 / 字幕显隐 |
| `Alt + O` | 加载外挂字幕 |
| `,` / `.` / `/` | 字幕延迟 -0.1s / +0.1s / 重置 |
| `[` / `]` / `\` | A-B 循环 A 点 / B 点 / 清除 |
| `Ctrl + E` / `Ctrl + S` | 截图 (PNG) |
| `Ctrl + R` | 画面旋转 +90° |
| `Ctrl + H` | 循环切换硬解模式 |
| `Ctrl + T` | 窗口置顶 |
| `F6` / `L` | 展开 / 收起侧栏 |
| `PageUp` / `PageDown` | 上一个 / 下一个文件 |
| `F4` | 停止播放 |
| `Ctrl + O` / `Ctrl + D` | 打开文件 / 打开文件夹 |

## 目录结构

- `src/main.rs` — 入口、`eframe` 配置与命令行参数
- `src/app.rs` — 主界面、进度条 A-B 标记、多标签控制面板、双后端切换
- `src/engine.rs` — `MpvEngine` 双后端播放核心、轨道/字幕/A-B/截图/HDR/画面变换
- `src/win32_host.rs` — Win32 原生视频宿主子窗口 `HWND`（D3D11 零拷贝直出与鼠标/拖放转发）
- `src/mpv_ffi.rs` — `libloading` 动态加载 `libmpv-2.dll` 与 `wglGetProcAddress` 适配
- `src/playlist.rs` — 播放列表与媒体/字幕扩展名识别
- `src/config.rs` — 配置持久化、硬解/HDR 模式映射与断点续播记录
- `src/shortcuts.rs` — PotPlayer 对齐快捷键映射

## 构建与运行

### 1. 准备 `libmpv-2.dll`

从 [shinchiro/mpv-winbuild-cmake](https://github.com/shinchiro/mpv-winbuild-cmake/releases)（或 [SourceForge 镜像](https://sourceforge.net/projects/mpv-player-windows/files/libmpv/)）下载 `mpv-dev-x86_64-*.7z`，将 `libmpv-2.dll` 放在：

- `third_party/libmpv/libmpv-2.dll`（用于 `cargo run`）
- 或与 `pot-rust.exe` 同级目录（用于发布运行）

### 2. 编译与测试

```powershell
cargo test
cargo build --release
Copy-Item third_party\libmpv\libmpv-2.dll target\release\libmpv-2.dll -Force
.\target\release\pot-rust.exe
```

## 许可协议

本项目源代码基于 [MIT License](LICENSE) 开源；运行时动态加载的 `libmpv-2.dll` 遵循其自身许可证（GPLv2+ / LGPLv2+）。
