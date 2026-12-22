use reqwest::{Certificate, Client, Method, Response, StatusCode};
use serde::{Deserialize, Serialize, de::DeserializeOwned};
use sha2::{Digest, Sha256};
use std::net::Ipv4Addr;
use tauri::async_runtime;

const WIFI_MONITOR_PORT: u16 = 39_542;
const MAX_RESPONSE_BYTES: usize = 1024 * 1024;
const MAX_CERTIFICATE_BYTES: usize = 8 * 1024;

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct WifiMonitorProbe {
    pub(crate) protocol_version: String,
    pub(crate) fingerprint: String,
    pub(crate) certificate_der: Vec<u8>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct WifiMonitorGrant {
    pub(crate) session_token: String,
    pub(crate) expires_in_seconds: u64,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct WifiMonitorSnapshot {
    pub(crate) protocol_version: String,
    pub(crate) generated_at_ms: u64,
    pub(crate) devices: Vec<MonitorDeviceSnapshot>,
    pub(crate) tasks: Vec<MonitorTaskSnapshot>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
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

#[derive(Clone, Debug, Deserialize, Serialize)]
pub(crate) struct MonitorTaskSnapshot {
    pub(crate) task_id: String,
    pub(crate) operation: String,
    pub(crate) status: String,
    pub(crate) progress_percent: u8,
    pub(crate) progress_stage: Option<String>,
    pub(crate) updated_at_ms: u64,
}

#[derive(Serialize)]
#[serde(deny_unknown_fields)]
struct PairRequest<'a> {
    code: &'a str,
}

#[derive(Deserialize)]
struct PairResponse {
    session_token: String,
    expires_in_seconds: u64,
}

#[derive(Deserialize)]
struct ProbeResponse {
    protocol_version: String,
    pairing_required: bool,
}

#[derive(Deserialize)]
struct ApiErrorBody {
    error: String,
}

#[tauri::command]
pub(crate) async fn probe_wifi_monitor(host: String) -> Result<WifiMonitorProbe, String> {
    let host = validate_host(&host)?;
    let client = reqwest::Client::builder()
        .danger_accept_invalid_certs(true)
        .tls_info(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(4))
        .build()
        .map_err(|error| format!("Could not prepare the TLS identity check: {error}"))?;

    let response = client
        .get(endpoint(&host, "probe"))
        .send()
        .await
        .map_err(|error| format!("Could not reach the Wi-Fi monitor: {error}"))?;
    let certificate_der = peer_certificate(&response)?;
    if certificate_der.is_empty() || certificate_der.len() > MAX_CERTIFICATE_BYTES {
        return Err("The monitor returned an invalid TLS certificate.".to_string());
    }
    let payload: ProbeResponse = read_json(response).await?;
    if payload.protocol_version != "2.0" || !payload.pairing_required {
        return Err("The host is not an ATSYNC Wi-Fi monitor.".to_string());
    }
    Ok(WifiMonitorProbe {
        protocol_version: payload.protocol_version,
        fingerprint: fingerprint(&certificate_der),
        certificate_der,
    })
}

#[tauri::command]
pub(crate) async fn pair_wifi_monitor(
    host: String,
    certificate_der: Vec<u8>,
    expected_fingerprint: String,
    code: String,
) -> Result<WifiMonitorGrant, String> {
    let host = validate_host(&host)?;
    validate_code(&code)?;
    let client = pinned_client(&certificate_der, &expected_fingerprint)?;
    let response = client
        .post(endpoint(&host, "pair"))
        .json(&PairRequest { code: &code })
        .send()
        .await
        .map_err(|error| format!("Could not pair with the Wi-Fi monitor: {error}"))?;
    verify_peer_certificate(&response, &certificate_der)?;
    let response = read_json::<PairResponse>(response).await?;
    if response.session_token.len() != 64
        || !response
            .session_token
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit())
        || response.expires_in_seconds == 0
    {
        return Err("The monitor returned an invalid viewer session.".to_string());
    }
    Ok(WifiMonitorGrant {
        session_token: response.session_token,
        expires_in_seconds: response.expires_in_seconds,
    })
}

#[tauri::command]
pub(crate) async fn fetch_wifi_monitor_snapshot(
    host: String,
    certificate_der: Vec<u8>,
    expected_fingerprint: String,
    session_token: String,
) -> Result<WifiMonitorSnapshot, String> {
    let host = validate_host(&host)?;
    validate_token(&session_token)?;
    let client = pinned_client(&certificate_der, &expected_fingerprint)?;
    let response = client
        .get(endpoint(&host, "snapshot"))
        .bearer_auth(session_token)
        .send()
        .await
        .map_err(|error| format!("Could not refresh the remote monitor: {error}"))?;
    verify_peer_certificate(&response, &certificate_der)?;
    let snapshot: WifiMonitorSnapshot = read_json(response).await?;
    if snapshot.protocol_version != "2.0"
        || snapshot.devices.len() > 32
        || snapshot.tasks.len() > 50
    {
        return Err("The monitor returned an unsupported or oversized snapshot.".to_string());
    }
    Ok(snapshot)
}

#[tauri::command]
pub(crate) async fn revoke_wifi_monitor(
    host: String,
    certificate_der: Vec<u8>,
    expected_fingerprint: String,
    session_token: String,
) -> Result<(), String> {
    let host = validate_host(&host)?;
    validate_token(&session_token)?;
    let client = pinned_client(&certificate_der, &expected_fingerprint)?;
    let response = client
        .request(Method::POST, endpoint(&host, "revoke"))
        .bearer_auth(session_token)
        .send()
        .await
        .map_err(|error| format!("Could not revoke the remote viewer session: {error}"))?;
    verify_peer_certificate(&response, &certificate_der)?;
    if response.status() == StatusCode::NO_CONTENT {
        Ok(())
    } else {
        Err(response_error(response).await)
    }
}

fn validate_host(host: &str) -> Result<Ipv4Addr, String> {
    let ip = host
        .trim()
        .parse::<Ipv4Addr>()
        .map_err(|_| "Enter the controller's private IPv4 address.".to_string())?;
    if !is_private_ipv4(ip) {
        return Err("Only private IPv4 addresses can be used for Wi-Fi monitoring.".to_string());
    }
    Ok(ip)
}

fn is_private_ipv4(ip: Ipv4Addr) -> bool {
    let octets = ip.octets();
    octets[0] == 10
        || (octets[0] == 172 && (16..=31).contains(&octets[1]))
        || (octets[0] == 192 && octets[1] == 168)
}

fn validate_code(code: &str) -> Result<(), String> {
    if code.len() == 8 && code.bytes().all(|byte| byte.is_ascii_digit()) {
        Ok(())
    } else {
        Err("Enter the 8-digit code shown on the controller.".to_string())
    }
}

fn validate_token(token: &str) -> Result<(), String> {
    if token.len() == 64 && token.bytes().all(|byte| byte.is_ascii_hexdigit()) {
        Ok(())
    } else {
        Err("The Wi-Fi monitor session is invalid. Pair again.".to_string())
    }
}

fn endpoint(host: &Ipv4Addr, route: &str) -> String {
    format!("https://{host}:{WIFI_MONITOR_PORT}/v2/monitor/{route}")
}

fn pinned_client(certificate_der: &[u8], expected_fingerprint: &str) -> Result<Client, String> {
    if certificate_der.is_empty() || certificate_der.len() > MAX_CERTIFICATE_BYTES {
        return Err("The pinned TLS certificate is invalid.".to_string());
    }
    if !constant_time_eq(
        fingerprint(certificate_der).as_bytes(),
        expected_fingerprint.as_bytes(),
    ) {
        return Err("The confirmed TLS fingerprint does not match the certificate.".to_string());
    }
    let certificate = Certificate::from_der(certificate_der)
        .map_err(|_| "The pinned TLS certificate is invalid.".to_string())?;
    Client::builder()
        .add_root_certificate(certificate)
        .tls_info(true)
        .redirect(reqwest::redirect::Policy::none())
        .timeout(std::time::Duration::from_secs(6))
        .build()
        .map_err(|error| format!("Could not prepare the pinned TLS connection: {error}"))
}

fn peer_certificate(response: &Response) -> Result<Vec<u8>, String> {
    response
        .extensions()
        .get::<reqwest::tls::TlsInfo>()
        .and_then(reqwest::tls::TlsInfo::peer_certificate)
        .map(<[u8]>::to_vec)
        .ok_or_else(|| "The remote monitor did not provide a TLS certificate.".to_string())
}

fn verify_peer_certificate(response: &Response, expected_der: &[u8]) -> Result<(), String> {
    let actual_der = peer_certificate(response)?;
    if constant_time_eq(&actual_der, expected_der) {
        Ok(())
    } else {
        Err("The controller's TLS identity changed. Pair again after verifying it.".to_string())
    }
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

async fn read_json<T: DeserializeOwned>(response: Response) -> Result<T, String> {
    if response
        .content_length()
        .is_some_and(|length| length > MAX_RESPONSE_BYTES as u64)
    {
        return Err("The monitor response is too large.".to_string());
    }
    let status = response.status();
    let mut response = response;
    let mut body = Vec::new();
    while let Some(chunk) = response
        .chunk()
        .await
        .map_err(|error| format!("Could not read the monitor response: {error}"))?
    {
        if body.len().saturating_add(chunk.len()) > MAX_RESPONSE_BYTES {
            return Err("The monitor response is too large.".to_string());
        }
        body.extend_from_slice(&chunk);
    }
    if !status.is_success() {
        if let Ok(error) = serde_json::from_slice::<ApiErrorBody>(&body) {
            return Err(error.error);
        }
        return Err(format!("The monitor request failed ({status})."));
    }
    serde_json::from_slice(&body)
        .map_err(|_| "The monitor returned an invalid response.".to_string())
}

async fn response_error(response: Response) -> String {
    read_json::<serde_json::Value>(response)
        .await
        .err()
        .unwrap_or_else(|| "The monitor request was rejected.".to_string())
}

#[cfg(test)]
mod tests {
    use super::{constant_time_eq, is_private_ipv4, validate_code, validate_host, validate_token};
    use std::net::Ipv4Addr;

    #[test]
    fn host_must_be_an_rfc1918_ipv4_address() {
        for value in ["10.0.0.2", "172.20.1.4", "192.168.1.8"] {
            assert!(validate_host(value).is_ok(), "{value}");
        }
        for value in [
            "127.0.0.1",
            "8.8.8.8",
            "192.168.1.2:39542",
            "controller.local",
        ] {
            assert!(validate_host(value).is_err(), "{value}");
        }
        assert!(is_private_ipv4(Ipv4Addr::new(192, 168, 0, 3)));
    }

    #[test]
    fn pairing_and_session_inputs_are_bounded() {
        assert!(validate_code("00123456").is_ok());
        assert!(validate_code("1234567").is_err());
        assert!(validate_code("1234567x").is_err());
        assert!(validate_token(&"a".repeat(64)).is_ok());
        assert!(validate_token(&"a".repeat(63)).is_err());
        assert!(validate_token(&"g".repeat(64)).is_err());
    }

    #[test]
    fn certificate_pin_comparison_requires_exact_bytes() {
        assert!(constant_time_eq(b"pinned", b"pinned"));
        assert!(!constant_time_eq(b"pinned", b"changed"));
        assert!(!constant_time_eq(b"short", b"pinned"));
    }
}
