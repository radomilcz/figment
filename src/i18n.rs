use gettextrs::LocaleCategory;
use std::path::{Path, PathBuf};

const DOMAIN: &str = "figment";

pub fn init() {
    // SAFETY: called once at the start of main() before any threads are spawned.
    unsafe {
        gettextrs::setlocale(LocaleCategory::LcAll, "");
    }
    let Some(dir) = locale_dir() else {
        return;
    };
    let _ = gettextrs::bindtextdomain(DOMAIN, &dir);
    let _ = gettextrs::bind_textdomain_codeset(DOMAIN, "UTF-8");
    let _ = gettextrs::textdomain(DOMAIN);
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
