use directories::{ProjectDirs, UserDirs};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};

const MAX_RESUME_ENTRIES: usize = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RenderBackend {
    /// Native Win32 child HWND + vo=gpu-next + gpu-api=d3d11 + hwdec=d3d11va (zero-copy, HDR passthrough)
    #[default]
    D3d11GpuNext,
    /// Offscreen OpenGL FBO + egui overlay (translucent HUD / OSD / context menu directly over video)
    OpenGlOverlay,
}

impl RenderBackend {
    pub const ALL: [RenderBackend; 2] = [RenderBackend::D3d11GpuNext, RenderBackend::OpenGlOverlay];

    pub fn label(self) -> &'static str {
        match self {
            RenderBackend::D3d11GpuNext => "D3D11 gpu-next (零拷贝/HDR)",
            RenderBackend::OpenGlOverlay => "OpenGL 叠加 (透明OSD)",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            RenderBackend::D3d11GpuNext => "D3D11",
            RenderBackend::OpenGlOverlay => "GL",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum HwdecMode {
    /// Direct zero-copy D3D11VA on D3D11 backend; auto-copy on OpenGL backend
    #[default]
    Auto,
    D3d11va,
    Dxva2,
    Nvdec,
    Software,
}

impl HwdecMode {
    pub const ALL: [HwdecMode; 5] = [
        HwdecMode::Auto,
        HwdecMode::D3d11va,
        HwdecMode::Dxva2,
        HwdecMode::Nvdec,
        HwdecMode::Software,
    ];

    pub fn mpv_value_for(self, backend: RenderBackend) -> &'static str {
        match backend {
            RenderBackend::D3d11GpuNext => match self {
                HwdecMode::Auto => "auto-safe",
                HwdecMode::D3d11va => "d3d11va",
                HwdecMode::Dxva2 => "dxva2",
                HwdecMode::Nvdec => "nvdec",
                HwdecMode::Software => "no",
            },
            RenderBackend::OpenGlOverlay => match self {
                HwdecMode::Auto => "auto-copy",
                HwdecMode::D3d11va => "d3d11va-copy",
                HwdecMode::Dxva2 => "dxva2-copy",
                HwdecMode::Nvdec => "nvdec-copy",
                HwdecMode::Software => "no",
            },
        }
    }

    pub fn label(self, backend: RenderBackend) -> &'static str {
        match (self, backend) {
            (HwdecMode::Auto, RenderBackend::D3d11GpuNext) => "自动硬解 (零拷贝 auto-safe)",
            (HwdecMode::Auto, RenderBackend::OpenGlOverlay) => "自动硬解 (auto-copy)",
            (HwdecMode::D3d11va, RenderBackend::D3d11GpuNext) => "D3D11VA 零拷贝",
            (HwdecMode::D3d11va, RenderBackend::OpenGlOverlay) => "D3D11VA (copy)",
            (HwdecMode::Dxva2, RenderBackend::D3d11GpuNext) => "DXVA2 硬解",
            (HwdecMode::Dxva2, RenderBackend::OpenGlOverlay) => "DXVA2 (copy)",
            (HwdecMode::Nvdec, RenderBackend::D3d11GpuNext) => "NVDEC 零拷贝",
            (HwdecMode::Nvdec, RenderBackend::OpenGlOverlay) => "NVDEC (copy)",
            (HwdecMode::Software, _) => "纯软解 (CPU)",
        }
    }

    pub fn next(self) -> Self {
        match self {
            HwdecMode::Auto => HwdecMode::D3d11va,
            HwdecMode::D3d11va => HwdecMode::Dxva2,
            HwdecMode::Dxva2 => HwdecMode::Nvdec,
            HwdecMode::Nvdec => HwdecMode::Software,
            HwdecMode::Software => HwdecMode::Auto,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum HdrMode {
    #[default]
    Auto,
    Passthrough,
    ToneMapBt2446a,
    ToneMapSpline,
    ToneMapReinhard,
}

impl HdrMode {
    pub const ALL: [HdrMode; 5] = [
        HdrMode::Auto,
        HdrMode::Passthrough,
        HdrMode::ToneMapBt2446a,
        HdrMode::ToneMapSpline,
        HdrMode::ToneMapReinhard,
    ];

    pub fn label(self) -> &'static str {
        match self {
            HdrMode::Auto => "自动 (HDR直通/SDR映射)",
            HdrMode::Passthrough => "强制 HDR 直通",
            HdrMode::ToneMapBt2446a => "SDR 映射: BT.2446a",
            HdrMode::ToneMapSpline => "SDR 映射: Spline",
            HdrMode::ToneMapReinhard => "SDR 映射: Reinhard",
        }
    }

    pub fn colorspace_hint(self) -> &'static str {
        match self {
            HdrMode::Auto => "auto",
            HdrMode::Passthrough => "yes",
            HdrMode::ToneMapBt2446a | HdrMode::ToneMapSpline | HdrMode::ToneMapReinhard => "no",
        }
    }

    pub fn tone_mapping(self) -> &'static str {
        match self {
            HdrMode::Auto | HdrMode::Passthrough => "auto",
            HdrMode::ToneMapBt2446a => "bt.2446a",
            HdrMode::ToneMapSpline => "spline",
            HdrMode::ToneMapReinhard => "reinhard",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum AspectRatio {
    #[default]
    Auto,
    R16x9,
    R4x3,
    R21x9,
    R16x10,
    R1x1,
}

impl AspectRatio {
    pub const ALL: [AspectRatio; 6] = [
        AspectRatio::Auto,
        AspectRatio::R16x9,
        AspectRatio::R4x3,
        AspectRatio::R21x9,
        AspectRatio::R16x10,
        AspectRatio::R1x1,
    ];

    pub fn mpv_value(self) -> &'static str {
        match self {
            AspectRatio::Auto => "-1",
            AspectRatio::R16x9 => "16:9",
            AspectRatio::R4x3 => "4:3",
            AspectRatio::R21x9 => "21:9",
            AspectRatio::R16x10 => "16:10",
            AspectRatio::R1x1 => "1:1",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            AspectRatio::Auto => "默认比例",
            AspectRatio::R16x9 => "16:9",
            AspectRatio::R4x3 => "4:3",
            AspectRatio::R21x9 => "21:9",
            AspectRatio::R16x10 => "16:10",
            AspectRatio::R1x1 => "1:1",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum RepeatMode {
    #[default]
    All,
    One,
    None,
}

impl RepeatMode {
    pub fn next(self) -> Self {
        match self {
            RepeatMode::All => RepeatMode::One,
            RepeatMode::One => RepeatMode::None,
            RepeatMode::None => RepeatMode::All,
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            RepeatMode::All => "列表循环",
            RepeatMode::One => "单曲循环",
            RepeatMode::None => "顺序播放",
        }
    }

    pub fn badge(self) -> &'static str {
        match self {
            RepeatMode::All => "循环:列表",
            RepeatMode::One => "循环:单曲",
            RepeatMode::None => "循环:顺序",
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct ResumeEntry {
    pub pos: f64,
    pub updated_at: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum BackdropMode {
    #[default]
    Mica,
    MicaAlt,
    SolidDark,
}

impl BackdropMode {
    pub const ALL: [BackdropMode; 3] = [
        BackdropMode::Mica,
        BackdropMode::MicaAlt,
        BackdropMode::SolidDark,
    ];

    pub fn label(self) -> &'static str {
        match self {
            BackdropMode::Mica => "Mica (云母透明)",
            BackdropMode::MicaAlt => "Mica Alt (深邃云母)",
            BackdropMode::SolidDark => "纯黑暗色",
        }
    }

    pub fn dwm_backdrop_type(self) -> i32 {
        match self {
            BackdropMode::SolidDark => 1, // DWMSBT_NONE
            BackdropMode::Mica => 2,      // DWMSBT_MAINWINDOW
            BackdropMode::MicaAlt => 4,   // DWMSBT_TABBEDWINDOW
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct AppConfig {
    pub backend: RenderBackend,
    pub backdrop: BackdropMode,
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub hwdec: HwdecMode,
    pub hdr_mode: HdrMode,
    pub repeat_mode: RepeatMode,
    pub always_on_top: bool,
    pub show_playlist: bool,
    pub resume_enabled: bool,
    pub last_dir: Option<PathBuf>,
    pub screenshot_dir: Option<PathBuf>,
    pub recent_playlist: Vec<PathBuf>,
    pub resume_positions: BTreeMap<String, ResumeEntry>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            backend: RenderBackend::D3d11GpuNext,
            backdrop: BackdropMode::Mica,
            volume: 80.0,
            muted: false,
            speed: 1.0,
            hwdec: HwdecMode::Auto,
            hdr_mode: HdrMode::Auto,
            repeat_mode: RepeatMode::All,
            always_on_top: false,
            show_playlist: true,
            resume_enabled: true,
            last_dir: None,
            screenshot_dir: None,
            recent_playlist: Vec::new(),
            resume_positions: BTreeMap::new(),
        }
    }
}

impl AppConfig {
    pub fn config_path() -> Option<PathBuf> {
        let dirs = ProjectDirs::from("com", "PotRust", "PotRust")?;
        Some(dirs.config_dir().join("config.json"))
    }

    pub fn default_screenshot_dir(&self) -> PathBuf {
        if let Some(dir) = &self.screenshot_dir {
            if !dir.as_os_str().is_empty() {
                return dir.clone();
            }
        }
        if let Some(user_dirs) = UserDirs::new() {
            if let Some(pic) = user_dirs.picture_dir() {
                return pic.join("PotRust_Screenshots");
            }
        }
        std::env::current_exe()
            .ok()
            .and_then(|p| p.parent().map(|d| d.join("screenshots")))
            .unwrap_or_else(|| PathBuf::from("screenshots"))
    }

    pub fn get_resume_pos(&self, path: &Path) -> Option<f64> {
        if !self.resume_enabled {
            return None;
        }
        let key = normalize_resume_key(path);
        self.resume_positions.get(&key).map(|e| e.pos)
    }

    pub fn set_resume_pos(&mut self, path: &Path, pos: f64, duration: f64) {
        let key = normalize_resume_key(path);
        if duration < 30.0 || pos < 5.0 || pos >= duration - 5.0 {
            self.resume_positions.remove(&key);
            return;
        }
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        self.resume_positions.insert(
            key,
            ResumeEntry {
                pos,
                updated_at: now,
            },
        );
        self.trim_resume_entries();
    }

    pub fn clear_resume_pos(&mut self, path: &Path) {
        let key = normalize_resume_key(path);
        self.resume_positions.remove(&key);
    }

    fn trim_resume_entries(&mut self) {
        if self.resume_positions.len() <= MAX_RESUME_ENTRIES {
            return;
        }
        let mut entries: Vec<(String, u64)> = self
            .resume_positions
            .iter()
            .map(|(k, v)| (k.clone(), v.updated_at))
            .collect();
        entries.sort_by_key(|(_, ts)| *ts);
        let remove_count = self.resume_positions.len() - MAX_RESUME_ENTRIES;
        for (k, _) in entries.into_iter().take(remove_count) {
            self.resume_positions.remove(&k);
        }
    }

    pub fn load() -> Self {
        let Some(path) = Self::config_path() else {
            return Self::default();
        };
        let Ok(raw) = fs::read_to_string(path) else {
            return Self::default();
        };
        serde_json::from_str(&raw).unwrap_or_default()
    }

    pub fn save(&self) {
        let Some(path) = Self::config_path() else {
            return;
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }
}

fn normalize_resume_key(path: &Path) -> String {
    path.to_string_lossy().to_ascii_lowercase()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn resume_respects_bounds_and_clears_on_eof() {
        let mut cfg = AppConfig::default();
        let p = Path::new("D:\\Movies\\demo.mkv");
        cfg.set_resume_pos(p, 2.0, 120.0);
        assert_eq!(cfg.get_resume_pos(p), None);
        cfg.set_resume_pos(p, 118.0, 120.0);
        assert_eq!(cfg.get_resume_pos(p), None);
        cfg.set_resume_pos(p, 45.5, 120.0);
        assert_eq!(cfg.get_resume_pos(Path::new("d:\\movies\\DEMO.MKV")), Some(45.5));
        cfg.clear_resume_pos(p);
        assert_eq!(cfg.get_resume_pos(p), None);
    }

    #[test]
    fn hwdec_maps_zero_copy_vs_copy_correctly() {
        assert_eq!(
            HwdecMode::D3d11va.mpv_value_for(RenderBackend::D3d11GpuNext),
            "d3d11va"
        );
        assert_eq!(
            HwdecMode::D3d11va.mpv_value_for(RenderBackend::OpenGlOverlay),
            "d3d11va-copy"
        );
        assert_eq!(
            HwdecMode::Auto.mpv_value_for(RenderBackend::D3d11GpuNext),
            "auto-safe"
        );
    }
}
