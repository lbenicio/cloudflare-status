use futures_util::future::{select, Either};
use futures_util::FutureExt;
use serde::{Deserialize, Serialize};
use status_core::{
    CertificateCheck, CertificateStatus, Config, MonitorConfig, MonitorResult, MonitorState,
};
use std::time::Duration;
use wasm_bindgen::JsValue;
use worker::{
    console_error, console_log, event, AbortController, CacheMode, Delay, Env, Fetch, Headers,
    Method, Request, RequestInit, Result, ScheduleContext, ScheduledEvent, SecureTransport, Socket,
};

const CONFIG_JSON: &str = include_str!("../../config/status.json");
const STATE_ROW_ID: f64 = 1.0;
const WRITE_RETRIES: usize = 3;

#[derive(Deserialize)]
struct StateRow {
    state_json: String,
}

#[derive(Deserialize)]
struct ZoneResponse {
    success: bool,
    #[serde(default)]
    errors: Vec<ApiError>,
    #[serde(default)]
    result: Vec<Zone>,
}

#[derive(Deserialize)]
struct Zone {
    id: String,
    name: String,
}

#[derive(Deserialize)]
struct CertificatePacksResponse {
    success: bool,
    #[serde(default)]
    errors: Vec<ApiError>,
    #[serde(default)]
    result: Vec<CertificatePack>,
    result_info: Option<ResultInfo>,
}

#[derive(Deserialize)]
struct ApiError {
    message: Option<String>,
}

#[derive(Deserialize)]
struct ResultInfo {
    total_pages: Option<u32>,
}

#[derive(Deserialize)]
struct CertificatePack {
    hosts: Option<Vec<String>>,
    status: Option<String>,
    certificates: Option<Vec<EdgeCertificate>>,
}

#[derive(Deserialize)]
struct EdgeCertificate {
    hosts: Option<Vec<String>>,
    status: Option<String>,
    expires_on: Option<String>,
}

#[derive(Clone)]
struct ActiveCertificate {
    hosts: Vec<String>,
    expires_at_ms: i64,
}

#[derive(Serialize)]
struct ApprisePayload<'a> {
    urls: &'a str,
    title: String,
    body: String,
    #[serde(rename = "type")]
    kind: &'static str,
    format: &'static str,
}

#[event(scheduled)]
pub async fn scheduled(_event: ScheduledEvent, env: Env, _context: ScheduleContext) {
    if let Err(error) = run_scheduled_check(env).await {
        console_error!("scheduled monitor failed: {}", error);
        panic!("scheduled monitor failed");
    }
}

async fn run_scheduled_check(env: Env) -> Result<()> {
    let config: Config = serde_json::from_str(CONFIG_JSON)
        .map_err(|error| worker::Error::RustError(format!("invalid status config: {error}")))?;
    let location = worker_location().await.unwrap_or_else(|| "UNK".to_string());
    let now = now_seconds();
    let db = env.d1("DB")?;
    let mut state = read_state(&db).await?;
    let had_state = state.last_update > 0;
    let monitors_missing_data = config.monitors.iter().any(|monitor| {
        !state.incident.contains_key(&monitor.id)
            || !state.latency.contains_key(&monitor.id)
            || (monitor.certificate_expiry_warning_days.is_some()
                && !state.certificates.contains_key(&monitor.id))
    });
    state.overall_up = 0;
    state.overall_down = 0;
    let mut status_changed = false;
    let mut notification_state_changed = false;
    let mut certificate_cache = std::collections::BTreeMap::new();

    for monitor in &config.monitors {
        let result = check_monitor(monitor, &env, &mut certificate_cache).await;
        if result.up {
            state.overall_up += 1;
        } else {
            state.overall_down += 1;
        }

        let changed = state.apply_result(monitor, result.clone(), &location, now);
        status_changed |= changed;
        notification_state_changed |=
            notify_if_configured(&config, monitor, &result, &mut state, &env, now).await;
        console_log!(
            "monitor check complete: id={}, up={}, latency_ms={}",
            monitor.id,
            result.up,
            result.ping
        );
    }

    let cooldown = config.state_write_cooldown_minutes.max(0) * 60 - 10;
    let should_write = status_changed
        || notification_state_changed
        || monitors_missing_data
        || !had_state
        || now - state.last_update >= cooldown.max(0);
    if should_write {
        state.last_update = now;
        write_state(&db, &state).await?;
    }
    console_log!(
        "scheduled check finished: colo={}, up={}, down={}, wrote_state={}",
        location,
        state.overall_up,
        state.overall_down,
        should_write
    );
    Ok(())
}

async fn read_state(db: &worker::D1Database) -> Result<MonitorState> {
    let row = db
        .prepare("SELECT state_json FROM status WHERE id = ?1")
        .bind(&[JsValue::from_f64(STATE_ROW_ID)])?
        .first::<StateRow>(None)
        .await?;
    match row {
        Some(row) => serde_json::from_str(&row.state_json)
            .map_err(|error| worker::Error::RustError(format!("invalid D1 state JSON: {error}"))),
        None => Ok(MonitorState::initial()),
    }
}

async fn write_state(db: &worker::D1Database, state: &MonitorState) -> Result<()> {
    let serialized = serde_json::to_string(state)
        .map_err(|error| worker::Error::RustError(format!("could not serialize state: {error}")))?;
    let mut last_error = None;
    for attempt in 0..WRITE_RETRIES {
        let result = db
            .prepare(
                "INSERT INTO status (id, state_json, updated_at) VALUES (?1, ?2, ?3) \
                 ON CONFLICT(id) DO UPDATE SET state_json = excluded.state_json, updated_at = excluded.updated_at \
                 WHERE excluded.updated_at > status.updated_at",
            )
            .bind(&[
                JsValue::from_f64(STATE_ROW_ID),
                JsValue::from_str(&serialized),
                JsValue::from_f64(state.last_update as f64),
            ])?
            .run()
            .await;
        match result {
            Ok(_) => return Ok(()),
            Err(error) => {
                console_error!(
                    "D1 status write failed (attempt {}): {}",
                    attempt + 1,
                    error
                );
                last_error = Some(error);
                if attempt + 1 < WRITE_RETRIES {
                    Delay::from(Duration::from_millis(150 * (1 << attempt))).await;
                }
            }
        }
    }
    Err(last_error.expect("at least one write attempt"))
}

async fn check_monitor(
    monitor: &MonitorConfig,
    env: &Env,
    certificate_cache: &mut std::collections::BTreeMap<
        String,
        std::result::Result<Vec<ActiveCertificate>, String>,
    >,
) -> MonitorResult {
    let mut result = match monitor.method.as_str() {
        "TCP_PING" => check_tcp(monitor).await,
        "SSL_CERT" => MonitorResult::down(0, "TLS-only monitor requires certificate metadata"),
        method if is_http_method(method) => check_http(monitor).await,
        _ => MonitorResult::down(0, "Unsupported monitor method"),
    };

    if monitor.certificate_expiry_warning_days.is_some() {
        let certificate = check_edge_certificate(monitor, env, certificate_cache).await;
        if monitor.method == "SSL_CERT" {
            result.up = certificate.status == CertificateStatus::Valid
                || certificate.status == CertificateStatus::Warning;
            result.error = certificate.error.clone().unwrap_or_default();
        }
        result.certificate = Some(certificate);
    }
    result
}

fn is_http_method(method: &str) -> bool {
    matches!(
        method,
        "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS"
    )
}

async fn check_http(monitor: &MonitorConfig) -> MonitorResult {
    let started = now_millis();
    let headers = Headers::new();
    for (name, value) in &monitor.headers {
        if let Err(error) = headers.set(name, value) {
            return MonitorResult::down(0, format!("Invalid request header: {error}"));
        }
    }
    let mut init = RequestInit::new();
    init.with_method(Method::from(monitor.method.clone()))
        .with_headers(headers)
        .with_cache(CacheMode::NoStore);
    if let Some(body) = &monitor.body {
        init.with_body(Some(JsValue::from_str(body)));
    }
    let request = match Request::new_with_init(&monitor.target, &init) {
        Ok(request) => request,
        Err(error) => return MonitorResult::down(0, format!("Invalid monitor request: {error}")),
    };
    let controller = AbortController::default();
    let signal = controller.signal();
    let request_future = async move {
        let mut response = Fetch::Request(request).send_with_signal(&signal).await?;
        let status = response.status_code();
        let body =
            if monitor.response_keyword.is_some() || monitor.response_forbidden_keyword.is_some() {
                response.text().await.unwrap_or_default()
            } else {
                String::new()
            };
        Ok::<_, worker::Error>((status, body))
    }
    .fuse();
    futures_util::pin_mut!(request_future);
    let timer = Delay::from(Duration::from_millis(monitor.timeout_ms() as u64)).fuse();
    futures_util::pin_mut!(timer);
    let (status, body) = match select(request_future, timer).await {
        Either::Left((Ok(response), _)) => response,
        Either::Left((Err(error), _)) => {
            return MonitorResult::down(elapsed_millis(started), format!("Request failed: {error}"))
        }
        Either::Right((_, _)) => {
            controller.abort();
            return MonitorResult::down(
                monitor.timeout_ms(),
                format!("Timeout after {}ms", monitor.timeout_ms()),
            );
        }
    };
    let ping = elapsed_millis(started);
    let accepted = monitor
        .expected_codes
        .as_ref()
        .map(|codes| codes.contains(&status))
        .unwrap_or((200..=299).contains(&status));
    if !accepted {
        let expected = monitor
            .expected_codes
            .as_ref()
            .map(|codes| serde_json::to_string(codes).unwrap_or_default())
            .unwrap_or_else(|| "2xx".to_string());
        return MonitorResult::down(ping, format!("Expected codes: {expected}, Got: {status}"));
    }
    if let Some(keyword) = &monitor.response_keyword {
        if !body.contains(keyword) {
            return MonitorResult::down(
                ping,
                "HTTP response does not contain the configured keyword",
            );
        }
    }
    if monitor
        .response_forbidden_keyword
        .as_ref()
        .is_some_and(|keyword| body.contains(keyword))
    {
        return MonitorResult::down(
            ping,
            "HTTP response contains the configured forbidden keyword",
        );
    }
    MonitorResult::up(ping)
}

async fn check_tcp(monitor: &MonitorConfig) -> MonitorResult {
    let (host, port) = match parse_host_port(&monitor.target) {
        Some(result) => result,
        None => return MonitorResult::down(0, "TCP target must be a hostname and port"),
    };
    let mut socket = match Socket::builder()
        .secure_transport(SecureTransport::Off)
        .connect(host, port)
    {
        Ok(socket) => socket,
        Err(error) => return MonitorResult::down(0, format!("TCP connection failed: {error}")),
    };
    let started = now_millis();
    let open_result = {
        let opened = socket.opened().fuse();
        futures_util::pin_mut!(opened);
        let timer = Delay::from(Duration::from_millis(monitor.timeout_ms() as u64)).fuse();
        futures_util::pin_mut!(timer);
        match select(opened, timer).await {
            Either::Left((Ok(_info), _)) => Ok(elapsed_millis(started)),
            Either::Left((Err(error), _)) => Err(format!("TCP connection failed: {error}")),
            Either::Right((_, _pending_open)) => {
                Err(format!("Timeout after {}ms", monitor.timeout_ms()))
            }
        }
    };
    let _ = socket.close().await;
    match open_result {
        Ok(ping) => MonitorResult::up(ping),
        Err(error) if error.starts_with("Timeout") => {
            MonitorResult::down(monitor.timeout_ms(), error)
        }
        Err(error) => MonitorResult::down(elapsed_millis(started), error),
    }
}

fn parse_host_port(target: &str) -> Option<(String, u16)> {
    let (host, port) = if let Some(without_brackets) = target.strip_prefix('[') {
        let (host, remainder) = without_brackets.split_once(']')?;
        let port = remainder.strip_prefix(':')?.parse::<u16>().ok()?;
        (host, port)
    } else {
        let (host, port) = target.rsplit_once(':')?;
        if host.contains(':') {
            return None;
        }
        (host, port.parse::<u16>().ok()?)
    };
    if host.is_empty() || port == 0 {
        None
    } else {
        Some((host.to_string(), port))
    }
}

async fn check_edge_certificate(
    monitor: &MonitorConfig,
    env: &Env,
    certificate_cache: &mut std::collections::BTreeMap<
        String,
        std::result::Result<Vec<ActiveCertificate>, String>,
    >,
) -> CertificateCheck {
    let checked_at = now_seconds();
    let unavailable = |message: String| CertificateCheck {
        status: CertificateStatus::Unavailable,
        checked_at,
        expires_at: None,
        days_remaining: None,
        error: Some(message),
    };
    let token = match env.secret("CLOUDFLARE_API_TOKEN") {
        Ok(secret) => secret.to_string(),
        Err(_) => {
            return unavailable(
                "Certificate check requires the CLOUDFLARE_API_TOKEN Worker secret".into(),
            )
        }
    };
    let zone_name = match monitor.certificate_zone_name.as_deref() {
        Some(zone) if !zone.is_empty() => zone,
        _ => return unavailable("certificateZoneName is not set for this monitor".into()),
    };
    if !certificate_cache.contains_key(zone_name) {
        certificate_cache.insert(
            zone_name.to_string(),
            fetch_zone_certificates(zone_name, &token, monitor.timeout_ms()).await,
        );
    }
    let certificates = match certificate_cache.get(zone_name) {
        Some(Ok(certificates)) => certificates,
        Some(Err(error)) => return unavailable(error.clone()),
        None => return unavailable("Certificate lookup was not cached".into()),
    };
    let hostname = match worker::Url::parse(&monitor.target)
        .ok()
        .and_then(|url| url.host_str().map(str::to_string))
    {
        Some(hostname) => hostname,
        None => return unavailable("Monitor target must be a valid URL for TLS checks".into()),
    };
    match certificates
        .iter()
        .filter(|certificate| {
            certificate
                .hosts
                .iter()
                .any(|host| host_matches(host, &hostname))
        })
        .map(|certificate| certificate.expires_at_ms)
        .min()
    {
        Some(expires_at_ms) => {
            let expires_at = expires_at_ms / 1000;
            let days_remaining = ((expires_at_ms - now_millis() as i64) as f64
                / (24.0 * 60.0 * 60.0 * 1000.0))
                .ceil() as i64;
            let warning_days = monitor.certificate_expiry_warning_days.unwrap_or(30).max(0);
            let status = if days_remaining <= warning_days {
                CertificateStatus::Warning
            } else {
                CertificateStatus::Valid
            };
            CertificateCheck {
                status,
                checked_at,
                expires_at: Some(expires_at),
                days_remaining: Some(days_remaining),
                error: (status == CertificateStatus::Warning).then(|| {
                    format!("Cloudflare edge certificate expires in {days_remaining} days")
                }),
            }
        }
        None => unavailable("No active Cloudflare edge certificate matched this hostname".into()),
    }
}

async fn fetch_zone_certificates(
    zone_name: &str,
    token: &str,
    timeout_ms: u32,
) -> std::result::Result<Vec<ActiveCertificate>, String> {
    let zone_url = format!(
        "https://api.cloudflare.com/client/v4/zones?name={}&per_page=1",
        url_encode(zone_name)
    );
    let zones: ZoneResponse = cloudflare_api_get(&zone_url, token, timeout_ms).await?;
    if !zones.success {
        return Err(api_error(
            &zones.errors,
            "Cloudflare Zones API request failed",
        ));
    }
    let zone = zones
        .result
        .iter()
        .find(|zone| zone.name == zone_name)
        .ok_or_else(|| format!("Cloudflare zone {zone_name} was not found"))?;

    let mut certificates = Vec::new();
    for page in 1..=20 {
        let url = format!(
            "https://api.cloudflare.com/client/v4/zones/{}/ssl/certificate_packs?status=all&per_page=50&page={page}",
            url_encode(&zone.id)
        );
        let packs: CertificatePacksResponse = cloudflare_api_get(&url, token, timeout_ms).await?;
        if !packs.success {
            return Err(api_error(
                &packs.errors,
                "Cloudflare certificate API request failed",
            ));
        }
        for pack in &packs.result {
            for certificate in pack.certificates.as_deref().unwrap_or_default() {
                let hosts = certificate
                    .hosts
                    .as_deref()
                    .filter(|hosts| !hosts.is_empty())
                    .or(pack.hosts.as_deref())
                    .unwrap_or_default();
                let status = certificate.status.as_deref().or(pack.status.as_deref());
                if status != Some("active") {
                    continue;
                }
                if let Some(expiry) = certificate.expires_on.as_deref().and_then(parse_rfc3339_ms) {
                    certificates.push(ActiveCertificate {
                        hosts: hosts.to_vec(),
                        expires_at_ms: expiry,
                    });
                }
            }
        }
        let total_pages = packs
            .result_info
            .and_then(|info| info.total_pages)
            .unwrap_or(page);
        if page >= total_pages || packs.result.len() < 50 {
            break;
        }
    }
    Ok(certificates)
}

async fn cloudflare_api_get<T: for<'de> Deserialize<'de>>(
    url: &str,
    token: &str,
    timeout_ms: u32,
) -> std::result::Result<T, String> {
    let headers = Headers::new();
    headers
        .set("Authorization", &format!("Bearer {token}"))
        .map_err(|_| "Invalid API authorization header".to_string())?;
    headers
        .set("Accept", "application/json")
        .map_err(|_| "Invalid API accept header".to_string())?;
    let mut init = RequestInit::new();
    init.with_headers(headers).with_cache(CacheMode::NoStore);
    let request = Request::new_with_init(url, &init)
        .map_err(|_| "Could not create Cloudflare API request".to_string())?;
    let controller = AbortController::default();
    let signal = controller.signal();
    let future = async move {
        let mut response = Fetch::Request(request)
            .send_with_signal(&signal)
            .await
            .map_err(|_| "Cloudflare API request failed".to_string())?;
        let status = response.status_code();
        if !(200..=299).contains(&status) {
            return Err(format!("Cloudflare API returned HTTP {status}"));
        }
        response
            .json::<T>()
            .await
            .map_err(|_| "Cloudflare API returned invalid JSON".to_string())
    }
    .fuse();
    futures_util::pin_mut!(future);
    let timer = Delay::from(Duration::from_millis(timeout_ms as u64)).fuse();
    futures_util::pin_mut!(timer);
    match select(future, timer).await {
        Either::Left((response, _)) => response,
        Either::Right((_, _)) => {
            controller.abort();
            Err(format!(
                "Cloudflare API request timed out after {timeout_ms}ms"
            ))
        }
    }
}

fn api_error(errors: &[ApiError], fallback: &str) -> String {
    let messages: Vec<_> = errors
        .iter()
        .filter_map(|error| error.message.as_deref())
        .collect();
    if messages.is_empty() {
        fallback.into()
    } else {
        messages.join("; ")
    }
}

fn host_matches(pattern: &str, hostname: &str) -> bool {
    if pattern == hostname {
        return true;
    }
    pattern
        .strip_prefix("*.")
        .map(|suffix| hostname.ends_with(&format!(".{suffix}")) && hostname != suffix)
        .unwrap_or(false)
}

fn parse_rfc3339_ms(value: &str) -> Option<i64> {
    let date = worker::Date::new(worker::DateInit::String(value.to_string()));
    let timestamp = date.as_millis() as i64;
    (timestamp > 0).then_some(timestamp)
}

fn url_encode(value: &str) -> String {
    value
        .bytes()
        .map(|byte| {
            if byte.is_ascii_alphanumeric() || b"-_.~".contains(&byte) {
                (byte as char).to_string()
            } else {
                format!("%{byte:02X}")
            }
        })
        .collect()
}

async fn worker_location() -> Option<String> {
    let mut response = Fetch::Url("https://cloudflare.com/cdn-cgi/trace".parse().ok()?)
        .send()
        .await
        .ok()?;
    let body = response.text().await.ok()?;
    body.lines()
        .find_map(|line| line.strip_prefix("colo=").map(str::to_string))
}

async fn notify_if_configured(
    config: &Config,
    monitor: &MonitorConfig,
    result: &MonitorResult,
    state: &mut MonitorState,
    env: &Env,
    now: i64,
) -> bool {
    let notified_start = state.notified_incidents.get(&monitor.id).copied();
    let suppressed = config.notification.as_ref().is_some_and(|notification| {
        notification
            .skip_notification_ids
            .iter()
            .any(|id| id == &monitor.id)
    }) || config
        .maintenances
        .iter()
        .any(|window| window.active_at(now) && window.applies_to(&monitor.id));

    if result.up && suppressed {
        return state.notified_incidents.remove(&monitor.id).is_some();
    }
    if suppressed {
        return false;
    }
    let Some(notification) = config.notification.as_ref() else {
        return false;
    };
    let Some(server) = notification.apprise_api_server.as_deref() else {
        return false;
    };
    let Ok(recipient) = env.secret("APPRISE_RECIPIENT_URL") else {
        return false;
    };
    if result.up {
        let Some(incident_start) = notified_start else {
            return false;
        };
        let outage_seconds = (now - incident_start).max(0);
        let payload = ApprisePayload {
            urls: &recipient.to_string(),
            title: format!("✅ {} is up", monitor.name),
            body: format!(
                "The service recovered after {} minutes.",
                outage_seconds / 60
            ),
            kind: "warning",
            format: "text",
        };
        if send_apprise(server, &payload).await.is_ok() {
            state.notified_incidents.remove(&monitor.id);
            true
        } else {
            false
        }
    } else {
        let incident_start = state
            .incident
            .get(&monitor.id)
            .and_then(|history| history.last())
            .and_then(|incident| incident.start.first())
            .copied()
            .unwrap_or(now);
        if notified_start == Some(incident_start) {
            return false;
        }
        let outage_seconds = (now - incident_start).max(0);
        let grace_seconds = notification.grace_period.unwrap_or(0).max(0) * 60;
        if outage_seconds < grace_seconds {
            return false;
        }
        let payload = ApprisePayload {
            urls: &recipient.to_string(),
            title: format!("🔴 {} is down", monitor.name),
            body: format!("The service is unavailable: {}", result.error),
            kind: "warning",
            format: "text",
        };
        if send_apprise(server, &payload).await.is_ok() {
            state
                .notified_incidents
                .insert(monitor.id.clone(), incident_start);
            true
        } else {
            false
        }
    }
}

async fn send_apprise(server: &str, payload: &ApprisePayload<'_>) -> Result<()> {
    let headers = Headers::new();
    headers.set("Content-Type", "application/json")?;
    let mut init = RequestInit::new();
    init.with_method(Method::Post)
        .with_headers(headers)
        .with_body(Some(JsValue::from_str(&serde_json::to_string(payload)?)));
    let request = Request::new_with_init(server, &init)?;
    let controller = AbortController::default();
    let signal = controller.signal();
    let fetch = Fetch::Request(request);
    let future = fetch.send_with_signal(&signal).fuse();
    futures_util::pin_mut!(future);
    let timer = Delay::from(Duration::from_secs(5)).fuse();
    futures_util::pin_mut!(timer);
    match select(future, timer).await {
        Either::Left((Ok(response), _)) if (200..=299).contains(&response.status_code()) => Ok(()),
        Either::Left((Ok(response), _)) => Err(worker::Error::RustError(format!(
            "Apprise returned HTTP {}",
            response.status_code()
        ))),
        Either::Left((Err(error), _)) => Err(error),
        Either::Right((_, _)) => {
            controller.abort();
            Err(worker::Error::RustError("Apprise request timed out".into()))
        }
    }
}

#[cfg(test)]
fn parse_rfc3339_ms_for_tests(value: &str) -> Option<i64> {
    let digits: String = value
        .chars()
        .filter(|character| character.is_ascii_digit())
        .collect();
    if digits.len() < 14 {
        return None;
    }
    let year = digits[0..4].parse::<i64>().ok()?;
    let month = digits[4..6].parse::<i64>().ok()?;
    let day = digits[6..8].parse::<i64>().ok()?;
    let hour = digits[8..10].parse::<i64>().ok()?;
    let minute = digits[10..12].parse::<i64>().ok()?;
    let second = digits[12..14].parse::<i64>().ok()?;
    let days = days_from_civil(year, month, day);
    Some((days * 86_400 + hour * 3600 + minute * 60 + second) * 1000)
}

#[cfg(test)]
fn days_from_civil(year: i64, month: i64, day: i64) -> i64 {
    let year = year - i64::from(month <= 2);
    let era = year.div_euclid(400);
    let year_of_era = year - era * 400;
    let month = month + if month > 2 { -3 } else { 9 };
    let day_of_year = (153 * month + 2) / 5 + day - 1;
    let day_of_era = year_of_era * 365 + year_of_era / 4 - year_of_era / 100 + day_of_year;
    era * 146_097 + day_of_era - 719_468
}

fn now_seconds() -> i64 {
    (worker::Date::now().as_millis() / 1000) as i64
}

fn now_millis() -> u64 {
    worker::Date::now().as_millis()
}

fn elapsed_millis(started: u64) -> u32 {
    now_millis().saturating_sub(started).min(u32::MAX as u64) as u32
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checked_in_monitor_config_has_no_notifications_or_secrets() {
        let config: Config = serde_json::from_str(CONFIG_JSON).unwrap();
        assert_eq!(config.monitors.len(), 8);
        assert!(config.notification.is_none());
        let serialized = serde_json::to_string(&config).unwrap();
        assert!(!serialized.contains("APPRISE_RECIPIENT_URL"));
        assert!(!serialized.contains("CLOUDFLARE_API_TOKEN"));
    }

    #[test]
    fn validates_http_methods_and_parses_tcp_targets() {
        assert!(is_http_method("GET"));
        assert!(!is_http_method("TRACE"));
        assert_eq!(
            parse_host_port("example.com:443"),
            Some(("example.com".into(), 443))
        );
        assert_eq!(
            parse_host_port("[2001:db8::1]:443"),
            Some(("2001:db8::1".into(), 443))
        );
        assert_eq!(parse_host_port("example.com"), None);
    }

    #[test]
    fn matches_exact_and_wildcard_certificate_hosts_without_matching_apex() {
        assert!(host_matches("service.example.test", "service.example.test"));
        assert!(host_matches("*.example.test", "service.example.test"));
        assert!(!host_matches("*.example.test", "example.test"));
        assert!(!host_matches("example.test", "evil-example.test"));
    }

    #[test]
    fn percent_encodes_api_path_and_query_values() {
        assert_eq!(url_encode("zone id/one"), "zone%20id%2Fone");
    }

    #[test]
    fn parses_utc_certificate_expiry_dates() {
        assert_eq!(
            parse_rfc3339_ms_for_tests("1970-01-01T00:00:01Z"),
            Some(1000)
        );
        assert!(parse_rfc3339_ms_for_tests("bad date").is_none());
    }
}
