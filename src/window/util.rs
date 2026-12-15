//! Pure helpers for URLs, titles and download file names.

use std::path::{Path, PathBuf};
use url::Url;

pub(super) fn clean_figma_title(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return "Figma".to_string();
    }
    for suffix in [" – Figma", " - Figma", " | Figma"] {
        if let Some(stripped) = trimmed.strip_suffix(suffix) {
            let s = stripped.trim();
            if !s.is_empty() {
                return s.to_string();
            }
        }
    }
    trimmed.to_string()
}

pub(super) fn is_figma_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    host == "figma.com" || host.ends_with(".figma.com")
}

pub(super) fn is_auth_url(raw: &str) -> bool {
    let Ok(parsed) = Url::parse(raw) else {
        return false;
    };
    let Some(host) = parsed.host_str() else {
        return false;
    };
    let auth_hosts = [
        "accounts.google.com",
        "appleid.apple.com",
        "login.microsoftonline.com",
        "login.live.com",
        "okta.com",
        "auth0.com",
        "onelogin.com",
        "sso.figma.com",
    ];
    if auth_hosts
        .iter()
        .any(|h| host == *h || host.ends_with(&format!(".{h}")))
    {
        return true;
    }
    is_figma_url(raw)
        && (parsed.path().contains("oauth")
            || parsed.path().contains("login")
            || parsed.path().contains("google_sso")
            || parsed.path().contains("saml"))
}

pub(super) fn sanitize_filename(name: &str) -> String {
    let base = Path::new(name)
        .file_name()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| "export".to_string());
    if base.is_empty() {
        "export".to_string()
    } else {
        base
    }
}

pub(super) fn unique_destination(dir: &Path, filename: &str) -> PathBuf {
    let candidate = dir.join(filename);
    if !candidate.exists() {
        return candidate;
    }
    let path = Path::new(filename);
    let stem = path
        .file_stem()
        .map(|s| s.to_string_lossy().into_owned())
        .unwrap_or_else(|| filename.to_string());
    let ext = path
        .extension()
        .map(|e| format!(".{}", e.to_string_lossy()))
        .unwrap_or_default();

    for i in 1..10_000 {
        let next = dir.join(format!("{stem} ({i}){ext}"));
        if !next.exists() {
            return next;
        }
    }
    dir.join(format!("{stem}-export{ext}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_figma_suffix_from_titles() {
        assert_eq!(clean_figma_title("Untitled – Figma"), "Untitled");
        assert_eq!(clean_figma_title("  Landing page | Figma "), "Landing page");
        assert_eq!(clean_figma_title(" – Figma"), "– Figma");
        assert_eq!(clean_figma_title("   "), "Figma");
    }

    #[test]
    fn recognises_only_real_figma_hosts() {
        assert!(is_figma_url("https://www.figma.com/design/abc"));
        assert!(is_figma_url("https://figma.com/"));
        assert!(!is_figma_url("https://figma.com.evil.example/"));
        assert!(!is_figma_url("https://notfigma.com/"));
        assert!(!is_figma_url("not a url"));
    }

    #[test]
    fn detects_sign_in_pages() {
        assert!(is_auth_url("https://accounts.google.com/o/oauth2/auth"));
        assert!(is_auth_url("https://mycorp.okta.com/login"));
        assert!(is_auth_url("https://www.figma.com/login"));
        assert!(!is_auth_url("https://www.figma.com/design/abc"));
        assert!(!is_auth_url("https://evilaccounts.google.com.example/"));
    }

    #[test]
    fn download_names_cannot_escape_the_target_dir() {
        assert_eq!(sanitize_filename("../../.bashrc"), ".bashrc");
        assert_eq!(sanitize_filename("/etc/passwd"), "passwd");
        assert_eq!(sanitize_filename("Frame 1.png"), "Frame 1.png");
        assert_eq!(sanitize_filename(""), "export");
        assert_eq!(sanitize_filename(".."), "export");
    }

    #[test]
    fn unique_destination_never_overwrites() {
        let dir = std::env::temp_dir().join(format!("figment-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        assert_eq!(unique_destination(&dir, "a.png"), dir.join("a.png"));
        std::fs::write(dir.join("a.png"), b"x").unwrap();
        assert_eq!(unique_destination(&dir, "a.png"), dir.join("a (1).png"));
        std::fs::write(dir.join("a (1).png"), b"x").unwrap();
        assert_eq!(unique_destination(&dir, "a.png"), dir.join("a (2).png"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
