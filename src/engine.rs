use crate::config::HwdecMode;
use crate::mpv_ffi::{
    win32_gl_get_proc_address, MpvApi, MpvEventEndFile, MpvHandle, MpvOpenGlFbo,
    MpvOpenGlInitParams, MpvRenderContext, MpvRenderParam, MPV_END_FILE_REASON_EOF,
    MPV_END_FILE_REASON_ERROR, MPV_EVENT_END_FILE, MPV_EVENT_FILE_LOADED, MPV_EVENT_NONE,
    MPV_EVENT_PLAYBACK_RESTART, MPV_EVENT_SHUTDOWN, MPV_EVENT_VIDEO_RECONFIG,
    MPV_RENDER_API_TYPE_OPENGL, MPV_RENDER_PARAM_ADVANCED_CONTROL, MPV_RENDER_PARAM_API_TYPE,
    MPV_RENDER_PARAM_BLOCK_FOR_TARGET_TIME, MPV_RENDER_PARAM_FLIP_Y,
    MPV_RENDER_PARAM_INVALID, MPV_RENDER_PARAM_OPENGL_FBO, MPV_RENDER_PARAM_OPENGL_INIT_PARAMS,
    MPV_RENDER_UPDATE_FRAME,
};
use eframe::glow::{self, HasContext};
use std::ffi::{c_int, c_void};
use std::path::Path;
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
}

impl PlaybackSnapshot {
    pub fn is_hwdec_active(&self) -> bool {
        !self.hwdec_current.is_empty() && self.hwdec_current != "no"
    }

    pub fn hwdec_badge(&self) -> String {
        if !self.has_media {
            return "就绪".to_string();
        }
        if self.is_hwdec_active() {
            format!("HW: {}", self.hwdec_current.to_ascii_uppercase())
        } else {
            "SW (CPU)".to_string()
        }
    }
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
    pub snapshot: PlaybackSnapshot,
}

unsafe impl Send for MpvEngine {}

impl MpvEngine {
    pub fn new(
        gl: &glow::Context,
        egui_ctx: eframe::egui::Context,
        initial_volume: f64,
        initial_muted: bool,
        initial_speed: f64,
        initial_hwdec: HwdecMode,
    ) -> Result<Self, String> {
        let api = Arc::new(MpvApi::load()?);

        let handle = unsafe { (api.create)() };
        if handle.is_null() {
            return Err("mpv_create() 返回空指针".to_string());
        }

        // Core options: keep mpv purely as headless decode/render engine
        let _ = api.set_option_str(handle, "vo", "libmpv");
        let _ = api.set_option_str(handle, "hwdec", initial_hwdec.mpv_value());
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
        let _ = api.set_option_str(handle, "ytdl", "no");

        let rc = unsafe { (api.initialize)(handle) };
        if rc < 0 {
            unsafe { (api.terminate_destroy)(handle) };
            return Err(format!("mpv_initialize 失败: {}", api.format_err(rc)));
        }

        let _ = api.set_prop_f64(handle, "volume", initial_volume.clamp(0.0, 150.0));
        let _ = api.set_prop_flag(handle, "mute", initial_muted);
        let _ = api.set_prop_f64(handle, "speed", initial_speed.clamp(0.25, 4.0));

        // Create OpenGL render context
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

        let mut render_ctx: *mut MpvRenderContext = ptr::null_mut();
        let rrc = unsafe { (api.render_context_create)(&mut render_ctx, handle, params.as_mut_ptr()) };
        if rrc < 0 || render_ctx.is_null() {
            unsafe { (api.terminate_destroy)(handle) };
            return Err(format!(
                "mpv_render_context_create (OpenGL) 失败: {}",
                api.format_err(rrc)
            ));
        }

        let signal = UpdateSignal::new();
        signal.set_egui_ctx(egui_ctx);
        let signal_raw = Arc::into_raw(Arc::clone(&signal));
        unsafe {
            (api.render_context_set_update_callback)(
                render_ctx,
                Some(on_mpv_render_update),
                signal_raw as *mut c_void,
            );
        }

        // Verify GL context is usable (touch nothing destructive)
        let _ = unsafe { gl.get_error() };

        Ok(Self {
            api,
            handle,
            render_ctx,
            signal,
            signal_raw,
            fbo: None,
            tex: None,
            fbo_size: (0, 0),
            snapshot: PlaybackSnapshot {
                volume: initial_volume,
                muted: initial_muted,
                speed: initial_speed,
                ..Default::default()
            },
        })
    }

    pub fn load_file(&mut self, path: &Path) -> Result<(), String> {
        let p = path.to_string_lossy().into_owned();
        self.snapshot.last_error = None;
        self.snapshot.eof_triggered = false;
        self.api.command_args(self.handle, &["loadfile", &p, "replace"])?;
        let _ = self.api.set_prop_flag(self.handle, "pause", false);
        self.snapshot.has_media = true;
        self.snapshot.paused = false;
        self.signal.needs_frame.store(true, Ordering::Release);
        Ok(())
    }

    pub fn stop(&mut self) {
        let _ = self.api.command_args(self.handle, &["stop"]);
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
        let _ = self.api.command_args(self.handle, &["seek", &s, "relative"]);
    }

    pub fn seek_absolute(&mut self, seconds: f64) {
        if !self.snapshot.has_media {
            return;
        }
        let target = seconds.clamp(0.0, self.snapshot.duration.max(0.0));
        let s = format!("{target:.3}");
        let _ = self.api.command_args(self.handle, &["seek", &s, "absolute"]);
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
        let _ = self.api.set_prop_str(self.handle, "hwdec", mode.mpv_value());
        // Force decoder re-evaluation when playing
        if self.snapshot.has_media {
            let cur_pos = self.snapshot.time_pos;
            if cur_pos > 0.05 {
                let s = format!("{cur_pos:.2}");
                let _ = self.api.command_args(self.handle, &["seek", &s, "absolute", "exact"]);
            }
        }
    }

    pub fn poll_events_and_telemetry(&mut self) {
        self.snapshot.eof_triggered = false;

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
                }
                MPV_EVENT_VIDEO_RECONFIG | MPV_EVENT_PLAYBACK_RESTART => {
                    self.signal.needs_frame.store(true, Ordering::Release);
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

        // Pull lightweight playback properties
        if let Some(paused) = self.api.get_prop_flag(self.handle, "pause") {
            self.snapshot.paused = paused;
        }
        if let Some(vol) = self.api.get_prop_f64(self.handle, "volume") {
            self.snapshot.volume = vol;
        }
        if let Some(mute) = self.api.get_prop_flag(self.handle, "mute") {
            self.snapshot.muted = mute;
        }
        if let Some(speed) = self.api.get_prop_f64(self.handle, "speed") {
            self.snapshot.speed = speed;
        }

        if let Some(idle) = self.api.get_prop_flag(self.handle, "idle-active") {
            if idle {
                self.snapshot.has_media = false;
                return;
            }
        }

        // Detect EOF in keep-open mode (mpv pauses on last frame and sets eof-reached=yes)
        if let Some(eof) = self.api.get_prop_flag(self.handle, "eof-reached") {
            if eof && !self.snapshot.eof_triggered {
                self.snapshot.eof_triggered = true;
            }
        }

        if let Some(pos) = self.api.get_prop_f64(self.handle, "time-pos") {
            self.snapshot.time_pos = pos;
        }
        if let Some(dur) = self.api.get_prop_f64(self.handle, "duration") {
            self.snapshot.duration = dur;
        }
        if let Some(w) = self.api.get_prop_i64(self.handle, "video-params/w") {
            self.snapshot.video_w = w;
        }
        if let Some(h) = self.api.get_prop_i64(self.handle, "video-params/h") {
            self.snapshot.video_h = h;
        }
        if let Some(codec) = self.api.get_prop_str(self.handle, "video-codec") {
            self.snapshot.video_codec = codec;
        }
        if let Some(acodec) = self.api.get_prop_str(self.handle, "audio-codec-name") {
            self.snapshot.audio_codec = acodec;
        }
        if let Some(hw) = self.api.get_prop_str(self.handle, "hwdec-current") {
            self.snapshot.hwdec_current = hw;
        }
        if let Some(fps) = self.api.get_prop_f64(self.handle, "estimated-vf-fps") {
            self.snapshot.fps = fps;
        } else if let Some(fps) = self.api.get_prop_f64(self.handle, "container-fps") {
            self.snapshot.fps = fps;
        }
        if let Some(title) = self.api.get_prop_str(self.handle, "media-title") {
            self.snapshot.media_title = title;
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

    /// Renders into our dedicated offscreen FBO (only when mpv has a new frame or size changed),
    /// then blits it into the exact target rectangle `(dst_x, dst_y_bottom, dst_w, dst_h)` of FBO 0.
    pub fn render_into_viewport(
        &mut self,
        gl: &glow::Context,
        dst_x: i32,
        dst_y_bottom: i32,
        dst_w: i32,
        dst_h: i32,
    ) {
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
            // Save minimal GL state that mpv / blit touch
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

            // Blit offscreen video FBO to the target rectangle on the active framebuffer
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

            // Restore GL state cleanly for egui_glow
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
