use axum::{
    Json, Router,
    extract::{ConnectInfo, DefaultBodyLimit, State},
    http::{HeaderMap, StatusCode},
    response::IntoResponse,
    routing::{get, post},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashMap,
    net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener},
    sync::{Arc, Mutex},
    thread::{self, JoinHandle},
    time::{Duration, Instant},
};

const WIFI_MONITOR_PORT: u16 = 39_542;
const PAIRING_CODE_LIFETIME: Duration = Duration::from_secs(300);
const VIEWER_SESSION_LIFETIME: Duration = Duration::from_secs(60 * 60);
const MAX_PAIRING_ATTEMPTS: u8 = 5;
const MAX_VIEWER_SESSIONS: usize = 8;
const SNAPSHOT_RATE_LIMIT: Duration = Duration::from_secs(1);

#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub(crate) struct PrivateInterface {
    pub(crate) name: String,
    pub(crate) ipv4: String,
    pub(crate) prefix_length: u8,
}

#[derive(Clone, Debug, PartialEq, Serialize)]
pub(crate) struct WifiMonitorOffer {
    pub(crate) address: String,
    pub(crate) port: u16,
    pub(crate) shared_device_ids: Vec<String>,
    pub(crate) pairing_code: String,
    pub(crate) code_expires_in_seconds: u64,
    pub(crate) certificate_fingerprint: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct WifiMonitorSnapshot {
    pub(crate) protocol_version: &'static str,
    pub(crate) generated_at_ms: u64,
    pub(crate) devices: Vec<MonitorDeviceSnapshot>,
    pub(crate) tasks: Vec<MonitorTaskSnapshot>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct MonitorDeviceSnapshot {
    pub(crate) device_id: String,
    pub(crate) model: Option<String>,
    pub(crate) battery_percent: Option<u32>,
    pub(crate) battery_temperature_celsius: Option<f64>,
    pub(crate) cpu_load_average_1m: Option<f64>,
    pub(crate) available_memory_mb: Option<u64>,
    pub(crate) thermal_status: Option<String>,
    pub(crate) battery_health: Option<String>,
    pub(crate) charging_source: Option<String>,
    pub(crate) connection_state: String,
    pub(crate) status: String,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct MonitorTaskSnapshot {
    pub(crate) task_id: String,
    pub(crate) operation: String,
    pub(crate) status: String,
    pub(crate) progress_percent: u8,
    pub(crate) progress_stage: Option<String>,
    pub(crate) updated_at_ms: u64,
}

pub(crate) type SnapshotProvider =
    Arc<dyn Fn() -> Result<WifiMonitorSnapshot, String> + Send + Sync + 'static>;

#[derive(Clone, Default)]
pub(crate) struct WifiMonitorService {
    state: Arc<Mutex<ServiceState>>,
}

#[derive(Default)]
struct ServiceState {
    server: Option<RunningServer>,
    offer: Option<WifiMonitorOffer>,
    pairing: Arc<PairingStore>,
}

impl WifiMonitorService {
    pub(crate) fn list_private_interfaces() -> Result<Vec<PrivateInterface>, String> {
        let interfaces = if_addrs::get_if_addrs()
            .map_err(|error| format!("Could not inspect network interfaces: {error}"))?;

        let mut result = interfaces
            .into_iter()
            .filter_map(|interface| match interface.addr {
                if_addrs::IfAddr::V4(address)
                    if is_private_ipv4(address.ip) && valid_netmask(address.netmask) =>
                {
                    Some(PrivateInterface {
                        name: interface.name,
                        ipv4: address.ip.to_string(),
                        prefix_length: address
                            .netmask
                            .octets()
                            .iter()
                            .map(|byte| byte.count_ones() as u8)
                            .sum(),
                    })
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        result.sort_by(|left, right| {
            left.ipv4
                .cmp(&right.ipv4)
                .then_with(|| left.name.cmp(&right.name))
        });
        result.dedup_by(|left, right| left.ipv4 == right.ipv4);
        Ok(result)
    }

    pub(crate) fn start(
        &self,
        interface_ip: &str,
        shared_device_ids: Vec<String>,
        snapshot_provider: SnapshotProvider,
    ) -> Result<WifiMonitorOffer, String> {
        let ip = interface_ip
            .parse::<Ipv4Addr>()
            .map_err(|_| "Select a valid private IPv4 interface.".to_string())?;
        if !is_private_ipv4(ip) {
            return Err("The Wi-Fi monitor can bind only to a private IPv4 interface.".to_string());
        }
        let interface = Self::list_private_interfaces()?
            .into_iter()
            .find(|interface| interface.ipv4 == ip.to_string())
            .ok_or_else(|| {
                "The selected private network interface is no longer available.".to_string()
            })?;
        let network = network_scope(ip)?;
        let key_pair = rcgen::KeyPair::generate()
            .map_err(|error| format!("Could not create a temporary TLS identity: {error}"))?;
        let mut certificate_params = rcgen::CertificateParams::default();
        certificate_params.subject_alt_names = vec![rcgen::SanType::IpAddress(IpAddr::V4(ip))];
        let certificate = certificate_params
            .self_signed(&key_pair)
            .map_err(|error| format!("Could not create a temporary TLS identity: {error}"))?;
        let fingerprint = fingerprint(certificate.der());
        let pairing_code = create_pairing_code()?;
        let offer = WifiMonitorOffer {
            address: interface.ipv4,
            port: WIFI_MONITOR_PORT,
            shared_device_ids,
            pairing_code: pairing_code.clone(),
            code_expires_in_seconds: PAIRING_CODE_LIFETIME.as_secs(),
            certificate_fingerprint: fingerprint,
        };

        let listener = TcpListener::bind(SocketAddr::new(IpAddr::V4(ip), WIFI_MONITOR_PORT))
            .map_err(|error| {
                format!("Could not start the Wi-Fi monitor on the selected interface: {error}")
            })?;
        listener
            .set_nonblocking(true)
            .map_err(|error| format!("Could not configure the Wi-Fi monitor listener: {error}"))?;

        let mut state = self
            .state
            .lock()
            .map_err(|_| "Wi-Fi monitor state is unavailable.".to_string())?;
        if state.server.is_some() {
            return Err("Stop the active Wi-Fi monitor before starting another.".to_string());
        }
        state.pairing.reset(pairing_code)?;
        let server = start_https_server(
            listener,
            certificate.pem().into_bytes(),
            key_pair.serialize_pem().into_bytes(),
            Arc::clone(&state.pairing),
            snapshot_provider,
            network,
        )?;
        state.offer = Some(offer.clone());
        state.server = Some(server);
        Ok(offer)
    }

    pub(crate) fn current(&self) -> Result<Option<WifiMonitorOffer>, String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Wi-Fi monitor state is unavailable.".to_string())?;
        if state
            .server
            .as_ref()
            .and_then(|server| server.thread.as_ref())
            .is_some_and(JoinHandle::is_finished)
        {
            state.server = None;
            state.offer = None;
            state.pairing.clear()?;
        }
        Ok(state.offer.clone())
    }

    pub(crate) fn rotate_pairing_code(&self) -> Result<WifiMonitorOffer, String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Wi-Fi monitor state is unavailable.".to_string())?;
        if state.server.is_none() {
            return Err("Start the Wi-Fi monitor before creating a pairing code.".to_string());
        }
        let code = create_pairing_code()?;
        state.pairing.replace_code(code.clone())?;
        let offer = state
            .offer
            .as_mut()
            .ok_or_else(|| "Wi-Fi monitor state is unavailable.".to_string())?;
        offer.pairing_code = code;
        offer.code_expires_in_seconds = PAIRING_CODE_LIFETIME.as_secs();
        Ok(offer.clone())
    }

    pub(crate) fn stop(&self) -> Result<(), String> {
        let server = {
            let mut state = self
                .state
                .lock()
                .map_err(|_| "Wi-Fi monitor state is unavailable.".to_string())?;
            state.offer = None;
            state.pairing.clear()?;
            state.server.take()
        };
        drop(server);
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct NetworkScope {
    network: Ipv4Addr,
    netmask: Ipv4Addr,
}

fn network_scope(ip: Ipv4Addr) -> Result<NetworkScope, String> {
    let interfaces = if_addrs::get_if_addrs()
        .map_err(|error| format!("Could not inspect network interfaces: {error}"))?;
    interfaces
        .into_iter()
        .find_map(|interface| match interface.addr {
            if_addrs::IfAddr::V4(address) if address.ip == ip && valid_netmask(address.netmask) => {
                let network = Ipv4Addr::from(u32::from(address.ip) & u32::from(address.netmask));
                Some(NetworkScope {
                    network,
                    netmask: address.netmask,
                })
            }
            _ => None,
        })
        .ok_or_else(|| "The selected network interface is no longer available.".to_string())
}

fn valid_netmask(netmask: Ipv4Addr) -> bool {
    let mask = u32::from(netmask);
    mask != 0 && (mask | mask.wrapping_sub(1)) == u32::MAX
}

fn is_private_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    (octets[0] == 10)
        || (octets[0] == 172 && (16..=31).contains(&octets[1]))
        || (octets[0] == 192 && octets[1] == 168)
}

fn is_peer_in_scope(peer: SocketAddr, scope: NetworkScope) -> bool {
    let IpAddr::V4(peer_ip) = peer.ip() else {
        return false;
    };
    is_private_ipv4(peer_ip)
        && (u32::from(peer_ip) & u32::from(scope.netmask)) == u32::from(scope.network)
}

struct RunningServer {
    handle: axum_server::Handle,
    thread: Option<JoinHandle<()>>,
}

impl Drop for RunningServer {
    fn drop(&mut self) {
        self.handle.graceful_shutdown(Some(Duration::from_secs(2)));
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

fn start_https_server(
    listener: TcpListener,
    certificate_pem: Vec<u8>,
    private_key_pem: Vec<u8>,
    pairing: Arc<PairingStore>,
    snapshot_provider: SnapshotProvider,
    network: NetworkScope,
) -> Result<RunningServer, String> {
    let handle = axum_server::Handle::new();
    let server_handle = handle.clone();
    let (startup_sender, startup_receiver) = std::sync::mpsc::sync_channel(1);
    let thread = thread::Builder::new()
        .name("atsync-wifi-monitor".to_string())
        .spawn(move || {
            let runtime = match tokio::runtime::Builder::new_multi_thread()
                .enable_all()
                .build()
            {
                Ok(runtime) => runtime,
                Err(error) => {
                    let _ = startup_sender.send(Err(format!(
                        "Could not start Wi-Fi monitor runtime: {error}"
                    )));
                    return;
                }
            };
            let tls_config = match runtime.block_on(
                axum_server::tls_rustls::RustlsConfig::from_pem(certificate_pem, private_key_pem),
            ) {
                Ok(config) => config,
                Err(error) => {
                    let _ = startup_sender.send(Err(format!(
                        "Could not configure Wi-Fi monitor TLS: {error}"
                    )));
                    return;
                }
            };
            let server = axum_server::from_tcp_rustls(listener, tls_config);
            let router = router(AppState {
                pairing,
                snapshot_provider,
                network,
            });
            let _ = startup_sender.send(Ok(()));
            if let Err(error) = runtime.block_on(
                server
                    .handle(server_handle)
                    .serve(router.into_make_service_with_connect_info::<SocketAddr>()),
            ) {
                eprintln!("ATSYNC Wi-Fi monitor stopped: {error}");
            }
        })
        .map_err(|error| format!("Could not create Wi-Fi monitor thread: {error}"))?;

    match startup_receiver.recv_timeout(Duration::from_secs(5)) {
        Ok(Ok(())) => Ok(RunningServer {
            handle,
            thread: Some(thread),
        }),
        Ok(Err(error)) => {
            let _ = thread.join();
            Err(error)
        }
        Err(error) => {
            handle.graceful_shutdown(Some(Duration::ZERO));
            let _ = thread.join();
            Err(format!("Wi-Fi monitor startup did not complete: {error}"))
        }
    }
}

#[derive(Clone)]
struct AppState {
    pairing: Arc<PairingStore>,
    snapshot_provider: SnapshotProvider,
    network: NetworkScope,
}

fn router(state: AppState) -> Router {
    Router::new()
        .route("/v2/monitor/probe", get(probe))
        .route("/v2/monitor/pair", post(pair))
        .route("/v2/monitor/snapshot", get(snapshot))
        .route("/v2/monitor/revoke", post(revoke))
        .layer(DefaultBodyLimit::max(256))
        .with_state(state)
}

#[derive(Serialize)]
struct ProbeResponse {
    protocol_version: &'static str,
    pairing_required: bool,
}

async fn probe(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
) -> Result<Json<ProbeResponse>, ApiError> {
    ensure_peer_in_scope(peer, state.network)?;
    Ok(Json(ProbeResponse {
        protocol_version: "2.0",
        pairing_required: true,
    }))
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct PairRequest {
    code: String,
}

#[derive(Serialize)]
struct PairResponse {
    session_token: String,
    expires_in_seconds: u64,
}

async fn pair(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    Json(request): Json<PairRequest>,
) -> Result<Json<PairResponse>, ApiError> {
    ensure_peer_in_scope(peer, state.network)?;
    if request.code.len() != 8 || !request.code.bytes().all(|byte| byte.is_ascii_digit()) {
        return Err(ApiError::bad_request(
            "Enter the 8-digit pairing code shown on the controller.",
        ));
    }
    let token = create_session_token().map_err(|_| ApiError::internal())?;
    state
        .pairing
        .pair(&request.code, token.clone())
        .map_err(ApiError::from_pair_error)?;
    Ok(Json(PairResponse {
        session_token: token,
        expires_in_seconds: VIEWER_SESSION_LIFETIME.as_secs(),
    }))
}

async fn snapshot(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<Json<WifiMonitorSnapshot>, ApiError> {
    ensure_peer_in_scope(peer, state.network)?;
    let token = bearer_token(&headers)?;
    state.pairing.authorize_snapshot(token)?;
    (state.snapshot_provider)()
        .map(Json)
        .map_err(|_| ApiError::unavailable())
}

async fn revoke(
    State(state): State<AppState>,
    ConnectInfo(peer): ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Result<StatusCode, ApiError> {
    ensure_peer_in_scope(peer, state.network)?;
    let token = bearer_token(&headers)?;
    if !state.pairing.revoke(token)? {
        return Err(ApiError::unauthorized());
    }
    Ok(StatusCode::NO_CONTENT)
}

fn ensure_peer_in_scope(peer: SocketAddr, scope: NetworkScope) -> Result<(), ApiError> {
    if is_peer_in_scope(peer, scope) {
        Ok(())
    } else {
        Err(ApiError::forbidden())
    }
}

fn bearer_token(headers: &HeaderMap) -> Result<&str, ApiError> {
    headers
        .get(axum::http::header::AUTHORIZATION)
        .and_then(|value| value.to_str().ok())
        .and_then(|value| value.strip_prefix("Bearer "))
        .filter(|token| token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .ok_or_else(ApiError::unauthorized)
}

#[derive(Serialize)]
struct ApiErrorBody {
    error: &'static str,
}

#[derive(Debug)]
struct ApiError {
    status: StatusCode,
    message: &'static str,
}

impl ApiError {
    fn bad_request(message: &'static str) -> Self {
        Self {
            status: StatusCode::BAD_REQUEST,
            message,
        }
    }

    fn unauthorized() -> Self {
        Self {
            status: StatusCode::UNAUTHORIZED,
            message: "Viewer session is not authorized.",
        }
    }

    fn forbidden() -> Self {
        Self {
            status: StatusCode::FORBIDDEN,
            message: "This network client is outside the selected local subnet.",
        }
    }

    fn unavailable() -> Self {
        Self {
            status: StatusCode::SERVICE_UNAVAILABLE,
            message: "Monitor snapshot is temporarily unavailable.",
        }
    }

    fn internal() -> Self {
        Self {
            status: StatusCode::INTERNAL_SERVER_ERROR,
            message: "Could not create a viewer session.",
        }
    }

    fn from_pair_error(error: PairError) -> Self {
        match error {
            PairError::Expired => Self {
                status: StatusCode::GONE,
                message: "The pairing code expired. Create a new code on the controller.",
            },
            PairError::InvalidCode => Self {
                status: StatusCode::UNAUTHORIZED,
                message: "The pairing code is invalid.",
            },
            PairError::Locked => Self {
                status: StatusCode::TOO_MANY_REQUESTS,
                message: "Too many pairing attempts. Create a new code on the controller.",
            },
            PairError::Full => Self {
                status: StatusCode::SERVICE_UNAVAILABLE,
                message: "The controller has reached its viewer session limit.",
            },
            PairError::Unavailable => Self::unavailable(),
        }
    }
}

impl IntoResponse for ApiError {
    fn into_response(self) -> axum::response::Response {
        (
            self.status,
            Json(ApiErrorBody {
                error: self.message,
            }),
        )
            .into_response()
    }
}

#[derive(Default)]
struct PairingStore {
    state: Mutex<PairingState>,
}

#[derive(Default)]
struct PairingState {
    code: Option<PairingCode>,
    failed_attempts: u8,
    sessions: HashMap<[u8; 32], ViewerSession>,
}

struct PairingCode {
    value: String,
    expires_at: Instant,
}

struct ViewerSession {
    expires_at: Instant,
    last_snapshot_at: Option<Instant>,
}

impl PairingStore {
    fn reset(&self, code: String) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Wi-Fi pairing state is unavailable.".to_string())?;
        state.code = Some(PairingCode {
            value: code,
            expires_at: Instant::now() + PAIRING_CODE_LIFETIME,
        });
        state.failed_attempts = 0;
        state.sessions.clear();
        Ok(())
    }

    fn replace_code(&self, code: String) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Wi-Fi pairing state is unavailable.".to_string())?;
        state.code = Some(PairingCode {
            value: code,
            expires_at: Instant::now() + PAIRING_CODE_LIFETIME,
        });
        state.failed_attempts = 0;
        Ok(())
    }

    fn clear(&self) -> Result<(), String> {
        let mut state = self
            .state
            .lock()
            .map_err(|_| "Wi-Fi pairing state is unavailable.".to_string())?;
        state.code = None;
        state.failed_attempts = 0;
        state.sessions.clear();
        Ok(())
    }

    fn pair(&self, code: &str, token: String) -> Result<(), PairError> {
        self.pair_at(code, token, Instant::now())
    }

    fn pair_at(&self, code: &str, token: String, now: Instant) -> Result<(), PairError> {
        let mut state = self.state.lock().map_err(|_| PairError::Unavailable)?;
        if state.failed_attempts >= MAX_PAIRING_ATTEMPTS {
            return Err(PairError::Locked);
        }
        let Some(pairing_code) = state.code.as_ref() else {
            return Err(PairError::InvalidCode);
        };
        if pairing_code.expires_at <= now {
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
        state.sessions.retain(|_, session| session.expires_at > now);
        if state.sessions.len() >= MAX_VIEWER_SESSIONS {
            return Err(PairError::Full);
        }

        state.code = None;
        state.failed_attempts = 0;
        state.sessions.insert(
            token_hash(&token),
            ViewerSession {
                expires_at: now + VIEWER_SESSION_LIFETIME,
                last_snapshot_at: None,
            },
        );
        Ok(())
    }

    fn authorize_snapshot(&self, token: &str) -> Result<(), ApiError> {
        self.authorize_snapshot_at(token, Instant::now())
    }

    fn authorize_snapshot_at(&self, token: &str, now: Instant) -> Result<(), ApiError> {
        let mut state = self.state.lock().map_err(|_| ApiError::unavailable())?;
        let hash = token_hash(token);
        let Some(session) = state.sessions.get_mut(&hash) else {
            return Err(ApiError::unauthorized());
        };
        if session.expires_at <= now {
            state.sessions.remove(&hash);
            return Err(ApiError::unauthorized());
        }
        if session
            .last_snapshot_at
            .is_some_and(|last| now.duration_since(last) < SNAPSHOT_RATE_LIMIT)
        {
            return Err(ApiError {
                status: StatusCode::TOO_MANY_REQUESTS,
                message: "Monitor snapshots are limited to one request per second.",
            });
        }
        session.last_snapshot_at = Some(now);
        Ok(())
    }

    fn revoke(&self, token: &str) -> Result<bool, ApiError> {
        let mut state = self.state.lock().map_err(|_| ApiError::unavailable())?;
        Ok(state.sessions.remove(&token_hash(token)).is_some())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PairError {
    Expired,
    InvalidCode,
    Locked,
    Full,
    Unavailable,
}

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

fn create_session_token() -> Result<String, String> {
    let mut bytes = [0; 32];
    getrandom::fill(&mut bytes)
        .map_err(|error| format!("Could not generate a secure viewer session: {error}"))?;
    Ok(bytes.iter().map(|byte| format!("{byte:02x}")).collect())
}

fn token_hash(token: &str) -> [u8; 32] {
    Sha256::digest(token.as_bytes()).into()
}

fn fingerprint(certificate_der: &[u8]) -> String {
    Sha256::digest(certificate_der)
        .iter()
        .map(|byte| format!("{byte:02X}"))
        .collect::<Vec<_>>()
        .join(":")
}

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

#[cfg(test)]
mod tests {
    use super::{
        MAX_PAIRING_ATTEMPTS, NetworkScope, PairError, PairingCode, PairingState, PairingStore,
        constant_time_eq, fingerprint, is_peer_in_scope, is_private_ipv4, token_hash,
    };
    use std::{
        net::{Ipv4Addr, SocketAddr},
        time::{Duration, Instant},
    };

    fn store_with_code(code: &str, expires_at: Instant) -> PairingStore {
        PairingStore {
            state: std::sync::Mutex::new(PairingState {
                code: Some(PairingCode {
                    value: code.to_string(),
                    expires_at,
                }),
                ..PairingState::default()
            }),
        }
    }

    #[test]
    fn pairing_codes_are_single_use_and_tokens_are_stored_hashed() {
        let now = Instant::now();
        let store = store_with_code("12345678", now + Duration::from_secs(30));
        store
            .pair_at("12345678", "a".repeat(64), now)
            .expect("first pair should succeed");
        assert_eq!(
            store.pair_at("12345678", "b".repeat(64), now),
            Err(PairError::InvalidCode)
        );
        let state = store.state.lock().unwrap();
        assert!(state.sessions.contains_key(&token_hash(&"a".repeat(64))));
        assert!(!state.sessions.contains_key(&[b'a'; 32]));
    }

    #[test]
    fn pairing_locks_after_five_invalid_attempts() {
        let now = Instant::now();
        let store = store_with_code("12345678", now + Duration::from_secs(30));
        for _ in 0..MAX_PAIRING_ATTEMPTS {
            assert_eq!(
                store.pair_at("00000000", "a".repeat(64), now),
                Err(PairError::InvalidCode)
            );
        }
        assert_eq!(
            store.pair_at("12345678", "b".repeat(64), now),
            Err(PairError::Locked)
        );
    }

    #[test]
    fn expired_code_is_rejected() {
        let now = Instant::now();
        let store = store_with_code("12345678", now - Duration::from_secs(1));
        assert_eq!(
            store.pair_at("12345678", "a".repeat(64), now),
            Err(PairError::Expired)
        );
    }

    #[test]
    fn replacing_pairing_code_does_not_revoke_existing_viewers() {
        let now = Instant::now();
        let store = store_with_code("12345678", now + Duration::from_secs(30));
        let token = "b".repeat(64);
        store.pair_at("12345678", token.clone(), now).unwrap();
        store.replace_code("87654321".to_string()).unwrap();
        assert!(store.authorize_snapshot_at(&token, Instant::now()).is_ok());
    }

    #[test]
    fn expired_viewer_session_is_rejected() {
        let now = Instant::now();
        let store = store_with_code("12345678", now + Duration::from_secs(30));
        let token = "e".repeat(64);
        store.pair_at("12345678", token.clone(), now).unwrap();
        assert_eq!(
            store
                .authorize_snapshot_at(&token, now + Duration::from_secs(60 * 60 + 1))
                .unwrap_err()
                .status,
            axum::http::StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn viewer_session_can_be_revoked_and_cannot_read_afterward() {
        let now = Instant::now();
        let store = store_with_code("12345678", now + Duration::from_secs(30));
        let token = "c".repeat(64);
        store.pair_at("12345678", token.clone(), now).unwrap();
        assert!(
            store
                .authorize_snapshot_at(&token, now + Duration::from_secs(2))
                .is_ok()
        );
        assert!(store.revoke(&token).unwrap());
        assert_eq!(
            store
                .authorize_snapshot_at(&token, now + Duration::from_secs(4))
                .unwrap_err()
                .status,
            axum::http::StatusCode::UNAUTHORIZED
        );
    }

    #[test]
    fn snapshot_rate_limit_rejects_bursts() {
        let now = Instant::now();
        let store = store_with_code("12345678", now + Duration::from_secs(30));
        let token = "d".repeat(64);
        store.pair_at("12345678", token.clone(), now).unwrap();
        store.authorize_snapshot_at(&token, now).unwrap();
        assert_eq!(
            store
                .authorize_snapshot_at(&token, now + Duration::from_millis(500))
                .unwrap_err()
                .status,
            axum::http::StatusCode::TOO_MANY_REQUESTS
        );
        store
            .authorize_snapshot_at(&token, now + Duration::from_secs(1))
            .unwrap();
    }

    #[test]
    fn token_hash_and_constant_time_comparison_are_stable() {
        let token = "f".repeat(64);
        assert_eq!(token_hash(&token), token_hash(&token));
        assert!(constant_time_eq(token.as_bytes(), token.as_bytes()));
        assert!(!constant_time_eq(
            token.as_bytes(),
            "0".repeat(64).as_bytes()
        ));
        assert!(!constant_time_eq(b"short", token.as_bytes()));
    }

    #[test]
    fn fingerprint_uses_uppercase_sha256_hex_pairs() {
        let value = fingerprint(b"certificate");
        assert_eq!(value.len(), 95);
        assert!(
            value
                .bytes()
                .all(|byte| byte.is_ascii_hexdigit() || byte == b':')
        );
    }

    #[test]
    fn private_network_filter_rejects_loopback_and_public_clients() {
        assert!(is_private_ipv4(Ipv4Addr::new(192, 168, 1, 4)));
        assert!(!is_private_ipv4(Ipv4Addr::new(127, 0, 0, 1)));
        assert!(!is_private_ipv4(Ipv4Addr::new(8, 8, 8, 8)));
        let scope = NetworkScope {
            network: Ipv4Addr::new(192, 168, 1, 0),
            netmask: Ipv4Addr::new(255, 255, 255, 0),
        };
        assert!(is_peer_in_scope(
            SocketAddr::from(([192, 168, 1, 77], 50000)),
            scope
        ));
        assert!(!is_peer_in_scope(
            SocketAddr::from(([192, 168, 2, 77], 50000)),
            scope
        ));
        assert!(!is_peer_in_scope(
            SocketAddr::from(([8, 8, 8, 8], 50000)),
            scope
        ));
    }
}
