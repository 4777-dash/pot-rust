use directories::ProjectDirs;
use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, Default)]
pub enum HwdecMode {
    #[default]
    AutoCopy,
    D3d11vaCopy,
    Dxva2Copy,
    NvdecCopy,
    Software,
}

impl HwdecMode {
    pub const ALL: [HwdecMode; 5] = [
        HwdecMode::AutoCopy,
        HwdecMode::D3d11vaCopy,
        HwdecMode::Dxva2Copy,
        HwdecMode::NvdecCopy,
        HwdecMode::Software,
    ];

    pub fn mpv_value(self) -> &'static str {
        match self {
            HwdecMode::AutoCopy => "auto-copy",
            HwdecMode::D3d11vaCopy => "d3d11va-copy",
            HwdecMode::Dxva2Copy => "dxva2-copy",
            HwdecMode::NvdecCopy => "nvdec-copy",
            HwdecMode::Software => "no",
        }
    }

    pub fn label(self) -> &'static str {
        match self {
            HwdecMode::AutoCopy => "自动硬解 (auto-copy)",
            HwdecMode::D3d11vaCopy => "D3D11VA 硬解",
            HwdecMode::Dxva2Copy => "DXVA2 硬解",
            HwdecMode::NvdecCopy => "NVDEC 硬解",
            HwdecMode::Software => "纯软解 (CPU)",
        }
    }

    pub fn next(self) -> Self {
        match self {
            HwdecMode::AutoCopy => HwdecMode::D3d11vaCopy,
            HwdecMode::D3d11vaCopy => HwdecMode::Dxva2Copy,
            HwdecMode::Dxva2Copy => HwdecMode::NvdecCopy,
            HwdecMode::NvdecCopy => HwdecMode::Software,
            HwdecMode::Software => HwdecMode::AutoCopy,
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
#[serde(default)]
pub struct AppConfig {
    pub volume: f64,
    pub muted: bool,
    pub speed: f64,
    pub hwdec: HwdecMode,
    pub repeat_mode: RepeatMode,
    pub always_on_top: bool,
    pub show_playlist: bool,
    pub last_dir: Option<PathBuf>,
    pub recent_playlist: Vec<PathBuf>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            volume: 80.0,
            muted: false,
            speed: 1.0,
            hwdec: HwdecMode::AutoCopy,
            repeat_mode: RepeatMode::All,
            always_on_top: false,
            show_playlist: true,
            last_dir: None,
            recent_playlist: Vec::new(),
        }
    }
}

impl AppConfig {
    pub fn config_path() -> Option<PathBuf> {
        let dirs = ProjectDirs::from("com", "PotRust", "PotRust")?;
        Some(dirs.config_dir().join("config.json"))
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
