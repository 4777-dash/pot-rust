use crate::config::{AppConfig, AspectRatio, BackdropMode, HdrMode, HwdecMode, RenderBackend};
use crate::engine::{EngineInitParams, MpvEngine, PlaybackSnapshot};
use crate::playlist::{format_time, Playlist, SUBTITLE_EXTENSIONS};
use crate::shortcuts::{poll_shortcut, ShortcutAction};
use crate::win32_host::{apply_window_backdrop, get_monitor_rect, HostEvent};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Margin, Order, Pos2, Rect,
    Response, RichText, Sense, Stroke, Vec2, ViewportCommand, WindowLevel,
};
use eframe::{egui_glow, glow};
use raw_window_handle::{HasWindowHandle, RawWindowHandle};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// Classic PotPlayer gold/amber + Windows 11 dark Mica palette
const BG_VIDEO: Color32 = Color32::from_rgb(0, 0, 0);
const BG_SOLID_BAR: Color32 = Color32::from_rgb(22, 23, 29);
const BG_SOLID_PANEL: Color32 = Color32::from_rgb(18, 19, 24);
const BG_CARD_HOVER: Color32 = Color32::from_rgb(44, 48, 60);
const BG_CARD_ACTIVE: Color32 = Color32::from_rgb(56, 48, 28);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(240, 242, 246);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(168, 174, 188);
const TEXT_MUTED: Color32 = Color32::from_rgb(120, 126, 140);
const ACCENT_GOLD: Color32 = Color32::from_rgb(245, 184, 46);
const ACCENT_HW: Color32 = Color32::from_rgb(46, 204, 113);
const ACCENT_HDR: Color32 = Color32::from_rgb(180, 120, 255);
const ACCENT_LOOP: Color32 = Color32::from_rgb(56, 189, 248);
const ACCENT_ERR: Color32 = Color32::from_rgb(235, 87, 87);

const SPEED_PRESETS: &[f64] = &[0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0];

fn bg_bar_for(mode: BackdropMode) -> Color32 {
    match mode {
        BackdropMode::Mica => Color32::from_rgba_unmultiplied(24, 26, 33, 108),
        BackdropMode::MicaAlt => Color32::from_rgba_unmultiplied(20, 22, 28, 138),
        BackdropMode::SolidDark => BG_SOLID_BAR,
    }
}

fn bg_panel_for(mode: BackdropMode) -> Color32 {
    match mode {
        BackdropMode::Mica => Color32::from_rgba_unmultiplied(20, 22, 28, 128),
        BackdropMode::MicaAlt => Color32::from_rgba_unmultiplied(16, 18, 24, 152),
        BackdropMode::SolidDark => BG_SOLID_PANEL,
    }
}

fn border_for(mode: BackdropMode) -> Color32 {
    match mode {
        BackdropMode::SolidDark => Color32::from_rgb(42, 45, 56),
        BackdropMode::Mica | BackdropMode::MicaAlt => Color32::from_rgba_unmultiplied(255, 255, 255, 22),
    }
}

fn bg_bar_glass() -> Color32 {
    Color32::from_rgba_unmultiplied(16, 17, 22, 214)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SideTab {
    Playlist,
    Tracks,
    VideoHdr,
    Shortcuts,
}

struct OsdToast {
    text: String,
    expires_at: Instant,
}

pub struct PotRustApp {
    engine: Option<Arc<Mutex<MpvEngine>>>,
    init_error: Option<String>,
    parent_hwnd: Option<isize>,
    config: AppConfig,
    playlist: Playlist,
    playlist_filter: String,
    side_tab: SideTab,
    snapshot: PlaybackSnapshot,
    fullscreen: bool,
    dragging_seek: bool,
    seek_preview_pos: f64,
    osd: Option<OsdToast>,
    hover_hint: Option<String>,
    last_mouse_pos: Option<Pos2>,
    last_mouse_move: Instant,
    last_title: String,
    last_config_save: Instant,
    last_resume_save: Instant,
    config_dirty: bool,
    startup_files: Vec<PathBuf>,
    startup_loaded: bool,
    pending_click_pause: Option<Instant>,
    pending_backend_switch: Option<RenderBackend>,
    gl_ctx: Option<Arc<glow::Context>>,
}

impl PotRustApp {
    pub fn new(cc: &eframe::CreationContext<'_>, startup_files: Vec<PathBuf>) -> Self {
        install_cjk_fonts(&cc.egui_ctx);
        let config = AppConfig::load();
        apply_potplayer_theme(&cc.egui_ctx, config.backdrop);

        let parent_hwnd = extract_win32_hwnd(cc);
        if let Some(hwnd) = parent_hwnd {
            apply_window_backdrop(hwnd, config.backdrop, false);
        }

        let mut playlist = Playlist::new(config.repeat_mode);
        for p in &config.recent_playlist {
            if p.exists() {
                playlist.add_path(p.clone());
            }
        }

        let gl_ctx = cc.gl.clone();
        let (engine, init_error) = match gl_ctx.as_ref() {
            Some(gl) => match MpvEngine::new(
                gl,
                cc.egui_ctx.clone(),
                EngineInitParams {
                    backend: config.backend,
                    volume: config.volume,
                    muted: config.muted,
                    speed: config.speed,
                    hwdec: config.hwdec,
                    hdr_mode: config.hdr_mode,
                    parent_hwnd,
                },
            ) {
                Ok(eng) => (Some(Arc::new(Mutex::new(eng))), None),
                Err(err) => (None, Some(err)),
            },
            None => (
                None,
                Some("未能获取 OpenGL 上下文（eframe glow 后端初始化失败）".to_string()),
            ),
        };

        let effective_backend = engine
            .as_ref()
            .and_then(|e| e.lock().ok().map(|g| g.backend))
            .unwrap_or(config.backend);

        if config.always_on_top {
            cc.egui_ctx
                .send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
        }

        Self {
            engine,
            init_error,
            parent_hwnd,
            snapshot: PlaybackSnapshot {
                volume: config.volume,
                muted: config.muted,
                speed: config.speed,
                backend: effective_backend,
                hdr_mode: config.hdr_mode,
                sub_visible: true,
                ..Default::default()
            },
            config,
            playlist,
            playlist_filter: String::new(),
            side_tab: SideTab::Playlist,
            fullscreen: false,
            dragging_seek: false,
            seek_preview_pos: 0.0,
            osd: None,
            hover_hint: None,
            last_mouse_pos: None,
            last_mouse_move: Instant::now(),
            last_title: String::new(),
            last_config_save: Instant::now(),
            last_resume_save: Instant::now(),
            config_dirty: false,
            startup_files,
            startup_loaded: false,
            pending_click_pause: None,
            pending_backend_switch: None,
            gl_ctx,
        }
    }

    /// Shows a hover tooltip safely: in OpenGL mode uses floating tooltip,
    /// in D3D11 child-HWND mode writes to `hover_hint` rendered inside the top bar so it NEVER renders behind video.
    fn hint(&mut self, resp: Response, text: &str) -> Response {
        if self.snapshot.backend == RenderBackend::OpenGlOverlay {
            resp.on_hover_text(text)
        } else {
            if resp.hovered() {
                self.hover_hint = Some(text.to_string());
            }
            resp
        }
    }

    fn show_osd(&mut self, msg: impl Into<String>) {
        self.osd = Some(OsdToast {
            text: msg.into(),
            expires_at: Instant::now() + Duration::from_millis(2200),
        });
    }

    fn active_osd_text(&self) -> Option<&str> {
        let toast = self.osd.as_ref()?;
        if Instant::now() < toast.expires_at {
            Some(&toast.text)
        } else {
            None
        }
    }

    fn mark_config_dirty(&mut self) {
        self.config.volume = self.snapshot.volume;
        self.config.muted = self.snapshot.muted;
        self.config.speed = self.snapshot.speed;
        self.config.repeat_mode = self.playlist.repeat_mode;
        self.config.recent_playlist = self.playlist.to_paths();
        self.config_dirty = true;
    }

    fn save_current_resume_pos(&mut self) {
        if !self.config.resume_enabled || !self.snapshot.has_media {
            return;
        }
        if let Some(item) = self.playlist.current_item() {
            let path = item.path.clone();
            self.config
                .set_resume_pos(&path, self.snapshot.time_pos, self.snapshot.duration);
            self.config_dirty = true;
        }
    }

    fn flush_config_if_needed(&mut self, force: bool) {
        if self.config_dirty && (force || self.last_config_save.elapsed() > Duration::from_secs(1)) {
            self.config.save();
            self.last_config_save = Instant::now();
            self.config_dirty = false;
        }
    }

    fn with_engine<R>(&self, f: impl FnOnce(&mut MpvEngine) -> R) -> Option<R> {
        let eng = self.engine.as_ref()?;
        let mut guard = eng.lock().ok()?;
        Some(f(&mut guard))
    }

    fn play_index(&mut self, index: usize) {
        self.save_current_resume_pos();
        let Some(item) = self.playlist.items.get(index).cloned() else {
            return;
        };
        if !item.path.exists() {
            self.show_osd(format!("文件不存在: {}", item.display_name));
            return;
        }
        let resume_pos = self.config.get_resume_pos(&item.path);
        let result = self.with_engine(|e| e.load_file_with_resume(&item.path, resume_pos));
        match result {
            Some(Ok(())) => {
                self.playlist.current = Some(index);
                if let Some(pos) = resume_pos {
                    self.show_osd(format!("▶ {} (续播 {})", item.display_name, format_time(pos)));
                } else {
                    self.show_osd(format!("▶ {}", item.display_name));
                }
                self.mark_config_dirty();
            }
            Some(Err(err)) => {
                self.show_osd(format!("打开失败: {err}"));
            }
            None => {}
        }
    }

    fn handle_incoming_paths(&mut self, paths: Vec<PathBuf>, play_first: bool) {
        if paths.is_empty() {
            return;
        }
        let mut media_paths = Vec::new();
        let mut sub_paths = Vec::new();

        for p in paths {
            if p.is_file() && Playlist::is_subtitle_file(&p) && self.snapshot.has_media {
                sub_paths.push(p);
            } else {
                media_paths.push(p);
            }
        }

        for sub in sub_paths {
            let name = sub
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            match self.with_engine(|e| e.add_subtitle_file(&sub)) {
                Some(Ok(())) => self.show_osd(format!("已加载外挂字幕: {name}")),
                Some(Err(err)) => self.show_osd(format!("字幕加载失败: {err}")),
                None => {}
            }
        }

        if media_paths.is_empty() {
            return;
        }
        let mut first_idx = None;
        for p in media_paths {
            if let Some(parent) = p.parent() {
                if p.is_file() {
                    self.config.last_dir = Some(parent.to_path_buf());
                } else if p.is_dir() {
                    self.config.last_dir = Some(p.clone());
                }
            }
            if let Some(idx) = self.playlist.add_path(p) {
                if first_idx.is_none() {
                    first_idx = Some(idx);
                }
            }
        }
        self.mark_config_dirty();
        if play_first {
            if let Some(idx) = first_idx {
                self.play_index(idx);
            }
        }
    }

    fn open_files_dialog(&mut self, play_first: bool) {
        let mut dialog =
            rfd::FileDialog::new().add_filter("媒体文件", crate::playlist::MEDIA_EXTENSIONS);
        if let Some(dir) = &self.config.last_dir {
            if dir.exists() {
                dialog = dialog.set_directory(dir);
            }
        }
        if let Some(files) = dialog.pick_files() {
            self.handle_incoming_paths(files, play_first);
        }
    }

    fn open_folder_dialog(&mut self, play_first: bool) {
        let mut dialog = rfd::FileDialog::new();
        if let Some(dir) = &self.config.last_dir {
            if dir.exists() {
                dialog = dialog.set_directory(dir);
            }
        }
        if let Some(dir) = dialog.pick_folder() {
            let added = self.playlist.add_folder(&dir);
            self.config.last_dir = Some(dir);
            if added.is_empty() {
                self.show_osd("该文件夹下未找到支持的媒体文件");
            } else {
                self.show_osd(format!("已添加 {} 个文件", added.len()));
                self.mark_config_dirty();
                if play_first {
                    self.play_index(added[0]);
                }
            }
        }
    }

    fn open_external_subtitle_dialog(&mut self) {
        if !self.snapshot.has_media {
            self.show_osd("请先打开视频文件再加载外挂字幕");
            return;
        }
        let mut dialog = rfd::FileDialog::new().add_filter("字幕文件", SUBTITLE_EXTENSIONS);
        if let Some(item) = self.playlist.current_item() {
            if let Some(parent) = item.path.parent() {
                dialog = dialog.set_directory(parent);
            }
        }
        if let Some(file) = dialog.pick_file() {
            let name = file
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            match self.with_engine(|e| e.add_subtitle_file(&file)) {
                Some(Ok(())) => self.show_osd(format!("已加载字幕: {name}")),
                Some(Err(err)) => self.show_osd(format!("字幕加载失败: {err}")),
                None => {}
            }
        }
    }

    fn take_screenshot(&mut self) {
        if !self.snapshot.has_media {
            self.show_osd("当前没有可截图的画面");
            return;
        }
        let dir = self.config.default_screenshot_dir();
        let stem = self
            .playlist
            .current_item()
            .and_then(|it| it.path.file_stem())
            .map(|s| sanitize_filename(&s.to_string_lossy()))
            .unwrap_or_else(|| "screenshot".to_string());
        let total_ms = (self.snapshot.time_pos.max(0.0) * 1000.0).round() as u64;
        let h = total_ms / 3_600_000;
        let m = (total_ms % 3_600_000) / 60_000;
        let s = (total_ms % 60_000) / 1000;
        let ms = total_ms % 1000;
        let filename = format!("{stem}_{h:02}-{m:02}-{s:02}-{ms:03}.png");
        let path = dir.join(&filename);
        match self.with_engine(|e| e.take_screenshot(&path, true)) {
            Some(Ok(_)) => self.show_osd(format!("已截图: {filename}")),
            Some(Err(err)) => self.show_osd(format!("截图失败: {err}")),
            None => {}
        }
    }

    fn switch_backend_now(&mut self, target: RenderBackend, ctx: &egui::Context) {
        let current_file = self.playlist.current_item().map(|i| i.path.clone());
        let resume_pos = if self.snapshot.has_media && self.snapshot.time_pos > 0.5 {
            Some(self.snapshot.time_pos)
        } else {
            None
        };
        let was_paused = self.snapshot.paused;
        let ab_a = self.snapshot.ab_loop_a;
        let ab_b = self.snapshot.ab_loop_b;
        let aspect = self.snapshot.aspect_ratio;
        let rotation = self.snapshot.rotation;

        let gl_arc = self.gl_ctx.clone();
        if let Some(eng) = self.engine.take() {
            if let Ok(mut guard) = eng.lock() {
                guard.shutdown(gl_arc.as_deref());
            }
        }

        self.config.backend = target;
        let Some(gl) = gl_arc.as_ref() else {
            self.init_error = Some("OpenGL 上下文不可用".to_string());
            return;
        };

        match MpvEngine::new(
            gl,
            ctx.clone(),
            EngineInitParams {
                backend: target,
                volume: self.config.volume,
                muted: self.config.muted,
                speed: self.config.speed,
                hwdec: self.config.hwdec,
                hdr_mode: self.config.hdr_mode,
                parent_hwnd: self.parent_hwnd,
            },
        ) {
            Ok(mut new_eng) => {
                new_eng.set_aspect_ratio(aspect);
                new_eng.set_rotation(rotation);
                if let Some(path) = current_file {
                    if path.exists() {
                        let _ = new_eng.load_file_with_resume(&path, resume_pos);
                        if was_paused {
                            new_eng.toggle_pause();
                        }
                        new_eng.restore_ab_loop(ab_a, ab_b);
                    }
                }
                let eff = new_eng.backend;
                self.snapshot = new_eng.snapshot.clone();
                self.snapshot.backend = eff;
                self.engine = Some(Arc::new(Mutex::new(new_eng)));
                self.init_error = None;
                self.show_osd(format!("渲染后端: {}", eff.label()));
                self.mark_config_dirty();
            }
            Err(err) => {
                self.init_error = Some(err);
            }
        }
    }

    fn set_backdrop(&mut self, mode: BackdropMode, ctx: &egui::Context) {
        self.config.backdrop = mode;
        apply_potplayer_theme(ctx, mode);
        if let Some(hwnd) = self.parent_hwnd {
            apply_window_backdrop(hwnd, mode, self.fullscreen);
        }
        self.show_osd(format!("背景材质: {}", mode.label()));
        self.mark_config_dirty();
    }

    fn set_hwdec(&mut self, mode: HwdecMode) {
        self.config.hwdec = mode;
        let backend = self.snapshot.backend;
        self.with_engine(|e| e.set_hwdec(mode));
        self.show_osd(format!("解码: {}", mode.label(backend)));
        self.mark_config_dirty();
    }

    fn set_hdr_mode(&mut self, mode: HdrMode) {
        self.config.hdr_mode = mode;
        self.with_engine(|e| e.set_hdr_mode(mode));
        self.snapshot.hdr_mode = mode;
        self.show_osd(format!("HDR: {}", mode.label()));
        self.mark_config_dirty();
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        if let Some(hwnd) = self.parent_hwnd {
            apply_window_backdrop(hwnd, self.config.backdrop, self.fullscreen);
        }
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.fullscreen));
        if self.fullscreen {
            // Immediately enter pure 0px-chrome edge-to-edge fullscreen
            self.last_mouse_move = Instant::now() - Duration::from_secs(10);
        } else {
            self.last_mouse_move = Instant::now();
        }
        ctx.request_repaint();
    }

    fn toggle_always_on_top(&mut self, ctx: &egui::Context) {
        self.config.always_on_top = !self.config.always_on_top;
        ctx.send_viewport_cmd(ViewportCommand::WindowLevel(if self.config.always_on_top {
            WindowLevel::AlwaysOnTop
        } else {
            WindowLevel::Normal
        }));
        self.show_osd(if self.config.always_on_top {
            "窗口已置顶"
        } else {
            "已取消置顶"
        });
        self.mark_config_dirty();
    }

    fn toggle_pause(&mut self) {
        if !self.snapshot.has_media {
            if let Some(idx) = self.playlist.current.or_else(|| {
                if self.playlist.items.is_empty() {
                    None
                } else {
                    Some(0)
                }
            }) {
                self.play_index(idx);
            }
            return;
        }
        self.with_engine(|e| e.toggle_pause());
        if let Some(snap) = self.with_engine(|e| e.snapshot.clone()) {
            self.snapshot = snap;
        }
        self.show_osd(if self.snapshot.paused {
            "⏸ 暂停"
        } else {
            "▶ 播放"
        });
    }

    fn open_tab(&mut self, tab: SideTab) {
        if self.config.show_playlist && self.side_tab == tab {
            self.config.show_playlist = false;
        } else {
            self.side_tab = tab;
            self.config.show_playlist = true;
        }
        self.mark_config_dirty();
    }

    fn apply_shortcut(&mut self, action: ShortcutAction, ctx: &egui::Context) {
        match action {
            ShortcutAction::TogglePause => self.toggle_pause(),
            ShortcutAction::Stop => {
                self.save_current_resume_pos();
                self.with_engine(|e| e.stop());
                self.show_osd("■ 已停止");
            }
            ShortcutAction::Seek(delta) => {
                self.with_engine(|e| e.seek_relative(delta));
                let sign = if delta >= 0.0 { "+" } else { "" };
                self.show_osd(format!("跳转 {sign}{delta:.0}s"));
            }
            ShortcutAction::FrameStep => {
                self.with_engine(|e| e.frame_step());
                self.show_osd("逐帧: 下一帧");
            }
            ShortcutAction::FrameBackStep => {
                self.with_engine(|e| e.frame_back_step());
                self.show_osd("逐帧: 上一帧");
            }
            ShortcutAction::VolumeDelta(delta) => {
                let target = (self.snapshot.volume + delta).clamp(0.0, 150.0);
                self.with_engine(|e| e.set_volume(target));
                self.snapshot.volume = target;
                self.show_osd(format!("音量 {target:.0}%"));
                self.mark_config_dirty();
            }
            ShortcutAction::ToggleMute => {
                self.with_engine(|e| e.toggle_mute());
                self.snapshot.muted = !self.snapshot.muted;
                self.show_osd(if self.snapshot.muted {
                    "已静音"
                } else {
                    "取消静音"
                });
                self.mark_config_dirty();
            }
            ShortcutAction::SpeedDelta(delta) => {
                let target = ((self.snapshot.speed + delta) * 10.0).round() / 10.0;
                let target = target.clamp(0.25, 4.0);
                self.with_engine(|e| e.set_speed(target));
                self.snapshot.speed = target;
                self.show_osd(format!("速度 {target:.2}x"));
                self.mark_config_dirty();
            }
            ShortcutAction::ResetSpeed => {
                self.with_engine(|e| e.set_speed(1.0));
                self.snapshot.speed = 1.0;
                self.show_osd("速度 1.00x");
                self.mark_config_dirty();
            }
            ShortcutAction::ToggleFullscreen => self.toggle_fullscreen(ctx),
            ShortcutAction::ExitFullscreen => {
                if self.fullscreen {
                    self.toggle_fullscreen(ctx);
                }
            }
            ShortcutAction::TogglePlaylist => self.open_tab(SideTab::Playlist),
            ShortcutAction::ToggleAlwaysOnTop => self.toggle_always_on_top(ctx),
            ShortcutAction::CycleHwdec => {
                let next = self.config.hwdec.next();
                self.set_hwdec(next);
            }
            ShortcutAction::OpenFile => self.open_files_dialog(true),
            ShortcutAction::OpenFolder => self.open_folder_dialog(true),
            ShortcutAction::PrevTrack => {
                if let Some(idx) = self.playlist.prev_index() {
                    self.play_index(idx);
                }
            }
            ShortcutAction::NextTrack => {
                if let Some(idx) = self.playlist.next_index(false) {
                    self.play_index(idx);
                }
            }
            ShortcutAction::CycleSubTrack => {
                if let Some(msg) = self.with_engine(|e| e.cycle_sub_track()) {
                    self.show_osd(msg);
                }
            }
            ShortcutAction::CycleAudioTrack => {
                if let Some(Some(label)) = self.with_engine(|e| e.cycle_audio_track()) {
                    self.show_osd(format!("音轨: {label}"));
                }
            }
            ShortcutAction::ToggleSubVisibility => {
                if let Some(vis) = self.with_engine(|e| e.toggle_sub_visibility()) {
                    self.show_osd(if vis { "字幕: 显示" } else { "字幕: 隐藏" });
                }
            }
            ShortcutAction::SubDelayDelta(delta) => {
                if let Some(val) = self.with_engine(|e| e.adjust_sub_delay(delta)) {
                    self.show_osd(format!("字幕延迟 {val:+.2}s"));
                }
            }
            ShortcutAction::ResetSubDelay => {
                self.with_engine(|e| e.reset_sub_delay());
                self.show_osd("字幕延迟 0.00s");
            }
            ShortcutAction::LoadExternalSub => self.open_external_subtitle_dialog(),
            ShortcutAction::SetLoopA => {
                if let Some(Some(a)) = self.with_engine(|e| e.set_ab_loop_a()) {
                    self.show_osd(format!("A-B 循环 A 点: {}", format_time(a)));
                }
            }
            ShortcutAction::SetLoopB => match self.with_engine(|e| e.set_ab_loop_b()) {
                Some(Some(b)) => self.show_osd(format!("A-B 循环 B 点: {}", format_time(b))),
                _ => self.show_osd("B 点需晚于 A 点"),
            },
            ShortcutAction::ClearLoop => {
                self.with_engine(|e| e.clear_ab_loop());
                self.show_osd("已清除 A-B 循环");
            }
            ShortcutAction::Screenshot => self.take_screenshot(),
            ShortcutAction::Rotate90 => {
                let next = (self.snapshot.rotation + 90) % 360;
                self.with_engine(|e| e.set_rotation(next));
                self.show_osd(format!("画面旋转: {next}°"));
            }
        }
    }

    fn drain_win32_host_events(&mut self, ctx: &egui::Context) {
        let events = self
            .with_engine(|e| {
                e.host
                    .as_ref()
                    .map(|h| h.drain_events())
                    .unwrap_or_default()
            })
            .unwrap_or_default();

        for ev in events {
            match ev {
                HostEvent::LeftClick => {
                    if self.snapshot.has_media {
                        self.pending_click_pause =
                            Some(Instant::now() + Duration::from_millis(210));
                    }
                }
                HostEvent::DoubleClick => {
                    self.pending_click_pause = None;
                    self.toggle_fullscreen(ctx);
                }
                HostEvent::RightClick => {
                    if self.fullscreen {
                        self.last_mouse_move = Instant::now();
                    } else {
                        self.side_tab = SideTab::VideoHdr;
                        self.config.show_playlist = true;
                        self.show_osd("已在右侧打开控制面板");
                        self.mark_config_dirty();
                    }
                }
                HostEvent::MouseWheel(steps) => {
                    let delta = (steps * 5.0) as f64;
                    let target = (self.snapshot.volume + delta).clamp(0.0, 150.0);
                    self.with_engine(|e| e.set_volume(target));
                    self.snapshot.volume = target;
                    self.show_osd(format!("音量 {target:.0}%"));
                    self.mark_config_dirty();
                }
                HostEvent::MouseMove => {
                    self.last_mouse_move = Instant::now();
                }
                HostEvent::DroppedFiles(files) => {
                    self.handle_incoming_paths(files, true);
                }
            }
        }
    }

    fn handle_dropped_files(&mut self, ctx: &egui::Context) {
        let dropped: Vec<PathBuf> = ctx.input(|i| {
            i.raw
                .dropped_files
                .iter()
                .filter_map(|f| f.path.clone())
                .collect()
        });
        if !dropped.is_empty() {
            self.handle_incoming_paths(dropped, true);
        }
    }

    fn update_window_title(&mut self, ctx: &egui::Context) {
        let title = if self.snapshot.has_media {
            let name = self
                .playlist
                .current_item()
                .map(|i| i.display_name.as_str())
                .filter(|s| !s.is_empty())
                .unwrap_or(self.snapshot.media_title.as_str());
            if name.is_empty() {
                "PotRust 播放器".to_string()
            } else {
                format!("{name} - PotRust")
            }
        } else {
            "PotRust 播放器".to_string()
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }

    fn render_top_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let title = if self.snapshot.has_media {
            self.playlist
                .current_item()
                .map(|i| i.display_name.clone())
                .unwrap_or_else(|| self.snapshot.media_title.clone())
        } else {
            "PotRust 播放器".to_string()
        };

        ui.horizontal_centered(|ui| {
            ui.add_space(8.0);
            ui.label(RichText::new("●").color(ACCENT_GOLD).size(12.5).strong());
            ui.label(RichText::new("PotRust").color(ACCENT_GOLD).strong().size(13.0));
            ui.separator();

            // Priority: OSD toast > hover hint (never occluded by D3D11 HWND!) > current filename
            if let Some(osd_text) = self.active_osd_text() {
                egui::Frame::NONE
                    .fill(Color32::from_rgba_unmultiplied(64, 52, 22, 180))
                    .stroke(Stroke::new(1.0_f32, ACCENT_GOLD.gamma_multiply(0.75)))
                    .corner_radius(CornerRadius::same(4))
                    .inner_margin(Margin::symmetric(8, 2))
                    .show(ui, |ui| {
                        ui.label(
                            RichText::new(osd_text)
                                .color(ACCENT_GOLD)
                                .strong()
                                .size(11.6),
                        );
                    });
            } else if let Some(hint) = self.hover_hint.as_deref() {
                ui.label(
                    RichText::new(hint)
                        .color(Color32::from_rgb(205, 214, 232))
                        .size(11.8),
                );
            } else {
                ui.add(
                    egui::Label::new(RichText::new(title).color(TEXT_PRIMARY).size(12.4))
                        .truncate(),
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);

                let r = ui.selectable_label(
                    self.config.show_playlist && self.side_tab == SideTab::Shortcuts,
                    RichText::new("?").size(12.5),
                );
                if self.hint(r, "快捷键速查").clicked() {
                    self.open_tab(SideTab::Shortcuts);
                }

                let r = ui.selectable_label(
                    self.config.show_playlist && self.side_tab == SideTab::VideoHdr,
                    RichText::new("画面/HDR").size(11.5),
                );
                if self
                    .hint(r, "渲染后端 / Mica 材质 / 硬解 / HDR / 比例 / 旋转")
                    .clicked()
                {
                    self.open_tab(SideTab::VideoHdr);
                }

                let r = ui.selectable_label(
                    self.config.show_playlist && self.side_tab == SideTab::Tracks,
                    RichText::new("音轨/字幕").size(11.5),
                );
                if self
                    .hint(r, "切换音轨、字幕轨、外挂字幕、字幕延迟")
                    .clicked()
                {
                    self.open_tab(SideTab::Tracks);
                }

                let r = ui.selectable_label(
                    self.config.show_playlist && self.side_tab == SideTab::Playlist,
                    RichText::new("播放列表").size(11.5),
                );
                if self.hint(r, "播放列表 (F6 / L)").clicked() {
                    self.open_tab(SideTab::Playlist);
                }

                let r = ui.selectable_label(
                    self.config.always_on_top,
                    RichText::new(if self.config.always_on_top {
                        "已置顶"
                    } else {
                        "置顶"
                    })
                    .size(11.5),
                );
                if self.hint(r, "窗口置顶 (Ctrl+T)").clicked() {
                    self.toggle_always_on_top(ctx);
                }

                let r = ui.button(RichText::new("打开").size(11.5));
                if self.hint(r, "打开媒体文件 (Ctrl+O)").clicked() {
                    self.open_files_dialog(true);
                }

                let hw_color = if !self.snapshot.has_media {
                    TEXT_MUTED
                } else if self.snapshot.is_hwdec_active() {
                    ACCENT_HW
                } else {
                    ACCENT_GOLD
                };
                let r = ui.button(
                    RichText::new(self.snapshot.hwdec_badge())
                        .color(hw_color)
                        .strong()
                        .size(11.0),
                );
                if self.hint(r, "点击切换硬解 / 渲染后端 (Ctrl+H)").clicked() {
                    self.side_tab = SideTab::VideoHdr;
                    self.config.show_playlist = true;
                }

                if let Some(hdr_badge) = self.snapshot.hdr_badge() {
                    let r = ui.button(
                        RichText::new(hdr_badge)
                            .color(ACCENT_HDR)
                            .strong()
                            .size(11.0),
                    );
                    if self.hint(r, "HDR 色域与色调映射设置").clicked() {
                        self.side_tab = SideTab::VideoHdr;
                        self.config.show_playlist = true;
                    }
                }

                if self.snapshot.has_media && self.snapshot.video_w > 0 {
                    let meta = if self.snapshot.fps > 0.1 {
                        format!(
                            "{}×{} {:.1}fps",
                            self.snapshot.video_w, self.snapshot.video_h, self.snapshot.fps
                        )
                    } else {
                        format!("{}×{}", self.snapshot.video_w, self.snapshot.video_h)
                    };
                    ui.label(RichText::new(meta).color(TEXT_SECONDARY).size(11.0));
                }
            });
        });
    }

    fn render_bottom_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.vertical(|ui| {
            // 1. Seek Timeline Bar — timestamp preview is rendered STRICTLY INSIDE the bottom panel
            //    so it can NEVER be clipped behind the D3D11 child HWND!
            let duration = self.snapshot.duration.max(0.0);
            let cur_pos = if self.dragging_seek {
                self.seek_preview_pos
            } else {
                self.snapshot.time_pos
            };

            let (bar_rect, bar_resp) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), 28.0),
                Sense::click_and_drag(),
            );
            let painter = ui.painter_at(bar_rect);

            let line_y = bar_rect.bottom() - 8.0;
            let track_h = if bar_resp.hovered() || self.dragging_seek {
                5.0
            } else {
                3.5
            };
            let track_rect = Rect::from_center_size(
                Pos2::new(bar_rect.center().x, line_y),
                Vec2::new((bar_rect.width() - 20.0).max(10.0), track_h),
            );
            painter.rect_filled(
                track_rect,
                CornerRadius::same(3),
                Color32::from_rgba_unmultiplied(255, 255, 255, 42),
            );

            // A-B loop range highlight
            if duration > 0.01 {
                if let Some(a) = self.snapshot.ab_loop_a {
                    let af = (a / duration).clamp(0.0, 1.0) as f32;
                    let ax = track_rect.left() + track_rect.width() * af;
                    if let Some(b) = self.snapshot.ab_loop_b {
                        let bf = (b / duration).clamp(0.0, 1.0) as f32;
                        let bx = track_rect.left() + track_rect.width() * bf;
                        if bx > ax {
                            let loop_rect = Rect::from_min_max(
                                Pos2::new(ax, track_rect.top() - 1.5),
                                Pos2::new(bx, track_rect.bottom() + 1.5),
                            );
                            painter.rect_filled(
                                loop_rect,
                                CornerRadius::same(2),
                                ACCENT_LOOP.gamma_multiply(0.5),
                            );
                        }
                        painter.line_segment(
                            [Pos2::new(bx, line_y - 6.0), Pos2::new(bx, line_y + 6.0)],
                            Stroke::new(2.0_f32, ACCENT_LOOP),
                        );
                    }
                    painter.line_segment(
                        [Pos2::new(ax, line_y - 6.0), Pos2::new(ax, line_y + 6.0)],
                        Stroke::new(2.0_f32, ACCENT_LOOP),
                    );
                }
            }

            let frac = if duration > 0.01 {
                (cur_pos / duration).clamp(0.0, 1.0) as f32
            } else {
                0.0
            };
            let fill_w = track_rect.width() * frac;
            if fill_w > 0.5 {
                let fill_rect = Rect::from_min_size(track_rect.min, Vec2::new(fill_w, track_h));
                painter.rect_filled(fill_rect, CornerRadius::same(3), ACCENT_GOLD);
            }

            if bar_resp.hovered() || self.dragging_seek {
                let knob_pos = Pos2::new(track_rect.left() + fill_w, line_y);
                painter.circle_filled(knob_pos, 5.5, ACCENT_GOLD);
                painter.circle_stroke(knob_pos, 5.5, Stroke::new(1.5_f32, Color32::WHITE));
            }

            if duration > 0.01 {
                if let Some(pointer) = bar_resp.hover_pos() {
                    let hfrac =
                        ((pointer.x - track_rect.left()) / track_rect.width()).clamp(0.0, 1.0);
                    let htime = duration * hfrac as f64;
                    if bar_resp.hovered() || self.dragging_seek {
                        // Draw hover timestamp chip STRICTLY inside bar_rect upper lane (zero HWND clipping!)
                        let tip_text = format_time(htime);
                        let tip_w = (tip_text.len() as f32) * 7.2 + 14.0;
                        let tip_x = pointer
                            .x
                            .clamp(track_rect.left() + tip_w * 0.5, track_rect.right() - tip_w * 0.5);
                        let tip_rect = Rect::from_center_size(
                            Pos2::new(tip_x, bar_rect.top() + 8.0),
                            Vec2::new(tip_w, 15.0),
                        );
                        painter.rect_filled(
                            tip_rect,
                            CornerRadius::same(3),
                            Color32::from_rgba_unmultiplied(15, 16, 22, 232),
                        );
                        painter.rect_stroke(
                            tip_rect,
                            CornerRadius::same(3),
                            Stroke::new(1.0_f32, ACCENT_GOLD.gamma_multiply(0.7)),
                            egui::StrokeKind::Inside,
                        );
                        painter.text(
                            tip_rect.center(),
                            Align2::CENTER_CENTER,
                            tip_text,
                            FontId::monospace(10.8),
                            ACCENT_GOLD,
                        );
                        // Cursor guide tick
                        painter.line_segment(
                            [Pos2::new(pointer.x, line_y - 5.0), Pos2::new(pointer.x, line_y + 5.0)],
                            Stroke::new(1.0_f32, Color32::from_rgba_unmultiplied(255, 255, 255, 150)),
                        );
                    }
                    if bar_resp.dragged() || bar_resp.drag_started() {
                        self.dragging_seek = true;
                        self.seek_preview_pos = htime;
                    } else if bar_resp.clicked() {
                        self.with_engine(|e| e.seek_absolute(htime));
                        self.snapshot.time_pos = htime;
                    }
                }
                if self.dragging_seek && !bar_resp.dragged() {
                    let target = self.seek_preview_pos;
                    self.dragging_seek = false;
                    self.with_engine(|e| e.seek_absolute(target));
                    self.snapshot.time_pos = target;
                }
            }

            // 2. Transport Controls Row
            ui.horizontal_centered(|ui| {
                ui.add_space(8.0);
                let play_label = if !self.snapshot.has_media || self.snapshot.paused {
                    "▶ 播放"
                } else {
                    "⏸ 暂停"
                };
                let play_btn = egui::Button::new(
                    RichText::new(play_label)
                        .color(Color32::from_rgb(16, 17, 20))
                        .strong()
                        .size(12.0),
                )
                .fill(ACCENT_GOLD)
                .min_size(Vec2::new(62.0, 26.0));
                let r = ui.add(play_btn);
                if self.hint(r, "播放 / 暂停 (Space)").clicked() {
                    self.toggle_pause();
                }

                let r = ui.add(egui::Button::new("■").min_size(Vec2::new(26.0, 26.0)));
                if self.hint(r, "停止 (F4)").clicked() {
                    self.save_current_resume_pos();
                    self.with_engine(|e| e.stop());
                    self.show_osd("■ 已停止");
                }
                let r = ui.add(egui::Button::new("⏮").min_size(Vec2::new(26.0, 26.0)));
                if self.hint(r, "上一个 (PageUp)").clicked() {
                    if let Some(idx) = self.playlist.prev_index() {
                        self.play_index(idx);
                    }
                }
                let r = ui.add(egui::Button::new("⏭").min_size(Vec2::new(26.0, 26.0)));
                if self.hint(r, "下一个 (PageDown)").clicked() {
                    if let Some(idx) = self.playlist.next_index(false) {
                        self.play_index(idx);
                    }
                }

                ui.add_space(4.0);
                ui.label(
                    RichText::new(format!("{} / {}", format_time(cur_pos), format_time(duration)))
                        .monospace()
                        .color(TEXT_PRIMARY)
                        .size(12.0),
                );

                ui.separator();

                let a_label = self
                    .snapshot
                    .ab_loop_a
                    .map(|a| format!("A:{}", format_time(a)))
                    .unwrap_or_else(|| "A".to_string());
                let r = ui.selectable_label(
                    self.snapshot.ab_loop_a.is_some(),
                    RichText::new(a_label).size(11.0),
                );
                if self.hint(r, "设置 A-B 循环 A 点 ([)").clicked() {
                    if let Some(Some(a)) = self.with_engine(|e| e.set_ab_loop_a()) {
                        self.show_osd(format!("A 点: {}", format_time(a)));
                    }
                }
                let b_label = self
                    .snapshot
                    .ab_loop_b
                    .map(|b| format!("B:{}", format_time(b)))
                    .unwrap_or_else(|| "B".to_string());
                let r = ui.selectable_label(
                    self.snapshot.ab_loop_b.is_some(),
                    RichText::new(b_label).size(11.0),
                );
                if self.hint(r, "设置 A-B 循环 B 点 (])").clicked() {
                    match self.with_engine(|e| e.set_ab_loop_b()) {
                        Some(Some(b)) => self.show_osd(format!("B 点: {}", format_time(b))),
                        _ => self.show_osd("B 点需晚于 A 点"),
                    }
                }
                if self.snapshot.ab_loop_a.is_some() || self.snapshot.ab_loop_b.is_some() {
                    let r = ui.small_button("×AB");
                    if self.hint(r, "清除 A-B 循环 (\\)").clicked() {
                        self.with_engine(|e| e.clear_ab_loop());
                        self.show_osd("已清除 A-B 循环");
                    }
                }

                let r = ui.button(RichText::new("截图").size(11.5));
                if self
                    .hint(r, "截图到 图片/PotRust_Screenshots (Ctrl+E / Ctrl+S)")
                    .clicked()
                {
                    self.take_screenshot();
                }

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(8.0);
                    let fs_text = if self.fullscreen { "退出全屏" } else { "全屏" };
                    let r = ui.add(egui::Button::new(fs_text).min_size(Vec2::new(48.0, 26.0)));
                    if self
                        .hint(r, "全屏切换 (F11 / Enter / 双击画面)")
                        .clicked()
                    {
                        self.toggle_fullscreen(ctx);
                    }

                    let mut vol = self.snapshot.volume;
                    let slider = egui::Slider::new(&mut vol, 0.0..=150.0)
                        .show_value(false)
                        .trailing_fill(true);
                    ui.spacing_mut().slider_width = 76.0;
                    let r = ui.add(slider);
                    if self.hint(r, "音量 (↑/↓ 或滚轮)").changed() {
                        self.with_engine(|e| e.set_volume(vol));
                        self.snapshot.volume = vol;
                        self.mark_config_dirty();
                    }

                    let mute_label = if self.snapshot.muted || self.snapshot.volume <= 0.1 {
                        "静音".to_string()
                    } else {
                        format!("{:.0}%", self.snapshot.volume)
                    };
                    let r = ui.add(
                        egui::Button::new(RichText::new(mute_label).size(11.0))
                            .min_size(Vec2::new(40.0, 26.0)),
                    );
                    if self.hint(r, "静音切换 (M)").clicked() {
                        self.with_engine(|e| e.toggle_mute());
                        self.snapshot.muted = !self.snapshot.muted;
                        self.mark_config_dirty();
                    }

                    let r = ui.small_button("+");
                    if self.hint(r, "加速 +0.1x (C)").clicked() {
                        let target = ((self.snapshot.speed + 0.1) * 10.0).round() / 10.0;
                        let target = target.clamp(0.25, 4.0);
                        self.with_engine(|e| e.set_speed(target));
                        self.snapshot.speed = target;
                        self.show_osd(format!("速度 {target:.2}x"));
                        self.mark_config_dirty();
                    }
                    let r = ui.button(RichText::new(format!("{:.2}x", self.snapshot.speed)).size(11.0));
                    if self.hint(r, "点击重置为 1.00x (Z)").clicked() {
                        self.with_engine(|e| e.set_speed(1.0));
                        self.snapshot.speed = 1.0;
                        self.show_osd("速度 1.00x");
                        self.mark_config_dirty();
                    }
                    let r = ui.small_button("-");
                    if self.hint(r, "减速 -0.1x (X)").clicked() {
                        let target = ((self.snapshot.speed - 0.1) * 10.0).round() / 10.0;
                        let target = target.clamp(0.25, 4.0);
                        self.with_engine(|e| e.set_speed(target));
                        self.snapshot.speed = target;
                        self.show_osd(format!("速度 {target:.2}x"));
                        self.mark_config_dirty();
                    }

                    let r = ui.button(RichText::new(self.playlist.repeat_mode.badge()).size(11.0));
                    if self.hint(r, "切换循环模式").clicked() {
                        self.playlist.repeat_mode = self.playlist.repeat_mode.next();
                        self.show_osd(self.playlist.repeat_mode.label());
                        self.mark_config_dirty();
                    }
                });
            });
        });
    }

    fn render_side_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.vertical(|ui| {
            ui.add_space(5.0);
            ui.horizontal(|ui| {
                ui.add_space(6.0);
                for (tab, label) in [
                    (SideTab::Playlist, "列表"),
                    (SideTab::Tracks, "音轨/字幕"),
                    (SideTab::VideoHdr, "画面/HDR"),
                    (SideTab::Shortcuts, "快捷键"),
                ] {
                    if ui
                        .selectable_label(self.side_tab == tab, RichText::new(label).size(11.5))
                        .clicked()
                    {
                        self.side_tab = tab;
                    }
                }
            });
            ui.separator();

            match self.side_tab {
                SideTab::Playlist => self.render_playlist_tab(ui),
                SideTab::Tracks => self.render_tracks_tab(ui),
                SideTab::VideoHdr => self.render_video_hdr_tab(ui, ctx),
                SideTab::Shortcuts => self.render_shortcuts_tab(ui),
            }
        });
    }

    fn render_playlist_tab(&mut self, ui: &mut egui::Ui) {
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.label(
                RichText::new(format!("{} 项", self.playlist.items.len()))
                    .color(TEXT_SECONDARY)
                    .size(12.0),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(6.0);
                let r = ui.small_button("清空");
                if self.hint(r, "清空播放列表").clicked() {
                    self.playlist.clear();
                    self.mark_config_dirty();
                }
                let r = ui.small_button("+目录");
                if self.hint(r, "添加文件夹 (Ctrl+D)").clicked() {
                    self.open_folder_dialog(false);
                }
                let r = ui.small_button("+文件");
                if self.hint(r, "添加文件到播放列表").clicked() {
                    self.open_files_dialog(false);
                }
            });
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(8.0);
            ui.add_sized(
                [ui.available_width() - 8.0, 24.0],
                egui::TextEdit::singleline(&mut self.playlist_filter).hint_text("筛选文件名..."),
            );
        });
        ui.add_space(4.0);

        let filter_lower = self.playlist_filter.trim().to_ascii_lowercase();
        let mut action_play: Option<usize> = None;
        let mut action_remove: Option<usize> = None;
        let mut action_move: Option<(usize, usize)> = None;
        let mut pending_hint: Option<String> = None;
        let is_gl = self.snapshot.backend == RenderBackend::OpenGlOverlay;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.playlist.items.is_empty() {
                    ui.add_space(28.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("列表为空").color(TEXT_MUTED).size(13.0));
                        ui.add_space(6.0);
                        ui.label(
                            RichText::new("可拖入视频或点击上方添加")
                                .color(TEXT_MUTED)
                                .size(11.5),
                        );
                    });
                    return;
                }

                let total = self.playlist.items.len();
                for (idx, item) in self.playlist.items.iter().enumerate() {
                    if !filter_lower.is_empty()
                        && !item.display_name.to_ascii_lowercase().contains(&filter_lower)
                    {
                        continue;
                    }
                    let is_cur = self.playlist.current == Some(idx);
                    let row_bg = if is_cur {
                        BG_CARD_ACTIVE.gamma_multiply(0.82)
                    } else {
                        Color32::TRANSPARENT
                    };

                    let row = egui::Frame::NONE
                        .fill(row_bg)
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::symmetric(8, 5))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if is_cur {
                                    let (bar_r, _) = ui.allocate_exact_size(
                                        Vec2::new(3.0, 20.0),
                                        Sense::hover(),
                                    );
                                    ui.painter().rect_filled(
                                        bar_r,
                                        CornerRadius::same(1),
                                        ACCENT_GOLD,
                                    );
                                }
                                ui.label(
                                    RichText::new(format!("{:02}", idx + 1))
                                        .monospace()
                                        .color(if is_cur { ACCENT_GOLD } else { TEXT_MUTED })
                                        .size(11.0),
                                );

                                let name_resp = ui.add(
                                    egui::Label::new(
                                        RichText::new(&item.display_name)
                                            .color(if is_cur { ACCENT_GOLD } else { TEXT_PRIMARY })
                                            .size(12.0),
                                    )
                                    .truncate()
                                    .sense(Sense::click()),
                                );
                                let path_str = item.path.to_string_lossy().into_owned();
                                let name_resp = if is_gl {
                                    name_resp.on_hover_text(&path_str)
                                } else {
                                    if name_resp.hovered() {
                                        pending_hint = Some(path_str);
                                    }
                                    name_resp
                                };
                                if name_resp.double_clicked() {
                                    action_play = Some(idx);
                                }

                                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                    if ui.small_button("×").clicked() {
                                        action_remove = Some(idx);
                                    }
                                    if idx + 1 < total && ui.small_button("↓").clicked() {
                                        action_move = Some((idx, idx + 1));
                                    }
                                    if idx > 0 && ui.small_button("↑").clicked() {
                                        action_move = Some((idx, idx - 1));
                                    }
                                    if !item.ext.is_empty() {
                                        ui.label(
                                            RichText::new(&item.ext).color(TEXT_MUTED).size(10.0),
                                        );
                                    }
                                });
                            });
                        });

                    let resp = row.response.interact(Sense::click());
                    if resp.hovered() && !is_cur {
                        ui.painter().rect_filled(
                            resp.rect,
                            CornerRadius::same(4),
                            BG_CARD_HOVER.gamma_multiply(0.35),
                        );
                    }
                    if resp.double_clicked() {
                        action_play = Some(idx);
                    }
                }
            });

        if let Some(h) = pending_hint {
            self.hover_hint = Some(h);
        }
        if let Some(idx) = action_play {
            self.play_index(idx);
        } else if let Some(idx) = action_remove {
            self.playlist.remove(idx);
            self.mark_config_dirty();
        } else if let Some((from, to)) = action_move {
            self.playlist.move_item(from, to);
            self.mark_config_dirty();
        }
    }

    fn render_tracks_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("音轨 (Alt+A 切换)")
                            .color(ACCENT_GOLD)
                            .strong()
                            .size(12.5),
                    );
                });
                ui.add_space(4.0);
                let active_aid = self.snapshot.active_audio_id();
                let mut select_audio: Option<Option<i64>> = None;
                if self.snapshot.audio_tracks.is_empty() {
                    ui.horizontal(|ui| {
                        ui.add_space(12.0);
                        ui.label(RichText::new("当前无音轨信息").color(TEXT_MUTED).size(11.5));
                    });
                } else {
                    for track in &self.snapshot.audio_tracks {
                        ui.horizontal(|ui| {
                            ui.add_space(8.0);
                            if ui
                                .selectable_label(
                                    active_aid == Some(track.id),
                                    RichText::new(track.display_label()).size(11.8),
                                )
                                .clicked()
                            {
                                select_audio = Some(Some(track.id));
                            }
                        });
                    }
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        if ui
                            .selectable_label(
                                active_aid.is_none(),
                                RichText::new("静音/禁用音轨").size(11.5),
                            )
                            .clicked()
                        {
                            select_audio = Some(None);
                        }
                    });
                }
                if let Some(id) = select_audio {
                    self.with_engine(|e| e.set_audio_track(id));
                    self.show_osd(match id {
                        Some(i) => format!("已切换音轨 #{i}"),
                        None => "已禁用音轨".to_string(),
                    });
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("字幕轨 (S 切换)")
                            .color(ACCENT_GOLD)
                            .strong()
                            .size(12.5),
                    );
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(8.0);
                        let r = ui.small_button("加载外挂字幕");
                        if self
                            .hint(r, "Alt+O，或直接将 .srt/.ass/.vtt 拖入窗口")
                            .clicked()
                        {
                            self.open_external_subtitle_dialog();
                        }
                    });
                });
                ui.add_space(4.0);

                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    if ui
                        .selectable_label(
                            self.snapshot.sub_visible,
                            RichText::new(if self.snapshot.sub_visible {
                                "字幕显示: 开 (V)"
                            } else {
                                "字幕显示: 关 (V)"
                            })
                            .size(11.5),
                        )
                        .clicked()
                    {
                        self.with_engine(|e| e.toggle_sub_visibility());
                    }
                });

                ui.add_space(4.0);
                let active_sid = self.snapshot.active_sub_id();
                let mut select_sub: Option<Option<i64>> = None;
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    if ui
                        .selectable_label(active_sid.is_none(), RichText::new("关闭字幕").size(11.8))
                        .clicked()
                    {
                        select_sub = Some(None);
                    }
                });
                for track in &self.snapshot.sub_tracks {
                    ui.horizontal(|ui| {
                        ui.add_space(8.0);
                        if ui
                            .selectable_label(
                                active_sid == Some(track.id),
                                RichText::new(track.display_label()).size(11.8),
                            )
                            .clicked()
                        {
                            select_sub = Some(Some(track.id));
                        }
                    });
                }
                if let Some(id) = select_sub {
                    self.with_engine(|e| e.set_sub_track(id));
                    self.show_osd(match id {
                        Some(i) => format!("已切换字幕 #{i}"),
                        None => "已关闭字幕".to_string(),
                    });
                }

                ui.add_space(10.0);
                ui.separator();
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new(format!("字幕延迟: {:+.2}s", self.snapshot.sub_delay))
                            .color(ACCENT_GOLD)
                            .strong()
                            .size(12.0),
                    );
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    for (lbl, delta) in [("-0.5s", -0.5), ("-0.1s", -0.1)] {
                        if ui.small_button(lbl).clicked() {
                            if let Some(v) = self.with_engine(|e| e.adjust_sub_delay(delta)) {
                                self.show_osd(format!("字幕延迟 {v:+.2}s"));
                            }
                        }
                    }
                    let r = ui.small_button("重置");
                    if self.hint(r, "重置字幕延迟 (/)").clicked() {
                        self.with_engine(|e| e.reset_sub_delay());
                        self.show_osd("字幕延迟 0.00s");
                    }
                    for (lbl, delta) in [("+0.1s", 0.1), ("+0.5s", 0.5)] {
                        if ui.small_button(lbl).clicked() {
                            if let Some(v) = self.with_engine(|e| e.adjust_sub_delay(delta)) {
                                self.show_osd(format!("字幕延迟 {v:+.2}s"));
                            }
                        }
                    }
                });
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    ui.add_space(8.0);
                    ui.label(
                        RichText::new("快捷键: , / . 微调 ±0.1s，/ 重置；拖放字幕直接挂载")
                            .color(TEXT_MUTED)
                            .size(10.8),
                    );
                });
            });
    }

    fn render_video_hdr_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                let pad = |ui: &mut egui::Ui| {
                    ui.add_space(8.0);
                };

                // Backdrop (Windows 11 Mica / Mica Alt / Solid)
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    pad(ui);
                    ui.label(RichText::new("背景材质 (Win11)").color(ACCENT_GOLD).strong().size(12.5));
                });
                for mode in BackdropMode::ALL {
                    ui.horizontal(|ui| {
                        pad(ui);
                        if ui
                            .selectable_label(
                                self.config.backdrop == mode,
                                RichText::new(mode.label()).size(11.6),
                            )
                            .clicked()
                            && self.config.backdrop != mode
                        {
                            self.set_backdrop(mode, ctx);
                        }
                    });
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                // Render Backend
                ui.horizontal(|ui| {
                    pad(ui);
                    ui.label(RichText::new("渲染后端").color(ACCENT_GOLD).strong().size(12.5));
                });
                for b in RenderBackend::ALL {
                    ui.horizontal(|ui| {
                        pad(ui);
                        if ui
                            .selectable_label(
                                self.snapshot.backend == b,
                                RichText::new(b.label()).size(11.6),
                            )
                            .clicked()
                            && self.snapshot.backend != b
                        {
                            self.pending_backend_switch = Some(b);
                        }
                    });
                }
                if !self.snapshot.current_vo.is_empty() {
                    ui.horizontal(|ui| {
                        pad(ui);
                        ui.label(
                            RichText::new(format!("当前 VO: {}", self.snapshot.current_vo))
                                .color(TEXT_SECONDARY)
                                .size(11.0),
                        );
                    });
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                // Hardware Decoding
                ui.horizontal(|ui| {
                    pad(ui);
                    ui.label(
                        RichText::new("硬件解码 (Ctrl+H)")
                            .color(ACCENT_GOLD)
                            .strong()
                            .size(12.5),
                    );
                });
                let backend = self.snapshot.backend;
                for mode in HwdecMode::ALL {
                    ui.horizontal(|ui| {
                        pad(ui);
                        if ui
                            .selectable_label(
                                self.config.hwdec == mode,
                                RichText::new(mode.label(backend)).size(11.6),
                            )
                            .clicked()
                        {
                            self.set_hwdec(mode);
                        }
                    });
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                // HDR / Tone Mapping
                ui.horizontal(|ui| {
                    pad(ui);
                    ui.label(
                        RichText::new("HDR 与色调映射")
                            .color(ACCENT_HDR)
                            .strong()
                            .size(12.5),
                    );
                });
                for mode in HdrMode::ALL {
                    ui.horizontal(|ui| {
                        pad(ui);
                        if ui
                            .selectable_label(
                                self.config.hdr_mode == mode,
                                RichText::new(mode.label()).size(11.6),
                            )
                            .clicked()
                        {
                            self.set_hdr_mode(mode);
                        }
                    });
                }
                if self.snapshot.has_media && !self.snapshot.video_primaries.is_empty() {
                    ui.horizontal(|ui| {
                        pad(ui);
                        ui.label(
                            RichText::new(format!(
                                "色域: {} · 曲线: {} · 峰值: {:.0} nit",
                                self.snapshot.video_primaries.to_ascii_uppercase(),
                                self.snapshot.video_gamma.to_ascii_uppercase(),
                                self.snapshot.video_max_luma
                            ))
                            .color(TEXT_SECONDARY)
                            .size(10.8),
                        );
                    });
                }

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                // Aspect Ratio
                ui.horizontal(|ui| {
                    pad(ui);
                    ui.label(RichText::new("画面比例").color(ACCENT_GOLD).strong().size(12.5));
                });
                ui.horizontal_wrapped(|ui| {
                    pad(ui);
                    for ratio in AspectRatio::ALL {
                        if ui
                            .selectable_label(self.snapshot.aspect_ratio == ratio, ratio.label())
                            .clicked()
                        {
                            self.with_engine(|e| e.set_aspect_ratio(ratio));
                            self.show_osd(format!("画面比例: {}", ratio.label()));
                        }
                    }
                });

                ui.add_space(6.0);

                // Rotation & Mirror
                ui.horizontal(|ui| {
                    pad(ui);
                    ui.label(
                        RichText::new("旋转 / 镜像 (Ctrl+R)")
                            .color(ACCENT_GOLD)
                            .strong()
                            .size(12.5),
                    );
                });
                ui.horizontal_wrapped(|ui| {
                    pad(ui);
                    for deg in [0_i64, 90, 180, 270] {
                        if ui
                            .selectable_label(self.snapshot.rotation == deg, format!("{deg}°"))
                            .clicked()
                        {
                            self.with_engine(|e| e.set_rotation(deg));
                            self.show_osd(format!("画面旋转: {deg}°"));
                        }
                    }
                });
                ui.horizontal(|ui| {
                    pad(ui);
                    if ui.selectable_label(self.snapshot.hflip, "水平镜像").clicked() {
                        if let Some(on) = self.with_engine(|e| e.toggle_hflip()) {
                            self.show_osd(if on { "水平镜像: 开" } else { "水平镜像: 关" });
                        }
                    }
                    if ui.selectable_label(self.snapshot.vflip, "垂直翻转").clicked() {
                        if let Some(on) = self.with_engine(|e| e.toggle_vflip()) {
                            self.show_osd(if on { "垂直翻转: 开" } else { "垂直翻转: 关" });
                        }
                    }
                });

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    pad(ui);
                    ui.label(RichText::new("倍速预设").color(ACCENT_GOLD).strong().size(12.5));
                });
                ui.horizontal_wrapped(|ui| {
                    pad(ui);
                    for &sp in SPEED_PRESETS {
                        if ui
                            .selectable_label(
                                (self.snapshot.speed - sp).abs() < 0.01,
                                format!("{sp:.2}x"),
                            )
                            .clicked()
                        {
                            self.with_engine(|e| e.set_speed(sp));
                            self.snapshot.speed = sp;
                            self.show_osd(format!("速度 {sp:.2}x"));
                            self.mark_config_dirty();
                        }
                    }
                });

                ui.add_space(8.0);
                ui.separator();
                ui.add_space(6.0);

                ui.horizontal(|ui| {
                    pad(ui);
                    let mut resume = self.config.resume_enabled;
                    if ui.checkbox(&mut resume, "启用断点续播").changed() {
                        self.config.resume_enabled = resume;
                        self.mark_config_dirty();
                    }
                });
                ui.horizontal(|ui| {
                    pad(ui);
                    if ui.small_button("截图目录").clicked() {
                        let dir = self.config.default_screenshot_dir();
                        let _ = std::fs::create_dir_all(&dir);
                        let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                    }
                    if ui.small_button("清空续播记录").clicked() {
                        self.config.resume_positions.clear();
                        self.mark_config_dirty();
                        self.show_osd("已清空所有断点续播记录");
                    }
                });
            });
    }

    fn render_shortcuts_tab(&self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(6.0);
                egui::Grid::new("shortcuts_grid")
                    .striped(true)
                    .spacing([14.0, 5.0])
                    .show(ui, |ui| {
                        let rows = [
                            ("Space / 单击", "播放 / 暂停"),
                            ("F11 / Enter / 双击", "全屏切换"),
                            ("Esc", "退出全屏"),
                            ("← / →", "±5 秒"),
                            ("Shift + ← / →", "±30 秒"),
                            ("Ctrl + ← / →", "±60 秒"),
                            ("D / F", "上一帧 / 下一帧"),
                            ("↑ / ↓ / 滚轮", "音量 ±5%"),
                            ("M", "静音"),
                            ("Z / X / C", "倍速重置 / ±0.1x"),
                            ("Alt + A", "切换音轨"),
                            ("S / V", "切换字幕 / 显隐"),
                            ("Alt + O", "加载外挂字幕"),
                            (", / . / /", "字幕延迟 ±0.1s / 重置"),
                            ("[ / ] / \\", "A-B 循环 A / B / 清除"),
                            ("Ctrl + E / S", "截图 (PNG)"),
                            ("Ctrl + R", "旋转 90°"),
                            ("Ctrl + H", "切换硬解模式"),
                            ("Ctrl + T", "窗口置顶"),
                            ("F6 / L", "切换侧栏"),
                            ("PageUp / Down", "上 / 下一个文件"),
                            ("F4", "停止播放"),
                            ("Ctrl + O / D", "打开文件 / 文件夹"),
                        ];
                        for (k, v) in rows {
                            ui.label(RichText::new(k).color(ACCENT_GOLD).monospace().size(11.0));
                            ui.label(RichText::new(v).color(TEXT_PRIMARY).size(11.2));
                            ui.end_row();
                        }
                    });
            });
    }

    fn sync_win32_host_geometry(&self, ctx: &egui::Context, rect: Rect, pure_fullscreen: bool) {
        let should_show = self.snapshot.has_media && self.init_error.is_none();
        let (x, y, w, h) = if pure_fullscreen {
            if let Some(hwnd) = self.parent_hwnd {
                if let Some((_mx, _my, mw, mh)) = get_monitor_rect(hwnd) {
                    (0, 0, mw, mh)
                } else {
                    let ppp = ctx.pixels_per_point();
                    let s = ctx.screen_rect();
                    (0, 0, (s.width() * ppp).round() as i32, (s.height() * ppp).round() as i32)
                }
            } else {
                let ppp = ctx.pixels_per_point();
                let s = ctx.screen_rect();
                (0, 0, (s.width() * ppp).round() as i32, (s.height() * ppp).round() as i32)
            }
        } else {
            let ppp = ctx.pixels_per_point();
            (
                (rect.left() * ppp).round() as i32,
                (rect.top() * ppp).round() as i32,
                (rect.width() * ppp).round() as i32,
                (rect.height() * ppp).round() as i32,
            )
        };

        self.with_engine(|e| {
            if let Some(host) = e.host.as_mut() {
                host.set_visible(should_show);
                if should_show {
                    host.set_rect(x, y, w, h);
                }
            }
        });
    }

    fn render_video_viewport(
        &mut self,
        ui: &mut egui::Ui,
        ctx: &egui::Context,
        pure_fullscreen: bool,
    ) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, Sense::click());

        // When idle with Mica/MicaAlt enabled, leave the viewport FULLY TRANSPARENT so native Mica shines through!
        let idle_bg = if !self.snapshot.has_media
            && !self.fullscreen
            && self.config.backdrop != BackdropMode::SolidDark
        {
            Color32::TRANSPARENT
        } else {
            BG_VIDEO
        };
        if idle_bg != Color32::TRANSPARENT {
            ui.painter().rect_filled(rect, CornerRadius::ZERO, idle_bg);
        }

        if self.snapshot.backend == RenderBackend::D3d11GpuNext {
            self.sync_win32_host_geometry(ctx, rect, pure_fullscreen);
        }

        if let Some(err) = self.init_error.clone() {
            ui.painter().text(
                rect.center() - Vec2::new(0.0, 20.0),
                Align2::CENTER_CENTER,
                "媒体内核初始化失败",
                FontId::proportional(20.0),
                ACCENT_ERR,
            );
            ui.painter().text(
                rect.center() + Vec2::new(0.0, 32.0),
                Align2::CENTER_CENTER,
                err,
                FontId::proportional(12.5),
                TEXT_SECONDARY,
            );
            return;
        }

        if self.snapshot.has_media {
            if self.snapshot.backend == RenderBackend::OpenGlOverlay {
                let ppp = ctx.pixels_per_point();
                let window_h_px = (ctx.screen_rect().height() * ppp).round() as i32;
                let dst_x = (rect.left() * ppp).round() as i32;
                let dst_w = (rect.width() * ppp).round() as i32;
                let dst_h = (rect.height() * ppp).round() as i32;
                let dst_y_bottom = window_h_px - (rect.bottom() * ppp).round() as i32;

                if let Some(eng) = self.engine.as_ref().map(Arc::clone) {
                    let cb = egui_glow::CallbackFn::new(move |_info, painter| {
                        if let Ok(mut guard) = eng.lock() {
                            guard.render_into_viewport(
                                painter.gl(),
                                dst_x,
                                dst_y_bottom,
                                dst_w,
                                dst_h,
                            );
                        }
                    });
                    ui.painter().add(egui::PaintCallback {
                        rect,
                        callback: Arc::new(cb),
                    });
                }
            }
        } else {
            // Crisp minimal Fluent/Mica idle canvas
            let center = rect.center();
            ui.painter().circle_filled(
                center - Vec2::new(0.0, 36.0),
                44.0,
                Color32::from_rgba_unmultiplied(245, 184, 46, 22),
            );
            ui.painter().circle_stroke(
                center - Vec2::new(0.0, 36.0),
                42.0,
                Stroke::new(2.0_f32, ACCENT_GOLD),
            );
            let tri = vec![
                center + Vec2::new(-11.0, -53.0),
                center + Vec2::new(21.0, -36.0),
                center + Vec2::new(-11.0, -19.0),
            ];
            ui.painter()
                .add(egui::Shape::convex_polygon(tri, ACCENT_GOLD, Stroke::NONE));
            ui.painter().text(
                center + Vec2::new(0.0, 26.0),
                Align2::CENTER_CENTER,
                "PotRust 播放器",
                FontId::proportional(21.0),
                TEXT_PRIMARY,
            );
            ui.painter().text(
                center + Vec2::new(0.0, 54.0),
                Align2::CENTER_CENTER,
                format!(
                    "{}  ·  {}  ·  拖放视频或字幕到此处播放",
                    self.config.backdrop.label(),
                    self.snapshot.backend.label(),
                ),
                FontId::proportional(12.0),
                TEXT_SECONDARY,
            );

            egui::Area::new(Id::new("idle_buttons_area"))
                .order(Order::Middle)
                .fixed_pos(center + Vec2::new(-112.0, 78.0))
                .show(ctx, |ui| {
                    ui.horizontal(|ui| {
                        let open_btn = egui::Button::new(
                            RichText::new("打开文件")
                                .color(Color32::from_rgb(16, 17, 20))
                                .strong(),
                        )
                        .fill(ACCENT_GOLD)
                        .min_size(Vec2::new(104.0, 32.0));
                        if ui.add(open_btn).clicked() {
                            self.open_files_dialog(true);
                        }
                        if ui
                            .add(egui::Button::new("打开文件夹").min_size(Vec2::new(104.0, 32.0)))
                            .clicked()
                        {
                            self.open_folder_dialog(true);
                        }
                    });
                });
        }

        if self.snapshot.backend == RenderBackend::OpenGlOverlay {
            if let Some(err) = &self.snapshot.last_error {
                egui::Area::new(Id::new("playback_err_toast"))
                    .order(Order::Foreground)
                    .fixed_pos(rect.left_top() + Vec2::new(16.0, 56.0))
                    .show(ctx, |ui| {
                        egui::Frame::NONE
                            .fill(Color32::from_rgba_unmultiplied(60, 20, 20, 225))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(12, 8))
                            .show(ui, |ui| {
                                ui.label(RichText::new(err).color(Color32::WHITE).size(12.5));
                            });
                    });
            }

            if resp.double_clicked() {
                self.pending_click_pause = None;
                self.toggle_fullscreen(ctx);
            } else if resp.clicked() && self.snapshot.has_media {
                self.pending_click_pause = Some(Instant::now() + Duration::from_millis(200));
            }

            if resp.hovered() {
                let scroll = ctx.input(|i| i.smooth_scroll_delta.y);
                if scroll.abs() > 1.0 {
                    let delta = if scroll > 0.0 { 5.0 } else { -5.0 };
                    let target = (self.snapshot.volume + delta).clamp(0.0, 150.0);
                    self.with_engine(|e| e.set_volume(target));
                    self.snapshot.volume = target;
                    self.show_osd(format!("音量 {target:.0}%"));
                    self.mark_config_dirty();
                }
            }

            resp.context_menu(|ui| {
                ui.set_min_width(180.0);
                if ui.button("打开文件... (Ctrl+O)").clicked() {
                    self.open_files_dialog(true);
                    ui.close_menu();
                }
                if ui.button("加载外挂字幕... (Alt+O)").clicked() {
                    self.open_external_subtitle_dialog();
                    ui.close_menu();
                }
                if ui.button("截图 (Ctrl+E)").clicked() {
                    self.take_screenshot();
                    ui.close_menu();
                }
                ui.separator();
                if ui.button("音轨 / 字幕面板").clicked() {
                    self.side_tab = SideTab::Tracks;
                    self.config.show_playlist = true;
                    ui.close_menu();
                }
                if ui.button("画面 / HDR / 后端").clicked() {
                    self.side_tab = SideTab::VideoHdr;
                    self.config.show_playlist = true;
                    ui.close_menu();
                }
                ui.separator();
                if ui
                    .button(if self.fullscreen {
                        "退出全屏 (Esc)"
                    } else {
                        "全屏 (F11 / Enter)"
                    })
                    .clicked()
                {
                    self.toggle_fullscreen(ctx);
                    ui.close_menu();
                }
            });

            if let Some(toast) = &self.osd {
                let now = Instant::now();
                if now < toast.expires_at {
                    let remaining = (toast.expires_at - now).as_secs_f32();
                    let alpha = (remaining / 0.35).clamp(0.0, 1.0);
                    egui::Area::new(Id::new("osd_toast_area"))
                        .order(Order::Foreground)
                        .interactable(false)
                        .fixed_pos(rect.left_top() + Vec2::new(16.0, 16.0))
                        .show(ctx, |ui| {
                            egui::Frame::NONE
                                .fill(Color32::from_rgba_unmultiplied(
                                    15,
                                    16,
                                    20,
                                    (205.0 * alpha) as u8,
                                ))
                                .stroke(Stroke::new(
                                    1.0_f32,
                                    Color32::from_rgba_unmultiplied(
                                        245,
                                        184,
                                        46,
                                        (160.0 * alpha) as u8,
                                    ),
                                ))
                                .corner_radius(CornerRadius::same(6))
                                .inner_margin(Margin::symmetric(12, 6))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&toast.text)
                                            .color(Color32::from_rgba_unmultiplied(
                                                255,
                                                255,
                                                255,
                                                (255.0 * alpha) as u8,
                                            ))
                                            .strong()
                                            .size(13.5),
                                    );
                                });
                        });
                    ctx.request_repaint_after(Duration::from_millis(50));
                } else {
                    self.osd = None;
                }
            }
        } else if let Some(toast) = &self.osd {
            if Instant::now() >= toast.expires_at {
                self.osd = None;
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
        }

        if let Some(due) = self.pending_click_pause {
            if Instant::now() >= due {
                self.pending_click_pause = None;
                self.toggle_pause();
            } else {
                ctx.request_repaint_after(Duration::from_millis(30));
            }
        }

        if ctx.input(|i| !i.raw.hovered_files.is_empty()) {
            ui.painter().rect_filled(
                rect,
                CornerRadius::ZERO,
                Color32::from_rgba_unmultiplied(245, 184, 46, 36),
            );
            ui.painter().rect_stroke(
                rect.shrink(6.0),
                CornerRadius::same(8),
                Stroke::new(2.0_f32, ACCENT_GOLD),
                egui::StrokeKind::Inside,
            );
            ui.painter().text(
                rect.center(),
                Align2::CENTER_CENTER,
                "松开即可播放视频或加载外挂字幕",
                FontId::proportional(18.0),
                ACCENT_GOLD,
            );
        }
    }
}

impl eframe::App for PotRustApp {
    fn clear_color(&self, _visuals: &egui::Visuals) -> [f32; 4] {
        if !self.fullscreen && self.config.backdrop != BackdropMode::SolidDark {
            [0.0, 0.0, 0.0, 0.0]
        } else {
            [0.0, 0.0, 0.0, 1.0]
        }
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Clear previous frame's hover hint before rendering widgets
        self.hover_hint = None;

        if let Some(target_backend) = self.pending_backend_switch.take() {
            self.switch_backend_now(target_backend, ctx);
        }

        if !self.startup_loaded {
            self.startup_loaded = true;
            let files = std::mem::take(&mut self.startup_files);
            if !files.is_empty() {
                self.handle_incoming_paths(files, true);
            }
        }

        // Real pointer movement detection (>2px delta avoids phantom wakeups)
        let cur_mouse = ctx.input(|i| i.pointer.hover_pos());
        if let (Some(cur), Some(prev)) = (cur_mouse, self.last_mouse_pos) {
            if (cur - prev).length() > 2.0 {
                self.last_mouse_pos = Some(cur);
                self.last_mouse_move = Instant::now();
            }
        } else if cur_mouse.is_some() && self.last_mouse_pos.is_none() {
            self.last_mouse_pos = cur_mouse;
        }

        self.drain_win32_host_events(ctx);
        self.handle_dropped_files(ctx);

        if let Some(action) = poll_shortcut(ctx) {
            self.apply_shortcut(action, ctx);
        }

        if let Some(snap) = self.with_engine(|e| {
            e.poll_events_and_telemetry();
            e.snapshot.clone()
        }) {
            let eof = snap.eof_triggered && self.snapshot.has_media && !self.dragging_seek;
            if let Some(resumed) = snap.resumed_from {
                self.show_osd(format!("已从 {} 断点续播", format_time(resumed)));
            }
            self.snapshot = snap;
            if eof {
                if let Some(item) = self.playlist.current_item() {
                    let p = item.path.clone();
                    self.config.clear_resume_pos(&p);
                    self.config_dirty = true;
                }
                if let Some(next_idx) = self.playlist.next_index(true) {
                    self.play_index(next_idx);
                } else {
                    self.with_engine(|e| e.stop());
                }
            }
        }

        if self.snapshot.has_media
            && !self.snapshot.paused
            && self.last_resume_save.elapsed() > Duration::from_secs(3)
        {
            self.save_current_resume_pos();
            self.last_resume_save = Instant::now();
        }

        self.update_window_title(ctx);
        self.flush_config_if_needed(false);

        let show_chrome = !self.fullscreen || self.last_mouse_move.elapsed() < Duration::from_secs(2);
        let pure_fullscreen = self.fullscreen && !show_chrome;
        let screen = ctx.screen_rect();
        let bar_bg = if self.fullscreen {
            bg_bar_glass()
        } else {
            bg_bar_for(self.config.backdrop)
        };
        let panel_bg = bg_panel_for(self.config.backdrop);
        let border_col = border_for(self.config.backdrop);

        if !self.fullscreen || self.snapshot.backend == RenderBackend::D3d11GpuNext {
            if show_chrome {
                egui::TopBottomPanel::top("top_bar")
                    .exact_height(36.0)
                    .frame(
                        egui::Frame::NONE
                            .fill(bar_bg)
                            .stroke(if self.fullscreen {
                                Stroke::NONE
                            } else {
                                Stroke::new(1.0_f32, border_col)
                            }),
                    )
                    .show(ctx, |ui| {
                        self.render_top_bar(ui, ctx);
                    });

                egui::TopBottomPanel::bottom("bottom_bar")
                    .exact_height(68.0)
                    .frame(
                        egui::Frame::NONE
                            .fill(bar_bg)
                            .stroke(if self.fullscreen {
                                Stroke::NONE
                            } else {
                                Stroke::new(1.0_f32, border_col)
                            }),
                    )
                    .show(ctx, |ui| {
                        self.render_bottom_bar(ui, ctx);
                    });
            }

            if !self.fullscreen && self.config.show_playlist {
                egui::SidePanel::right("side_panel")
                    .default_width(292.0)
                    .width_range(240.0..=420.0)
                    .resizable(true)
                    .frame(
                        egui::Frame::NONE
                            .fill(panel_bg)
                            .stroke(Stroke::new(1.0_f32, border_col)),
                    )
                    .show(ctx, |ui| {
                        self.render_side_panel(ui, ctx);
                    });
            }

            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(Color32::TRANSPARENT))
                .show(ctx, |ui| {
                    self.render_video_viewport(ui, ctx, pure_fullscreen);
                });
        } else {
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(BG_VIDEO))
                .show(ctx, |ui| {
                    self.render_video_viewport(ui, ctx, pure_fullscreen);
                });

            if show_chrome {
                egui::Area::new(Id::new("fs_top_bar"))
                    .order(Order::Foreground)
                    .fixed_pos(screen.left_top())
                    .show(ctx, |ui| {
                        egui::Frame::NONE.fill(bg_bar_glass()).show(ui, |ui| {
                            ui.set_min_size(Vec2::new(screen.width(), 36.0));
                            self.render_top_bar(ui, ctx);
                        });
                    });

                egui::Area::new(Id::new("fs_bottom_bar"))
                    .order(Order::Foreground)
                    .fixed_pos(Pos2::new(screen.left(), screen.bottom() - 68.0))
                    .show(ctx, |ui| {
                        egui::Frame::NONE.fill(bg_bar_glass()).show(ui, |ui| {
                            ui.set_min_size(Vec2::new(screen.width(), 68.0));
                            self.render_bottom_bar(ui, ctx);
                        });
                    });
            }
        }

        if self.snapshot.has_media && !self.snapshot.paused {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if self.fullscreen && show_chrome {
            ctx.request_repaint_after(Duration::from_millis(200));
        }
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        self.save_current_resume_pos();
        self.flush_config_if_needed(true);
        if let Some(eng) = self.engine.take() {
            if let Ok(mut guard) = eng.lock() {
                guard.shutdown(gl);
            }
        }
    }
}

fn extract_win32_hwnd(cc: &eframe::CreationContext<'_>) -> Option<isize> {
    let handle = cc.window_handle().ok()?;
    match handle.as_raw() {
        RawWindowHandle::Win32(h) => Some(h.hwnd.get()),
        _ => None,
    }
}

fn sanitize_filename(name: &str) -> String {
    name.chars()
        .map(|c| match c {
            '\\' | '/' | ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            other => other,
        })
        .collect()
}

fn apply_potplayer_theme(ctx: &egui::Context, backdrop: BackdropMode) {
    let mut style = (*ctx.style()).clone();
    let mut visuals = egui::Visuals::dark();
    let is_mica = backdrop != BackdropMode::SolidDark;
    visuals.panel_fill = if is_mica {
        Color32::TRANSPARENT
    } else {
        BG_SOLID_PANEL
    };
    visuals.window_fill = bg_bar_for(backdrop);
    visuals.extreme_bg_color = if is_mica {
        Color32::from_rgba_unmultiplied(12, 13, 18, 128)
    } else {
        Color32::from_rgb(13, 14, 18)
    };
    visuals.widgets.noninteractive.bg_fill = Color32::TRANSPARENT;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_fill = if is_mica {
        Color32::from_rgba_unmultiplied(255, 255, 255, 18)
    } else {
        Color32::from_rgb(35, 38, 48)
    };
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.bg_fill = if is_mica {
        Color32::from_rgba_unmultiplied(255, 255, 255, 34)
    } else {
        Color32::from_rgb(48, 52, 66)
    };
    visuals.widgets.active.bg_fill = ACCENT_GOLD;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(15, 16, 20));
    visuals.selection.bg_fill = ACCENT_GOLD.gamma_multiply(0.32);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT_GOLD);
    style.visuals = visuals;
    ctx.set_style(style);
}

fn install_cjk_fonts(ctx: &egui::Context) {
    let candidates = [
        r"C:\Windows\Fonts\msyh.ttc",
        r"C:\Windows\Fonts\msyh.ttf",
        r"C:\Windows\Fonts\simhei.ttf",
        r"C:\Windows\Fonts\simsun.ttc",
    ];
    for path in candidates {
        if let Ok(bytes) = std::fs::read(path) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "windows_cjk".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
            fonts
                .families
                .entry(egui::FontFamily::Proportional)
                .or_default()
                .insert(0, "windows_cjk".to_owned());
            fonts
                .families
                .entry(egui::FontFamily::Monospace)
                .or_default()
                .push("windows_cjk".to_owned());
            ctx.set_fonts(fonts);
            break;
        }
    }
}
