use crate::{Config, MonitorConfig};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(super) const NINETY_DAYS: i64 = 90 * 24 * 60 * 60;
const TWELVE_HOURS: i64 = 12 * 60 * 60;

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CertificateCheck {
    pub status: CertificateStatus,
    pub checked_at: i64,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub expires_at: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub days_remaining: Option<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub enum CertificateStatus {
    Valid,
    Warning,
    Invalid,
    Unavailable,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorState {
    #[serde(default)]
    pub version: u32,
    #[serde(default)]
    pub last_update: i64,
    #[serde(default)]
    pub overall_up: u32,
    #[serde(default)]
    pub overall_down: u32,
    #[serde(default)]
    pub incident: BTreeMap<String, Vec<Incident>>,
    #[serde(default)]
    pub certificates: BTreeMap<String, CertificateCheck>,
    #[serde(default)]
    pub notified_incidents: BTreeMap<String, i64>,
    #[serde(default)]
    pub latency: BTreeMap<String, LatencySeries>,
}

impl MonitorState {
    pub fn initial() -> Self {
        Self {
            version: 1,
            ..Self::default()
        }
    }

    pub fn monitor_is_up(&self, monitor_id: &str) -> Option<bool> {
        self.incident
            .get(monitor_id)
            .and_then(|history| history.last())
            .map(|last| last.end.is_some())
    }

    pub fn apply_result(
        &mut self,
        monitor: &MonitorConfig,
        result: MonitorResult,
        location: &str,
        now: i64,
    ) -> bool {
        if let Some(certificate) = result.certificate.clone() {
            self.certificates.insert(monitor.id.clone(), certificate);
        }

        let history = self.incident.entry(monitor.id.clone()).or_default();
        if history.is_empty() {
            history.push(Incident {
                start: vec![now],
                end: Some(now),
                error: vec!["dummy".to_string()],
            });
        }

        let mut changed = false;
        let latest = history.last_mut().expect("initial incident exists");
        if result.up {
            if latest.end.is_none() {
                latest.end = Some(now);
                changed = true;
            }
        } else if latest.end.is_some() {
            history.push(Incident {
                start: vec![now],
                end: None,
                error: vec![result.error.clone()],
            });
            changed = true;
        } else {
            let current_reason = history
                .last()
                .and_then(|incident| incident.error.last())
                .map(String::as_str)
                .unwrap_or_default();
            if current_reason != result.error {
                let latest = history.last_mut().expect("incident exists");
                latest.start.push(now);
                latest.error.push(result.error.clone());
                changed = true;
            }
        }

        let incidents = self.incident.entry(monitor.id.clone()).or_default();
        incidents.retain(|incident| {
            incident
                .end
                .map(|end| end >= now - NINETY_DAYS)
                .unwrap_or(true)
        });
        if incidents.is_empty()
            || (incidents[0].start.first().copied().unwrap_or(now) > now - NINETY_DAYS
                && incidents[0].error.first().map(String::as_str) != Some("dummy"))
        {
            incidents.insert(
                0,
                Incident {
                    start: vec![now - NINETY_DAYS],
                    end: Some(now - NINETY_DAYS),
                    error: vec!["dummy".to_string()],
                },
            );
        }

        let latency = self.latency.entry(monitor.id.clone()).or_default();
        latency.all.clear();
        latency.recent.push(LatencyRecord {
            loc: location.to_string(),
            ping: result.ping,
            time: now,
        });
        latency
            .recent
            .retain(|record| record.time >= now - TWELVE_HOURS);
        changed
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Incident {
    pub start: Vec<i64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub end: Option<i64>,
    pub error: Vec<String>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
pub struct LatencySeries {
    #[serde(default)]
    pub recent: Vec<LatencyRecord>,
    #[serde(default)]
    pub all: Vec<LatencyRecord>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
pub struct LatencyRecord {
    pub loc: String,
    pub ping: u32,
    pub time: i64,
}

#[derive(Clone, Debug)]
pub struct MonitorResult {
    pub ping: u32,
    pub up: bool,
    pub error: String,
    pub certificate: Option<CertificateCheck>,
}

impl MonitorResult {
    pub fn up(ping: u32) -> Self {
        Self {
            ping,
            up: true,
            error: String::new(),
            certificate: None,
        }
    }

    pub fn down(ping: u32, error: impl Into<String>) -> Self {
        Self {
            ping,
            up: false,
            error: error.into(),
            certificate: None,
        }
    }
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PublicStatus<'a> {
    pub up: u32,
    pub down: u32,
    pub updated_at: i64,
    pub monitors: BTreeMap<&'a str, PublicMonitorStatus<'a>>,
}

#[derive(Serialize)]
pub struct PublicMonitorStatus<'a> {
    pub up: bool,
    pub latency: u32,
    pub location: &'a str,
    pub message: &'a str,
}

impl MonitorState {
    pub fn public_status<'a>(&'a self, config: &'a Config) -> PublicStatus<'a> {
        let mut monitors = BTreeMap::new();
        for monitor in &config.monitors {
            let Some(incident) = self.incident.get(&monitor.id).and_then(|list| list.last()) else {
                continue;
            };
            let Some(latency) = self
                .latency
                .get(&monitor.id)
                .and_then(|series| series.recent.last())
            else {
                continue;
            };
            let is_up = incident.end.is_some();
            let message = if is_up {
                "OK"
            } else {
                incident
                    .error
                    .last()
                    .map(String::as_str)
                    .unwrap_or("Unknown")
            };
            monitors.insert(
                monitor.id.as_str(),
                PublicMonitorStatus {
                    up: is_up,
                    latency: latency.ping,
                    location: latency.loc.as_str(),
                    message,
                },
            );
        }
        PublicStatus {
            up: self.overall_up,
            down: self.overall_down,
            updated_at: self.last_update,
            monitors,
        }
    }
}
