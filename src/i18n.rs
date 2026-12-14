use gettextrs::LocaleCategory;
use std::ffi::OsString;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;

const DOMAIN: &str = "figment";

static ORIGINAL_LANGUAGE_ENV: OnceLock<Option<OsString>> = OnceLock::new();

/// Languages shipped with Figment, sorted alphabetically by native name (GNOME HIG).
pub const AVAILABLE_LANGUAGES: &[(&str, &str)] = &[
    ("cs", "Čeština"),
    ("de", "Deutsch"),
    ("en", "English"),
    ("es", "Español"),
    ("fr", "Français"),
    ("it", "Italiano"),
    ("pl", "Polski"),
    ("pt_BR", "Português (Brasil)"),
    ("sk", "Slovenčina"),
    ("uk", "Українська"),
];

pub fn init(preferred_lang: &str) {
    let _ = ORIGINAL_LANGUAGE_ENV.set(std::env::var_os("LANGUAGE"));
    // SAFETY: called once at the very start of main() before any threads are spawned.
    unsafe {
        if !preferred_lang.is_empty() {
            let lang_val = if preferred_lang == "en" {
                "C"
            } else {
                preferred_lang
            };
            std::env::set_var("LANGUAGE", lang_val);
        }
        if gettextrs::setlocale(LocaleCategory::LcAll, "").is_none() {
            gettextrs::setlocale(LocaleCategory::LcAll, "C.UTF-8");
        }
    }
    let Some(dir) = locale_dir() else {
        return;
    };
    let _ = gettextrs::bindtextdomain(DOMAIN, &dir);
    let _ = gettextrs::bind_textdomain_codeset(DOMAIN, "UTF-8");
    let _ = gettextrs::textdomain(DOMAIN);
}

/// Returns the original `LANGUAGE` environment variable captured before Figment applied any override.
pub fn original_language_env() -> Option<&'static OsString> {
    ORIGINAL_LANGUAGE_ENV.get().and_then(|v| v.as_ref())
}

fn locale_dir() -> Option<PathBuf> {
    let mut candidates: Vec<PathBuf> = Vec::new();
    if let Some(env_dir) = std::env::var_os("FIGMENT_LOCALEDIR") {
        candidates.push(PathBuf::from(env_dir));
    }
    if let Some(data_dir) = dirs::data_local_dir() {
        candidates.push(data_dir.join("locale"));
    }
    candidates.push(Path::new(env!("CARGO_MANIFEST_DIR")).join("po/.build"));
    if let Ok(exe) = std::env::current_exe() {
        if let Some(prefix) = exe.parent().and_then(|p| p.parent()) {
            candidates.push(prefix.join("share/locale"));
        }
    }
    candidates.push(PathBuf::from("/usr/local/share/locale"));
    candidates.push(PathBuf::from("/usr/share/locale"));

    candidates.into_iter().find(|dir| has_catalogue(dir))
}

fn has_catalogue(dir: &Path) -> bool {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return false;
    };
    entries.flatten().any(|e| {
        e.path()
            .join("LC_MESSAGES")
            .join(format!("{DOMAIN}.mo"))
            .is_file()
    })
}

pub fn tr(msgid: &str) -> String {
    gettextrs::gettext(msgid)
}

pub fn tr_f(msgid: &str, args: &[(&str, String)]) -> String {
    let mut out = tr(msgid);
    for (k, v) in args {
        out = out.replace(&format!("{{{k}}}"), v);
    }
    out
}
