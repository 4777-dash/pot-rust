use crate::config::RepeatMode;
use std::fs;
use std::path::{Path, PathBuf};

pub const MEDIA_EXTENSIONS: &[&str] = &[
    // Video
    "mp4", "mkv", "avi", "mov", "wmv", "flv", "webm", "m4v", "ts", "m2ts", "mts", "vob", "mpg",
    "mpeg", "rm", "rmvb", "asf", "3gp", "3g2", "ogv", "divx", "f4v", "dat", "iso",
    // Audio
    "mp3", "flac", "wav", "aac", "m4a", "ogg", "opus", "wma", "ape", "alac", "ac3", "dts", "mka",
];

pub const SUBTITLE_EXTENSIONS: &[&str] = &[
    "srt", "ass", "ssa", "sub", "vtt", "sup", "idx", "smi", "lrc", "txt",
];

impl Playlist {
    pub fn is_subtitle_file(path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| {
                let lower = e.to_ascii_lowercase();
                SUBTITLE_EXTENSIONS.contains(&lower.as_str())
            })
            .unwrap_or(false)
    }
}

#[derive(Debug, Clone)]
pub struct PlaylistItem {
    pub path: PathBuf,
    pub display_name: String,
    pub ext: String,
}

impl PlaylistItem {
    pub fn from_path(path: PathBuf) -> Self {
        let display_name = path
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| path.to_string_lossy().into_owned());
        let ext = path
            .extension()
            .map(|e| e.to_string_lossy().to_ascii_uppercase())
            .unwrap_or_default();
        Self {
            path,
            display_name,
            ext,
        }
    }
}

#[derive(Debug, Default)]
pub struct Playlist {
    pub items: Vec<PlaylistItem>,
    pub current: Option<usize>,
    pub repeat_mode: RepeatMode,
}

impl Playlist {
    pub fn new(repeat_mode: RepeatMode) -> Self {
        Self {
            items: Vec::new(),
            current: None,
            repeat_mode,
        }
    }

    pub fn is_media_file(path: &Path) -> bool {
        path.extension()
            .and_then(|e| e.to_str())
            .map(|e| {
                let lower = e.to_ascii_lowercase();
                MEDIA_EXTENSIONS.contains(&lower.as_str())
            })
            .unwrap_or(false)
    }

    pub fn add_path(&mut self, path: PathBuf) -> Option<usize> {
        if path.is_dir() {
            return self.add_folder(&path).first().copied();
        }
        if let Some(idx) = self.items.iter().position(|it| it.path == path) {
            return Some(idx);
        }
        let idx = self.items.len();
        self.items.push(PlaylistItem::from_path(path));
        Some(idx)
    }

    pub fn add_folder(&mut self, dir: &Path) -> Vec<usize> {
        let mut found = Vec::new();
        collect_media_recursive(dir, &mut found, 0);
        found.sort_by(|a, b| a.to_string_lossy().cmp(&b.to_string_lossy()));
        let mut added = Vec::new();
        for p in found {
            if let Some(idx) = self.add_path(p) {
                added.push(idx);
            }
        }
        added
    }

    pub fn remove(&mut self, index: usize) -> Option<PathBuf> {
        if index >= self.items.len() {
            return None;
        }
        let removed = self.items.remove(index);
        self.current = match self.current {
            Some(cur) if cur == index => {
                if self.items.is_empty() {
                    None
                } else {
                    Some(cur.min(self.items.len() - 1))
                }
            }
            Some(cur) if cur > index => Some(cur - 1),
            other => other,
        };
        Some(removed.path)
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.current = None;
    }

    #[cfg(test)]
    pub fn move_item(&mut self, from: usize, to: usize) {
        if from >= self.items.len() || to >= self.items.len() || from == to {
            return;
        }
        let item = self.items.remove(from);
        self.items.insert(to, item);
        self.current = self.current.map(|cur| {
            if cur == from {
                to
            } else if from < cur && cur <= to {
                cur - 1
            } else if to <= cur && cur < from {
                cur + 1
            } else {
                cur
            }
        });
    }

    pub fn current_item(&self) -> Option<&PlaylistItem> {
        self.current.and_then(|idx| self.items.get(idx))
    }

    pub fn next_index(&self, automatic: bool) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }
        let cur = match self.current {
            Some(c) => c,
            None => return Some(0),
        };
        if automatic && self.repeat_mode == RepeatMode::One {
            return Some(cur);
        }
        if cur + 1 < self.items.len() {
            Some(cur + 1)
        } else if self.repeat_mode == RepeatMode::All || (!automatic && self.items.len() > 1) {
            Some(0)
        } else {
            None
        }
    }

    pub fn prev_index(&self) -> Option<usize> {
        if self.items.is_empty() {
            return None;
        }
        let cur = match self.current {
            Some(c) => c,
            None => return Some(0),
        };
        if cur > 0 {
            Some(cur - 1)
        } else if self.repeat_mode == RepeatMode::All || self.items.len() > 1 {
            Some(self.items.len() - 1)
        } else {
            Some(0)
        }
    }

    pub fn to_paths(&self) -> Vec<PathBuf> {
        self.items.iter().map(|it| it.path.clone()).collect()
    }
}

fn collect_media_recursive(dir: &Path, out: &mut Vec<PathBuf>, depth: usize) {
    if depth > 6 {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_media_recursive(&path, out, depth + 1);
        } else if Playlist::is_media_file(&path) {
            out.push(path);
        }
    }
}

pub fn format_time(seconds: f64) -> String {
    if !seconds.is_finite() || seconds < 0.0 {
        return "00:00".to_string();
    }
    let total = seconds.floor() as u64;
    let h = total / 3600;
    let m = (total % 3600) / 60;
    let s = total % 60;
    if h > 0 {
        format!("{h:02}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_timestamps_properly() {
        assert_eq!(format_time(0.0), "00:00");
        assert_eq!(format_time(75.9), "01:15");
        assert_eq!(format_time(3661.0), "01:01:01");
        assert_eq!(format_time(-3.0), "00:00");
    }

    #[test]
    fn detects_media_extensions() {
        assert!(Playlist::is_media_file(Path::new("movie.MKV")));
        assert!(Playlist::is_media_file(Path::new("song.flac")));
        assert!(!Playlist::is_media_file(Path::new("notes.txt")));
    }

    #[test]
    fn playlist_navigation_and_move() {
        let mut pl = Playlist::new(RepeatMode::All);
        pl.add_path(PathBuf::from("a.mp4"));
        pl.add_path(PathBuf::from("b.mp4"));
        pl.add_path(PathBuf::from("c.mp4"));
        pl.current = Some(2);
        assert_eq!(pl.next_index(true), Some(0));
        pl.repeat_mode = RepeatMode::One;
        assert_eq!(pl.next_index(true), Some(2));
        pl.repeat_mode = RepeatMode::None;
        assert_eq!(pl.next_index(true), None);
        pl.move_item(2, 0);
        assert_eq!(pl.current, Some(0));
        assert_eq!(pl.items[0].display_name, "c.mp4");
        pl.remove(0);
        assert_eq!(pl.items.len(), 2);
        assert_eq!(pl.current, Some(0));
    }
}
