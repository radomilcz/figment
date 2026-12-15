use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

pub const DEFAULT_FIGMA_URL: &str = "https://www.figma.com/files/recents-and-sharing";
pub const NEW_DESIGN_URL: &str = "https://www.figma.com/design/new";
pub const NEW_FIGJAM_URL: &str = "https://www.figma.com/board/new";
pub const NEW_SLIDES_URL: &str = "https://www.figma.com/slides/new";

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct SessionState {
    pub tabs: Vec<String>,
    #[serde(default)]
    pub pinned_tabs: Vec<bool>,
    pub active_index: usize,
    pub width: i32,
    pub height: i32,
    pub maximized: bool,
}

impl Default for SessionState {
    fn default() -> Self {
        Self {
            tabs: vec![DEFAULT_FIGMA_URL.to_string()],
            pinned_tabs: vec![false],
            active_index: 0,
            width: 1440,
            height: 900,
            maximized: false,
        }
    }
}

pub fn app_data_dir() -> PathBuf {
    let dir = dirs::data_local_dir()
        .unwrap_or_else(|| PathBuf::from("."))
        .join("figment");
    let _ = fs::create_dir_all(&dir);
    dir
}

pub fn app_cache_dir() -> PathBuf {
    let dir = dirs::cache_dir()
        .unwrap_or_else(|| PathBuf::from("/tmp"))
        .join("figment");
    let _ = fs::create_dir_all(&dir);
    dir
}

fn session_file_path() -> PathBuf {
    app_data_dir().join("session.json")
}

fn config_file_path() -> PathBuf {
    app_data_dir().join("config.json")
}

fn default_true() -> bool {
    true
}

fn default_color_scheme() -> String {
    "system".to_string()
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub custom_font_dirs: Vec<PathBuf>,
    /// "" = follow system, or language code ("en", "cs", "sk", "de", "fr", "es", "it", "pl", "pt_BR", "uk")
    #[serde(default)]
    pub language: String,
    /// "system" | "light" | "dark"
    #[serde(default = "default_color_scheme")]
    pub color_scheme: String,
    #[serde(default = "default_true")]
    pub show_splash: bool,
    #[serde(default = "default_true")]
    pub restore_tabs: bool,
    #[serde(default = "default_true")]
    pub notifications: bool,
    #[serde(default)]
    pub download_dir: Option<PathBuf>,
    /// Show a save dialog for every export instead of saving straight to `download_dir`.
    #[serde(default = "default_true")]
    pub ask_download_location: bool,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            custom_font_dirs: Vec::new(),
            language: String::new(),
            color_scheme: default_color_scheme(),
            show_splash: true,
            restore_tabs: true,
            notifications: true,
            download_dir: None,
            ask_download_location: true,
        }
    }
}

impl AppConfig {
    pub fn load() -> Self {
        let path = config_file_path();
        let Ok(content) = fs::read_to_string(&path) else {
            return Self::default();
        };
        serde_json::from_str(&content).unwrap_or_default()
    }

    pub fn save(&self) {
        let path = config_file_path();
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }

    pub fn add_font_dir(&mut self, dir: PathBuf) -> bool {
        let canonical = fs::canonicalize(&dir).unwrap_or(dir);
        if self.custom_font_dirs.iter().any(|existing| {
            fs::canonicalize(existing).unwrap_or_else(|_| existing.clone()) == canonical
        }) {
            return false;
        }
        self.custom_font_dirs.push(canonical);
        self.save();
        true
    }

    pub fn remove_font_dir(&mut self, dir: &PathBuf) -> bool {
        let before = self.custom_font_dirs.len();
        self.custom_font_dirs.retain(|d| d != dir);
        if self.custom_font_dirs.len() != before {
            self.save();
            true
        } else {
            false
        }
    }
}

impl SessionState {
    pub fn load() -> Self {
        let path = session_file_path();
        let Ok(content) = fs::read_to_string(&path) else {
            return Self::default();
        };
        let mut state: Self = serde_json::from_str(&content).unwrap_or_default();
        let mut filtered_tabs = Vec::new();
        let mut filtered_pinned = Vec::new();
        for (idx, u) in state.tabs.into_iter().enumerate() {
            if is_valid_restorable_url(&u) {
                filtered_tabs.push(u);
                filtered_pinned.push(*state.pinned_tabs.get(idx).unwrap_or(&false));
            }
        }
        state.tabs = filtered_tabs;
        state.pinned_tabs = filtered_pinned;
        if state.tabs.is_empty() {
            state.tabs.push(DEFAULT_FIGMA_URL.to_string());
            state.pinned_tabs.push(false);
        }
        if state.active_index >= state.tabs.len() {
            state.active_index = 0;
        }
        if state.width < 600 {
            state.width = 1280;
        }
        if state.height < 400 {
            state.height = 800;
        }
        state
    }

    pub fn save(&self) {
        let path = session_file_path();
        if let Ok(json) = serde_json::to_string_pretty(self) {
            let _ = fs::write(path, json);
        }
    }
}

fn is_valid_restorable_url(u: &str) -> bool {
    u.starts_with("https://www.figma.com") || u.starts_with("https://figma.com")
}

/// Converts figma:// deep links (e.g. figma://file/XYZ, figma://design/XYZ)
/// into standard https://www.figma.com/ URLs.
pub fn normalize_figma_url(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(rest) = trimmed.strip_prefix("figma://") {
        let rest = rest.trim_start_matches('/');
        if rest.is_empty() {
            return Some(DEFAULT_FIGMA_URL.to_string());
        }
        return Some(format!("https://www.figma.com/{rest}"));
    }
    if trimmed.starts_with("https://") || trimmed.starts_with("http://") {
        return Some(trimmed.to_string());
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn converts_figma_scheme() {
        assert_eq!(
            normalize_figma_url("figma://design/abc123/My-App?node-id=1-2"),
            Some("https://www.figma.com/design/abc123/My-App?node-id=1-2".to_string())
        );
        assert_eq!(
            normalize_figma_url("figma://"),
            Some(DEFAULT_FIGMA_URL.to_string())
        );
        assert_eq!(
            normalize_figma_url("https://www.figma.com/file/xyz"),
            Some("https://www.figma.com/file/xyz".to_string())
        );
    }
}
