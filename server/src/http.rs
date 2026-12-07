use std::io::Read;
use std::path::PathBuf;
use std::sync::Arc;
use std::thread;

use serde::Deserialize;
use serde_json::{json, Value};
use tiny_http::{Header, Method, Request, Response, Server, StatusCode};

use crate::chat;
#[cfg(feature = "voice")]
use crate::{stt, tts};

const HTML: &[u8] = include_bytes!("../web/full.html");
const BACKGROUND: &[u8] = include_bytes!("../web/background.webp");
const AVATAR: &[u8] = include_bytes!("../web/avatar.webp");

struct State {
    dir: PathBuf,
    token: String,
    html: Vec<u8>,
}

pub fn start(
    dir: PathBuf,
    token: String,
) -> Result<u16, Box<dyn std::error::Error + Send + Sync>> {
    // espeak-rs expects the directory containing phontab and the other
    // unpacked espeak-ng-data files, not the app's files directory itself.
    let espeak_data = dir.join("espeak-ng-data");
    std::env::set_var("PIPER_ESPEAKNG_DATA_DIRECTORY", &espeak_data);

    // A stable port keeps the WebView origin stable, which is what lets
    // localStorage (chat history, API key) survive an app restart.
    const BASE_PORT: u16 = 47653;
    let mut bound = None;
    for offset in 0..8u16 {
        let candidate = BASE_PORT + offset;
        if let Ok(server) = Server::http(format!("127.0.0.1:{candidate}")) {
            bound = Some((server, candidate));
            break;
        }
    }
    let (server, port) = bound.ok_or("could not bind a local port")?;

    let html = String::from_utf8_lossy(HTML)
        .replace("__WIFU_TOKEN__", &token)
        .into_bytes();

    let state = Arc::new(State { dir, token, html });

    // Load both local voice engines off the UI request path. This removes
    // the multi-second model initialization delay from the first voice turn.
    #[cfg(feature = "voice")]
    {
        let voice_dir = state.dir.clone();
        if let Err(err) = thread::Builder::new()
            .name("wifu-voice-warmup".into())
            .spawn(move || {
                if let Err(error) = stt::warmup(&voice_dir) {
                    log::warn!("speech recognition warmup failed: {error}");
                }
                if let Err(error) = tts::warmup(&voice_dir) {
                    log::warn!("speech synthesis warmup failed: {error}");
                }
            })
        {
            log::warn!("could not start voice warmup: {err}");
        }
    }

    thread::Builder::new()
        .name("wifu-http".into())
        .spawn(move || {
            for request in server.incoming_requests() {
                let state = Arc::clone(&state);
                let _ = thread::Builder::new().spawn(move || {
                    if let Err(err) = handle(request, &state) {
                        log::warn!("request failed: {err}");
                    }
                });
            }
        })?;

    log::info!("wifu server listening on 127.0.0.1:{port}");
    Ok(port)
}

fn handle(
    mut request: Request,
    state: &State,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let method = request.method().clone();
    let url = request.url().to_string();
    let path = url.split('?').next().unwrap_or("/");
    let query = url.split_once('?').map(|(_, q)| q).unwrap_or("");

    match (method, path) {
        (Method::Get, "/") | (Method::Get, "/index.html") => {
            if !query_has_token(query, &state.token) {
                return forbidden(request);
            }
            respond_bytes(
                request,
                state.html.clone(),
                "text/html; charset=utf-8",
                "no-store",
            );
        }
        (Method::Get, "/background.webp") => respond_bytes(
            request,
            BACKGROUND.to_vec(),
            "image/webp",
            "public, max-age=86400",
        ),
        (Method::Get, "/avatar.webp") => respond_bytes(
            request,
            AVATAR.to_vec(),
            "image/webp",
            "public, max-age=86400",
        ),
        (Method::Get, "/favicon.ico") => {
            respond_bytes(request, Vec::new(), "image/x-icon", "public, max-age=86400")
        }
        (Method::Get, "/api/health") => {
            if !header_has_token(&request, &state.token) {
                return forbidden(request);
            }
            respond_json(
                request,
                200,
                json!({"ok": true, "voice": cfg!(feature = "voice")}),
            );
        }
        (Method::Post, "/api/chat") => {
            if !header_has_token(&request, &state.token) {
                return forbidden(request);
            }
            let body = read_body(&mut request, 2 * 1024 * 1024)?;
            match chat::handle(&body) {
                Ok(text) => respond_json(request, 200, json!({"text": text})),
                Err((status, message)) => respond_json(request, status, json!({"error": message})),
            }
        }
        (Method::Post, "/api/tts") => {
            if !header_has_token(&request, &state.token) {
                return forbidden(request);
            }
            let body = read_body(&mut request, 64 * 1024)?;
            #[derive(Deserialize)]
            struct Body {
                text: String,
            }
            let parsed: Body = match serde_json::from_slice(&body) {
                Ok(value) => value,
                Err(_) => {
                    respond_json(request, 400, json!({"error": "invalid json"}));
                    return Ok(());
                }
            };
            #[cfg(feature = "voice")]
            {
                match tts::synthesize(&state.dir, &parsed.text) {
                    Ok(wav) => respond_bytes(request, wav, "audio/wav", "no-store"),
                    Err(message) => respond_json(request, 500, json!({"error": message})),
                }
            }
            #[cfg(not(feature = "voice"))]
            {
                let _ = parsed;
                respond_json(request, 501, json!({"error": "voice support is not built in"}));
            }
        }
        (Method::Post, "/api/stt") => {
            if !header_has_token(&request, &state.token) {
                return forbidden(request);
            }
            let body = read_body(&mut request, 16 * 1024 * 1024)?;
            #[cfg(feature = "voice")]
            {
                match stt::transcribe(&state.dir, &body) {
                    Ok(text) => respond_json(request, 200, json!({"text": text})),
                    Err(message) => respond_json(request, 400, json!({"error": message})),
                }
            }
            #[cfg(not(feature = "voice"))]
            {
                let _ = body;
                respond_json(request, 501, json!({"error": "voice support is not built in"}));
            }
        }
        _ => respond_json(request, 404, json!({"error": "not found"})),
    }

    Ok(())
}

fn read_body(
    request: &mut Request,
    max: usize,
) -> Result<Vec<u8>, Box<dyn std::error::Error + Send + Sync>> {
    let mut body = Vec::new();
    request
        .as_reader()
        .take(max as u64 + 1)
        .read_to_end(&mut body)?;
    if body.len() > max {
        return Err("request body too large".into());
    }
    Ok(body)
}

fn header_has_token(request: &Request, token: &str) -> bool {
    request.headers().iter().any(|header| {
        header.field.equiv("X-Wifu-Token") && header.value.as_str() == token
    })
}

fn query_has_token(query: &str, token: &str) -> bool {
    query.split('&').any(|pair| {
        let mut parts = pair.splitn(2, '=');
        parts.next() == Some("k") && parts.next() == Some(token)
    })
}

fn forbidden(request: Request) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    respond_json(request, 403, json!({"error": "forbidden"}));
    Ok(())
}

fn respond_json(request: Request, status: u16, value: Value) {
    let body = serde_json::to_vec(&value)
        .unwrap_or_else(|_| b"{\"error\":\"could not encode json\"}".to_vec());
    let content_type =
        Header::from_bytes(&b"Content-Type"[..], &b"application/json; charset=utf-8"[..])
            .expect("valid header");
    let response = Response::from_data(body)
        .with_status_code(StatusCode(status))
        .with_header(content_type);
    let _ = request.respond(response);
}

fn respond_bytes(request: Request, body: Vec<u8>, content_type: &str, cache: &str) {
    let content_type =
        Header::from_bytes(&b"Content-Type"[..], content_type.as_bytes()).expect("valid header");
    let cache = Header::from_bytes(&b"Cache-Control"[..], cache.as_bytes()).expect("valid header");
    let response = Response::from_data(body)
        .with_header(content_type)
        .with_header(cache);
    let _ = request.respond(response);
}
