use futures_util::future::{select, Either};
use futures_util::FutureExt;
use serde::Deserialize;
use status_core::{CertificateCheck, CertificateStatus, MonitorConfig};
use std::time::Duration;
use worker::{AbortController, CacheMode, Delay, Env, Fetch, Headers, Request, RequestInit};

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
pub(crate) struct ActiveCertificate {
    hosts: Vec<String>,
    expires_at_ms: i64,
}

pub(crate) async fn check_edge_certificate(
    monitor: &MonitorConfig,
    env: &Env,
    certificate_cache: &mut std::collections::BTreeMap<
        String,
        std::result::Result<Vec<ActiveCertificate>, String>,
    >,
) -> CertificateCheck {
    let checked_at = crate::adapters::cloudflare::time::now_seconds();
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
            let days_remaining =
                ((expires_at_ms - crate::adapters::cloudflare::time::now_millis() as i64) as f64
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

pub(crate) fn host_matches(pattern: &str, hostname: &str) -> bool {
    if pattern == hostname {
        return true;
    }
    pattern
        .strip_prefix("*.")
        .map(|suffix| hostname.ends_with(&format!(".{suffix}")) && hostname != suffix)
        .unwrap_or(false)
}

pub(crate) fn parse_rfc3339_ms(value: &str) -> Option<i64> {
    let date = worker::Date::new(worker::DateInit::String(value.to_string()));
    let timestamp = date.as_millis() as i64;
    (timestamp > 0).then_some(timestamp)
}

pub(crate) fn url_encode(value: &str) -> String {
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

#[cfg(test)]
pub(crate) fn parse_rfc3339_ms_for_tests(value: &str) -> Option<i64> {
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
