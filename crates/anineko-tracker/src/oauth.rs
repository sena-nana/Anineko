//! Loopback HTTP callback listener for Bangumi OAuth2 Authorization Code login.
//!
//! Spins up a local `127.0.0.1` TCP listener on an ephemeral (or configured) port, generates a
//! random CSRF `state` token, builds the Bangumi `/oauth/authorize` URL, and waits for the
//! browser redirect to `/oauth/callback?code=...&state=...`.

use std::collections::hash_map::RandomState;
use std::hash::{BuildHasher, Hasher};
use std::io::{ErrorKind, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use url::Url;

use crate::TrackerError;
use crate::bangumi::{DEFAULT_OAUTH_BASE, OAuthConfig};

const CALLBACK_PATH: &str = "/oauth/callback";
/// Port of the login callback. Bangumi only redirects to the exact address registered for the
/// app, so it has to stay the same.
pub const OAUTH_CALLBACK_PORT: u16 = 38_479;
const MAX_REQUEST_BYTES: usize = 16 * 1024;
const POLL_INTERVAL: Duration = Duration::from_millis(50);

/// Local loopback OAuth2 callback session bound to `127.0.0.1`.
#[derive(Debug)]
pub struct OAuthLoopbackSession {
    listener: TcpListener,
    port: u16,
    state: String,
    oauth_base: String,
}

impl OAuthLoopbackSession {
    /// Binds [`OAUTH_CALLBACK_PORT`], the port of the registered callback address.
    pub fn bind_registered() -> Result<Self, TrackerError> {
        Self::bind_port(OAUTH_CALLBACK_PORT)
    }

    /// Binds an ephemeral local loopback port (`127.0.0.1:0`) with a fresh CSRF `state` token.
    pub fn bind_ephemeral() -> Result<Self, TrackerError> {
        Self::bind_port(0)
    }

    /// Binds a specific local loopback port (`127.0.0.1:{port}`; pass `0` for an ephemeral port).
    pub fn bind_port(port: u16) -> Result<Self, TrackerError> {
        let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|err| {
            TrackerError::Network(format!(
                "failed to bind local OAuth callback listener on 127.0.0.1:{port}: {err}"
            ))
        })?;
        let bound_port = listener
            .local_addr()
            .map_err(|err| TrackerError::Network(format!("failed to read listener addr: {err}")))?
            .port();
        Ok(Self {
            listener,
            port: bound_port,
            state: generate_csrf_state(),
            oauth_base: DEFAULT_OAUTH_BASE.to_owned(),
        })
    }

    /// Overrides the Bangumi OAuth web origin (defaults to [`DEFAULT_OAUTH_BASE`]).
    #[must_use]
    pub fn with_oauth_base(mut self, oauth_base: impl Into<String>) -> Self {
        self.oauth_base = oauth_base.into();
        self
    }

    /// Returns the bound local TCP port.
    #[must_use]
    pub const fn port(&self) -> u16 {
        self.port
    }

    /// Returns the CSRF `state` token expected in the browser callback query string.
    #[must_use]
    pub fn state(&self) -> &str {
        &self.state
    }

    /// Returns the callback URI (`http://127.0.0.1:{port}/oauth/callback`).
    #[must_use]
    pub fn redirect_uri(&self) -> String {
        format!("http://127.0.0.1:{}{CALLBACK_PATH}", self.port)
    }

    /// Builds an [`OAuthConfig`] wired to this loopback session's `redirect_uri` and `oauth_base`.
    #[must_use]
    pub fn oauth_config(&self, client_id: impl Into<String>) -> OAuthConfig {
        OAuthConfig {
            client_id: client_id.into(),
            redirect_uri: self.redirect_uri(),
            oauth_base: self.oauth_base.clone(),
        }
    }

    /// Builds the browser authorization URL containing `client_id`, `redirect_uri`, and CSRF `state`.
    pub fn authorize_url(&self, client_id: &str) -> Result<String, TrackerError> {
        let trimmed = client_id.trim();
        if trimmed.is_empty() {
            return Err(TrackerError::InvalidRequest(
                "OAuth client_id cannot be empty".into(),
            ));
        }
        self.oauth_config(trimmed).authorize_url(Some(&self.state))
    }

    /// Waits for the browser OAuth2 callback until `timeout` elapses or `cancel` becomes `true`.
    ///
    /// Validates the CSRF `state` query parameter, replies with a clean Chinese HTML status page,
    /// and returns the authorization `code`.
    pub fn wait_for_code(
        &self,
        timeout: Duration,
        cancel: &AtomicBool,
    ) -> Result<String, TrackerError> {
        self.listener.set_nonblocking(true).map_err(|err| {
            TrackerError::Network(format!("failed to configure OAuth listener: {err}"))
        })?;

        let deadline = Instant::now() + timeout;
        loop {
            if cancel.load(Ordering::Relaxed) {
                return Err(TrackerError::InvalidRequest("OAuth 授权已取消".into()));
            }
            if Instant::now() >= deadline {
                return Err(TrackerError::Network(
                    "等待 Bangumi OAuth 浏览器回调超时".into(),
                ));
            }

            match self.listener.accept() {
                Ok((mut stream, _)) => {
                    if let Some(outcome) = self.handle_connection(&mut stream) {
                        return outcome;
                    }
                }
                Err(err) if err.kind() == ErrorKind::WouldBlock => {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    std::thread::sleep(remaining.min(POLL_INTERVAL));
                }
                Err(err) => {
                    return Err(TrackerError::Network(format!(
                        "OAuth callback accept failed: {err}"
                    )));
                }
            }
        }
    }

    fn handle_connection(&self, stream: &mut TcpStream) -> Option<Result<String, TrackerError>> {
        let _ = stream.set_nonblocking(false);
        let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
        let _ = stream.set_write_timeout(Some(Duration::from_secs(5)));

        let request = read_http_head(stream)?;
        let first_line = request.lines().next().unwrap_or("");
        let mut parts = first_line.split_whitespace();
        let method = parts.next().unwrap_or("");
        let target = parts.next().unwrap_or("");

        if method != "GET" {
            write_html_response(
                stream,
                "405 Method Not Allowed",
                "请求方式不受支持",
                "请通过浏览器完成 Bangumi 授权流程后返回 Anineko。",
                false,
            );
            return None;
        }

        let Ok(parsed) = Url::parse(&format!("http://127.0.0.1{target}")) else {
            write_html_response(
                stream,
                "400 Bad Request",
                "无效的回调请求",
                "回调地址解析失败，请返回 Anineko 重试。",
                false,
            );
            return None;
        };

        // Ignore incidental browser requests such as /favicon.ico while keeping the listener alive.
        if parsed.path() != CALLBACK_PATH {
            let resp = "HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n";
            let _ = stream.write_all(resp.as_bytes());
            let _ = stream.flush();
            return None;
        }

        let mut code: Option<String> = None;
        let mut state: Option<String> = None;
        let mut error: Option<String> = None;
        let mut error_description: Option<String> = None;

        for (k, v) in parsed.query_pairs() {
            match k.as_ref() {
                "code" => code = Some(v.into_owned()),
                "state" => state = Some(v.into_owned()),
                "error" => error = Some(v.into_owned()),
                "error_description" => error_description = Some(v.into_owned()),
                _ => {}
            }
        }

        if let Some(err_code) = error.filter(|s| !s.trim().is_empty()) {
            let detail = error_description
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| err_code.clone());
            write_html_response(
                stream,
                "400 Bad Request",
                "Bangumi 授权未完成",
                "授权已被取消或被拒绝，可关闭此页面并返回 Anineko。",
                false,
            );
            return Some(Err(TrackerError::InvalidRequest(format!(
                "Bangumi OAuth error: {detail}"
            ))));
        }

        let received_state = state.as_deref().unwrap_or("");
        if !constant_time_eq(received_state.as_bytes(), self.state.as_bytes()) {
            write_html_response(
                stream,
                "400 Bad Request",
                "安全校验失败",
                "回调 state 校验不匹配，请关闭此页面并在 Anineko 中重新发起授权。",
                false,
            );
            return Some(Err(TrackerError::InvalidRequest(
                "OAuth callback state mismatch".into(),
            )));
        }

        let Some(auth_code) = code.map(|c| c.trim().to_owned()).filter(|c| !c.is_empty()) else {
            write_html_response(
                stream,
                "400 Bad Request",
                "缺少授权码",
                "未从 Bangumi 回调中收到有效的授权码，请返回 Anineko 重试。",
                false,
            );
            return Some(Err(TrackerError::InvalidRequest(
                "OAuth callback missing authorization code".into(),
            )));
        };

        write_html_response(
            stream,
            "200 OK",
            "授权成功，可返回 Anineko",
            "Bangumi 账号授权已完成，你可以安全关闭此浏览器标签页并返回 Anineko。",
            true,
        );
        Some(Ok(auth_code))
    }
}

fn read_http_head(stream: &mut TcpStream) -> Option<String> {
    let mut raw = Vec::with_capacity(1024);
    let mut buf = [0u8; 1024];
    loop {
        match stream.read(&mut buf) {
            Ok(0) => break,
            Ok(n) => {
                let remaining = MAX_REQUEST_BYTES.saturating_sub(raw.len());
                if remaining == 0 {
                    break;
                }
                raw.extend_from_slice(&buf[..n.min(remaining)]);
                if raw.windows(4).any(|w| w == b"\r\n\r\n") {
                    break;
                }
            }
            Err(_) => break,
        }
    }
    if raw.is_empty() {
        return None;
    }
    Some(String::from_utf8_lossy(&raw).into_owned())
}

fn write_html_response(
    stream: &mut TcpStream,
    status: &str,
    title: &str,
    message: &str,
    success: bool,
) {
    let accent = if success { "#2b7de9" } else { "#d94b4b" };
    let badge = if success { "✓" } else { "!" };
    let body = format!(
        "<!DOCTYPE html><html lang=\"zh-CN\"><head><meta charset=\"utf-8\">\
         <title>{title} - Anineko</title>\
         <style>body{{margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;\
         background:#0f1722;color:#eef4fc;font-family:-apple-system,BlinkMacSystemFont,'Segoe UI','Microsoft YaHei',sans-serif;}}\
         .card{{max-width:420px;padding:32px 28px;border-radius:16px;background:#162233;\
         border:1px solid rgba(255,255,255,0.08);text-align:center;box-shadow:0 16px 40px rgba(0,0,0,0.35);}}\
         .icon{{width:48px;height:48px;line-height:48px;margin:0 auto 16px;border-radius:999px;\
         background:{accent};color:#fff;font-size:24px;font-weight:700;}}\
         h1{{margin:0 0 10px;font-size:20px;font-weight:600;}}\
         p{{margin:0;color:#a9bdd8;font-size:14px;line-height:1.6;}}</style></head>\
         <body><div class=\"card\"><div class=\"icon\">{badge}</div><h1>{title}</h1><p>{message}</p></div></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nCache-Control: no-store\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

fn generate_csrf_state() -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = u64::from(std::process::id());
    let mut out = String::with_capacity(48);
    for round in 0..3u64 {
        let state = RandomState::new();
        let mut hasher = state.build_hasher();
        hasher.write_u64(round);
        hasher.write_u64(pid);
        hasher.write_u128(nanos);
        let h = hasher.finish();
        out.push_str(&format!("{h:016x}"));
    }
    out
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    if a.len() != b.len() {
        return false;
    }
    let mut diff = 0u8;
    for (&x, &y) in a.iter().zip(b.iter()) {
        diff |= x ^ y;
    }
    diff == 0
}
