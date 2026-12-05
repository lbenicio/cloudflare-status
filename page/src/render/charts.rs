use super::{escape_into, CertificateStatus, LatencyRecord};
use std::fmt::Write as _;

pub(super) fn render_latency(html: &mut String, records: &[LatencyRecord]) {
    html.push_str("<div class=\"latency-heading\"><span>Response time</span><span>Recent 12 hours</span></div>");
    if records.is_empty() {
        html.push_str("<p class=\"latency-empty\">No response time data available.</p>");
        return;
    }
    let max = records
        .iter()
        .map(|record| record.ping)
        .max()
        .unwrap_or(1)
        .max(1) as f64;
    let points = records
        .iter()
        .enumerate()
        .map(|(index, record)| {
            let x = if records.len() == 1 {
                0.0
            } else {
                index as f64 * 100.0 / (records.len() - 1) as f64
            };
            let y = 38.0 - (record.ping as f64 / max * 32.0);
            format!("{x:.2},{y:.2}")
        })
        .collect::<Vec<_>>()
        .join(" ");
    let last = records.last().unwrap();
    html.push_str("<div class=\"latency-chart\"><svg viewBox=\"0 0 100 42\" preserveAspectRatio=\"none\" role=\"img\" aria-label=\"");
    let _ = write!(
        html,
        "Response time over the last 12 hours, latest {} milliseconds",
        last.ping
    );
    html.push_str("\"><path class=\"chart-grid\" d=\"M0 6H100 M0 22H100 M0 38H100\"/><polyline class=\"chart-line\" points=\"");
    html.push_str(&points);
    html.push_str("\"/></svg><div class=\"chart-latest\"><strong>");
    let _ = write!(html, "{} ms", last.ping);
    html.push_str("</strong><span>latest · ");
    escape_into(html, &last.loc);
    html.push_str("</span></div></div>");
}

pub(super) fn render_certificate(
    html: &mut String,
    certificate: Option<&status_core::CertificateCheck>,
) {
    let (status, label, detail) = match certificate {
        Some(cert) => match cert.status {
            CertificateStatus::Valid => (
                "valid",
                "TLS",
                cert.days_remaining
                    .map(|days| format!("Certificate valid, expires in {days} days"))
                    .unwrap_or_else(|| "Certificate valid".into()),
            ),
            CertificateStatus::Warning => (
                "warning",
                "TLS",
                cert.days_remaining
                    .map(|days| format!("Certificate expires in {days} days"))
                    .unwrap_or_else(|| "Certificate expiry is approaching".into()),
            ),
            CertificateStatus::Invalid => (
                "invalid",
                "TLS",
                cert.error
                    .clone()
                    .unwrap_or_else(|| "Certificate is invalid".into()),
            ),
            CertificateStatus::Unavailable => (
                "unavailable",
                "TLS",
                cert.error
                    .clone()
                    .unwrap_or_else(|| "Certificate check unavailable".into()),
            ),
        },
        None => ("pending", "TLS", "Certificate check pending".into()),
    };
    html.push_str("<span class=\"certificate\" data-certificate=\"");
    html.push_str(status);
    html.push_str("\" title=\"");
    escape_into(html, &detail);
    html.push_str("\" aria-label=\"");
    escape_into(html, &detail);
    html.push_str("\">");
    html.push_str(label);
    html.push_str("</span>");
}
