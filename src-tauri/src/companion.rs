use serde::{Deserialize, Serialize};
#[cfg(not(target_os = "android"))]
use std::{
    io::Read,
    net::SocketAddr,
    sync::atomic::{AtomicBool, Ordering},
    thread::{self, JoinHandle},
    time::Duration,
};
use std::{
    sync::{Arc, Mutex},
    time::Instant,
};
#[cfg(not(target_os = "android"))]
use tiny_http::{Header, Response, Server, StatusCode};

#[cfg(not(target_os = "android"))]
pub(crate) const COMPANION_PORT: u16 = 39_541;
#[cfg(not(target_os = "android"))]
const PAIRING_CODE_LIFETIME: Duration = Duration::from_secs(300);
#[cfg(not(target_os = "android"))]
const SESSION_LIFETIME: Duration = Duration::from_secs(8 * 60 * 60);
#[cfg(not(target_os = "android"))]
const MAX_PAIRING_ATTEMPTS: u8 = 5;
#[cfg(not(target_os = "android"))]
const MAX_REQUEST_BODY_BYTES: u64 = 128;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct PairingOffer {
    pub(crate) code: String,
    pub(crate) device_id: String,
    pub(crate) expires_in_seconds: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct PairingSnapshot {
    pub(crate) paired: bool,
    pub(crate) waiting_for_companion: bool,
    pub(crate) device_id: Option<String>,
}

#[cfg(not(target_os = "android"))]
#[derive(Clone, Debug, Serialize)]
struct ControllerSnapshot {
    controller_name: String,
    protocol_version: &'static str,
    status: &'static str,
    session_expires_in_seconds: u64,
}

#[cfg(not(target_os = "android"))]
#[derive(Clone, Debug, Deserialize)]
struct PairRequest {
    code: String,
}

#[cfg(not(target_os = "android"))]
#[derive(Clone, Debug)]
struct PairingCode {
    value: String,
    expires_at: Instant,
}

#[derive(Default)]
struct PairingState {
    #[cfg(not(target_os = "android"))]
    code: Option<PairingCode>,
    active_token: Option<(String, Instant)>,
    device_id: Option<String>,
    #[cfg(not(target_os = "android"))]
    failed_attempts: u8,
}

#[derive(Default)]
struct PairingStore {
    state: Mutex<PairingState>,
}

impl PairingStore {
    #[cfg(not(target_os = "android"))]
    fn begin(&self, device_id: String, code: String) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Companion pairing state is unavailable.".to_string())?;
        state.code = Some(PairingCode {
            value: code,
            expires_at: Instant::now() + PAIRING_CODE_LIFETIME,
        });
        state.active_token = None;
        state.device_id = Some(device_id);
        state.failed_attempts = 0;
        Ok(())
    }

    #[cfg(not(target_os = "android"))]
    fn pair(&self, code: &str, token: String) -> Result<(), PairError> {
        let mut state = self.state.lock().map_err(|_| PairError::Unavailable)?;
        if state.failed_attempts >= MAX_PAIRING_ATTEMPTS {
            return Err(PairError::Locked);
        }
        let Some(pairing_code) = state.code.as_ref() else {
            return Err(PairError::InvalidCode);
        };
        if pairing_code.expires_at <= Instant::now() {
            state.code = None;
            return Err(PairError::Expired);
        }
        if !constant_time_eq(pairing_code.value.as_bytes(), code.as_bytes()) {
            state.failed_attempts += 1;
            if state.failed_attempts >= MAX_PAIRING_ATTEMPTS {
                state.code = None;
            }
            return Err(PairError::InvalidCode);
        }

        state.code = None;
        state.failed_attempts = 0;
        state.active_token = Some((token, Instant::now() + SESSION_LIFETIME));
        Ok(())
    }

    #[cfg(not(target_os = "android"))]
    fn authenticate(&self, token: &str) -> Result<bool, String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Companion pairing state is unavailable.".to_string())?;
        let Some((active_token, expires_at)) = state.active_token.as_ref() else {
            return Ok(false);
        };
        if *expires_at <= Instant::now() {
            state.active_token = None;
            return Ok(false);
        }
        Ok(constant_time_eq(active_token.as_bytes(), token.as_bytes()))
    }

    fn snapshot(&self) -> Result<PairingSnapshot, String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Companion pairing state is unavailable.".to_string())?;
        let paired = state
            .active_token
            .as_ref()
            .is_some_and(|(_, expires_at)| *expires_at > Instant::now());
        if !paired {
            state.active_token = None;
        }
        #[cfg(not(target_os = "android"))]
        let waiting_for_companion = {
            let waiting = state
                .code
                .as_ref()
                .is_some_and(|code| code.expires_at > Instant::now());
            if !waiting {
                state.code = None;
            }
            waiting
        };
        #[cfg(target_os = "android")]
        let waiting_for_companion = false;
        Ok(PairingSnapshot {
            paired,
            waiting_for_companion,
            device_id: state.device_id.clone(),
        })
    }

    #[cfg(not(target_os = "android"))]
    fn revoke_session(&self) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Companion pairing state is unavailable.".to_string())?;
        state.code = None;
        state.active_token = None;
        state.failed_attempts = 0;
        Ok(())
    }

    #[cfg(not(target_os = "android"))]
    fn stop(&self) -> Result<Option<String>, String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Companion pairing state is unavailable.".to_string())?;
        #[cfg(not(target_os = "android"))]
        {
            state.code = None;
        }
        state.active_token = None;
        #[cfg(not(target_os = "android"))]
        {
            state.failed_attempts = 0;
        }
        Ok(state.device_id.take())
    }
}

#[cfg(not(target_os = "android"))]
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PairError {
    Expired,
    InvalidCode,
    Locked,
    Unavailable,
}

#[cfg(not(target_os = "android"))]
struct RunningServer {
    shutdown: Arc<AtomicBool>,
    thread: Option<JoinHandle<()>>,
}

#[cfg(not(target_os = "android"))]
impl Drop for RunningServer {
    fn drop(&mut self) {
        self.shutdown.store(true, Ordering::Relaxed);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

#[derive(Default)]
pub(crate) struct CompanionService {
    pairing: Arc<PairingStore>,
    #[cfg(not(target_os = "android"))]
    server: Mutex<Option<RunningServer>>,
}

impl CompanionService {
    #[cfg(not(target_os = "android"))]
    pub(crate) fn begin_pairing(&self, device_id: String) -> Result<PairingOffer, String> {
        self.ensure_server()?;
        let code = create_pairing_code()?;
        self.pairing.begin(device_id.clone(), code.clone())?;
        Ok(PairingOffer {
            code,
            device_id,
            expires_in_seconds: PAIRING_CODE_LIFETIME.as_secs(),
        })
    }

    pub(crate) fn snapshot(&self) -> Result<PairingSnapshot, String> {
        self.pairing.snapshot()
    }

    #[cfg(not(target_os = "android"))]
    pub(crate) fn stop(&self) -> Result<Option<String>, String> {
        self.pairing.stop()
    }

    #[cfg(not(target_os = "android"))]
    fn ensure_server(&self) -> Result<(), String> {
        let mut running_server = self
            .server
            .lock()
            .map_err(|_| "Companion service state is unavailable.".to_string())?;
        if running_server.is_some() {
            return Ok(());
        }

        let (server, _) = spawn_http_server(COMPANION_PORT, Arc::clone(&self.pairing))?;
        *running_server = Some(server);
        Ok(())
    }
}

#[cfg(not(target_os = "android"))]
fn spawn_http_server(
    port: u16,
    pairing: Arc<PairingStore>,
) -> Result<(RunningServer, SocketAddr), String> {
    let server = Server::http(("127.0.0.1", port))
        .map_err(|error| format!("Could not start the USB companion service: {error}"))?;
    let address = server
        .server_addr()
        .to_ip()
        .ok_or_else(|| "USB companion service did not bind an IP address.".to_string())?;
    let shutdown = Arc::new(AtomicBool::new(false));
    let server_shutdown = Arc::clone(&shutdown);
    let thread = thread::Builder::new()
        .name("atsync-companion-http".to_string())
        .spawn(move || {
            while !server_shutdown.load(Ordering::Relaxed) {
                match server.recv_timeout(Duration::from_millis(100)) {
                    Ok(Some(request)) => handle_request(request, &pairing),
                    Ok(None) => {}
                    Err(error) => {
                        eprintln!("ATSYNC companion service stopped: {error}");
                        break;
                    }
                }
            }
        })
        .map_err(|error| format!("Could not start the USB companion service: {error}"))?;
    Ok((
        RunningServer {
            shutdown,
            thread: Some(thread),
        },
        address,
    ))
}

#[cfg(not(target_os = "android"))]
fn handle_request(mut request: tiny_http::Request, pairing: &PairingStore) {
    let method = request.method().as_str();
    let path = request.url();

    if method == "OPTIONS" {
        reply(request, 204, "");
        return;
    }

    match (method, path) {
        ("POST", "/v1/pair") => {
            let body = match read_body(&mut request) {
                Ok(body) => body,
                Err((status, message)) => {
                    reply_json(request, status, &serde_json::json!({ "error": message }));
                    return;
                }
            };
            let pair_request = match serde_json::from_slice::<PairRequest>(&body) {
                Ok(pair_request)
                    if pair_request.code.len() == 8
                        && pair_request.code.bytes().all(|byte| byte.is_ascii_digit()) =>
                {
                    pair_request
                }
                _ => {
                    reply_json(
                        request,
                        400,
                        &serde_json::json!({ "error": "Enter the 8-digit pairing code shown on the controller." }),
                    );
                    return;
                }
            };
            let token = match create_session_token() {
                Ok(token) => token,
                Err(error) => {
                    eprintln!("ATSYNC could not create a companion session: {error}");
                    reply_json(
                        request,
                        500,
                        &serde_json::json!({ "error": "Could not create a secure companion session." }),
                    );
                    return;
                }
            };
            match pairing.pair(&pair_request.code, token.clone()) {
                Ok(()) => {
                    reply_json(
                        request,
                        200,
                        &serde_json::json!({
                            "session_token": token,
                            "expires_in_seconds": SESSION_LIFETIME.as_secs()
                        }),
                    );
                }
                Err(PairError::Expired) => {
                    reply_json(
                        request,
                        410,
                        &serde_json::json!({ "error": "The pairing code expired. Start a new pairing from the controller." }),
                    );
                }
                Err(PairError::InvalidCode) => {
                    reply_json(
                        request,
                        401,
                        &serde_json::json!({ "error": "The pairing code is invalid." }),
                    );
                }
                Err(PairError::Locked) => {
                    reply_json(
                        request,
                        429,
                        &serde_json::json!({ "error": "Too many pairing attempts. Start a new pairing from the controller." }),
                    );
                }
                Err(PairError::Unavailable) => {
                    eprintln!("ATSYNC companion pairing state lock is unavailable.");
                    reply_json(
                        request,
                        503,
                        &serde_json::json!({ "error": "Companion pairing is temporarily unavailable." }),
                    );
                }
            }
        }
        ("GET", "/v1/status") => {
            match authorized(&request, pairing) {
                Ok(true) => {}
                Ok(false) => {
                    reply_json(
                        request,
                        401,
                        &serde_json::json!({ "error": "Pair this companion before accessing controller data." }),
                    );
                    return;
                }
                Err(error) => {
                    eprintln!("ATSYNC could not verify companion authorization: {error}");
                    reply_json(
                        request,
                        503,
                        &serde_json::json!({ "error": "Companion authorization is temporarily unavailable." }),
                    );
                    return;
                }
            }
            let controller_name = std::env::var("COMPUTERNAME")
                .ok()
                .filter(|name| !name.trim().is_empty())
                .unwrap_or_else(|| "ATSYNC controller".to_string());
            let snapshot = ControllerSnapshot {
                controller_name,
                protocol_version: "1.0",
                status: "online",
                session_expires_in_seconds: SESSION_LIFETIME.as_secs(),
            };
            reply_json(request, 200, &snapshot);
        }
        ("POST", "/v1/revoke") => {
            match authorized(&request, pairing) {
                Ok(true) => {}
                Ok(false) => {
                    reply_json(
                        request,
                        401,
                        &serde_json::json!({ "error": "Companion session is not authorized." }),
                    );
                    return;
                }
                Err(error) => {
                    eprintln!("ATSYNC could not verify companion authorization: {error}");
                    reply_json(
                        request,
                        503,
                        &serde_json::json!({ "error": "Companion authorization is temporarily unavailable." }),
                    );
                    return;
                }
            }
            match pairing.revoke_session() {
                Ok(()) => {
                    reply_json(request, 200, &serde_json::json!({ "revoked": true }));
                }
                Err(error) => {
                    eprintln!("ATSYNC could not revoke companion session: {error}");
                    reply_json(
                        request,
                        503,
                        &serde_json::json!({ "error": "Companion session could not be revoked." }),
                    );
                }
            }
        }
        _ => {
            reply_json(
                request,
                404,
                &serde_json::json!({ "error": "Unknown companion endpoint." }),
            );
        }
    }
}

#[cfg(not(target_os = "android"))]
fn authorized(request: &tiny_http::Request, pairing: &PairingStore) -> Result<bool, String> {
    request
        .headers()
        .iter()
        .find(|header| header.field.equiv("Authorization"))
        .and_then(|header| header.value.as_str().strip_prefix("Bearer "))
        .map_or(Ok(false), |token| pairing.authenticate(token))
}

#[cfg(not(target_os = "android"))]
fn reply_json<T: Serialize>(request: tiny_http::Request, status: u16, body: &T) {
    if let Err(error) = respond_json(request, status, body) {
        eprintln!("ATSYNC could not send companion response: {error}");
    }
}

#[cfg(not(target_os = "android"))]
fn reply(request: tiny_http::Request, status: u16, body: &str) {
    if let Err(error) = respond(request, status, body) {
        eprintln!("ATSYNC could not send companion response: {error}");
    }
}

#[cfg(not(target_os = "android"))]
fn read_body(request: &mut tiny_http::Request) -> Result<Vec<u8>, (u16, &'static str)> {
    let mut body = Vec::new();
    request
        .as_reader()
        .take(MAX_REQUEST_BODY_BYTES + 1)
        .read_to_end(&mut body)
        .map_err(|_| (400, "Could not read the pairing request."))?;
    if body.len() as u64 > MAX_REQUEST_BODY_BYTES {
        return Err((413, "Pairing request is too large."));
    }
    Ok(body)
}

#[cfg(not(target_os = "android"))]
fn respond_json<T: Serialize>(
    request: tiny_http::Request,
    status: u16,
    body: &T,
) -> Result<(), String> {
    let body = serde_json::to_string(body)
        .map_err(|error| format!("Could not serialize companion response: {error}"))?;
    respond(request, status, &body)
}

#[cfg(not(target_os = "android"))]
fn respond(request: tiny_http::Request, status: u16, body: &str) -> Result<(), String> {
    let cors_headers = [
        ("Access-Control-Allow-Origin", "*"),
        (
            "Access-Control-Allow-Headers",
            "Authorization, Content-Type",
        ),
        ("Access-Control-Allow-Methods", "GET, POST, OPTIONS"),
        ("Cache-Control", "no-store"),
        ("Content-Type", "application/json; charset=utf-8"),
    ];
    let mut response = Response::from_string(body.to_string()).with_status_code(StatusCode(status));
    for (name, value) in cors_headers {
        let header = Header::from_bytes(name, value)
            .map_err(|_| "Could not construct companion response headers.".to_string())?;
        response = response.with_header(header);
    }
    request
        .respond(response)
        .map_err(|error| format!("Could not send companion response: {error}"))
}

#[cfg(not(target_os = "android"))]
fn create_pairing_code() -> Result<String, String> {
    const CODE_SPACE: u32 = 100_000_000;
    let limit = u32::MAX - u32::MAX % CODE_SPACE;
    loop {
        let mut bytes = [0; 4];
        getrandom::fill(&mut bytes)
            .map_err(|error| format!("Could not generate a secure pairing code: {error}"))?;
        let value = u32::from_be_bytes(bytes);
        if value < limit {
            return Ok(format!("{:08}", value % CODE_SPACE));
        }
    }
}

#[cfg(not(target_os = "android"))]
fn create_session_token() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("Could not generate a secure companion session: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

#[cfg(not(target_os = "android"))]
fn constant_time_eq(left: &[u8], right: &[u8]) -> bool {
    if left.len() != right.len() {
        return false;
    }
    left.iter()
        .zip(right)
        .fold(0_u8, |difference, (left, right)| {
            difference | (left ^ right)
        })
        == 0
}

#[cfg(all(test, not(target_os = "android")))]
mod tests {
    use super::{MAX_PAIRING_ATTEMPTS, PairError, PairingCode, PairingStore, spawn_http_server};
    use std::{
        io::{Read, Write},
        net::{SocketAddr, TcpStream},
        sync::Arc,
        time::{Duration, Instant},
    };

    fn store_with_code(code: &str) -> PairingStore {
        PairingStore {
            state: std::sync::Mutex::new(super::PairingState {
                code: Some(PairingCode {
                    value: code.to_string(),
                    expires_at: Instant::now() + Duration::from_secs(30),
                }),
                device_id: Some("authorized-device".to_string()),
                ..super::PairingState::default()
            }),
        }
    }

    #[test]
    fn pairing_code_is_single_use_and_session_can_be_revoked() {
        let store = store_with_code("12345678");
        store.pair("12345678", "session-token".to_string()).unwrap();

        assert!(store.authenticate("session-token").unwrap());
        assert_eq!(
            store.pair("12345678", "another-token".to_string()),
            Err(PairError::InvalidCode)
        );

        store.revoke_session().unwrap();
        assert!(!store.authenticate("session-token").unwrap());
    }

    #[test]
    fn pairing_locks_after_five_incorrect_codes() {
        let store = store_with_code("12345678");
        for _ in 0..MAX_PAIRING_ATTEMPTS {
            assert_eq!(
                store.pair("87654321", "session-token".to_string()),
                Err(PairError::InvalidCode)
            );
        }
        assert_eq!(
            store.pair("12345678", "session-token".to_string()),
            Err(PairError::Locked)
        );
    }

    #[test]
    fn expired_code_is_rejected() {
        let store = PairingStore {
            state: std::sync::Mutex::new(super::PairingState {
                code: Some(PairingCode {
                    value: "12345678".to_string(),
                    expires_at: Instant::now() - Duration::from_secs(1),
                }),
                ..super::PairingState::default()
            }),
        };

        assert_eq!(
            store.pair("12345678", "session-token".to_string()),
            Err(PairError::Expired)
        );
    }

    #[test]
    fn http_pairing_authorizes_status_and_revocation() {
        let store = Arc::new(PairingStore::default());
        store
            .begin("authorized-device".to_string(), "12345678".to_string())
            .unwrap();
        let (_server, address) = spawn_http_server(0, Arc::clone(&store)).unwrap();

        let unauthorized = send_request(address, "GET", "/v1/status", "", None);
        assert!(unauthorized.starts_with("HTTP/1.1 401"));

        let paired = send_request(address, "POST", "/v1/pair", r#"{"code":"12345678"}"#, None);
        assert!(paired.starts_with("HTTP/1.1 200"));
        let paired_body = response_body(&paired);
        let paired_json: serde_json::Value = serde_json::from_str(paired_body).unwrap();
        let token = paired_json["session_token"].as_str().unwrap();

        let status = send_request(address, "GET", "/v1/status", "", Some(token));
        assert!(status.starts_with("HTTP/1.1 200"));
        let status_body: serde_json::Value = serde_json::from_str(response_body(&status)).unwrap();
        assert_eq!(status_body["status"], "online");
        assert!(status_body.get("session_token").is_none());

        let revoked = send_request(address, "POST", "/v1/revoke", "", Some(token));
        assert!(revoked.starts_with("HTTP/1.1 200"));
        let after_revoke = send_request(address, "GET", "/v1/status", "", Some(token));
        assert!(after_revoke.starts_with("HTTP/1.1 401"));
    }

    fn send_request(
        address: SocketAddr,
        method: &str,
        path: &str,
        body: &str,
        token: Option<&str>,
    ) -> String {
        let mut stream = TcpStream::connect(address).unwrap();
        stream
            .set_read_timeout(Some(Duration::from_secs(2)))
            .unwrap();
        let authorization = token
            .map(|token| format!("Authorization: Bearer {token}\r\n"))
            .unwrap_or_default();
        let request = format!(
            "{method} {path} HTTP/1.1\r\nHost: localhost\r\nConnection: close\r\n{authorization}Content-Length: {}\r\n\r\n{body}",
            body.len()
        );
        stream.write_all(request.as_bytes()).unwrap();
        let mut response = String::new();
        stream.read_to_string(&mut response).unwrap();
        response
    }

    fn response_body(response: &str) -> &str {
        response.split_once("\r\n\r\n").unwrap().1
    }
}
