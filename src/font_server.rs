use crate::fonts::{AGENT_PACKAGE, AGENT_VERSION, SharedFontCatalog};
use gtk4::glib;
use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::thread;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
use url::Url;

pub const PRIMARY_PORT: u16 = 44950;
pub const LEGACY_PORT: u16 = 18412;

#[derive(Debug, Serialize)]
pub struct BridgeReply {
    pub status: u16,
    #[serde(rename = "contentType")]
    pub content_type: &'static str,
    pub body: String,
    #[serde(rename = "isBase64")]
    pub is_base64: bool,
}

/// Handles a Figma font-helper request directly in-process for the WebKitGTK IPC bridge
/// (bypasses WebKitGTK's Mixed Content and CSP blocks on http://127.0.0.1 without weakening web security).
pub fn handle_bridge_request(raw_url: &str, catalog: &SharedFontCatalog) -> BridgeReply {
    let Ok(parsed) = Url::parse(raw_url) else {
        return BridgeReply {
            status: 400,
            content_type: "application/json; charset=utf-8",
            body: r#"{"error":"bad url"}"#.to_string(),
            is_base64: false,
        };
    };

    match parsed.path() {
        "/figma/version" => {
            eprintln!("Figment font bridge: /figma/version -> v{AGENT_VERSION} ({AGENT_PACKAGE})");
            BridgeReply {
                status: 200,
                content_type: "application/json; charset=utf-8",
                body: format!(r#"{{"version":{AGENT_VERSION},"package":"{AGENT_PACKAGE}"}}"#),
                is_base64: false,
            }
        }
        "/figma/font-files" => {
            let (body, count) = {
                let guard = catalog.read().unwrap();
                let resp = guard.to_response();
                let count = resp.font_files.len();
                (
                    serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into()),
                    count,
                )
            };
            eprintln!("Figment font bridge: /figma/font-files -> served {count} files");
            BridgeReply {
                status: 200,
                content_type: "application/json; charset=utf-8",
                body,
                is_base64: false,
            }
        }
        "/figma/font-file" => {
            let file_param = parsed
                .query_pairs()
                .find(|(k, _)| k == "file")
                .map(|(_, v)| v.into_owned());

            let Some(file_str) = file_param else {
                return BridgeReply {
                    status: 400,
                    content_type: "application/json; charset=utf-8",
                    body: r#"{"error":"missing file parameter"}"#.to_string(),
                    is_base64: false,
                };
            };

            let candidate = PathBuf::from(&file_str);
            let canonical = fs::canonicalize(&candidate).unwrap_or(candidate);

            let is_allowed = {
                let guard = catalog.read().unwrap();
                guard.allowed_paths.contains(&canonical)
            };

            if !is_allowed {
                return BridgeReply {
                    status: 403,
                    content_type: "application/json; charset=utf-8",
                    body: r#"{"error":"font file not in allowlist"}"#.to_string(),
                    is_base64: false,
                };
            }

            match fs::read(&canonical) {
                Ok(bytes) => {
                    eprintln!(
                        "Figment font bridge: /figma/font-file -> {} ({} bytes)",
                        canonical.display(),
                        bytes.len()
                    );
                    BridgeReply {
                        status: 200,
                        content_type: "application/octet-stream",
                        body: glib::base64_encode(&bytes).to_string(),
                        is_base64: true,
                    }
                }
                Err(_) => BridgeReply {
                    status: 404,
                    content_type: "application/json; charset=utf-8",
                    body: r#"{"error":"could not read font file"}"#.to_string(),
                    is_base64: false,
                },
            }
        }
        _ => BridgeReply {
            status: 404,
            content_type: "application/json; charset=utf-8",
            body: r#"{"error":"not found"}"#.to_string(),
            is_base64: false,
        },
    }
}

#[derive(Debug, Clone)]
pub struct FontServerStatus {
    pub primary_bound: bool,
    #[allow(dead_code)]
    pub legacy_bound: bool,
}

pub fn start_font_servers(catalog: SharedFontCatalog) -> FontServerStatus {
    let primary_bound = spawn_listener(PRIMARY_PORT, catalog.clone());
    let legacy_bound = spawn_listener(LEGACY_PORT, catalog);
    FontServerStatus {
        primary_bound,
        legacy_bound,
    }
}

fn spawn_listener(port: u16, catalog: SharedFontCatalog) -> bool {
    let addr = format!("127.0.0.1:{port}");
    let Ok(server) = Server::http(&addr) else {
        eprintln!("Figment: nepodařilo se obsadit {addr} (možná již běží jiný font agent)");
        return false;
    };
    eprintln!("Figment: lokální server písem naslouchá na http://{addr}");
    thread::spawn(move || {
        for request in server.incoming_requests() {
            handle_request(request, &catalog);
        }
    });
    true
}

fn allowed_origin(req: &Request) -> String {
    for h in req.headers() {
        if h.field.equiv("Origin") {
            let val = h.value.as_str();
            if val == "https://www.figma.com"
                || val == "https://figma.com"
                || val.ends_with(".figma.com")
                || val.starts_with("http://127.0.0.1")
                || val.starts_with("http://localhost")
            {
                return val.to_string();
            }
        }
    }
    "https://www.figma.com".to_string()
}

fn cors_headers(origin: &str) -> Vec<Header> {
    let pairs = [
        ("Access-Control-Allow-Origin", origin),
        ("Access-Control-Allow-Methods", "GET, OPTIONS"),
        ("Access-Control-Allow-Headers", "*"),
        ("Access-Control-Allow-Private-Network", "true"),
        ("Access-Control-Max-Age", "86400"),
        ("Vary", "Origin"),
    ];
    pairs
        .into_iter()
        .filter_map(|(k, v)| Header::from_bytes(k.as_bytes(), v.as_bytes()).ok())
        .collect()
}

fn respond_json(req: Request, status: u16, body: String, origin: &str) {
    let mut resp = Response::from_string(body).with_status_code(StatusCode(status));
    if let Ok(ct) = Header::from_bytes("Content-Type", "application/json; charset=utf-8") {
        resp.add_header(ct);
    }
    for h in cors_headers(origin) {
        resp.add_header(h);
    }
    let _ = req.respond(resp);
}

fn handle_request(req: Request, catalog: &SharedFontCatalog) {
    let origin = allowed_origin(&req);

    if *req.method() == Method::Options {
        let mut resp = Response::empty(StatusCode(204));
        for h in cors_headers(&origin) {
            resp.add_header(h);
        }
        let _ = req.respond(resp);
        return;
    }

    if *req.method() != Method::Get {
        respond_json(req, 405, r#"{"error":"method not allowed"}"#.into(), &origin);
        return;
    }

    let raw_url = format!("http://127.0.0.1{}", req.url());
    let Ok(parsed) = Url::parse(&raw_url) else {
        respond_json(req, 400, r#"{"error":"bad url"}"#.into(), &origin);
        return;
    };

    match parsed.path() {
        "/figma/version" => {
            respond_json(
                req,
                200,
                format!(r#"{{"version":{AGENT_VERSION},"package":"{AGENT_PACKAGE}"}}"#),
                &origin,
            );
        }
        "/figma/font-files" => {
            let body = {
                let guard = catalog.read().unwrap();
                serde_json::to_string(&guard.to_response()).unwrap_or_else(|_| "{}".into())
            };
            respond_json(req, 200, body, &origin);
        }
        "/figma/font-file" => {
            let file_param = parsed
                .query_pairs()
                .find(|(k, _)| k == "file")
                .map(|(_, v)| v.into_owned());

            let Some(file_str) = file_param else {
                respond_json(req, 400, r#"{"error":"missing file parameter"}"#.into(), &origin);
                return;
            };

            let candidate = PathBuf::from(&file_str);
            let canonical = fs::canonicalize(&candidate).unwrap_or(candidate);

            let is_allowed = {
                let guard = catalog.read().unwrap();
                guard.allowed_paths.contains(&canonical)
            };

            if !is_allowed {
                respond_json(req, 403, r#"{"error":"font file not in allowlist"}"#.into(), &origin);
                return;
            }

            match fs::read(&canonical) {
                Ok(bytes) => {
                    let mut resp = Response::from_data(bytes).with_status_code(StatusCode(200));
                    if let Ok(ct) = Header::from_bytes("Content-Type", "application/octet-stream") {
                        resp.add_header(ct);
                    }
                    if let Ok(cc) = Header::from_bytes("Cache-Control", "public, max-age=3600") {
                        resp.add_header(cc);
                    }
                    for h in cors_headers(&origin) {
                        resp.add_header(h);
                    }
                    let _ = req.respond(resp);
                }
                Err(_) => {
                    respond_json(req, 404, r#"{"error":"could not read font file"}"#.into(), &origin);
                }
            }
        }
        "/health" => {
            let (files, faces, families) = {
                let guard = catalog.read().unwrap();
                (guard.files.len(), guard.total_faces, guard.family_count())
            };
            respond_json(
                req,
                200,
                format!(
                    r#"{{"status":"ok","files":{files},"faces":{faces},"families":{families}}}"#
                ),
                &origin,
            );
        }
        _ => {
            respond_json(req, 404, r#"{"error":"not found"}"#.into(), &origin);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fonts::FontCatalog;
    use std::sync::{Arc, RwLock};

    const BASE: &str = "http://127.0.0.1:44950";

    fn catalog() -> SharedFontCatalog {
        let cat = FontCatalog::scan(&[]);
        assert!(!cat.files.is_empty(), "tests need at least one system font");
        Arc::new(RwLock::new(cat))
    }

    fn first_font_path(catalog: &SharedFontCatalog) -> String {
        catalog.read().unwrap().files.keys().next().unwrap().clone()
    }

    fn json(reply: &BridgeReply) -> serde_json::Value {
        assert!(!reply.is_base64);
        serde_json::from_str(&reply.body).expect("reply body must be JSON")
    }

    fn font_file_url(path: &str) -> String {
        let mut url = Url::parse(&format!("{BASE}/figma/font-file")).unwrap();
        url.query_pairs_mut()
            .append_pair("file", path)
            .append_pair("freetype_minimum_api_version", "20");
        url.to_string()
    }

    #[test]
    fn version_reports_agent_protocol() {
        let reply = handle_bridge_request(&format!("{BASE}/figma/version"), &catalog());
        assert_eq!(reply.status, 200);
        let v = json(&reply);
        assert_eq!(v["version"], AGENT_VERSION);
        assert_eq!(v["package"], AGENT_PACKAGE);
    }

    #[test]
    fn font_files_matches_figma_payload_shape() {
        let reply = handle_bridge_request(
            &format!("{BASE}/figma/font-files?freetype_minimum_api_version=20&isolate=true&"),
            &catalog(),
        );
        assert_eq!(reply.status, 200);
        let v = json(&reply);
        assert_eq!(v["version"], AGENT_VERSION);
        let files = v["fontFiles"].as_object().expect("fontFiles must be an object");
        assert!(!files.is_empty());
        for faces in files.values() {
            for face in faces.as_array().unwrap() {
                for key in [
                    "family",
                    "style",
                    "postscript",
                    "weight",
                    "stretch",
                    "italic",
                    "modified_at",
                    "user_installed",
                ] {
                    assert!(face.get(key).is_some(), "face is missing `{key}`: {face}");
                }
            }
        }
    }

    #[test]
    fn font_file_serves_allowlisted_font_as_base64() {
        let catalog = catalog();
        let path = first_font_path(&catalog);
        let reply = handle_bridge_request(&font_file_url(&path), &catalog);
        assert_eq!(reply.status, 200);
        assert!(reply.is_base64);
        let decoded = glib::base64_decode(&reply.body);
        assert_eq!(decoded, fs::read(&path).unwrap());
    }

    #[test]
    fn font_file_rejects_paths_outside_allowlist() {
        let catalog = catalog();
        let reply = handle_bridge_request(&font_file_url("/etc/passwd"), &catalog);
        assert_eq!(reply.status, 403);

        // Path traversal that starts inside an allowed font path still resolves outside it.
        let font_path = first_font_path(&catalog);
        let font_dir = std::path::Path::new(&font_path).parent().unwrap();
        let sneaky = format!("{}/../../../../../../../etc/passwd", font_dir.display());
        assert!(fs::canonicalize(&sneaky).is_ok(), "traversal path must resolve");
        let reply = handle_bridge_request(&font_file_url(&sneaky), &catalog);
        assert_eq!(reply.status, 403);
    }

    #[test]
    fn malformed_requests_get_client_errors() {
        let catalog = catalog();
        assert_eq!(handle_bridge_request("not a url", &catalog).status, 400);
        assert_eq!(
            handle_bridge_request(&format!("{BASE}/figma/font-file"), &catalog).status,
            400
        );
        assert_eq!(
            handle_bridge_request(&format!("{BASE}/figma/nope"), &catalog).status,
            404
        );
    }
}
