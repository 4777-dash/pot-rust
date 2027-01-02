use crate::config::{AppConfig, AspectRatio, BackdropMode, HdrMode, HwdecMode, RenderBackend};
use crate::engine::{EngineInitParams, MpvEngine, PlaybackSnapshot};
use crate::icons;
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

// Quiet Windows 11 Fluent Dark Mica palette (zero loud rainbow pills)
const ACCENT: Color32 = Color32::from_rgb(96, 205, 255); // Win11 Fluent dark accent (#60CDFF)
const ACCENT_LOOP: Color32 = Color32::from_rgb(112, 214, 198);
const ACCENT_ERR: Color32 = Color32::from_rgb(255, 130, 122);

const TEXT_PRIMARY: Color32 = Color32::from_rgb(242, 244, 248);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(166, 172, 184);
const TEXT_MUTED: Color32 = Color32::from_rgb(118, 124, 136);
const BG_VIDEO: Color32 = Color32::from_rgb(0, 0, 0);

const SPEED_PRESETS: &[f64] = &[0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0];

// WinUI 3 LayerFillColorDefault / Subtle translucent tints so native DWM Mica gleams through cleanly
fn bg_bar_for(mode: BackdropMode) -> Color32 {
    match mode {
        BackdropMode::Mica | BackdropMode::MicaAlt => Color32::TRANSPARENT,
        BackdropMode::SolidDark => Color32::from_rgb(20, 21, 25),
    }
}

fn bg_panel_for(mode: BackdropMode) -> Color32 {
    match mode {
        BackdropMode::Mica => Color32::from_rgba_unmultiplied(255, 255, 255, 10),
        BackdropMode::MicaAlt => Color32::from_rgba_unmultiplied(255, 255, 255, 12),
        BackdropMode::SolidDark => Color32::from_rgb(16, 17, 21),
    }
}

fn bg_transport_for(mode: BackdropMode) -> Color32 {
    match mode {
        BackdropMode::Mica => Color32::from_rgba_unmultiplied(255, 255, 255, 7),
        BackdropMode::MicaAlt => Color32::from_rgba_unmultiplied(255, 255, 255, 9),
        BackdropMode::SolidDark => Color32::from_rgb(20, 21, 25),
    }
}

fn border_for(mode: BackdropMode) -> Color32 {
    match mode {
        BackdropMode::SolidDark => Color32::from_rgb(38, 40, 48),
        BackdropMode::Mica | BackdropMode::MicaAlt => {
            Color32::from_rgba_unmultiplied(255, 255, 255, 18)
        }
    }
}

fn bg_fs_bar() -> Color32 {
    Color32::from_rgba_unmultiplied(12, 13, 16, 210)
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
        apply_fluent_theme(&cc.egui_ctx, config.backdrop);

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
                Some("未能获取 OpenGL 上下文".to_string()),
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
            expires_at: Instant::now() + Duration::from_millis(1800),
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
                    self.show_osd(format!("续播 {}", format_time(pos)));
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
                Some(Ok(())) => self.show_osd(format!("字幕: {name}")),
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
                self.show_osd("未找到媒体文件");
            } else {
                self.show_osd(format!("已添加 {} 项", added.len()));
                self.mark_config_dirty();
                if play_first {
                    self.play_index(added[0]);
                }
            }
        }
    }

    fn open_external_subtitle_dialog(&mut self) {
        if !self.snapshot.has_media {
            self.show_osd("请先打开视频");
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
                Some(Ok(())) => self.show_osd(format!("字幕: {name}")),
                Some(Err(err)) => self.show_osd(format!("字幕加载失败: {err}")),
                None => {}
            }
        }
    }

    fn take_screenshot(&mut self) {
        if !self.snapshot.has_media {
            return;
        }
        let dir = self.config.default_screenshot_dir();
        let stem = self
            .playlist
            .current_item()
            .and_then(|it| it.path.file_stem())
            .map(|s| sanitize_filename(&s.to_string_lossy()))
            .unwrap_or_else(|| "capture".to_string());
        let total_ms = (self.snapshot.time_pos.max(0.0) * 1000.0).round() as u64;
        let h = total_ms / 3_600_000;
        let m = (total_ms % 3_600_000) / 60_000;
        let s = (total_ms % 60_000) / 1000;
        let ms = total_ms % 1000;
        let filename = format!("{stem}_{h:02}-{m:02}-{s:02}-{ms:03}.png");
        let path = dir.join(&filename);
        match self.with_engine(|e| e.take_screenshot(&path, true)) {
            Some(Ok(_)) => self.show_osd(format!("已截图 {filename}")),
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
                self.show_osd(eff.badge());
                self.mark_config_dirty();
            }
            Err(err) => {
                self.init_error = Some(err);
            }
        }
    }

    fn set_backdrop(&mut self, mode: BackdropMode, ctx: &egui::Context) {
        self.config.backdrop = mode;
        apply_fluent_theme(ctx, mode);
        if let Some(hwnd) = self.parent_hwnd {
            apply_window_backdrop(hwnd, mode, self.fullscreen);
        }
        self.mark_config_dirty();
    }

    fn set_hwdec(&mut self, mode: HwdecMode) {
        self.config.hwdec = mode;
        let backend = self.snapshot.backend;
        self.with_engine(|e| e.set_hwdec(mode));
        self.show_osd(mode.label(backend));
        self.mark_config_dirty();
    }

    fn set_hdr_mode(&mut self, mode: HdrMode) {
        self.config.hdr_mode = mode;
        self.with_engine(|e| e.set_hdr_mode(mode));
        self.snapshot.hdr_mode = mode;
        self.show_osd(mode.label());
        self.mark_config_dirty();
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        if let Some(hwnd) = self.parent_hwnd {
            apply_window_backdrop(hwnd, self.config.backdrop, self.fullscreen);
        }
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.fullscreen));
        if self.fullscreen {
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
        self.show_osd(if self.config.always_on_top { "置顶" } else { "取消置顶" });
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
        self.show_osd(if self.snapshot.paused { "暂停" } else { "播放" });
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
            }
            ShortcutAction::Seek(delta) => {
                self.with_engine(|e| e.seek_relative(delta));
                self.show_osd(format!("{delta:+.0}s"));
            }
            ShortcutAction::FrameStep => {
                self.with_engine(|e| e.frame_step());
                self.show_osd("下一帧");
            }
            ShortcutAction::FrameBackStep => {
                self.with_engine(|e| e.frame_back_step());
                self.show_osd("上一帧");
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
                self.show_osd(if self.snapshot.muted { "静音" } else { "取消静音" });
                self.mark_config_dirty();
            }
            ShortcutAction::SpeedDelta(delta) => {
                let target = ((self.snapshot.speed + delta) * 10.0).round() / 10.0;
                let target = target.clamp(0.25, 4.0);
                self.with_engine(|e| e.set_speed(target));
                self.snapshot.speed = target;
                self.show_osd(format!("{target:.2}x"));
                self.mark_config_dirty();
            }
            ShortcutAction::ResetSpeed => {
                self.with_engine(|e| e.set_speed(1.0));
                self.snapshot.speed = 1.0;
                self.show_osd("1.00x");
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
                    self.show_osd(format!("音轨 {label}"));
                }
            }
            ShortcutAction::ToggleSubVisibility => {
                if let Some(vis) = self.with_engine(|e| e.toggle_sub_visibility()) {
                    self.show_osd(if vis { "字幕开" } else { "字幕关" });
                }
            }
            ShortcutAction::SubDelayDelta(delta) => {
                if let Some(val) = self.with_engine(|e| e.adjust_sub_delay(delta)) {
                    self.show_osd(format!("字幕 {val:+.2}s"));
                }
            }
            ShortcutAction::ResetSubDelay => {
                self.with_engine(|e| e.reset_sub_delay());
                self.show_osd("字幕 0.00s");
            }
            ShortcutAction::LoadExternalSub => self.open_external_subtitle_dialog(),
            ShortcutAction::SetLoopA => {
                if let Some(Some(a)) = self.with_engine(|e| e.set_ab_loop_a()) {
                    self.show_osd(format!("A {}", format_time(a)));
                }
            }
            ShortcutAction::SetLoopB => match self.with_engine(|e| e.set_ab_loop_b()) {
                Some(Some(b)) => self.show_osd(format!("B {}", format_time(b))),
                _ => self.show_osd("B 需晚于 A"),
            },
            ShortcutAction::ClearLoop => {
                self.with_engine(|e| e.clear_ab_loop());
                self.show_osd("清除 A-B");
            }
            ShortcutAction::Screenshot => self.take_screenshot(),
            ShortcutAction::Rotate90 => {
                let next = (self.snapshot.rotation + 90) % 360;
                self.with_engine(|e| e.set_rotation(next));
                self.show_osd(format!("{next}°"));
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
                        self.open_tab(SideTab::VideoHdr);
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
                "PotRust".to_string()
            } else {
                format!("{name} - PotRust")
            }
        } else {
            "PotRust".to_string()
        };
        if title != self.last_title {
            ctx.send_viewport_cmd(ViewportCommand::Title(title.clone()));
            self.last_title = title;
        }
    }

    fn compact_meta_line(&self) -> String {
        if !self.snapshot.has_media {
            return String::new();
        }
        let mut parts = Vec::new();
        if self.snapshot.video_w > 0 {
            if self.snapshot.fps > 0.1 {
                parts.push(format!(
                    "{}×{} · {:.0}fps",
                    self.snapshot.video_w, self.snapshot.video_h, self.snapshot.fps
                ));
            } else {
                parts.push(format!("{}×{}", self.snapshot.video_w, self.snapshot.video_h));
            }
        }
        if self.snapshot.is_hwdec_active() {
            parts.push(self.snapshot.hwdec_current.to_ascii_uppercase());
        } else if self.snapshot.video_w > 0 {
            parts.push("SW".to_string());
        }
        if self.snapshot.is_hdr_content() {
            let tf = match self.snapshot.video_gamma.as_str() {
                "pq" | "st2084" => "PQ",
                "hlg" | "arib-std-b67" => "HLG",
                _ => "HDR",
            };
            parts.push(tf.to_string());
        }
        parts.join(" · ")
    }

    fn render_top_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let title = if self.snapshot.has_media {
            self.playlist
                .current_item()
                .map(|i| i.display_name.clone())
                .unwrap_or_else(|| self.snapshot.media_title.clone())
        } else {
            "PotRust".to_string()
        };

        let meta_line = self.compact_meta_line();

        ui.horizontal_centered(|ui| {
            ui.add_space(12.0);
            if let Some(osd_text) = self.active_osd_text() {
                ui.label(RichText::new(osd_text).color(ACCENT).size(12.0));
            } else if let Some(hint) = self.hover_hint.as_deref() {
                ui.label(RichText::new(hint).color(TEXT_SECONDARY).size(11.8));
            } else {
                ui.add(
                    egui::Label::new(RichText::new(title).color(TEXT_PRIMARY).size(12.5))
                        .truncate(),
                );
            }

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                let sz = Vec2::new(30.0, 26.0);

                let pl_active = self.config.show_playlist && self.side_tab == SideTab::Playlist;
                let r = icons::icon_btn(ui, sz, pl_active, ACCENT, icons::draw_playlist);
                if self.hint(r, "播放列表 (F6)").clicked() {
                    self.open_tab(SideTab::Playlist);
                }

                let tr_active = self.config.show_playlist && self.side_tab == SideTab::Tracks;
                let r = icons::icon_btn(ui, sz, tr_active, ACCENT, icons::draw_tracks);
                if self.hint(r, "音轨与字幕").clicked() {
                    self.open_tab(SideTab::Tracks);
                }

                let vh_active = self.config.show_playlist && self.side_tab == SideTab::VideoHdr;
                let r = icons::icon_btn(ui, sz, vh_active, ACCENT, icons::draw_sliders);
                if self.hint(r, "画面、HDR 与外观").clicked() {
                    self.open_tab(SideTab::VideoHdr);
                }

                let r = icons::icon_btn(
                    ui,
                    sz,
                    self.config.always_on_top,
                    ACCENT,
                    icons::draw_pin,
                );
                if self.hint(r, "置顶 (Ctrl+T)").clicked() {
                    self.toggle_always_on_top(ctx);
                }

                let r = icons::icon_btn(ui, sz, false, ACCENT, icons::draw_folder);
                if self.hint(r, "打开文件 (Ctrl+O)").clicked() {
                    self.open_files_dialog(true);
                }

                if !meta_line.is_empty() {
                    ui.add_space(6.0);
                    ui.label(RichText::new(meta_line).color(TEXT_MUTED).size(11.0));
                }
            });
        });
    }

    fn render_bottom_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.vertical(|ui| {
            // 1. Razor-thin Fluent seekbar with inline hover timestamp chip (never behind video!)
            let duration = self.snapshot.duration.max(0.0);
            let cur_pos = if self.dragging_seek {
                self.seek_preview_pos
            } else {
                self.snapshot.time_pos
            };

            let (bar_rect, bar_resp) = ui.allocate_exact_size(
                Vec2::new(ui.available_width(), 24.0),
                Sense::click_and_drag(),
            );
            let painter = ui.painter_at(bar_rect);

            let line_y = bar_rect.bottom() - 7.0;
            let track_h = if bar_resp.hovered() || self.dragging_seek {
                4.0
            } else {
                2.5
            };
            let track_rect = Rect::from_center_size(
                Pos2::new(bar_rect.center().x, line_y),
                Vec2::new((bar_rect.width() - 28.0).max(10.0), track_h),
            );
            painter.rect_filled(
                track_rect,
                CornerRadius::same(2),
                Color32::from_rgba_unmultiplied(255, 255, 255, 42),
            );

            // A-B loop range
            if duration > 0.01 {
                if let Some(a) = self.snapshot.ab_loop_a {
                    let af = (a / duration).clamp(0.0, 1.0) as f32;
                    let ax = track_rect.left() + track_rect.width() * af;
                    if let Some(b) = self.snapshot.ab_loop_b {
                        let bf = (b / duration).clamp(0.0, 1.0) as f32;
                        let bx = track_rect.left() + track_rect.width() * bf;
                        if bx > ax {
                            let lr = Rect::from_min_max(
                                Pos2::new(ax, track_rect.top() - 1.0),
                                Pos2::new(bx, track_rect.bottom() + 1.0),
                            );
                            painter.rect_filled(lr, CornerRadius::same(2), ACCENT_LOOP.gamma_multiply(0.5));
                        }
                        painter.line_segment(
                            [Pos2::new(bx, line_y - 5.0), Pos2::new(bx, line_y + 5.0)],
                            Stroke::new(1.5_f32, ACCENT_LOOP),
                        );
                    }
                    painter.line_segment(
                        [Pos2::new(ax, line_y - 5.0), Pos2::new(ax, line_y + 5.0)],
                        Stroke::new(1.5_f32, ACCENT_LOOP),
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
                let fr = Rect::from_min_size(track_rect.min, Vec2::new(fill_w, track_h));
                painter.rect_filled(fr, CornerRadius::same(2), ACCENT);
            }

            if bar_resp.hovered() || self.dragging_seek {
                let knob = Pos2::new(track_rect.left() + fill_w, line_y);
                painter.circle_filled(knob, 5.5, ACCENT);
                painter.circle_stroke(knob, 5.5, Stroke::new(1.5_f32, Color32::WHITE));
            }

            if duration > 0.01 {
                if let Some(pointer) = bar_resp.hover_pos() {
                    let hfrac =
                        ((pointer.x - track_rect.left()) / track_rect.width()).clamp(0.0, 1.0);
                    let htime = duration * hfrac as f64;
                    if bar_resp.hovered() || self.dragging_seek {
                        let tip = format_time(htime);
                        let tw = (tip.len() as f32) * 6.8 + 12.0;
                        let tx = pointer
                            .x
                            .clamp(track_rect.left() + tw * 0.5, track_rect.right() - tw * 0.5);
                        let tr = Rect::from_center_size(
                            Pos2::new(tx, bar_rect.top() + 7.0),
                            Vec2::new(tw, 14.0),
                        );
                        painter.rect_filled(
                            tr,
                            CornerRadius::same(3),
                            Color32::from_rgba_unmultiplied(16, 18, 22, 228),
                        );
                        painter.text(
                            tr.center(),
                            Align2::CENTER_CENTER,
                            tip,
                            FontId::proportional(10.5),
                            TEXT_PRIMARY,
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

            // 2. Clean Vector Transport Row
            ui.horizontal_centered(|ui| {
                ui.add_space(12.0);
                let sz = Vec2::new(28.0, 28.0);

                let r = icons::icon_btn(ui, sz, false, ACCENT, icons::draw_prev);
                if self.hint(r, "上一个 (PageUp)").clicked() {
                    if let Some(idx) = self.playlist.prev_index() {
                        self.play_index(idx);
                    }
                }

                ui.add_space(2.0);
                let is_playing = self.snapshot.has_media && !self.snapshot.paused;
                let r = icons::play_pause_circle(ui, 32.0, is_playing, ACCENT);
                if self.hint(r, "播放 / 暂停 (Space)").clicked() {
                    self.toggle_pause();
                }
                ui.add_space(2.0);

                let r = icons::icon_btn(ui, sz, false, ACCENT, icons::draw_next);
                if self.hint(r, "下一个 (PageDown)").clicked() {
                    if let Some(idx) = self.playlist.next_index(false) {
                        self.play_index(idx);
                    }
                }

                let r = icons::icon_btn(ui, sz, false, ACCENT, icons::draw_stop);
                if self.hint(r, "停止 (F4)").clicked() {
                    self.save_current_resume_pos();
                    self.with_engine(|e| e.stop());
                }

                ui.add_space(10.0);
                ui.label(
                    RichText::new(format!("{} / {}", format_time(cur_pos), format_time(duration)))
                        .color(TEXT_SECONDARY)
                        .size(11.6),
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(10.0);

                    let r = icons::icon_btn(ui, sz, false, ACCENT, |p, r, c| {
                        icons::draw_fullscreen(p, r, c, self.fullscreen);
                    });
                    if self.hint(r, "全屏 (F11 / 双击)").clicked() {
                        self.toggle_fullscreen(ctx);
                    }

                    // Minimal volume slider
                    let mut vol = self.snapshot.volume;
                    ui.spacing_mut().slider_width = 74.0;
                    let slider = egui::Slider::new(&mut vol, 0.0..=150.0)
                        .show_value(false)
                        .trailing_fill(true);
                    let r = ui.add(slider);
                    if self.hint(r, "音量 (滚轮 / ↑↓)").changed() {
                        self.with_engine(|e| e.set_volume(vol));
                        self.snapshot.volume = vol;
                        self.mark_config_dirty();
                    }

                    let muted = self.snapshot.muted;
                    let level = self.snapshot.volume;
                    let r = icons::icon_btn(ui, sz, muted, ACCENT, |p, r, c| {
                        icons::draw_volume(p, r, c, muted, level);
                    });
                    if self.hint(r, "静音 (M)").clicked() {
                        self.with_engine(|e| e.toggle_mute());
                        self.snapshot.muted = !self.snapshot.muted;
                        self.mark_config_dirty();
                    }

                    ui.add_space(4.0);
                    let is_one = self.playlist.repeat_mode == crate::config::RepeatMode::One;
                    let rep_active = self.playlist.repeat_mode != crate::config::RepeatMode::None;
                    let r = icons::icon_btn(ui, sz, rep_active, ACCENT, |p, r, c| {
                        icons::draw_repeat(p, r, c, is_one);
                    });
                    let rep_label = self.playlist.repeat_mode.label();
                    if self.hint(r, rep_label).clicked() {
                        self.playlist.repeat_mode = self.playlist.repeat_mode.next();
                        self.show_osd(self.playlist.repeat_mode.label());
                        self.mark_config_dirty();
                    }

                    let r = icons::icon_btn(ui, sz, false, ACCENT, icons::draw_camera);
                    if self.hint(r, "截图 (Ctrl+E)").clicked() {
                        self.take_screenshot();
                    }

                    // Compact quiet speed button (click cycles common speeds)
                    let sp_text = if (self.snapshot.speed - 1.0).abs() < 0.01 {
                        "1x".to_string()
                    } else {
                        format!("{:.2}x", self.snapshot.speed)
                    };
                    let r = ui.add(
                        egui::Button::new(RichText::new(sp_text).color(TEXT_SECONDARY).size(11.4))
                            .frame(false),
                    );
                    if self.hint(r, "倍速 (Z 重置 / X 慢 / C 快)").clicked() {
                        let next = match self.snapshot.speed {
                            s if s < 0.99 => 1.0,
                            s if s < 1.24 => 1.25,
                            s if s < 1.49 => 1.5,
                            s if s < 1.99 => 2.0,
                            _ => 1.0,
                        };
                        self.with_engine(|e| e.set_speed(next));
                        self.snapshot.speed = next;
                        self.show_osd(format!("{next:.2}x"));
                        self.mark_config_dirty();
                    }

                    // Subtle A-B toggle
                    if self.snapshot.ab_loop_a.is_some() || self.snapshot.ab_loop_b.is_some() {
                        let r = ui.add(
                            egui::Button::new(RichText::new("A-B ×").color(ACCENT_LOOP).size(11.0))
                                .frame(false),
                        );
                        if self.hint(r, "清除 A-B 循环 (\\)").clicked() {
                            self.with_engine(|e| e.clear_ab_loop());
                            self.show_osd("清除 A-B");
                        }
                    } else {
                        let r = ui.add(
                            egui::Button::new(RichText::new("A-B").color(TEXT_MUTED).size(11.0))
                                .frame(false),
                        );
                        if self.hint(r, "A-B 循环 ([ 设A / ] 设B / \\ 清除)").clicked() {
                            if let Some(Some(a)) = self.with_engine(|e| e.set_ab_loop_a()) {
                                self.show_osd(format!("A {}", format_time(a)));
                            }
                        }
                    }
                });
            });
        });
    }

    fn render_side_panel(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.vertical(|ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(10.0);
                for (tab, label) in [
                    (SideTab::Playlist, "列表"),
                    (SideTab::Tracks, "音轨"),
                    (SideTab::VideoHdr, "画面"),
                    (SideTab::Shortcuts, "按键"),
                ] {
                    let active = self.side_tab == tab;
                    let text = RichText::new(label)
                        .color(if active { TEXT_PRIMARY } else { TEXT_MUTED })
                        .size(12.0);
                    let resp = ui.add(egui::Button::new(text).frame(false));
                    if active {
                        let r = resp.rect;
                        ui.painter().line_segment(
                            [Pos2::new(r.left() + 4.0, r.bottom() + 2.0), Pos2::new(r.right() - 4.0, r.bottom() + 2.0)],
                            Stroke::new(2.0_f32, ACCENT),
                        );
                    }
                    if resp.clicked() {
                        self.side_tab = tab;
                    }
                    ui.add_space(8.0);
                }
            });
            ui.add_space(4.0);
            let div_r = ui.available_rect_before_wrap();
            ui.painter().line_segment(
                [Pos2::new(div_r.left(), div_r.top()), Pos2::new(div_r.right(), div_r.top())],
                Stroke::new(1.0_f32, border_for(self.config.backdrop)),
            );
            ui.add_space(6.0);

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
            ui.add_space(10.0);
            ui.label(
                RichText::new(format!("{} 项", self.playlist.items.len()))
                    .color(TEXT_MUTED)
                    .size(11.5),
            );
            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(8.0);
                let r = ui.add(egui::Button::new(RichText::new("清空").color(TEXT_MUTED).size(11.0)).frame(false));
                if self.hint(r, "清空播放列表").clicked() {
                    self.playlist.clear();
                    self.mark_config_dirty();
                }
                let r = ui.add(egui::Button::new(RichText::new("+目录").color(TEXT_SECONDARY).size(11.0)).frame(false));
                if self.hint(r, "添加文件夹 (Ctrl+D)").clicked() {
                    self.open_folder_dialog(false);
                }
                let r = ui.add(egui::Button::new(RichText::new("+文件").color(TEXT_SECONDARY).size(11.0)).frame(false));
                if self.hint(r, "添加文件").clicked() {
                    self.open_files_dialog(false);
                }
            });
        });

        ui.add_space(4.0);
        ui.horizontal(|ui| {
            ui.add_space(10.0);
            ui.add_sized(
                [ui.available_width() - 10.0, 24.0],
                egui::TextEdit::singleline(&mut self.playlist_filter).hint_text("筛选"),
            );
        });
        ui.add_space(6.0);

        let filter_lower = self.playlist_filter.trim().to_ascii_lowercase();
        let mut action_play: Option<usize> = None;
        let mut action_remove: Option<usize> = None;
        let mut pending_hint: Option<String> = None;
        let is_gl = self.snapshot.backend == RenderBackend::OpenGlOverlay;

        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                if self.playlist.items.is_empty() {
                    ui.add_space(40.0);
                    ui.vertical_centered(|ui| {
                        ui.label(RichText::new("暂无内容").color(TEXT_MUTED).size(12.0));
                    });
                    return;
                }

                for (idx, item) in self.playlist.items.iter().enumerate() {
                    if !filter_lower.is_empty()
                        && !item.display_name.to_ascii_lowercase().contains(&filter_lower)
                    {
                        continue;
                    }
                    let is_cur = self.playlist.current == Some(idx);
                    let row_bg = if is_cur {
                        Color32::from_rgba_unmultiplied(255, 255, 255, 16)
                    } else {
                        Color32::TRANSPARENT
                    };

                    let row = egui::Frame::NONE
                        .fill(row_bg)
                        .corner_radius(CornerRadius::same(4))
                        .inner_margin(Margin::symmetric(10, 6))
                        .show(ui, |ui| {
                            ui.set_min_width(ui.available_width());
                            ui.horizontal(|ui| {
                                if is_cur {
                                    let (bar_r, _) = ui.allocate_exact_size(
                                        Vec2::new(2.5, 16.0),
                                        Sense::hover(),
                                    );
                                    ui.painter().rect_filled(
                                        bar_r,
                                        CornerRadius::same(1),
                                        ACCENT,
                                    );
                                }
                                let name_resp = ui.add(
                                    egui::Label::new(
                                        RichText::new(&item.display_name)
                                            .color(if is_cur { TEXT_PRIMARY } else { TEXT_SECONDARY })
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
                                    if ui
                                        .add(egui::Button::new(RichText::new("×").color(TEXT_MUTED).size(11.5)).frame(false))
                                        .clicked()
                                    {
                                        action_remove = Some(idx);
                                    }
                                    if !item.ext.is_empty() {
                                        ui.label(
                                            RichText::new(&item.ext).color(TEXT_MUTED).size(9.5),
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
                            Color32::from_rgba_unmultiplied(255, 255, 255, 10),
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
        }
    }

    fn render_tracks_tab(&mut self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(2.0);
                section_title(ui, "音轨");
                let active_aid = self.snapshot.active_audio_id();
                let mut select_audio: Option<Option<i64>> = None;
                if self.snapshot.audio_tracks.is_empty() {
                    muted_row(ui, "无音轨");
                } else {
                    for track in &self.snapshot.audio_tracks {
                        if choice_row(ui, active_aid == Some(track.id), &track.display_label()) {
                            select_audio = Some(Some(track.id));
                        }
                    }
                    if choice_row(ui, active_aid.is_none(), "禁用") {
                        select_audio = Some(None);
                    }
                }
                if let Some(id) = select_audio {
                    self.with_engine(|e| e.set_audio_track(id));
                }

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    ui.label(RichText::new("字幕").color(TEXT_MUTED).size(11.0));
                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                        ui.add_space(8.0);
                        let r = ui.add(
                            egui::Button::new(RichText::new("添加文件").color(ACCENT).size(11.0))
                                .frame(false),
                        );
                        if self.hint(r, "Alt+O，或直接拖入字幕").clicked() {
                            self.open_external_subtitle_dialog();
                        }
                    });
                });
                ui.add_space(2.0);

                if choice_row(ui, !self.snapshot.sub_visible, "隐藏字幕") {
                    if self.snapshot.sub_visible {
                        self.with_engine(|e| e.toggle_sub_visibility());
                    }
                }
                let active_sid = self.snapshot.active_sub_id();
                let mut select_sub: Option<Option<i64>> = None;
                if choice_row(ui, self.snapshot.sub_visible && active_sid.is_none(), "关闭") {
                    select_sub = Some(None);
                }
                for track in &self.snapshot.sub_tracks {
                    if choice_row(
                        ui,
                        self.snapshot.sub_visible && active_sid == Some(track.id),
                        &track.display_label(),
                    ) {
                        select_sub = Some(Some(track.id));
                    }
                }
                if let Some(id) = select_sub {
                    self.with_engine(|e| e.set_sub_track(id));
                }

                ui.add_space(12.0);
                section_title(ui, &format!("字幕延迟  {:+.2}s", self.snapshot.sub_delay));
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    for (lbl, delta) in [("-0.5", -0.5), ("-0.1", -0.1)] {
                        if ui.small_button(lbl).clicked() {
                            self.with_engine(|e| e.adjust_sub_delay(delta));
                        }
                    }
                    if ui.small_button("0").clicked() {
                        self.with_engine(|e| e.reset_sub_delay());
                    }
                    for (lbl, delta) in [("+0.1", 0.1), ("+0.5", 0.5)] {
                        if ui.small_button(lbl).clicked() {
                            self.with_engine(|e| e.adjust_sub_delay(delta));
                        }
                    }
                });
            });
    }

    fn render_video_hdr_tab(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(2.0);
                section_title(ui, "材质");
                for mode in BackdropMode::ALL {
                    if choice_row(ui, self.config.backdrop == mode, mode.label())
                        && self.config.backdrop != mode
                    {
                        self.set_backdrop(mode, ctx);
                    }
                }

                ui.add_space(10.0);
                section_title(ui, "渲染后端");
                for b in RenderBackend::ALL {
                    if choice_row(ui, self.snapshot.backend == b, b.label())
                        && self.snapshot.backend != b
                    {
                        self.pending_backend_switch = Some(b);
                    }
                }

                ui.add_space(10.0);
                section_title(ui, "硬件解码");
                let backend = self.snapshot.backend;
                for mode in HwdecMode::ALL {
                    if choice_row(ui, self.config.hwdec == mode, mode.label(backend)) {
                        self.set_hwdec(mode);
                    }
                }

                ui.add_space(10.0);
                section_title(ui, "HDR");
                for mode in HdrMode::ALL {
                    if choice_row(ui, self.config.hdr_mode == mode, mode.label()) {
                        self.set_hdr_mode(mode);
                    }
                }

                ui.add_space(10.0);
                section_title(ui, "比例");
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(10.0);
                    for ratio in AspectRatio::ALL {
                        if ui
                            .selectable_label(self.snapshot.aspect_ratio == ratio, ratio.label())
                            .clicked()
                        {
                            self.with_engine(|e| e.set_aspect_ratio(ratio));
                        }
                    }
                });

                ui.add_space(8.0);
                section_title(ui, "旋转与镜像");
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(10.0);
                    for deg in [0_i64, 90, 180, 270] {
                        if ui
                            .selectable_label(self.snapshot.rotation == deg, format!("{deg}°"))
                            .clicked()
                        {
                            self.with_engine(|e| e.set_rotation(deg));
                        }
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    if ui.selectable_label(self.snapshot.hflip, "水平镜像").clicked() {
                        self.with_engine(|e| e.toggle_hflip());
                    }
                    if ui.selectable_label(self.snapshot.vflip, "垂直翻转").clicked() {
                        self.with_engine(|e| e.toggle_vflip());
                    }
                });

                ui.add_space(8.0);
                section_title(ui, "倍速");
                ui.horizontal_wrapped(|ui| {
                    ui.add_space(10.0);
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
                            self.mark_config_dirty();
                        }
                    }
                });

                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    let mut resume = self.config.resume_enabled;
                    if ui.checkbox(&mut resume, "断点续播").changed() {
                        self.config.resume_enabled = resume;
                        self.mark_config_dirty();
                    }
                });
                ui.horizontal(|ui| {
                    ui.add_space(10.0);
                    if ui.small_button("打开截图目录").clicked() {
                        let dir = self.config.default_screenshot_dir();
                        let _ = std::fs::create_dir_all(&dir);
                        let _ = std::process::Command::new("explorer").arg(&dir).spawn();
                    }
                });
            });
    }

    fn render_shortcuts_tab(&self, ui: &mut egui::Ui) {
        egui::ScrollArea::vertical()
            .auto_shrink([false, false])
            .show(ui, |ui| {
                ui.add_space(4.0);
                let rows = [
                    ("Space / 单击", "播放 / 暂停"),
                    ("F11 / Enter / 双击", "全屏"),
                    ("← / →", "±5 秒"),
                    ("Shift + ← / →", "±30 秒"),
                    ("↑ / ↓ / 滚轮", "音量"),
                    ("M", "静音"),
                    ("Z / X / C", "倍速"),
                    ("Alt + A", "切换音轨"),
                    ("S / V", "字幕 / 显隐"),
                    ("Alt + O", "外挂字幕"),
                    (", / . / /", "字幕延迟"),
                    ("[ / ] / \\", "A-B 循环"),
                    ("Ctrl + E", "截图"),
                    ("Ctrl + R", "旋转 90°"),
                    ("Ctrl + H", "切换硬解"),
                    ("Ctrl + T", "置顶"),
                    ("F6 / L", "侧栏"),
                    ("Ctrl + O / D", "打开"),
                ];
                for (k, v) in rows {
                    ui.horizontal(|ui| {
                        ui.add_space(10.0);
                        ui.label(RichText::new(format!("{k:<16}")).monospace().color(TEXT_SECONDARY).size(10.8));
                        ui.label(RichText::new(v).color(TEXT_PRIMARY).size(11.2));
                    });
                }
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
                rect.center(),
                Align2::CENTER_CENTER,
                err,
                FontId::proportional(13.0),
                ACCENT_ERR,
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
            // Minimal, quiet empty state sitting straight on pure Windows 11 Mica
            let c = rect.center();
            let icon_rect = Rect::from_center_size(c - Vec2::new(0.0, 28.0), Vec2::splat(44.0));
            icons::draw_play(
                ui.painter(),
                icon_rect.translate(Vec2::new(2.0, 0.0)),
                Color32::from_rgba_unmultiplied(255, 255, 255, 58),
            );
            ui.painter().text(
                c + Vec2::new(0.0, 14.0),
                Align2::CENTER_CENTER,
                "拖放媒体文件到此处打开",
                FontId::proportional(13.0),
                Color32::from_rgba_unmultiplied(255, 255, 255, 130),
            );

            egui::Area::new(Id::new("idle_open_area"))
                .order(Order::Middle)
                .fixed_pos(c + Vec2::new(-46.0, 38.0))
                .show(ctx, |ui| {
                    let btn = egui::Button::new(
                        RichText::new("选择文件").color(TEXT_PRIMARY).size(12.0),
                    )
                    .fill(Color32::from_rgba_unmultiplied(255, 255, 255, 18))
                    .stroke(Stroke::new(
                        1.0_f32,
                        Color32::from_rgba_unmultiplied(255, 255, 255, 28),
                    ))
                    .min_size(Vec2::new(92.0, 30.0));
                    if ui.add(btn).clicked() {
                        self.open_files_dialog(true);
                    }
                });
        }

        if self.snapshot.backend == RenderBackend::OpenGlOverlay {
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
            if let Some(toast) = &self.osd {
                let now = Instant::now();
                if now < toast.expires_at {
                    let alpha = ((toast.expires_at - now).as_secs_f32() / 0.3).clamp(0.0, 1.0);
                    egui::Area::new(Id::new("osd_toast_area"))
                        .order(Order::Foreground)
                        .interactable(false)
                        .fixed_pos(rect.left_top() + Vec2::new(16.0, 16.0))
                        .show(ctx, |ui| {
                            egui::Frame::NONE
                                .fill(Color32::from_rgba_unmultiplied(16, 18, 22, (190.0 * alpha) as u8))
                                .corner_radius(CornerRadius::same(5))
                                .inner_margin(Margin::symmetric(10, 5))
                                .show(ui, |ui| {
                                    ui.label(
                                        RichText::new(&toast.text)
                                            .color(Color32::from_rgba_unmultiplied(245, 247, 250, (255.0 * alpha) as u8))
                                            .size(12.5),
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
            ui.painter().rect_stroke(
                rect.shrink(10.0),
                CornerRadius::same(8),
                Stroke::new(1.5_f32, ACCENT.gamma_multiply(0.8)),
                egui::StrokeKind::Inside,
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
                self.show_osd(format!("续播 {}", format_time(resumed)));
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
        let top_bg = if self.fullscreen {
            bg_fs_bar()
        } else {
            bg_bar_for(self.config.backdrop)
        };
        let bot_bg = if self.fullscreen {
            bg_fs_bar()
        } else {
            bg_transport_for(self.config.backdrop)
        };
        let panel_bg = bg_panel_for(self.config.backdrop);
        let border_col = border_for(self.config.backdrop);

        if !self.fullscreen || self.snapshot.backend == RenderBackend::D3d11GpuNext {
            if show_chrome {
                egui::TopBottomPanel::top("top_bar")
                    .exact_height(36.0)
                    .frame(egui::Frame::NONE.fill(top_bg))
                    .show(ctx, |ui| {
                        self.render_top_bar(ui, ctx);
                    });

                egui::TopBottomPanel::bottom("bottom_bar")
                    .exact_height(64.0)
                    .frame(
                        egui::Frame::NONE
                            .fill(bot_bg)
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
                    .default_width(276.0)
                    .width_range(220.0..=380.0)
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
                        egui::Frame::NONE.fill(bg_fs_bar()).show(ui, |ui| {
                            ui.set_min_size(Vec2::new(screen.width(), 36.0));
                            self.render_top_bar(ui, ctx);
                        });
                    });

                egui::Area::new(Id::new("fs_bottom_bar"))
                    .order(Order::Foreground)
                    .fixed_pos(Pos2::new(screen.left(), screen.bottom() - 64.0))
                    .show(ctx, |ui| {
                        egui::Frame::NONE.fill(bg_fs_bar()).show(ui, |ui| {
                            ui.set_min_size(Vec2::new(screen.width(), 64.0));
                            self.render_bottom_bar(ui, ctx);
                        });
                    });
            }
        }

        // Low-overhead UI cadence: D3D11 renders natively at full monitor Hz in mpv's own thread,
        // so egui only ticks at 10Hz for clock display unless actively interacting.
        if self.snapshot.has_media && !self.snapshot.paused {
            if self.snapshot.backend == RenderBackend::OpenGlOverlay || self.dragging_seek {
                ctx.request_repaint_after(Duration::from_millis(16));
            } else {
                ctx.request_repaint_after(Duration::from_millis(100));
            }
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

fn section_title(ui: &mut egui::Ui, label: &str) {
    ui.horizontal(|ui| {
        ui.add_space(10.0);
        ui.label(RichText::new(label).color(TEXT_MUTED).size(11.0));
    });
    ui.add_space(2.0);
}

fn muted_row(ui: &mut egui::Ui, label: &str) {
    ui.horizontal(|ui| {
        ui.add_space(12.0);
        ui.label(RichText::new(label).color(TEXT_MUTED).size(11.5));
    });
}

fn choice_row(ui: &mut egui::Ui, selected: bool, label: &str) -> bool {
    let mut clicked = false;
    ui.horizontal(|ui| {
        ui.add_space(8.0);
        let fill = if selected {
            Color32::from_rgba_unmultiplied(255, 255, 255, 16)
        } else {
            Color32::TRANSPARENT
        };
        let btn = egui::Button::new(
            RichText::new(label)
                .color(if selected { TEXT_PRIMARY } else { TEXT_SECONDARY })
                .size(11.8),
        )
        .fill(fill)
        .min_size(Vec2::new((ui.available_width() - 10.0).max(40.0), 24.0));
        let resp = ui.add(btn);
        if selected {
            let r = resp.rect;
            ui.painter().rect_filled(
                Rect::from_min_size(Pos2::new(r.left() + 1.0, r.top() + 5.0), Vec2::new(2.5, r.height() - 10.0)),
                CornerRadius::same(1),
                ACCENT,
            );
        }
        clicked = resp.clicked();
    });
    clicked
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

fn apply_fluent_theme(ctx: &egui::Context, backdrop: BackdropMode) {
    let mut style = (*ctx.style()).clone();
    let mut visuals = egui::Visuals::dark();
    let is_mica = backdrop != BackdropMode::SolidDark;
    visuals.panel_fill = if is_mica {
        Color32::TRANSPARENT
    } else {
        Color32::from_rgb(16, 17, 21)
    };
    visuals.window_fill = if is_mica {
        Color32::from_rgba_unmultiplied(24, 26, 32, 220)
    } else {
        Color32::from_rgb(20, 21, 25)
    };
    visuals.extreme_bg_color = if is_mica {
        Color32::from_rgba_unmultiplied(255, 255, 255, 10)
    } else {
        Color32::from_rgb(12, 13, 17)
    };
    visuals.widgets.noninteractive.bg_fill = Color32::TRANSPARENT;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_fill = if is_mica {
        Color32::from_rgba_unmultiplied(255, 255, 255, 14)
    } else {
        Color32::from_rgb(32, 34, 42)
    };
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.bg_fill = if is_mica {
        Color32::from_rgba_unmultiplied(255, 255, 255, 26)
    } else {
        Color32::from_rgb(44, 48, 58)
    };
    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, Color32::from_rgb(15, 17, 20));
    visuals.selection.bg_fill = ACCENT.gamma_multiply(0.28);
    visuals.selection.stroke = Stroke::new(1.0_f32, ACCENT);
    visuals.widgets.noninteractive.corner_radius = CornerRadius::same(4);
    visuals.widgets.inactive.corner_radius = CornerRadius::same(4);
    visuals.widgets.hovered.corner_radius = CornerRadius::same(4);
    visuals.widgets.active.corner_radius = CornerRadius::same(4);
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
