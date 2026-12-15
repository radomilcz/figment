use serde::Serialize;
use std::collections::{BTreeMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, RwLock};
use std::time::UNIX_EPOCH;
use ttf_parser::{Face, Tag, name_id};
use walkdir::WalkDir;

pub const AGENT_VERSION: u32 = 23;
pub const AGENT_PACKAGE: &str = "125.9.10";

#[derive(Debug, Clone, Serialize)]
pub struct VariationAxis {
    pub tag: String,
    pub name: String,
    pub value: f32,
    pub min: f32,
    pub max: f32,
    pub default: f32,
    pub hidden: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct FigmaFontFace {
    pub family: String,
    pub style: String,
    pub postscript: String,
    pub weight: u16,
    pub stretch: u16,
    pub italic: bool,
    #[serde(rename = "variationAxes", skip_serializing_if = "Option::is_none")]
    pub variation_axes: Option<Vec<VariationAxis>>,
    pub modified_at: u64,
    pub user_installed: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct FontFilesResponse {
    #[serde(rename = "fontFiles")]
    pub font_files: BTreeMap<String, Vec<FigmaFontFace>>,
    pub modified_at: Option<u64>,
    pub modified_fonts: Option<BTreeMap<String, Vec<FigmaFontFace>>>,
    pub package: String,
    pub version: u32,
}

#[derive(Debug, Default)]
pub struct FontCatalog {
    pub files: BTreeMap<String, Vec<FigmaFontFace>>,
    pub allowed_paths: HashSet<PathBuf>,
    pub total_faces: usize,
    pub default_dirs: Vec<PathBuf>,
    /// Unix time of the last rescan that found added or removed font files.
    pub modified_at: Option<u64>,
    /// Font files added since Figment started; Figma uses these to announce new fonts.
    pub modified_fonts: BTreeMap<String, Vec<FigmaFontFace>>,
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
            if let Some(path_str) = canonical.to_str()
                && let Some(faces) = parse_font_file(&canonical)
                && !faces.is_empty()
            {
                total_faces += faces.len();
                allowed_paths.insert(canonical.clone());
                files.insert(path_str.to_string(), faces);
            }
            on_progress(idx + 1, total);
        }

        Self {
            files,
            allowed_paths,
            total_faces,
            default_dirs,
            modified_at: None,
            modified_fonts: BTreeMap::new(),
        }
    }

    /// Carries change tracking over from the previous catalog after a rescan.
    /// Returns `true` when font files were added or removed.
    pub fn track_changes_from(&mut self, previous: &FontCatalog, now: u64) -> bool {
        let mut modified: BTreeMap<String, Vec<FigmaFontFace>> = previous
            .modified_fonts
            .keys()
            .filter_map(|path| Some((path.clone(), self.files.get(path)?.clone())))
            .collect();
        let mut changed = previous.files.keys().any(|p| !self.files.contains_key(p));
        for (path, faces) in &self.files {
            if !previous.files.contains_key(path) {
                modified.insert(path.clone(), faces.clone());
                changed = true;
            }
        }
        self.modified_fonts = modified;
        self.modified_at = if changed {
            Some(now)
        } else {
            previous.modified_at
        };
        changed
    }

    pub fn to_response(&self) -> FontFilesResponse {
        FontFilesResponse {
            font_files: self.files.clone(),
            modified_at: self.modified_at,
            modified_fonts: (!self.modified_fonts.is_empty()).then(|| self.modified_fonts.clone()),
            package: AGENT_PACKAGE.to_string(),
            version: AGENT_VERSION,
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
    let modified_at = fs::metadata(path)
        .ok()
        .and_then(|m| m.modified().ok())
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs())
        .unwrap_or(0);

    let data = fs::read(path).ok()?;
    let count = ttf_parser::fonts_in_collection(&data).unwrap_or(1);
    let mut out = Vec::with_capacity(count as usize);

    for idx in 0..count {
        let Ok(face) = Face::parse(&data, idx) else {
            continue;
        };
        out.extend(extract_face_entries(&face, modified_at));
    }
    Some(out)
}

fn extract_face_entries(face: &Face<'_>, modified_at: u64) -> Vec<FigmaFontFace> {
    let Some(family) =
        get_name(face, name_id::TYPOGRAPHIC_FAMILY).or_else(|| get_name(face, name_id::FAMILY))
    else {
        return Vec::new();
    };
    let style = get_name(face, name_id::TYPOGRAPHIC_SUBFAMILY)
        .or_else(|| get_name(face, name_id::SUBFAMILY))
        .unwrap_or_else(|| "Regular".to_string());
    let postscript = get_name(face, name_id::POST_SCRIPT_NAME)
        .unwrap_or_else(|| format!("{}-{}", family.replace(' ', ""), style.replace(' ', "")));

    let weight = face.weight().to_number();
    let stretch = face.width().to_number();
    let italic = face.is_italic() || face.is_oblique();

    let axes: Vec<VariationAxis> = face
        .variation_axes()
        .into_iter()
        .map(|ax| {
            let tag = ax.tag.to_string();
            let name = get_name(face, ax.name_id).unwrap_or_else(|| tag.clone());
            VariationAxis {
                tag,
                name,
                value: ax.def_value,
                min: ax.min_value,
                max: ax.max_value,
                default: ax.def_value,
                hidden: ax.hidden,
            }
        })
        .collect();

    let base = FigmaFontFace {
        family: family.clone(),
        style,
        postscript,
        weight,
        stretch,
        italic,
        variation_axes: if axes.is_empty() { None } else { Some(axes) },
        modified_at,
        user_installed: true,
    };

    if base.variation_axes.is_none() {
        return vec![base];
    }

    let instances = parse_fvar_named_instances(face);
    if instances.is_empty() {
        return vec![base];
    }

    instances
        .into_iter()
        .map(|inst| {
            let mut entry = base.clone();
            if let Some(sub) = get_name(face, inst.subfamily_name_id) {
                entry.style = sub;
            }
            if let Some(ps_id) = inst.postscript_name_id {
                if let Some(ps) = get_name(face, ps_id) {
                    entry.postscript = ps;
                }
            } else {
                entry.postscript = format!(
                    "{}-{}",
                    family.replace(' ', ""),
                    entry.style.replace(' ', "")
                );
            }
            if let Some(v_axes) = &mut entry.variation_axes {
                let mut is_ital = italic;
                for (ax, &coord) in v_axes.iter_mut().zip(inst.coordinates.iter()) {
                    ax.value = coord;
                    match ax.tag.as_str() {
                        "wght" => entry.weight = (coord.round() as i32).clamp(1, 1000) as u16,
                        "wdth" => entry.stretch = width_percent_to_class(coord),
                        "ital" => is_ital = coord != 0.0,
                        "slnt" => is_ital = is_ital || coord != 0.0,
                        _ => {}
                    }
                }
                entry.italic = is_ital;
            }
            entry
        })
        .collect()
}

struct FvarInstance {
    subfamily_name_id: u16,
    postscript_name_id: Option<u16>,
    coordinates: Vec<f32>,
}

fn parse_fvar_named_instances(face: &Face<'_>) -> Vec<FvarInstance> {
    let Some(data) = face.raw_face().table(Tag::from_bytes(b"fvar")) else {
        return Vec::new();
    };
    if data.len() < 16 {
        return Vec::new();
    }
    let read_u16 = |off: usize| -> Option<u16> {
        let bytes: [u8; 2] = data.get(off..off + 2)?.try_into().ok()?;
        Some(u16::from_be_bytes(bytes))
    };
    let read_i32 = |off: usize| -> Option<i32> {
        let bytes: [u8; 4] = data.get(off..off + 4)?.try_into().ok()?;
        Some(i32::from_be_bytes(bytes))
    };

    let Some(axes_offset) = read_u16(4).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(axis_count) = read_u16(8).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(axis_size) = read_u16(10).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(instance_count) = read_u16(12).map(|v| v as usize) else {
        return Vec::new();
    };
    let Some(instance_size) = read_u16(14).map(|v| v as usize) else {
        return Vec::new();
    };

    let min_inst_size = 4 + axis_count * 4;
    if instance_count == 0 || instance_size < min_inst_size {
        return Vec::new();
    }
    let instances_start = axes_offset.saturating_add(axis_count.saturating_mul(axis_size));
    let has_ps_id = instance_size >= min_inst_size + 2;

    let mut out = Vec::with_capacity(instance_count);
    for i in 0..instance_count {
        let base = instances_start + i * instance_size;
        if base + instance_size > data.len() {
            break;
        }
        let Some(subfamily_name_id) = read_u16(base) else {
            break;
        };
        let mut coordinates = Vec::with_capacity(axis_count);
        for a in 0..axis_count {
            if let Some(fixed) = read_i32(base + 4 + a * 4) {
                coordinates.push(fixed as f32 / 65536.0);
            }
        }
        let postscript_name_id = if has_ps_id {
            read_u16(base + min_inst_size).filter(|&id| id != 0xFFFF)
        } else {
            None
        };
        out.push(FvarInstance {
            subfamily_name_id,
            postscript_name_id,
            coordinates,
        });
    }
    out
}

fn width_percent_to_class(percent: f32) -> u16 {
    if percent <= 56.25 {
        1
    } else if percent <= 68.75 {
        2
    } else if percent <= 81.25 {
        3
    } else if percent <= 93.75 {
        4
    } else if percent <= 106.25 {
        5
    } else if percent <= 118.75 {
        6
    } else if percent <= 137.5 {
        7
    } else if percent <= 175.0 {
        8
    } else {
        9
    }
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

    fn face(family: &str) -> FigmaFontFace {
        FigmaFontFace {
            family: family.into(),
            style: "Regular".into(),
            postscript: format!("{family}-Regular"),
            weight: 400,
            stretch: 5,
            italic: false,
            variation_axes: None,
            modified_at: 0,
            user_installed: true,
        }
    }

    fn catalog_with(paths: &[&str]) -> FontCatalog {
        FontCatalog {
            files: paths
                .iter()
                .map(|p| (p.to_string(), vec![face(p)]))
                .collect(),
            ..Default::default()
        }
    }

    #[test]
    fn tracks_added_and_removed_fonts() {
        let first = catalog_with(&["/a.ttf"]);

        let mut same = catalog_with(&["/a.ttf"]);
        assert!(!same.track_changes_from(&first, 100));
        assert_eq!(same.to_response().modified_at, None);

        let mut added = catalog_with(&["/a.ttf", "/b.ttf"]);
        assert!(added.track_changes_from(&same, 200));
        let resp = added.to_response();
        assert_eq!(resp.modified_at, Some(200));
        let modified = resp.modified_fonts.unwrap();
        assert_eq!(modified.keys().collect::<Vec<_>>(), ["/b.ttf"]);

        // A later unrelated change keeps earlier additions and bumps the timestamp.
        let mut removed_a = catalog_with(&["/b.ttf"]);
        assert!(removed_a.track_changes_from(&added, 300));
        assert_eq!(removed_a.modified_at, Some(300));
        assert!(removed_a.modified_fonts.contains_key("/b.ttf"));

        let mut unchanged = catalog_with(&["/b.ttf"]);
        assert!(!unchanged.track_changes_from(&removed_a, 400));
        assert_eq!(unchanged.modified_at, Some(300));
    }
}
