use crate::adapters::cloudflare::time::{elapsed_millis, now_millis};
use futures_util::future::{select, Either};
use futures_util::FutureExt;
use status_core::{CertificateStatus, MonitorConfig, MonitorResult};
use std::time::Duration;
use wasm_bindgen::JsValue;
use worker::{
    AbortController, CacheMode, Delay, Env, Fetch, Headers, Method, Request, RequestInit,
    SecureTransport, Socket,
};

pub(crate) async fn check_monitor(
    monitor: &MonitorConfig,
    env: &Env,
    certificate_cache: &mut std::collections::BTreeMap<
        String,
        std::result::Result<
            Vec<crate::adapters::cloudflare::certificates::ActiveCertificate>,
            String,
        >,
    >,
) -> MonitorResult {
    let mut result = match monitor.method.as_str() {
        "TCP_PING" => check_tcp(monitor).await,
        "SSL_CERT" => MonitorResult::down(0, "TLS-only monitor requires certificate metadata"),
        method if is_http_method(method) => check_http(monitor).await,
        _ => MonitorResult::down(0, "Unsupported monitor method"),
    };

    if monitor.certificate_expiry_warning_days.is_some() {
        let certificate = crate::adapters::cloudflare::certificates::check_edge_certificate(
            monitor,
            env,
            certificate_cache,
        )
        .await;
        if monitor.method == "SSL_CERT" {
            result.up = certificate.status == CertificateStatus::Valid
                || certificate.status == CertificateStatus::Warning;
            result.error = certificate.error.clone().unwrap_or_default();
        }
        result.certificate = Some(certificate);
    }
    result
}

pub(crate) fn is_http_method(method: &str) -> bool {
    matches!(
        method,
        "GET" | "HEAD" | "POST" | "PUT" | "PATCH" | "DELETE" | "OPTIONS"
    )
}

pub(crate) async fn check_http(monitor: &MonitorConfig) -> MonitorResult {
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

pub(crate) async fn check_tcp(monitor: &MonitorConfig) -> MonitorResult {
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

pub(crate) fn parse_host_port(target: &str) -> Option<(String, u16)> {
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
