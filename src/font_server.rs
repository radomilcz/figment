use crate::fonts::SharedFontCatalog;
use std::fs;
use std::path::PathBuf;
use std::thread;
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};
use url::Url;

pub const PRIMARY_PORT: u16 = 44950;
pub const LEGACY_PORT: u16 = 18412;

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
                r#"{"version":20,"package":"figment"}"#.to_string(),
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
