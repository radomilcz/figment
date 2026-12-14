use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use ttf_parser::{Face, name_id};
use walkdir::WalkDir;

#[derive(Debug, Clone, Serialize)]
pub struct FigmaFontFace {
    pub family: String,
    pub id: String,
    pub italic: bool,
    pub postscript: String,
    pub stretch: u16,
    pub style: String,
    pub weight: u16,
}

#[derive(Debug, Clone, Serialize)]
pub struct FontFilesResponse {
    pub version: u32,
    #[serde(rename = "fontFiles")]
    pub font_files: BTreeMap<String, Vec<FigmaFontFace>>,
}

#[derive(Debug, Default)]
pub struct FontCatalog {
    pub files: BTreeMap<String, Vec<FigmaFontFace>>,
    pub allowed_paths: HashSet<PathBuf>,
    pub total_faces: usize,
    pub default_dirs: Vec<PathBuf>,
}

pub type SharedFontCatalog = Arc<RwLock<FontCatalog>>;

impl FontCatalog {
    pub fn scan(custom_dirs: &[PathBuf]) -> Self {
        Self::scan_with_progress(custom_dirs, |_, _| {})
    }

    pub fn scan_with_progress<F>(custom_dirs: &[PathBuf], mut on_progress: F) -> Self
    where
        F: FnMut(usize, usize),
    {
        let default_dirs = default_font_directories();
        let mut all_dirs = default_dirs.clone();
        for d in custom_dirs {
            all_dirs.push(d.clone());
        }

        let mut candidate_files: Vec<PathBuf> = Vec::new();
        let mut seen_canonical: HashSet<PathBuf> = HashSet::new();

        for dir in &all_dirs {
            if !dir.exists() {
                continue;
            }
            for entry in WalkDir::new(dir).follow_links(true).into_iter().flatten() {
                let path = entry.path();
                if !path.is_file() || !is_font_extension(path) {
                    continue;
                }
                let canonical = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
                if seen_canonical.insert(canonical.clone()) {
                    candidate_files.push(canonical);
                }
            }
        }

        let total = candidate_files.len();
        on_progress(0, total);

        let mut files: BTreeMap<String, Vec<FigmaFontFace>> = BTreeMap::new();
        let mut allowed_paths: HashSet<PathBuf> = HashSet::new();
        let mut total_faces = 0usize;

        for (idx, canonical) in candidate_files.into_iter().enumerate() {
            if let Some(path_str) = canonical.to_str() {
                if let Some(faces) = parse_font_file(&canonical) {
                    if !faces.is_empty() {
                        total_faces += faces.len();
                        allowed_paths.insert(canonical.clone());
                        files.insert(path_str.to_string(), faces);
                    }
                }
            }
            on_progress(idx + 1, total);
        }

        Self {
            files,
            allowed_paths,
            total_faces,
            default_dirs,
        }
    }

    pub fn to_response(&self) -> FontFilesResponse {
        FontFilesResponse {
            version: 4,
            font_files: self.files.clone(),
        }
    }

    pub fn family_count(&self) -> usize {
        let mut families = HashSet::new();
        for faces in self.files.values() {
            for face in faces {
                families.insert(face.family.as_str());
            }
        }
        families.len()
    }

    /// Returns sorted (family_name, sorted_unique_styles) pairs for the UI font browser.
    pub fn families_summary(&self) -> Vec<(String, Vec<String>)> {
        let mut by_family: BTreeMap<String, Vec<String>> = BTreeMap::new();
        for faces in self.files.values() {
            for face in faces {
                let styles = by_family.entry(face.family.clone()).or_default();
                if !styles.contains(&face.style) {
                    styles.push(face.style.clone());
                }
            }
        }
        for styles in by_family.values_mut() {
            styles.sort();
        }
        by_family.into_iter().collect()
    }
}

pub fn default_font_directories() -> Vec<PathBuf> {
    let mut dirs = vec![
        PathBuf::from("/usr/share/fonts"),
        PathBuf::from("/usr/local/share/fonts"),
    ];
    // Flatpak sandbox exposes host fonts under /run/host/fonts and /run/host/user-fonts
    for flatpak_dir in ["/run/host/fonts", "/run/host/user-fonts"] {
        let p = PathBuf::from(flatpak_dir);
        if p.exists() {
            dirs.push(p);
        }
    }
    if let Some(data_dir) = dirs::data_local_dir() {
        dirs.push(data_dir.join("fonts"));
    }
    if let Some(home) = dirs::home_dir() {
        dirs.push(home.join(".fonts"));
    }
    // Deduplicate while preserving order
    let mut unique = Vec::new();
    let mut seen = HashSet::new();
    for d in dirs {
        let key = fs::canonicalize(&d).unwrap_or_else(|_| d.clone());
        if seen.insert(key) {
            unique.push(d);
        }
    }
    unique
}

fn is_font_extension(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
        return false;
    };
    matches!(
        ext.to_ascii_lowercase().as_str(),
        "ttf" | "otf" | "ttc" | "otc"
    )
}

fn parse_font_file(path: &Path) -> Option<Vec<FigmaFontFace>> {
    let data = fs::read(path).ok()?;
    let count = ttf_parser::fonts_in_collection(&data).unwrap_or(1);
    let mut out = Vec::with_capacity(count as usize);

    for idx in 0..count {
        let Ok(face) = Face::parse(&data, idx) else {
            continue;
        };
        let Some(meta) = extract_face_meta(&face) else {
            continue;
        };
        out.push(meta);
    }
    Some(out)
}

fn extract_face_meta(face: &Face<'_>) -> Option<FigmaFontFace> {
    let family = get_name(face, name_id::TYPOGRAPHIC_FAMILY)
        .or_else(|| get_name(face, name_id::FAMILY))?;
    let style = get_name(face, name_id::TYPOGRAPHIC_SUBFAMILY)
        .or_else(|| get_name(face, name_id::SUBFAMILY))
        .unwrap_or_else(|| "Regular".to_string());
    let postscript = get_name(face, name_id::POST_SCRIPT_NAME).unwrap_or_else(|| {
        format!(
            "{}-{}",
            family.replace(' ', ""),
            style.replace(' ', "")
        )
    });

    let weight = face.weight().to_number();
    let stretch = face.width().to_number();
    let italic = face.is_italic() || face.is_oblique();

    Some(FigmaFontFace {
        id: family.clone(),
        family,
        italic,
        postscript,
        stretch,
        style,
        weight,
    })
}

fn get_name(face: &Face<'_>, id: u16) -> Option<String> {
    // Prefer English US (0x0409) Unicode/Windows names, then any Unicode name
    let mut fallback: Option<String> = None;
    for name in face.names() {
        if name.name_id != id || !name.is_unicode() {
            continue;
        }
        let Some(s) = name.to_string() else {
            continue;
        };
        let trimmed = s.trim();
        if trimmed.is_empty() {
            continue;
        }
        if name.language_id == 0x0409 {
            return Some(trimmed.to_string());
        }
        if fallback.is_none() {
            fallback = Some(trimmed.to_string());
        }
    }
    fallback
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scans_system_fonts() {
        let cat = FontCatalog::scan(&[]);
        assert!(cat.total_faces > 0, "expected local fonts on Fedora");
        assert!(!cat.files.is_empty());
        assert_eq!(cat.files.len(), cat.allowed_paths.len());
    }
}
