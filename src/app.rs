use crate::config::{AppConfig, HwdecMode};
use crate::engine::{MpvEngine, PlaybackSnapshot};
use crate::playlist::{format_time, Playlist};
use crate::shortcuts::{poll_shortcut, ShortcutAction};
use eframe::egui::{
    self, Align, Align2, Color32, CornerRadius, FontId, Id, Layout, Margin, Order, Pos2, Rect,
    RichText, Sense, Stroke, Vec2, ViewportCommand, WindowLevel,
};
use eframe::{egui_glow, glow};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

// Classic PotPlayer dark obsidian + gold/amber palette
const BG_VIDEO: Color32 = Color32::from_rgb(10, 11, 14);
const BG_BAR: Color32 = Color32::from_rgb(22, 23, 29);
fn bg_bar_glass() -> Color32 {
    Color32::from_rgba_unmultiplied(20, 21, 27, 224)
}
const BG_PANEL: Color32 = Color32::from_rgb(18, 19, 24);
const BG_CARD_HOVER: Color32 = Color32::from_rgb(34, 37, 46);
const BG_CARD_ACTIVE: Color32 = Color32::from_rgb(42, 38, 28);
const BORDER_SUBTLE: Color32 = Color32::from_rgb(42, 45, 56);
const TEXT_PRIMARY: Color32 = Color32::from_rgb(235, 237, 242);
const TEXT_SECONDARY: Color32 = Color32::from_rgb(154, 160, 174);
const TEXT_MUTED: Color32 = Color32::from_rgb(104, 110, 124);
const ACCENT_GOLD: Color32 = Color32::from_rgb(245, 184, 46);
const ACCENT_HW: Color32 = Color32::from_rgb(46, 204, 113);
const ACCENT_ERR: Color32 = Color32::from_rgb(235, 87, 87);

const SPEED_PRESETS: &[f64] = &[0.5, 0.75, 1.0, 1.25, 1.5, 1.75, 2.0, 3.0];

struct OsdToast {
    text: String,
    expires_at: Instant,
}

pub struct PotRustApp {
    engine: Option<Arc<Mutex<MpvEngine>>>,
    init_error: Option<String>,
    config: AppConfig,
    playlist: Playlist,
    playlist_filter: String,
    snapshot: PlaybackSnapshot,
    fullscreen: bool,
    show_help: bool,
    dragging_seek: bool,
    seek_preview_pos: f64,
    osd: Option<OsdToast>,
    last_mouse_pos: Option<Pos2>,
    last_mouse_move: Instant,
    last_title: String,
    last_config_save: Instant,
    config_dirty: bool,
    startup_files: Vec<PathBuf>,
    startup_loaded: bool,
    pending_click_pause: Option<Instant>,
}

impl PotRustApp {
    pub fn new(cc: &eframe::CreationContext<'_>, startup_files: Vec<PathBuf>) -> Self {
        install_cjk_fonts(&cc.egui_ctx);
        apply_potplayer_theme(&cc.egui_ctx);

        let config = AppConfig::load();
        let mut playlist = Playlist::new(config.repeat_mode);
        for p in &config.recent_playlist {
            if p.exists() {
                playlist.add_path(p.clone());
            }
        }

        let (engine, init_error) = match cc.gl.as_ref() {
            Some(gl) => match MpvEngine::new(
                gl,
                cc.egui_ctx.clone(),
                config.volume,
                config.muted,
                config.speed,
                config.hwdec,
            ) {
                Ok(eng) => (Some(Arc::new(Mutex::new(eng))), None),
                Err(err) => (None, Some(err)),
            },
            None => (
                None,
                Some("未能获取 OpenGL 上下文（eframe glow 后端初始化失败）".to_string()),
            ),
        };

        if config.always_on_top {
            cc.egui_ctx
                .send_viewport_cmd(ViewportCommand::WindowLevel(WindowLevel::AlwaysOnTop));
        }

        Self {
            engine,
            init_error,
            snapshot: PlaybackSnapshot {
                volume: config.volume,
                muted: config.muted,
                speed: config.speed,
                ..Default::default()
            },
            config,
            playlist,
            playlist_filter: String::new(),
            fullscreen: false,
            show_help: false,
            dragging_seek: false,
            seek_preview_pos: 0.0,
            osd: None,
            last_mouse_pos: None,
            last_mouse_move: Instant::now(),
            last_title: String::new(),
            last_config_save: Instant::now(),
            config_dirty: false,
            startup_files,
            startup_loaded: false,
            pending_click_pause: None,
        }
    }

    fn show_osd(&mut self, msg: impl Into<String>) {
        self.osd = Some(OsdToast {
            text: msg.into(),
            expires_at: Instant::now() + Duration::from_millis(1800),
        });
    }

    fn mark_config_dirty(&mut self) {
        self.config.volume = self.snapshot.volume;
        self.config.muted = self.snapshot.muted;
        self.config.speed = self.snapshot.speed;
        self.config.repeat_mode = self.playlist.repeat_mode;
        self.config.recent_playlist = self.playlist.to_paths();
        self.config_dirty = true;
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
        let Some(item) = self.playlist.items.get(index).cloned() else {
            return;
        };
        if !item.path.exists() {
            self.show_osd(format!("文件不存在: {}", item.display_name));
            return;
        }
        let result = self.with_engine(|e| e.load_file(&item.path));
        match result {
            Some(Ok(())) => {
                self.playlist.current = Some(index);
                self.show_osd(format!("▶ {}", item.display_name));
                self.mark_config_dirty();
            }
            Some(Err(err)) => {
                self.show_osd(format!("打开失败: {err}"));
            }
            None => {}
        }
    }

    fn add_and_optionally_play(&mut self, paths: Vec<PathBuf>, play_first: bool) {
        if paths.is_empty() {
            return;
        }
        let mut first_idx = None;
        for p in paths {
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
        let mut dialog = rfd::FileDialog::new().add_filter(
            "媒体文件",
            crate::playlist::MEDIA_EXTENSIONS,
        );
        if let Some(dir) = &self.config.last_dir {
            if dir.exists() {
                dialog = dialog.set_directory(dir);
            }
        }
        if let Some(files) = dialog.pick_files() {
            self.add_and_optionally_play(files, play_first);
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

    fn set_hwdec(&mut self, mode: HwdecMode) {
        self.config.hwdec = mode;
        self.with_engine(|e| e.set_hwdec(mode));
        self.show_osd(format!("解码模式: {}", mode.label()));
        self.mark_config_dirty();
    }

    fn toggle_fullscreen(&mut self, ctx: &egui::Context) {
        self.fullscreen = !self.fullscreen;
        ctx.send_viewport_cmd(ViewportCommand::Fullscreen(self.fullscreen));
        self.last_mouse_move = Instant::now();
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

    fn apply_shortcut(&mut self, action: ShortcutAction, ctx: &egui::Context) {
        match action {
            ShortcutAction::TogglePause => self.toggle_pause(),
            ShortcutAction::Stop => {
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
                self.show_osd(format!("音量 {:.0}%", target));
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
            ShortcutAction::TogglePlaylist => {
                self.config.show_playlist = !self.config.show_playlist;
                self.mark_config_dirty();
            }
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
            self.add_and_optionally_play(dropped, true);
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
            ui.add_space(6.0);
            // Gold brand badge
            ui.label(
                RichText::new("●")
                    .color(ACCENT_GOLD)
                    .size(13.0)
                    .strong(),
            );
            ui.label(RichText::new("PotRust").color(ACCENT_GOLD).strong().size(13.5));
            ui.separator();
            ui.add(
                egui::Label::new(
                    RichText::new(title)
                        .color(TEXT_PRIMARY)
                        .size(13.0),
                )
                .truncate(),
            );

            ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                ui.add_space(6.0);
                let help_resp = ui.selectable_label(self.show_help, RichText::new("?").size(13.0));
                if help_resp.on_hover_text("快捷键说明").clicked() {
                    self.show_help = !self.show_help;
                }

                let pl_resp = ui.selectable_label(
                    self.config.show_playlist,
                    RichText::new("播放列表").size(12.0),
                );
                if pl_resp.on_hover_text("切换播放列表 (F6 / L)").clicked() {
                    self.config.show_playlist = !self.config.show_playlist;
                    self.mark_config_dirty();
                }

                let pin_resp = ui.selectable_label(
                    self.config.always_on_top,
                    RichText::new(if self.config.always_on_top {
                        "已置顶"
                    } else {
                        "置顶"
                    })
                    .size(12.0),
                );
                if pin_resp.on_hover_text("窗口置顶 (Ctrl+T)").clicked() {
                    self.toggle_always_on_top(ctx);
                }

                if ui
                    .button(RichText::new("打开").size(12.0))
                    .on_hover_text("打开媒体文件 (Ctrl+O)")
                    .clicked()
                {
                    self.open_files_dialog(true);
                }

                // Live media & hardware decode telemetry pill
                if self.snapshot.has_media && self.snapshot.video_w > 0 {
                    let meta = if self.snapshot.fps > 0.1 {
                        format!(
                            "{}×{}  {:.1}fps",
                            self.snapshot.video_w, self.snapshot.video_h, self.snapshot.fps
                        )
                    } else {
                        format!("{}×{}", self.snapshot.video_w, self.snapshot.video_h)
                    };
                    ui.label(RichText::new(meta).color(TEXT_SECONDARY).size(11.5));
                }

                // HWDEC interactive badge
                let hw_active = self.snapshot.is_hwdec_active();
                let hw_color = if !self.snapshot.has_media {
                    TEXT_MUTED
                } else if hw_active {
                    ACCENT_HW
                } else {
                    ACCENT_GOLD
                };
                egui::ComboBox::from_id_salt("top_hwdec_combo")
                    .selected_text(
                        RichText::new(self.snapshot.hwdec_badge())
                            .color(hw_color)
                            .strong()
                            .size(11.5),
                    )
                    .width(96.0)
                    .show_ui(ui, |ui| {
                        for mode in HwdecMode::ALL {
                            if ui
                                .selectable_label(self.config.hwdec == mode, mode.label())
                                .clicked()
                            {
                                self.set_hwdec(mode);
                            }
                        }
                    });
            });
        });
    }

    fn render_bottom_bar(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.vertical(|ui| {
            // 1. Seek Timeline Bar
            let duration = self.snapshot.duration.max(0.0);
            let cur_pos = if self.dragging_seek {
                self.seek_preview_pos
            } else {
                self.snapshot.time_pos
            };

            let (bar_rect, bar_resp) =
                ui.allocate_exact_size(Vec2::new(ui.available_width(), 18.0), Sense::click_and_drag());
            let painter = ui.painter_at(bar_rect);

            let track_h = if bar_resp.hovered() || self.dragging_seek {
                5.0
            } else {
                3.5
            };
            let track_rect = Rect::from_center_size(
                bar_rect.center(),
                Vec2::new((bar_rect.width() - 16.0).max(10.0), track_h),
            );
            painter.rect_filled(
                track_rect,
                CornerRadius::same(3),
                Color32::from_rgb(52, 55, 68),
            );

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
                let knob_pos = Pos2::new(track_rect.left() + fill_w, track_rect.center().y);
                painter.circle_filled(knob_pos, 6.0, ACCENT_GOLD);
                painter.circle_stroke(knob_pos, 6.0, Stroke::new(1.5_f32, Color32::WHITE));
            }

            if duration > 0.01 {
                if let Some(pointer) = bar_resp.hover_pos() {
                    let hfrac = ((pointer.x - track_rect.left()) / track_rect.width()).clamp(0.0, 1.0);
                    let htime = duration * hfrac as f64;
                    if bar_resp.hovered() || self.dragging_seek {
                        egui::show_tooltip_at(
                            ctx,
                            ui.layer_id(),
                            Id::new("seek_hover_tip"),
                            Pos2::new(pointer.x - 24.0, bar_rect.top() - 28.0),
                            |ui| {
                                ui.label(
                                    RichText::new(format_time(htime))
                                        .color(ACCENT_GOLD)
                                        .monospace()
                                        .size(12.0),
                                );
                            },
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
                        .size(12.5),
                )
                .fill(ACCENT_GOLD)
                .min_size(Vec2::new(66.0, 26.0));
                if ui.add(play_btn).on_hover_text("播放 / 暂停 (Space)").clicked() {
                    self.toggle_pause();
                }

                if ui
                    .add(egui::Button::new("■").min_size(Vec2::new(28.0, 26.0)))
                    .on_hover_text("停止 (F4)")
                    .clicked()
                {
                    self.with_engine(|e| e.stop());
                    self.show_osd("■ 已停止");
                }
                if ui
                    .add(egui::Button::new("⏮").min_size(Vec2::new(28.0, 26.0)))
                    .on_hover_text("上一个 (PageUp)")
                    .clicked()
                {
                    if let Some(idx) = self.playlist.prev_index() {
                        self.play_index(idx);
                    }
                }
                if ui
                    .add(egui::Button::new("⏭").min_size(Vec2::new(28.0, 26.0)))
                    .on_hover_text("下一个 (PageDown)")
                    .clicked()
                {
                    if let Some(idx) = self.playlist.next_index(false) {
                        self.play_index(idx);
                    }
                }

                ui.add_space(6.0);
                let time_text = format!(
                    "{} / {}",
                    format_time(cur_pos),
                    format_time(duration)
                );
                ui.label(
                    RichText::new(time_text)
                        .monospace()
                        .color(TEXT_PRIMARY)
                        .size(12.5),
                );

                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(8.0);
                    let fs_text = if self.fullscreen { "退出全屏" } else { "全屏" };
                    if ui
                        .add(egui::Button::new(fs_text).min_size(Vec2::new(48.0, 26.0)))
                        .on_hover_text("全屏切换 (Enter / 双击画面)")
                        .clicked()
                    {
                        self.toggle_fullscreen(ctx);
                    }

                    // Volume slider
                    let mut vol = self.snapshot.volume;
                    let slider = egui::Slider::new(&mut vol, 0.0..=150.0)
                        .show_value(false)
                        .trailing_fill(true);
                    ui.spacing_mut().slider_width = 86.0;
                    if ui.add(slider).on_hover_text("音量 (↑/↓ 或滚轮)").changed() {
                        self.with_engine(|e| e.set_volume(vol));
                        self.snapshot.volume = vol;
                        self.mark_config_dirty();
                    }

                    let mute_label = if self.snapshot.muted || self.snapshot.volume <= 0.1 {
                        "静音".to_string()
                    } else {
                        format!("{:.0}%", self.snapshot.volume)
                    };
                    if ui
                        .add(
                            egui::Button::new(RichText::new(mute_label).size(11.5))
                                .min_size(Vec2::new(42.0, 26.0)),
                        )
                        .on_hover_text("静音切换 (M)")
                        .clicked()
                    {
                        self.with_engine(|e| e.toggle_mute());
                        self.snapshot.muted = !self.snapshot.muted;
                        self.mark_config_dirty();
                    }

                    // Speed selector
                    egui::ComboBox::from_id_salt("bottom_speed_combo")
                        .selected_text(format!("{:.2}x", self.snapshot.speed))
                        .width(64.0)
                        .show_ui(ui, |ui| {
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

                    // Repeat mode toggle
                    if ui
                        .button(RichText::new(self.playlist.repeat_mode.badge()).size(11.5))
                        .on_hover_text("切换循环模式")
                        .clicked()
                    {
                        self.playlist.repeat_mode = self.playlist.repeat_mode.next();
                        self.show_osd(self.playlist.repeat_mode.label());
                        self.mark_config_dirty();
                    }
                });
            });
        });
    }

    fn render_playlist_panel(&mut self, ui: &mut egui::Ui) {
        ui.vertical(|ui| {
            ui.add_space(6.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.label(
                    RichText::new(format!("播放列表 ({})", self.playlist.items.len()))
                        .color(TEXT_PRIMARY)
                        .strong()
                        .size(13.0),
                );
                ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                    ui.add_space(6.0);
                    if ui.small_button("清空").on_hover_text("清空列表").clicked() {
                        self.playlist.clear();
                        self.mark_config_dirty();
                    }
                    if ui.small_button("+目录").on_hover_text("添加文件夹 (Ctrl+D)").clicked() {
                        self.open_folder_dialog(false);
                    }
                    if ui.small_button("+文件").on_hover_text("添加文件").clicked() {
                        self.open_files_dialog(false);
                    }
                });
            });

            ui.add_space(4.0);
            ui.horizontal(|ui| {
                ui.add_space(8.0);
                ui.add_sized(
                    [ui.available_width() - 8.0, 24.0],
                    egui::TextEdit::singleline(&mut self.playlist_filter)
                        .hint_text("筛选文件名..."),
                );
            });
            ui.add_space(6.0);
            ui.separator();

            let filter_lower = self.playlist_filter.trim().to_ascii_lowercase();
            let mut action_play: Option<usize> = None;
            let mut action_remove: Option<usize> = None;
            let mut action_move: Option<(usize, usize)> = None;

            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    if self.playlist.items.is_empty() {
                        ui.add_space(28.0);
                        ui.vertical_centered(|ui| {
                            ui.label(
                                RichText::new("列表为空")
                                    .color(TEXT_MUTED)
                                    .size(13.0),
                            );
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
                            BG_CARD_ACTIVE
                        } else {
                            Color32::TRANSPARENT
                        };

                        let row = egui::Frame::NONE
                            .fill(row_bg)
                            .inner_margin(Margin::symmetric(8, 5))
                            .show(ui, |ui| {
                                ui.set_min_width(ui.available_width());
                                ui.horizontal(|ui| {
                                    // Active gold indicator bar
                                    if is_cur {
                                        let (bar_r, _) = ui.allocate_exact_size(
                                            Vec2::new(3.0, 22.0),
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
                                                .color(if is_cur {
                                                    ACCENT_GOLD
                                                } else {
                                                    TEXT_PRIMARY
                                                })
                                                .size(12.2),
                                        )
                                        .truncate()
                                        .sense(Sense::click()),
                                    );
                                    if name_resp
                                        .on_hover_text(item.path.to_string_lossy().as_ref())
                                        .double_clicked()
                                    {
                                        action_play = Some(idx);
                                    }

                                    ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
                                        if ui
                                            .small_button("×")
                                            .on_hover_text("移除")
                                            .clicked()
                                        {
                                            action_remove = Some(idx);
                                        }
                                        if idx + 1 < total
                                            && ui.small_button("↓").on_hover_text("下移").clicked()
                                        {
                                            action_move = Some((idx, idx + 1));
                                        }
                                        if idx > 0
                                            && ui.small_button("↑").on_hover_text("上移").clicked()
                                        {
                                            action_move = Some((idx, idx - 1));
                                        }
                                        if !item.ext.is_empty() {
                                            ui.label(
                                                RichText::new(&item.ext)
                                                    .color(TEXT_MUTED)
                                                    .size(10.0),
                                            );
                                        }
                                    });
                                });
                            });

                        let resp = row.response.interact(Sense::click());
                        if resp.hovered() && !is_cur {
                            ui.painter().rect_filled(
                                resp.rect,
                                CornerRadius::same(2),
                                BG_CARD_HOVER.gamma_multiply(0.45),
                            );
                        }
                        if resp.double_clicked() {
                            action_play = Some(idx);
                        }
                    }
                });

            if let Some(idx) = action_play {
                self.play_index(idx);
            } else if let Some(idx) = action_remove {
                self.playlist.remove(idx);
                self.mark_config_dirty();
            } else if let Some((from, to)) = action_move {
                self.playlist.move_item(from, to);
                self.mark_config_dirty();
            }
        });
    }

    fn render_video_viewport(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        let rect = ui.available_rect_before_wrap();
        let resp = ui.allocate_rect(rect, Sense::click());

        // Base background
        ui.painter().rect_filled(rect, CornerRadius::ZERO, BG_VIDEO);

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
            // Compute exact physical pixel coordinates for OpenGL glBlitFramebuffer
            let ppp = ctx.pixels_per_point();
            let window_h_px = (ctx.screen_rect().height() * ppp).round() as i32;
            let dst_x = (rect.left() * ppp).round() as i32;
            let dst_w = (rect.width() * ppp).round() as i32;
            let dst_h = (rect.height() * ppp).round() as i32;
            let dst_y_bottom = window_h_px - (rect.bottom() * ppp).round() as i32;

            if let Some(eng) = self.engine.as_ref().map(Arc::clone) {
                let cb = egui_glow::CallbackFn::new(move |_info, painter| {
                    if let Ok(mut guard) = eng.lock() {
                        guard.render_into_viewport(painter.gl(), dst_x, dst_y_bottom, dst_w, dst_h);
                    }
                });
                ui.painter().add(egui::PaintCallback {
                    rect,
                    callback: Arc::new(cb),
                });
            }
        } else {
            // Sleek idle screen inspired by PotPlayer
            let center = rect.center();
            ui.painter()
                .circle_stroke(center - Vec2::new(0.0, 36.0), 42.0, Stroke::new(2.5_f32, ACCENT_GOLD));
            let tri = vec![
                center + Vec2::new(-12.0, -54.0),
                center + Vec2::new(22.0, -36.0),
                center + Vec2::new(-12.0, -18.0),
            ];
            ui.painter().add(egui::Shape::convex_polygon(
                tri,
                ACCENT_GOLD,
                Stroke::NONE,
            ));
            ui.painter().text(
                center + Vec2::new(0.0, 26.0),
                Align2::CENTER_CENTER,
                "PotRust 播放器",
                FontId::proportional(20.0),
                TEXT_PRIMARY,
            );
            ui.painter().text(
                center + Vec2::new(0.0, 52.0),
                Align2::CENTER_CENTER,
                "拖放音视频文件到此处播放  ·  Ctrl+O 打开文件  ·  默认启用硬解",
                FontId::proportional(12.5),
                TEXT_MUTED,
            );

            // Centered quick action buttons
            egui::Area::new(Id::new("idle_buttons_area"))
                .order(Order::Middle)
                .fixed_pos(center + Vec2::new(-112.0, 74.0))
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

        // Video error overlay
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

        // Mouse interactions on video area
        if resp.double_clicked() {
            self.pending_click_pause = None;
            self.toggle_fullscreen(ctx);
        } else if resp.clicked() && self.snapshot.has_media {
            // Short delay prevents double-click from toggling pause twice
            self.pending_click_pause = Some(Instant::now() + Duration::from_millis(200));
        }

        if let Some(due) = self.pending_click_pause {
            if Instant::now() >= due {
                self.pending_click_pause = None;
                self.toggle_pause();
            } else {
                ctx.request_repaint_after(Duration::from_millis(30));
            }
        }

        // Scroll wheel adjusts volume when hovering viewport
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

        // Right-click PotPlayer-style context menu
        resp.context_menu(|ui| {
            ui.set_min_width(180.0);
            if ui.button("打开文件... (Ctrl+O)").clicked() {
                self.open_files_dialog(true);
                ui.close_menu();
            }
            if ui.button("打开文件夹... (Ctrl+D)").clicked() {
                self.open_folder_dialog(true);
                ui.close_menu();
            }
            ui.separator();
            if ui
                .button(if self.snapshot.paused {
                    "播放 (Space)"
                } else {
                    "暂停 (Space)"
                })
                .clicked()
            {
                self.toggle_pause();
                ui.close_menu();
            }
            if ui.button("停止 (F4)").clicked() {
                self.with_engine(|e| e.stop());
                ui.close_menu();
            }
            if ui.button("上一个 (PageUp)").clicked() {
                if let Some(idx) = self.playlist.prev_index() {
                    self.play_index(idx);
                }
                ui.close_menu();
            }
            if ui.button("下一个 (PageDown)").clicked() {
                if let Some(idx) = self.playlist.next_index(false) {
                    self.play_index(idx);
                }
                ui.close_menu();
            }
            ui.separator();
            ui.menu_button("硬件解码模式", |ui| {
                for mode in HwdecMode::ALL {
                    if ui
                        .selectable_label(self.config.hwdec == mode, mode.label())
                        .clicked()
                    {
                        self.set_hwdec(mode);
                        ui.close_menu();
                    }
                }
            });
            ui.menu_button("播放速度", |ui| {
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
                        ui.close_menu();
                    }
                }
            });
            ui.separator();
            if ui
                .selectable_label(self.config.show_playlist, "显示播放列表 (F6)")
                .clicked()
            {
                self.config.show_playlist = !self.config.show_playlist;
                self.mark_config_dirty();
                ui.close_menu();
            }
            if ui
                .selectable_label(self.config.always_on_top, "窗口置顶 (Ctrl+T)")
                .clicked()
            {
                self.toggle_always_on_top(ctx);
                ui.close_menu();
            }
            if ui
                .button(if self.fullscreen {
                    "退出全屏 (Esc)"
                } else {
                    "全屏 (Enter)"
                })
                .clicked()
            {
                self.toggle_fullscreen(ctx);
                ui.close_menu();
            }
            ui.separator();
            if ui.button("快捷键说明...").clicked() {
                self.show_help = true;
                ui.close_menu();
            }
        });

        // OSD Toast overlay (top-left of video viewport)
        if let Some(toast) = &self.osd {
            let now = Instant::now();
            if now < toast.expires_at {
                let remaining = (toast.expires_at - now).as_secs_f32();
                let alpha = (remaining / 0.35).clamp(0.0, 1.0);
                let bg_a = (205.0 * alpha) as u8;
                let txt_a = (255.0 * alpha) as u8;
                egui::Area::new(Id::new("osd_toast_area"))
                    .order(Order::Foreground)
                    .interactable(false)
                    .fixed_pos(rect.left_top() + Vec2::new(16.0, 16.0))
                    .show(ctx, |ui| {
                        egui::Frame::NONE
                            .fill(Color32::from_rgba_unmultiplied(15, 16, 20, bg_a))
                            .stroke(Stroke::new(
                                1.0_f32,
                                Color32::from_rgba_unmultiplied(245, 184, 46, (160.0 * alpha) as u8),
                            ))
                            .corner_radius(CornerRadius::same(6))
                            .inner_margin(Margin::symmetric(12, 6))
                            .show(ui, |ui| {
                                ui.label(
                                    RichText::new(&toast.text)
                                        .color(Color32::from_rgba_unmultiplied(255, 255, 255, txt_a))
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

        // Drag-over visual hint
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
                "松开即可添加到播放列表并播放",
                FontId::proportional(18.0),
                ACCENT_GOLD,
            );
        }
    }

    fn render_help_window(&mut self, ctx: &egui::Context) {
        if !self.show_help {
            return;
        }
        let mut open = self.show_help;
        egui::Window::new("PotRust 快捷键速查")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                egui::Grid::new("shortcuts_grid")
                    .striped(true)
                    .spacing([24.0, 6.0])
                    .show(ui, |ui| {
                        let rows = [
                            ("Space / 单击画面", "播放 / 暂停"),
                            ("Enter / 双击画面", "进入 / 退出全屏"),
                            ("Esc", "退出全屏"),
                            ("← / →", "后退 / 快进 5 秒"),
                            ("Shift + ← / →", "后退 / 快进 30 秒"),
                            ("Ctrl + ← / →", "后退 / 快进 60 秒"),
                            ("D / F", "上一帧 / 下一帧"),
                            ("↑ / ↓ / 滚轮", "音量 ±5%"),
                            ("M", "静音切换"),
                            ("Z / X / C", "倍速重置 / -0.1x / +0.1x"),
                            ("PageUp / PageDown", "上一个 / 下一个文件"),
                            ("F4", "停止播放"),
                            ("F6 / L", "展开 / 收起播放列表"),
                            ("Ctrl + O", "打开文件"),
                            ("Ctrl + D", "打开文件夹"),
                            ("Ctrl + T", "窗口置顶"),
                            ("Ctrl + H", "循环切换硬解模式"),
                        ];
                        for (k, v) in rows {
                            ui.label(RichText::new(k).color(ACCENT_GOLD).monospace().size(12.0));
                            ui.label(RichText::new(v).color(TEXT_PRIMARY).size(12.0));
                            ui.end_row();
                        }
                    });
            });
        self.show_help = open;
    }
}

impl eframe::App for PotRustApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Load CLI startup files once
        if !self.startup_loaded {
            self.startup_loaded = true;
            let files = std::mem::take(&mut self.startup_files);
            if !files.is_empty() {
                self.add_and_optionally_play(files, true);
            }
        }

        // Poll mouse movement for fullscreen auto-hide HUD
        let cur_mouse = ctx.input(|i| i.pointer.hover_pos());
        if cur_mouse != self.last_mouse_pos {
            self.last_mouse_pos = cur_mouse;
            self.last_mouse_move = Instant::now();
        }

        // Handle drag & drop files
        self.handle_dropped_files(ctx);

        // Handle PotPlayer shortcuts
        if let Some(action) = poll_shortcut(ctx) {
            self.apply_shortcut(action, ctx);
        }

        // Poll libmpv events & telemetry
        if let Some(snap) = self.with_engine(|e| {
            e.poll_events_and_telemetry();
            e.snapshot.clone()
        }) {
            let eof = snap.eof_triggered && self.snapshot.has_media && !self.dragging_seek;
            self.snapshot = snap;
            if eof {
                if let Some(next_idx) = self.playlist.next_index(true) {
                    self.play_index(next_idx);
                } else {
                    self.with_engine(|e| e.stop());
                }
            }
        }

        self.update_window_title(ctx);
        self.flush_config_if_needed(false);

        let show_chrome = !self.fullscreen || self.last_mouse_move.elapsed() < Duration::from_secs(2);
        let screen = ctx.screen_rect();

        if !self.fullscreen {
            // Standard docked PotPlayer layout
            egui::TopBottomPanel::top("top_bar")
                .exact_height(34.0)
                .frame(
                    egui::Frame::NONE
                        .fill(BG_BAR)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
                )
                .show(ctx, |ui| {
                    self.render_top_bar(ui, ctx);
                });

            egui::TopBottomPanel::bottom("bottom_bar")
                .exact_height(58.0)
                .frame(
                    egui::Frame::NONE
                        .fill(BG_BAR)
                        .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
                )
                .show(ctx, |ui| {
                    self.render_bottom_bar(ui, ctx);
                });

            if self.config.show_playlist {
                egui::SidePanel::right("playlist_panel")
                    .default_width(276.0)
                    .width_range(210.0..=420.0)
                    .resizable(true)
                    .frame(
                        egui::Frame::NONE
                            .fill(BG_PANEL)
                            .stroke(Stroke::new(1.0_f32, BORDER_SUBTLE)),
                    )
                    .show(ctx, |ui| {
                        self.render_playlist_panel(ui);
                    });
            }

            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(BG_VIDEO))
                .show(ctx, |ui| {
                    self.render_video_viewport(ui, ctx);
                });
        } else {
            // Fullscreen: full video viewport + floating auto-hiding translucent chrome
            egui::CentralPanel::default()
                .frame(egui::Frame::NONE.fill(BG_VIDEO))
                .show(ctx, |ui| {
                    self.render_video_viewport(ui, ctx);
                });

            if show_chrome {
                egui::Area::new(Id::new("fs_top_bar"))
                    .order(Order::Foreground)
                    .fixed_pos(screen.left_top())
                    .show(ctx, |ui| {
                        egui::Frame::NONE
                            .fill(bg_bar_glass())
                            .show(ui, |ui| {
                                ui.set_min_size(Vec2::new(screen.width(), 36.0));
                                self.render_top_bar(ui, ctx);
                            });
                    });

                egui::Area::new(Id::new("fs_bottom_bar"))
                    .order(Order::Foreground)
                    .fixed_pos(Pos2::new(screen.left(), screen.bottom() - 62.0))
                    .show(ctx, |ui| {
                        egui::Frame::NONE
                            .fill(bg_bar_glass())
                            .show(ui, |ui| {
                                ui.set_min_size(Vec2::new(screen.width(), 62.0));
                                self.render_bottom_bar(ui, ctx);
                            });
                    });
            }
        }

        self.render_help_window(ctx);

        // Keep smooth telemetry updates during active playback without spinning CPU when idle
        if self.snapshot.has_media && !self.snapshot.paused {
            ctx.request_repaint_after(Duration::from_millis(16));
        } else if self.fullscreen && show_chrome {
            ctx.request_repaint_after(Duration::from_millis(250));
        }
    }

    fn on_exit(&mut self, gl: Option<&glow::Context>) {
        self.flush_config_if_needed(true);
        if let Some(eng) = self.engine.take() {
            if let Ok(mut guard) = eng.lock() {
                guard.shutdown(gl);
            }
        }
    }
}

fn apply_potplayer_theme(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = BG_PANEL;
    visuals.window_fill = BG_BAR;
    visuals.extreme_bg_color = Color32::from_rgb(13, 14, 18);
    visuals.widgets.noninteractive.bg_fill = BG_BAR;
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(35, 38, 48);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, TEXT_PRIMARY);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(48, 52, 66);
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
