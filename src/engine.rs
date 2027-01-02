use crate::config::{AspectRatio, HdrMode, HwdecMode, RenderBackend};
use crate::mpv_ffi::{
    win32_gl_get_proc_address, MpvApi, MpvEventEndFile, MpvEventProperty, MpvHandle, MpvOpenGlFbo,
    MpvOpenGlInitParams, MpvRenderContext, MpvRenderParam, MPV_END_FILE_REASON_EOF,
    MPV_END_FILE_REASON_ERROR, MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED, MPV_EVENT_NONE,
    MPV_EVENT_PLAYBACK_RESTART, MPV_EVENT_PROPERTY_CHANGE, MPV_EVENT_SHUTDOWN,
    MPV_EVENT_VIDEO_RECONFIG, MPV_FORMAT_DOUBLE, MPV_FORMAT_FLAG, MPV_FORMAT_INT64,
    MPV_FORMAT_STRING, MPV_RENDER_API_TYPE_OPENGL, MPV_RENDER_PARAM_ADVANCED_CONTROL,
    MPV_RENDER_PARAM_API_TYPE, MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME, MPV_RENDER_PARAM_FLIP_Y,
    MPV_RENDER_PARAM_INVALID, MPV_RENDER_PARAM_OPENGL_FBO, MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
    MPV_RENDER_UPDATE_FRAME,
};
use std::ffi::CStr;

const OBS_PAUSE: u64 = 1;
const OBS_VOLUME: u64 = 2;
const OBS_MUTE: u64 = 3;
const OBS_SPEED: u64 = 4;
const OBS_TIME_POS: u64 = 5;
const OBS_DURATION: u64 = 6;
const OBS_IDLE: u64 = 7;
const OBS_EOF: u64 = 8;
const OBS_SUB_VIS: u64 = 9;
const OBS_SUB_DELAY: u64 = 10;
const OBS_VIDEO_W: u64 = 11;
const OBS_VIDEO_H: u64 = 12;
const OBS_VIDEO_CODEC: u64 = 13;
const OBS_AUDIO_CODEC: u64 = 14;
const OBS_HWDEC: u64 = 15;
const OBS_CURRENT_VO: u64 = 16;
const OBS_FPS: u64 = 17;
const OBS_TITLE: u64 = 18;
const OBS_PRIMARIES: u64 = 19;
const OBS_GAMMA: u64 = 20;
const OBS_MAX_LUMA: u64 = 21;
const OBS_TRACK_COUNT: u64 = 22;
use crate::win32_host::Win32VideoHost;
use eframe::glow::{self, HasContext};
use std::ffi::{c_int, c_void};
use std::path::{Path, PathBuf};
use std::ptr;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

pub struct UpdateSignal {
    pub needs_frame: AtomicBool,
    pub egui_ctx: Mutex<Option<eframe::egui::Context>>,
}

impl UpdateSignal {
    pub fn new() -> Arc<Self> {
        Arc::new(Self {
            needs_frame: AtomicBool::new(false),
            egui_ctx: Mutex::new(None),
        })
    }

    pub fn set_egui_ctx(&self, ctx: eframe::egui::Context) {
        if let Ok(mut guard) = self.egui_ctx.lock() {
            *guard = Some(ctx);
        }
    }
}

unsafe extern "C" fn on_mpv_render_update(cb_ctx: *mut c_void) {
    if cb_ctx.is_null() {
        return;
    }
    let signal = &*(cb_ctx as *const UpdateSignal);
    signal.needs_frame.store(true, Ordering::Release);
    if let Ok(guard) = signal.egui_ctx.lock() {
        if let Some(ctx) = guard.as_ref() {
            ctx.request_repaint();
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TrackInfo {
    pub id: i64,
    pub title: String,
    pub lang: String,
    pub codec: String,
    pub selected: bool,
    pub external: bool,
}

impl TrackInfo {
    pub fn display_label(&self) -> String {
        let mut parts = Vec::new();
        if !self.title.is_empty() {
            parts.push(self.title.clone());
        }
        if !self.lang.is_empty() && !self.title.to_ascii_lowercase().contains(&self.lang.to_ascii_lowercase()) {
            parts.push(self.lang.to_ascii_uppercase());
        }
        if !self.codec.is_empty() {
            parts.push(self.codec.to_ascii_uppercase());
        }
        if self.external {
            parts.push("外挂".to_string());
        }
        if parts.is_empty() {
            format!("轨道 #{}", self.id)
        } else {
            format!("#{} {}", self.id, parts.join(" · "))
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct PlaybackSnapshot {
    pub has_media: bool,
    pub paused: bool,
    pub time_pos: f64,
    pub duration: f64,
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub video_w: i64,
    pub video_h: i64,
    pub video_codec: String,
    pub audio_codec: String,
    pub hwdec_current: String,
    pub fps: f64,
    pub media_title: String,
    pub eof_triggered: bool,
    pub last_error: Option<String>,
    pub backend: RenderBackend,
    // Tracks & subtitle
    pub audio_tracks: Vec<TrackInfo>,
    pub sub_tracks: Vec<TrackInfo>,
    pub sub_visible: bool,
    pub sub_delay: f64,
    // A-B loop
    pub ab_loop_a: Option<f64>,
    pub ab_loop_b: Option<f64>,
    // Video transforms
    pub aspect_ratio: AspectRatio,
    pub rotation: i64,
    pub hflip: bool,
    pub vflip: bool,
    // HDR & colorspace
    pub hdr_mode: HdrMode,
    pub video_primaries: String,
    pub video_gamma: String,
    pub video_max_luma: f64,
    pub current_vo: String,
    // Resume feedback
    pub resumed_from: Option<f64>,
}

impl PlaybackSnapshot {
    pub fn is_hwdec_active(&self) -> bool {
        !self.hwdec_current.is_empty() && self.hwdec_current != "no"
    }

    pub fn is_hdr_content(&self) -> bool {
        matches!(
            self.video_gamma.as_str(),
            "pq" | "hlg" | "st2084" | "arib-std-b67"
        ) || self.video_primaries == "bt.2020"
            || self.video_max_luma > 250.0
    }

    pub fn active_audio_id(&self) -> Option<i64> {
        self.audio_tracks.iter().find(|t| t.selected).map(|t| t.id)
    }

    pub fn active_sub_id(&self) -> Option<i64> {
        self.sub_tracks.iter().find(|t| t.selected).map(|t| t.id)
    }
}

pub struct EngineInitParams {
    pub backend: RenderBackend,
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub hwdec: HwdecMode,
    pub hdr_mode: HdrMode,
    pub parent_hwnd: Option<isize>,
}

pub struct MpvEngine {
    pub api: Arc<MpvApi>,
    handle: *mut MpvHandle,
    render_ctx: *mut MpvRenderContext,
    signal: Arc<UpdateSignal>,
    signal_raw: *const UpdateSignal,
    fbo: Option<glow::Framebuffer>,
    tex: Option<glow::Texture>,
    fbo_size: (i32, i32),
    pub host: Option<Win32VideoHost>,
    pub backend: RenderBackend,
    pub snapshot: PlaybackSnapshot,
    pending_resume_seek: Option<f64>,
    tracks_dirty: bool,
    last_track_poll: std::time::Instant,
}

unsafe impl Send for MpvEngine {}

impl MpvEngine {
    pub fn new(
        gl: &glow::Context,
        egui_ctx: eframe::egui::Context,
        init: EngineInitParams,
    ) -> Result<Self, String> {
        let api = Arc::new(MpvApi::load()?);

        // If D3D11 gpu-next was requested, try creating the native child HWND first
        let mut effective_backend = init.backend;
        let mut host = None;
        if effective_backend == RenderBackend::D3d11GpuNext {
            if let Some(parent_hwnd) = init.parent_hwnd {
                match Win32VideoHost::new(parent_hwnd, egui_ctx.clone()) {
                    Ok(h) => host = Some(h),
                    Err(_) => effective_backend = RenderBackend::OpenGlOverlay,
                }
            } else {
                effective_backend = RenderBackend::OpenGlOverlay;
            }
        }

        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err("mpv_create() 返回空指针".to_string());
        }

        // Common options
        let _ = api.set_option_str(handle, "hwdec", init.hwdec.mpv_value_for(effective_backend));
        let _ = api.set_option_str(handle, "hwdec-codecs", "all");
        let _ = api.set_option_str(handle, "keep-open", "yes");
        let _ = api.set_option_str(handle, "idle", "yes");
        let _ = api.set_option_str(handle, "osc", "no");
        let _ = api.set_option_str(handle, "osd-level", "0");
        let _ = api.set_option_str(handle, "input-default-bindings", "no");
        let _ = api.set_option_str(handle, "input-vo-keyboard", "no");
        let _ = api.set_option_str(handle, "audio-client-name", "PotRust");
        let _ = api.set_option_str(handle, "sub-auto", "fuzzy");
        let _ = api.set_option_str(handle, "sub-font", "Microsoft YaHei");
        let _ = api.set_option_str(handle, "screenshot-format", "png");
        let _ = api.set_option_str(handle, "ytdl", "no");

        // Fast-open local playback & persistent GPU shader cache
        let _ = api.set_option_str(handle, "gpu-shader-cache", "yes");
        if let Some(dirs) = directories::ProjectDirs::from("com", "PotRust", "PotRust") {
            let cache_dir = dirs.cache_dir().join("shader_cache");
            let _ = std::fs::create_dir_all(&cache_dir);
            let _ = api.set_option_str(
                handle,
                "gpu-shader-cache-dir",
                &cache_dir.to_string_lossy(),
            );
        }
        let _ = api.set_option_str(handle, "demuxer-lavf-probesize", "1048576");
        let _ = api.set_option_str(handle, "demuxer-lavf-analyzeduration", "1");
        let _ = api.set_option_str(handle, "demuxer-readahead-secs", "6");
        let _ = api.set_option_str(handle, "cache", "yes");
        let _ = api.set_option_str(handle, "cache-secs", "12");
        let _ = api.set_option_str(handle, "audio-buffer", "0.05");
        let _ = api.set_option_str(handle, "hr-seek", "no");
        let _ = api.set_option_str(handle, "vd-lavc-threads", "0");
        let _ = api.set_option_str(handle, "framedrop", "vo");

        // HDR / colorspace options
        let _ = api.set_option_str(
            handle,
            "target-colorspace-hint",
            init.hdr_mode.colorspace_hint(),
        );
        let _ = api.set_option_str(handle, "tone-mapping", init.hdr_mode.tone_mapping());

        if let Some(ref h) = host {
            // Native D3D11 zero-copy gpu-next path
            let _ = api.set_option_str(handle, "vo", "gpu-next,gpu");
            let _ = api.set_option_str(handle, "gpu-api", "d3d11");
            let _ = api.set_option_str(handle, "gpu-context", "d3d11");
            let _ = api.set_option_str(handle, "d3d11-flip", "yes");
            let _ = api.set_option_str(handle, "d3d11-sync-interval", "1");
            let _ = api.set_option_str(handle, "target-peak", "auto");
            let _ = api.set_option_str(handle, "wid", &h.wid().to_string());
        } else {
            let _ = api.set_option_str(handle, "vo", "libmpv");
        }

        let rc = unsafe { (api.initialize)(handle) };
        if rc < 0 {
            unsafe { (api.terminate_destroy)(handle) };
            return Err(format!("mpv_initialize 失败: {}", api.format_err(rc)));
        }

        let _ = api.set_prop_f64(handle, "volume", init.volume.clamp(0.0, 150.0));
        let _ = api.set_prop_flag(handle, "mute", init.muted);
        let _ = api.set_prop_f64(handle, "speed", init.speed.clamp(0.25, 4.0));

        // Push-based property observation: cuts per-frame mpv lock/IPC overhead by >95%
        api.observe(handle, OBS_PAUSE, "pause", MPV_FORMAT_FLAG);
        api.observe(handle, OBS_VOLUME, "volume", MPV_FORMAT_DOUBLE);
        api.observe(handle, OBS_MUTE, "mute", MPV_FORMAT_FLAG);
        api.observe(handle, OBS_SPEED, "speed", MPV_FORMAT_DOUBLE);
        api.observe(handle, OBS_TIME_POS, "time-pos", MPV_FORMAT_DOUBLE);
        api.observe(handle, OBS_DURATION, "duration", MPV_FORMAT_DOUBLE);
        api.observe(handle, OBS_IDLE, "idle-active", MPV_FORMAT_FLAG);
        api.observe(handle, OBS_EOF, "eof-reached", MPV_FORMAT_FLAG);
        api.observe(handle, OBS_SUB_VIS, "sub-visibility", MPV_FORMAT_FLAG);
        api.observe(handle, OBS_SUB_DELAY, "sub-delay", MPV_FORMAT_DOUBLE);
        api.observe(handle, OBS_VIDEO_W, "video-params/w", MPV_FORMAT_INT64);
        api.observe(handle, OBS_VIDEO_H, "video-params/h", MPV_FORMAT_INT64);
        api.observe(handle, OBS_VIDEO_CODEC, "video-codec", MPV_FORMAT_STRING);
        api.observe(handle, OBS_AUDIO_CODEC, "audio-codec-name", MPV_FORMAT_STRING);
        api.observe(handle, OBS_HWDEC, "hwdec-current", MPV_FORMAT_STRING);
        api.observe(handle, OBS_CURRENT_VO, "current-vo", MPV_FORMAT_STRING);
        api.observe(handle, OBS_FPS, "estimated-vf-fps", MPV_FORMAT_DOUBLE);
        api.observe(handle, OBS_TITLE, "media-title", MPV_FORMAT_STRING);
        api.observe(handle, OBS_PRIMARIES, "video-params/primaries", MPV_FORMAT_STRING);
        api.observe(handle, OBS_GAMMA, "video-params/gamma", MPV_FORMAT_STRING);
        api.observe(handle, OBS_MAX_LUMA, "video-params/max-luma", MPV_FORMAT_DOUBLE);
        api.observe(handle, OBS_TRACK_COUNT, "track-list/count", MPV_FORMAT_INT64);

        let signal = UpdateSignal::new();
        signal.set_egui_ctx(egui_ctx);
        let mut render_ctx: *mut MpvRenderContext = ptr::null_mut();
        let mut signal_raw: *const UpdateSignal = ptr::null();

        if effective_backend == RenderBackend::OpenGlOverlay {
            let mut init_params = MpvOpenGlInitParams {
                get_proc_address: Some(win32_gl_get_proc_address),
                get_proc_address_ctx: ptr::null_mut(),
            };
            let mut adv: c_int = 0;
            let mut params = [
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_API_TYPE,
                    data: MPV_RENDER_API_TYPE_OPENGL.as_ptr() as *mut c_void,
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
                    data: (&mut init_params as *mut MpvOpenGlInitParams).cast(),
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_ADVANCED_CONTROL,
                    data: (&mut adv as *mut c_int).cast(),
                },
                MpvRenderParam {
                    param_type: MPV_RENDER_PARAM_INVALID,
                    data: ptr::null_mut(),
                },
            ];
            let rrc = unsafe {
                (api.render_context_create)(&mut render_ctx, handle, params.as_mut_ptr())
            };
            if rrc < 0 || render_ctx.is_null() {
                unsafe { (api.terminate_destroy)(handle) };
                return Err(format!(
                    "mpv_render_context_create (OpenGL) 失败: {}",
                    api.format_err(rrc)
                ));
            }
            signal_raw = Arc::into_raw(Arc::clone(&signal));
            unsafe {
                (api.render_context_set_update_callback)(
                    render_ctx,
                    Some(on_mpv_render_update),
                    signal_raw as *mut c_void,
                );
            }
            let _ = unsafe { gl.get_error() };
        }

        Ok(Self {
            api,
            handle,
            render_ctx,
            signal,
            signal_raw,
            fbo: None,
            tex: None,
            fbo_size: (0, 0),
            host,
            backend: effective_backend,
            snapshot: PlaybackSnapshot {
                volume: init.volume,
                muted: init.muted,
                speed: init.speed,
                backend: effective_backend,
                sub_visible: true,
                hdr_mode: init.hdr_mode,
                ..Default::default()
            },
            pending_resume_seek: None,
            tracks_dirty: true,
            last_track_poll: std::time::Instant::now(),
        })
    }

    pub fn load_file_with_resume(&mut self, path: &Path, resume_pos: Option<f64>) -> Result<(), String> {
        let p = path.to_string_lossy().into_owned();
        self.snapshot.last_error = None;
        self.snapshot.eof_triggered = false;
        self.snapshot.resumed_from = None;
        self.snapshot.ab_loop_a = None;
        self.snapshot.ab_loop_b = None;
        self.pending_resume_seek = resume_pos.filter(|&t| t >= 1.0);
        let _ = self.api.set_prop_str(self.handle, "ab-loop-a", "no");
        let _ = self.api.set_prop_str(self.handle, "ab-loop-b", "no");
        self.api
            .command_args_async(self.handle, &["loadfile", &p, "replace"])?;
        let _ = self.api.set_prop_flag(self.handle, "pause", false);
        self.snapshot.has_media = true;
        self.snapshot.paused = false;
        self.tracks_dirty = true;
        self.signal.needs_frame.store(true, Ordering::Release);
        Ok(())
    }

    pub fn stop(&mut self) {
        let _ = self.api.command_args(self.handle, &["stop"]);
        self.pending_resume_seek = None;
        self.snapshot.has_media = false;
        self.snapshot.paused = false;
        self.snapshot.time_pos = 0.0;
        self.snapshot.duration = 0.0;
        self.snapshot.video_w = 0;
        self.snapshot.video_h = 0;
        self.snapshot.video_codec.clear();
        self.snapshot.audio_codec.clear();
        self.snapshot.hwdec_current.clear();
        self.snapshot.fps = 0.0;
        self.snapshot.media_title.clear();
        self.snapshot.audio_tracks.clear();
        self.snapshot.sub_tracks.clear();
        self.snapshot.ab_loop_a = None;
        self.snapshot.ab_loop_b = None;
        self.snapshot.video_primaries.clear();
        self.snapshot.video_gamma.clear();
        self.snapshot.video_max_luma = 0.0;
        self.snapshot.resumed_from = None;
        self.signal.needs_frame.store(true, Ordering::Release);
    }

    pub fn toggle_pause(&mut self) {
        if !self.snapshot.has_media {
            return;
        }
        let target = !self.snapshot.paused;
        let _ = self.api.set_prop_flag(self.handle, "pause", target);
        self.snapshot.paused = target;
    }

    pub fn seek_relative(&mut self, seconds: f64) {
        if !self.snapshot.has_media {
            return;
        }
        let s = format!("{seconds:.2}");
        let _ = self
            .api
            .command_args_async(self.handle, &["seek", &s, "relative"]);
    }

    pub fn seek_absolute(&mut self, seconds: f64) {
        if !self.snapshot.has_media {
            return;
        }
        let target = seconds.clamp(0.0, self.snapshot.duration.max(0.0));
        let s = format!("{target:.3}");
        let _ = self
            .api
            .command_args_async(self.handle, &["seek", &s, "absolute"]);
        self.snapshot.time_pos = target;
    }

    pub fn frame_step(&mut self) {
        if !self.snapshot.has_media {
            return;
        }
        let _ = self.api.command_args(self.handle, &["frame-step"]);
        self.snapshot.paused = true;
    }

    pub fn frame_back_step(&mut self) {
        if !self.snapshot.has_media {
            return;
        }
        let _ = self.api.command_args(self.handle, &["frame-back-step"]);
        self.snapshot.paused = true;
    }

    pub fn set_volume(&mut self, vol: f64) {
        let clamped = vol.clamp(0.0, 150.0);
        let _ = self.api.set_prop_f64(self.handle, "volume", clamped);
        self.snapshot.volume = clamped;
    }

    pub fn toggle_mute(&mut self) {
        let target = !self.snapshot.muted;
        let _ = self.api.set_prop_flag(self.handle, "mute", target);
        self.snapshot.muted = target;
    }

    pub fn set_speed(&mut self, speed: f64) {
        let clamped = speed.clamp(0.25, 4.0);
        let _ = self.api.set_prop_f64(self.handle, "speed", clamped);
        self.snapshot.speed = clamped;
    }

    pub fn set_hwdec(&mut self, mode: HwdecMode) {
        let val = mode.mpv_value_for(self.backend);
        let _ = self.api.set_prop_str(self.handle, "hwdec", val);
        if self.snapshot.has_media && self.snapshot.time_pos > 0.05 {
            let s = format!("{:.2}", self.snapshot.time_pos);
            let _ = self.api.command_args(self.handle, &["seek", &s, "absolute", "exact"]);
        }
    }

    pub fn set_hdr_mode(&mut self, mode: HdrMode) {
        self.snapshot.hdr_mode = mode;
        let _ = self
            .api
            .set_prop_str(self.handle, "target-colorspace-hint", mode.colorspace_hint());
        let _ = self
            .api
            .set_prop_str(self.handle, "tone-mapping", mode.tone_mapping());
        self.signal.needs_frame.store(true, Ordering::Release);
    }

    // ---- Audio & Subtitle Tracks ----

    pub fn set_audio_track(&mut self, id: Option<i64>) {
        let val = id.map(|i| i.to_string()).unwrap_or_else(|| "no".to_string());
        let _ = self.api.set_prop_str(self.handle, "aid", &val);
        self.tracks_dirty = true;
    }

    pub fn cycle_audio_track(&mut self) -> Option<String> {
        if self.snapshot.audio_tracks.is_empty() {
            return None;
        }
        let _ = self.api.command_args(self.handle, &["cycle", "audio"]);
        self.poll_tracks();
        self.snapshot
            .audio_tracks
            .iter()
            .find(|t| t.selected)
            .map(|t| t.display_label())
    }

    pub fn set_sub_track(&mut self, id: Option<i64>) {
        let val = id.map(|i| i.to_string()).unwrap_or_else(|| "no".to_string());
        let _ = self.api.set_prop_str(self.handle, "sid", &val);
        if id.is_some() {
            let _ = self.api.set_prop_flag(self.handle, "sub-visibility", true);
            self.snapshot.sub_visible = true;
        }
        self.tracks_dirty = true;
    }

    pub fn cycle_sub_track(&mut self) -> String {
        let _ = self.api.command_args(self.handle, &["cycle", "sub"]);
        self.poll_tracks();
        match self.snapshot.sub_tracks.iter().find(|t| t.selected) {
            Some(t) => format!("字幕: {}", t.display_label()),
            None => "字幕: 已关闭".to_string(),
        }
    }

    pub fn toggle_sub_visibility(&mut self) -> bool {
        let target = !self.snapshot.sub_visible;
        let _ = self.api.set_prop_flag(self.handle, "sub-visibility", target);
        self.snapshot.sub_visible = target;
        target
    }

    pub fn adjust_sub_delay(&mut self, delta: f64) -> f64 {
        let target = ((self.snapshot.sub_delay + delta) * 100.0).round() / 100.0;
        let _ = self.api.set_prop_f64(self.handle, "sub-delay", target);
        self.snapshot.sub_delay = target;
        target
    }

    pub fn reset_sub_delay(&mut self) {
        let _ = self.api.set_prop_f64(self.handle, "sub-delay", 0.0);
        self.snapshot.sub_delay = 0.0;
    }

    pub fn add_subtitle_file(&mut self, path: &Path) -> Result<(), String> {
        let p = path.to_string_lossy().into_owned();
        self.api.command_args(self.handle, &["sub-add", &p, "select"])?;
        let _ = self.api.set_prop_flag(self.handle, "sub-visibility", true);
        self.snapshot.sub_visible = true;
        self.tracks_dirty = true;
        Ok(())
    }

    // ---- A-B Loop ----

    pub fn set_ab_loop_a(&mut self) -> Option<f64> {
        if !self.snapshot.has_media {
            return None;
        }
        let pos = self.snapshot.time_pos;
        let _ = self.api.set_prop_f64(self.handle, "ab-loop-a", pos);
        self.snapshot.ab_loop_a = Some(pos);
        if let Some(b) = self.snapshot.ab_loop_b {
            if b <= pos {
                let _ = self.api.set_prop_str(self.handle, "ab-loop-b", "no");
                self.snapshot.ab_loop_b = None;
            }
        }
        Some(pos)
    }

    pub fn set_ab_loop_b(&mut self) -> Option<f64> {
        if !self.snapshot.has_media {
            return None;
        }
        let pos = self.snapshot.time_pos;
        if let Some(a) = self.snapshot.ab_loop_a {
            if pos <= a {
                return None;
            }
        }
        let _ = self.api.set_prop_f64(self.handle, "ab-loop-b", pos);
        self.snapshot.ab_loop_b = Some(pos);
        Some(pos)
    }

    pub fn clear_ab_loop(&mut self) {
        let _ = self.api.set_prop_str(self.handle, "ab-loop-a", "no");
        let _ = self.api.set_prop_str(self.handle, "ab-loop-b", "no");
        self.snapshot.ab_loop_a = None;
        self.snapshot.ab_loop_b = None;
    }

    pub fn restore_ab_loop(&mut self, a: Option<f64>, b: Option<f64>) {
        if let Some(a_val) = a {
            let _ = self.api.set_prop_f64(self.handle, "ab-loop-a", a_val);
            self.snapshot.ab_loop_a = Some(a_val);
        }
        if let Some(b_val) = b {
            let _ = self.api.set_prop_f64(self.handle, "ab-loop-b", b_val);
            self.snapshot.ab_loop_b = Some(b_val);
        }
    }

    // ---- Screenshot ----

    pub fn take_screenshot(&mut self, output_path: &Path, include_subs: bool) -> Result<PathBuf, String> {
        if !self.snapshot.has_media {
            return Err("当前没有正在播放的媒体".to_string());
        }
        if let Some(parent) = output_path.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("创建截图目录失败: {e}"))?;
        }
        let p = output_path.to_string_lossy().into_owned();
        let mode = if include_subs { "subtitles" } else { "video" };
        self.api
            .command_args(self.handle, &["screenshot-to-file", &p, mode])?;
        Ok(output_path.to_path_buf())
    }

    // ---- Video Transform ----

    pub fn set_aspect_ratio(&mut self, ratio: AspectRatio) {
        let _ = self
            .api
            .set_prop_str(self.handle, "video-aspect-override", ratio.mpv_value());
        self.snapshot.aspect_ratio = ratio;
        self.signal.needs_frame.store(true, Ordering::Release);
    }

    pub fn set_rotation(&mut self, degrees: i64) {
        let norm = ((degrees % 360) + 360) % 360;
        let _ = self
            .api
            .set_prop_str(self.handle, "video-rotate", &norm.to_string());
        self.snapshot.rotation = norm;
        self.signal.needs_frame.store(true, Ordering::Release);
    }

    pub fn toggle_hflip(&mut self) -> bool {
        self.snapshot.hflip = !self.snapshot.hflip;
        self.apply_flip_filters();
        self.snapshot.hflip
    }

    pub fn toggle_vflip(&mut self) -> bool {
        self.snapshot.vflip = !self.snapshot.vflip;
        self.apply_flip_filters();
        self.snapshot.vflip
    }

    fn apply_flip_filters(&mut self) {
        let mut filters = Vec::new();
        if self.snapshot.hflip {
            filters.push("hflip");
        }
        if self.snapshot.vflip {
            filters.push("vflip");
        }
        let _ = self
            .api
            .set_prop_str(self.handle, "vf", &filters.join(","));
        self.signal.needs_frame.store(true, Ordering::Release);
    }

    // ---- Events & Telemetry ----

    pub fn poll_tracks(&mut self) {
        let count = self.api.get_prop_i64(self.handle, "track-list/count").unwrap_or(0);
        let mut audio = Vec::new();
        let mut subs = Vec::new();

        for i in 0..count {
            let prefix = format!("track-list/{i}");
            let Some(ty) = self.api.get_prop_str(self.handle, &format!("{prefix}/type")) else {
                continue;
            };
            if ty != "audio" && ty != "sub" {
                continue;
            }
            let id = self
                .api
                .get_prop_i64(self.handle, &format!("{prefix}/id"))
                .unwrap_or(0);
            let title = self
                .api
                .get_prop_str(self.handle, &format!("{prefix}/title"))
                .unwrap_or_default();
            let lang = self
                .api
                .get_prop_str(self.handle, &format!("{prefix}/lang"))
                .unwrap_or_default();
            let codec = self
                .api
                .get_prop_str(self.handle, &format!("{prefix}/codec"))
                .unwrap_or_default();
            let selected = self
                .api
                .get_prop_flag(self.handle, &format!("{prefix}/selected"))
                .unwrap_or(false);
            let external = self
                .api
                .get_prop_flag(self.handle, &format!("{prefix}/external"))
                .unwrap_or(false);

            let info = TrackInfo {
                id,
                title,
                lang,
                codec,
                selected,
                external,
            };
            if ty == "audio" {
                audio.push(info);
            } else {
                subs.push(info);
            }
        }

        self.snapshot.audio_tracks = audio;
        self.snapshot.sub_tracks = subs;
        self.tracks_dirty = false;
        self.last_track_poll = std::time::Instant::now();
    }

    pub fn poll_events_and_telemetry(&mut self) {
        self.snapshot.eof_triggered = false;
        self.snapshot.resumed_from = None;

        loop {
            let ev = unsafe { (self.api.wait_event)(self.handle, 0.0) };
            if ev.is_null() {
                break;
            }
            let event_id = unsafe { (*ev).event_id };
            match event_id {
                MPV_EVENT_NONE => break,
                MPV_EVENT_FILE_LOADED => {
                    self.snapshot.has_media = true;
                    self.snapshot.last_error = None;
                    self.tracks_dirty = true;
                    if let Some(pos) = self.pending_resume_seek.take() {
                        let dur = self.api.get_prop_f64(self.handle, "duration").unwrap_or(0.0);
                        if dur <= 0.0 || pos < dur - 3.0 {
                            let s = format!("{pos:.2}");
                            let _ = self.api.command_args_async(
                                self.handle,
                                &["seek", &s, "absolute", "exact"],
                            );
                            self.snapshot.time_pos = pos;
                            self.snapshot.resumed_from = Some(pos);
                        }
                    }
                }
                MPV_EVENT_VIDEO_RECONFIG | MPV_EVENT_PLAYBACK_RESTART => {
                    self.signal.needs_frame.store(true, Ordering::Release);
                    self.tracks_dirty = true;
                }
                MPV_EVENT_PROPERTY_CHANGE => {
                    let ud = unsafe { (*ev).reply_userdata };
                    let data = unsafe { (*ev).data };
                    if !data.is_null() {
                        let prop = unsafe { &*(data as *const MpvEventProperty) };
                        self.apply_property_event(ud, prop);
                    }
                }
                MPV_EVENT_END_FILE => {
                    let data = unsafe { (*ev).data };
                    if !data.is_null() {
                        let end = unsafe { &*(data as *const MpvEventEndFile) };
                        if end.reason == MPV_END_FILE_REASON_EOF {
                            self.snapshot.eof_triggered = true;
                        } else if end.reason == MPV_END_FILE_REASON_ERROR {
                            self.snapshot.last_error = Some(format!(
                                "播放失败: {}",
                                self.api.format_err(end.error)
                            ));
                        }
                    }
                }
                MPV_EVENT_SHUTDOWN => break,
                _ => {}
            }
        }

        // Only refresh full track list when mpv notified track-list/count changed or media loaded
        if self.tracks_dirty && self.snapshot.has_media && self.last_track_poll.elapsed() > std::time::Duration::from_millis(80) {
            self.poll_tracks();
        }
    }

    fn apply_property_event(&mut self, userdata: u64, prop: &MpvEventProperty) {
        if prop.data.is_null() {
            return;
        }
        unsafe {
            match (userdata, prop.format) {
                (OBS_PAUSE, MPV_FORMAT_FLAG) => {
                    self.snapshot.paused = *(prop.data as *const c_int) != 0;
                }
                (OBS_VOLUME, MPV_FORMAT_DOUBLE) => {
                    self.snapshot.volume = *(prop.data as *const f64);
                }
                (OBS_MUTE, MPV_FORMAT_FLAG) => {
                    self.snapshot.muted = *(prop.data as *const c_int) != 0;
                }
                (OBS_SPEED, MPV_FORMAT_DOUBLE) => {
                    self.snapshot.speed = *(prop.data as *const f64);
                }
                (OBS_TIME_POS, MPV_FORMAT_DOUBLE) => {
                    self.snapshot.time_pos = *(prop.data as *const f64);
                }
                (OBS_DURATION, MPV_FORMAT_DOUBLE) => {
                    self.snapshot.duration = *(prop.data as *const f64);
                }
                (OBS_IDLE, MPV_FORMAT_FLAG) => {
                    if *(prop.data as *const c_int) != 0 {
                        self.snapshot.has_media = false;
                    }
                }
                (OBS_EOF, MPV_FORMAT_FLAG) => {
                    if *(prop.data as *const c_int) != 0 {
                        self.snapshot.eof_triggered = true;
                    }
                }
                (OBS_SUB_VIS, MPV_FORMAT_FLAG) => {
                    self.snapshot.sub_visible = *(prop.data as *const c_int) != 0;
                }
                (OBS_SUB_DELAY, MPV_FORMAT_DOUBLE) => {
                    self.snapshot.sub_delay = *(prop.data as *const f64);
                }
                (OBS_VIDEO_W, MPV_FORMAT_INT64) => {
                    self.snapshot.video_w = *(prop.data as *const i64);
                }
                (OBS_VIDEO_H, MPV_FORMAT_INT64) => {
                    self.snapshot.video_h = *(prop.data as *const i64);
                }
                (OBS_VIDEO_CODEC, MPV_FORMAT_STRING) => {
                    let s = *(prop.data as *const *const std::ffi::c_char);
                    if !s.is_null() {
                        self.snapshot.video_codec = CStr::from_ptr(s).to_string_lossy().into_owned();
                    }
                }
                (OBS_AUDIO_CODEC, MPV_FORMAT_STRING) => {
                    let s = *(prop.data as *const *const std::ffi::c_char);
                    if !s.is_null() {
                        self.snapshot.audio_codec = CStr::from_ptr(s).to_string_lossy().into_owned();
                    }
                }
                (OBS_HWDEC, MPV_FORMAT_STRING) => {
                    let s = *(prop.data as *const *const std::ffi::c_char);
                    if !s.is_null() {
                        self.snapshot.hwdec_current = CStr::from_ptr(s).to_string_lossy().into_owned();
                    }
                }
                (OBS_CURRENT_VO, MPV_FORMAT_STRING) => {
                    let s = *(prop.data as *const *const std::ffi::c_char);
                    if !s.is_null() {
                        self.snapshot.current_vo = CStr::from_ptr(s).to_string_lossy().into_owned();
                    }
                }
                (OBS_FPS, MPV_FORMAT_DOUBLE) => {
                    self.snapshot.fps = *(prop.data as *const f64);
                }
                (OBS_TITLE, MPV_FORMAT_STRING) => {
                    let s = *(prop.data as *const *const std::ffi::c_char);
                    if !s.is_null() {
                        self.snapshot.media_title = CStr::from_ptr(s).to_string_lossy().into_owned();
                    }
                }
                (OBS_PRIMARIES, MPV_FORMAT_STRING) => {
                    let s = *(prop.data as *const *const std::ffi::c_char);
                    if !s.is_null() {
                        self.snapshot.video_primaries = CStr::from_ptr(s).to_string_lossy().into_owned();
                    }
                }
                (OBS_GAMMA, MPV_FORMAT_STRING) => {
                    let s = *(prop.data as *const *const std::ffi::c_char);
                    if !s.is_null() {
                        self.snapshot.video_gamma = CStr::from_ptr(s).to_string_lossy().into_owned();
                    }
                }
                (OBS_MAX_LUMA, MPV_FORMAT_DOUBLE) => {
                    self.snapshot.video_max_luma = *(prop.data as *const f64);
                }
                (OBS_TRACK_COUNT, MPV_FORMAT_INT64) => {
                    self.tracks_dirty = true;
                }
                _ => {}
            }
        }
    }

    pub fn ensure_fbo(&mut self, gl: &glow::Context, width: i32, height: i32) {
        let w = width.max(1);
        let h = height.max(1);
        if self.fbo.is_some() && self.fbo_size == (w, h) {
            return;
        }

        unsafe {
            if let Some(old_fbo) = self.fbo.take() {
                gl.delete_framebuffer(old_fbo);
            }
            if let Some(old_tex) = self.tex.take() {
                gl.delete_texture(old_tex);
            }

            let tex = match gl.create_texture() {
                Ok(t) => t,
                Err(_) => return,
            };
            gl.bind_texture(glow::TEXTURE_2D, Some(tex));
            gl.tex_image_2d(
                glow::TEXTURE_2D,
                0,
                glow::RGBA8 as i32,
                w,
                h,
                0,
                glow::RGBA,
                glow::UNSIGNED_BYTE,
                glow::PixelUnpackData::Slice(None),
            );
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MIN_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_MAG_FILTER, glow::LINEAR as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_S, glow::CLAMP_TO_EDGE as i32);
            gl.tex_parameter_i32(glow::TEXTURE_2D, glow::TEXTURE_WRAP_T, glow::CLAMP_TO_EDGE as i32);

            let fbo = match gl.create_framebuffer() {
                Ok(f) => f,
                Err(_) => {
                    gl.delete_texture(tex);
                    return;
                }
            };
            gl.bind_framebuffer(glow::FRAMEBUFFER, Some(fbo));
            gl.framebuffer_texture_2d(
                glow::FRAMEBUFFER,
                glow::COLOR_ATTACHMENT0,
                glow::TEXTURE_2D,
                Some(tex),
                0,
            );
            gl.bind_framebuffer(glow::FRAMEBUFFER, None);
            gl.bind_texture(glow::TEXTURE_2D, None);

            self.fbo = Some(fbo);
            self.tex = Some(tex);
            self.fbo_size = (w, h);
            self.signal.needs_frame.store(true, Ordering::Release);
        }
    }

    pub fn render_into_viewport(
        &mut self,
        gl: &glow::Context,
        dst_x: i32,
        dst_y_bottom: i32,
        dst_w: i32,
        dst_h: i32,
    ) {
        if self.backend != RenderBackend::OpenGlOverlay || self.render_ctx.is_null() {
            return;
        }
        if dst_w <= 0 || dst_h <= 0 {
            return;
        }

        let size_changed = self.fbo_size != (dst_w, dst_h);
        self.ensure_fbo(gl, dst_w, dst_h);
        let Some(fbo) = self.fbo else {
            return;
        };

        let signalled = self.signal.needs_frame.swap(false, Ordering::AcqRel);
        let update_flags = unsafe { (self.api.render_context_update)(self.render_ctx) };
        let should_render = size_changed || signalled || (update_flags & MPV_RENDER_UPDATE_FRAME != 0);

        unsafe {
            let prev_prog = gl.get_parameter_program(glow::CURRENT_PROGRAM);
            let prev_vao = gl.get_parameter_vertex_array(glow::VERTEX_ARRAY_BINDING);
            let prev_draw_fbo = gl.get_parameter_framebuffer(glow::DRAW_FRAMEBUFFER_BINDING);
            let prev_read_fbo = gl.get_parameter_framebuffer(glow::READ_FRAMEBUFFER_BINDING);
            let prev_blend = gl.is_enabled(glow::BLEND);
            let prev_scissor = gl.is_enabled(glow::SCISSOR_TEST);
            let prev_depth = gl.is_enabled(glow::DEPTH_TEST);
            let prev_cull = gl.is_enabled(glow::CULL_FACE);

            if should_render {
                let raw_fbo_id = fbo.0.get() as c_int;
                let mut fbo_param = MpvOpenGlFbo {
                    fbo: raw_fbo_id,
                    w: dst_w,
                    h: dst_h,
                    internal_format: glow::RGBA8 as c_int,
                };
                let mut flip_y: c_int = 0;
                let mut block: c_int = 0;
                let mut params = [
                    MpvRenderParam {
                        param_type: MPV_RENDER_PARAM_OPENGL_FBO,
                        data: (&mut fbo_param as *mut MpvOpenGlFbo).cast(),
                    },
                    MpvRenderParam {
                        param_type: MPV_RENDER_PARAM_FLIP_Y,
                        data: (&mut flip_y as *mut c_int).cast(),
                    },
                    MpvRenderParam {
                        param_type: MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME,
                        data: (&mut block as *mut c_int).cast(),
                    },
                    MpvRenderParam {
                        param_type: MPV_RENDER_PARAM_INVALID,
                        data: ptr::null_mut(),
                    },
                ];

                gl.disable(glow::SCISSOR_TEST);
                gl.disable(glow::BLEND);
                gl.disable(glow::DEPTH_TEST);
                gl.disable(glow::CULL_FACE);
                let _ = (self.api.render_context_render)(self.render_ctx, params.as_mut_ptr());
                (self.api.render_context_report_swap)(self.render_ctx);
            }

            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, Some(fbo));
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, prev_draw_fbo);
            gl.disable(glow::SCISSOR_TEST);
            gl.disable(glow::BLEND);
            gl.blit_framebuffer(
                0,
                0,
                dst_w,
                dst_h,
                dst_x,
                dst_y_bottom,
                dst_x + dst_w,
                dst_y_bottom + dst_h,
                glow::COLOR_BUFFER_BIT,
                glow::LINEAR,
            );

            gl.bind_framebuffer(glow::READ_FRAMEBUFFER, prev_read_fbo);
            gl.bind_framebuffer(glow::DRAW_FRAMEBUFFER, prev_draw_fbo);
            gl.use_program(prev_prog);
            gl.bind_vertex_array(prev_vao);
            if prev_blend {
                gl.enable(glow::BLEND);
            } else {
                gl.disable(glow::BLEND);
            }
            if prev_scissor {
                gl.enable(glow::SCISSOR_TEST);
            } else {
                gl.disable(glow::SCISSOR_TEST);
            }
            if prev_depth {
                gl.enable(glow::DEPTH_TEST);
            } else {
                gl.disable(glow::DEPTH_TEST);
            }
            if prev_cull {
                gl.enable(glow::CULL_FACE);
            } else {
                gl.disable(glow::CULL_FACE);
            }
        }
    }

    pub fn shutdown(&mut self, gl: Option<&glow::Context>) {
        if let Some(gl) = gl {
            unsafe {
                if let Some(fbo) = self.fbo.take() {
                    gl.delete_framebuffer(fbo);
                }
                if let Some(tex) = self.tex.take() {
                    gl.delete_texture(tex);
                }
            }
        }
        if !self.render_ctx.is_null() {
            unsafe {
                (self.api.render_context_set_update_callback)(self.render_ctx, None, ptr::null_mut());
                (self.api.render_context_free)(self.render_ctx);
            }
            self.render_ctx = ptr::null_mut();
        }
        if !self.handle.is_null() {
            unsafe {
                (self.api.terminate_destroy)(self.handle);
            }
            self.handle = ptr::null_mut();
        }
        if let Some(mut host) = self.host.take() {
            host.destroy();
        }
        if !self.signal_raw.is_null() {
            unsafe {
                drop(Arc::from_raw(self.signal_raw));
            }
            self.signal_raw = ptr::null();
        }
    }
}

impl Drop for MpvEngine {
    fn drop(&mut self) {
        self.shutdown(None);
    }
}
