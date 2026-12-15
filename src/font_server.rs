use crate::fonts::{AGENT_PACKAGE, AGENT_VERSION, FontCatalog, SharedFontCatalog};
use gtk4::glib;
use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::sync::RwLockReadGuard;
use std::thread;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
use url::Url;

pub const PRIMARY_PORT: u16 = 44950;
pub const LEGACY_PORT: u16 = 18412;

const JSON: &str = "application/json; charset=utf-8";
const OCTET_STREAM: &str = "application/octet-stream";

/// Body of a font-agent response, independent of transport (IPC bridge or HTTP).
enum AgentBody {
    Json(String),
    Font(Vec<u8>),
}

struct AgentResponse {
    status: u16,
    body: AgentBody,
}

impl AgentResponse {
    fn json(status: u16, body: impl Into<String>) -> Self {
        Self {
            status,
            body: AgentBody::Json(body.into()),
        }
    }

    fn error(status: u16, message: &str) -> Self {
        Self::json(status, serde_json::json!({ "error": message }).to_string())
    }
}

fn read_catalog(catalog: &SharedFontCatalog) -> RwLockReadGuard<'_, FontCatalog> {
    // A panic while rescanning must not take the font agent down with it.
    catalog
        .read()
        .unwrap_or_else(|poisoned| poisoned.into_inner())
}

/// Implements the Figma font-agent protocol (`/figma/version`, `/figma/font-files`,
/// `/figma/font-file?file=…`) shared by the WebKitGTK IPC bridge and the HTTP listeners.
fn agent_response(url: &Url, catalog: &SharedFontCatalog, via: &str) -> AgentResponse {
    match url.path() {
        "/figma/version" => {
            eprintln!("Figment font {via}: /figma/version -> v{AGENT_VERSION} ({AGENT_PACKAGE})");
            AgentResponse::json(
                200,
                format!(r#"{{"version":{AGENT_VERSION},"package":"{AGENT_PACKAGE}"}}"#),
            )
        }
        "/figma/font-files" => {
            let (body, count) = {
                let guard = read_catalog(catalog);
                let resp = guard.to_response();
                let body = serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into());
                (body, resp.font_files.len())
            };
            eprintln!("Figment font {via}: /figma/font-files -> served {count} files");
            AgentResponse::json(200, body)
        }
        "/figma/font-file" => {
            let Some(file) = url
                .query_pairs()
                .find(|(k, _)| k == "file")
                .map(|(_, v)| v.into_owned())
            else {
                return AgentResponse::error(400, "missing file parameter");
            };

            let candidate = PathBuf::from(file);
            let canonical = fs::canonicalize(&candidate).unwrap_or(candidate);
            if !read_catalog(catalog).allowed_paths.contains(&canonical) {
                return AgentResponse::error(403, "font file not in allowlist");
            }

            match fs::read(&canonical) {
                Ok(bytes) => {
                    eprintln!(
                        "Figment font {via}: /figma/font-file -> {} ({} bytes)",
                        canonical.display(),
                        bytes.len()
                    );
                    AgentResponse {
                        status: 200,
                        body: AgentBody::Font(bytes),
                    }
                }
                Err(_) => AgentResponse::error(404, "could not read font file"),
            }
        }
        "/health" => {
            let guard = read_catalog(catalog);
            AgentResponse::json(
                200,
                serde_json::json!({
                    "status": "ok",
                    "files": guard.files.len(),
                    "faces": guard.total_faces,
                    "families": guard.family_count(),
                })
                .to_string(),
            )
        }
        _ => AgentResponse::error(404, "not found"),
    }
}

/// Reply handed back to the injected page script through the WebKitGTK message handler.
#[derive(Debug, Serialize)]
pub struct BridgeReply {
    pub status: u16,
    #[serde(rename = "contentType")]
    pub content_type: &'static str,
    pub body: String,
    #[serde(rename = "isBase64")]
    pub is_base64: bool,
}

/// Handles a Figma font-agent request in-process for the WebKitGTK IPC bridge
/// (bypasses WebKitGTK's Mixed Content and CSP blocks on http://127.0.0.1 without weakening web security).
pub fn handle_bridge_request(raw_url: &str, catalog: &SharedFontCatalog) -> BridgeReply {
    let resp = match Url::parse(raw_url) {
        Ok(url) => agent_response(&url, catalog, "bridge"),
        Err(_) => AgentResponse::error(400, "bad url"),
    };
    match resp.body {
        AgentBody::Json(body) => BridgeReply {
            status: resp.status,
            content_type: JSON,
            body,
            is_base64: false,
        },
        AgentBody::Font(bytes) => BridgeReply {
            status: resp.status,
            content_type: OCTET_STREAM,
            body: glib::base64_encode(&bytes).to_string(),
            is_base64: true,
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

fn handle_request(req: Request, catalog: &SharedFontCatalog) {
    let origin = allowed_origin(&req);
    let mut headers = cors_headers(&origin);

    if *req.method() == Method::Options {
        let mut resp = Response::empty(StatusCode(204));
        for h in headers {
            resp.add_header(h);
        }
        let _ = req.respond(resp);
        return;
    }

    let agent = if *req.method() != Method::Get {
        AgentResponse::error(405, "method not allowed")
    } else {
        match Url::parse(&format!("http://127.0.0.1{}", req.url())) {
            Ok(url) => agent_response(&url, catalog, "http"),
            Err(_) => AgentResponse::error(400, "bad url"),
        }
    };

    let data = match agent.body {
        AgentBody::Json(json) => {
            headers.extend(Header::from_bytes("Content-Type", JSON).ok());
            json.into_bytes()
        }
        AgentBody::Font(bytes) => {
            headers.extend(Header::from_bytes("Content-Type", OCTET_STREAM).ok());
            headers.extend(Header::from_bytes("Cache-Control", "public, max-age=3600").ok());
            bytes
        }
    };

    let mut resp = Response::from_data(data).with_status_code(StatusCode(agent.status));
    for h in headers {
        resp.add_header(h);
    }
    let _ = req.respond(resp);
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
        let files = v["fontFiles"]
            .as_object()
            .expect("fontFiles must be an object");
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
        assert!(
            fs::canonicalize(&sneaky).is_ok(),
            "traversal path must resolve"
        );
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

    fn http_get(catalog: SharedFontCatalog, path_and_query: &str) -> (String, Vec<u8>) {
        use std::io::{Read, Write};
        // HTTP/1.0 keeps tiny_http from switching large bodies to chunked encoding.
        let server = Server::http("127.0.0.1:0").unwrap();
        let port = server.server_addr().to_ip().unwrap().port();
        let handle = thread::spawn(move || {
            let req = server.recv().unwrap();
            handle_request(req, &catalog);
        });
        let mut stream = std::net::TcpStream::connect(("127.0.0.1", port)).unwrap();
        write!(
            stream,
            "GET {path_and_query} HTTP/1.0\r\nHost: 127.0.0.1\r\nOrigin: https://www.figma.com\r\n\r\n"
        )
        .unwrap();
        let mut raw = Vec::new();
        stream.read_to_end(&mut raw).unwrap();
        handle.join().unwrap();
        let split = raw.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
        let head = String::from_utf8_lossy(&raw[..split]).to_ascii_lowercase();
        (head, raw[split + 4..].to_vec())
    }

    #[test]
    fn http_listener_serves_fonts_with_cors() {
        let catalog = catalog();
        let path = first_font_path(&catalog);
        let query = font_file_url(&path);
        let query = &query[BASE.len()..];

        let (head, body) = http_get(catalog.clone(), query);
        assert!(head.starts_with("http/1.0 200"), "{head}");
        assert!(head.contains("access-control-allow-origin: https://www.figma.com"));
        assert!(head.contains("content-type: application/octet-stream"));
        assert_eq!(body, fs::read(&path).unwrap());

        let (head, _) = http_get(catalog, &font_file_url("/etc/passwd")[BASE.len()..]);
        assert!(head.starts_with("http/1.0 403"), "{head}");
    }
}
