use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    #[serde(default)]
    pub page: PageConfig,
    #[serde(default)]
    pub state_write_cooldown_minutes: i64,
    #[serde(default)]
    pub monitors: Vec<MonitorConfig>,
    #[serde(default)]
    pub notification: Option<NotificationConfig>,
    #[serde(default)]
    pub maintenances: Vec<MaintenanceConfig>,
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageConfig {
    pub title: Option<String>,
    #[serde(default)]
    pub links: Vec<PageLink>,
    #[serde(default)]
    pub group: BTreeMap<String, Vec<String>>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PageLink {
    pub link: String,
    pub label: String,
    #[serde(default)]
    pub highlight: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorConfig {
    pub id: String,
    pub name: String,
    pub method: String,
    pub target: String,
    pub tooltip: Option<String>,
    pub status_page_link: Option<String>,
    #[serde(default)]
    pub hide_latency_chart: bool,
    pub expected_codes: Option<Vec<u16>>,
    pub timeout: Option<u32>,
    pub certificate_expiry_warning_days: Option<i64>,
    pub certificate_zone_name: Option<String>,
    #[serde(default)]
    pub headers: BTreeMap<String, String>,
    pub body: Option<String>,
    pub response_keyword: Option<String>,
    pub response_forbidden_keyword: Option<String>,
}

impl MonitorConfig {
    pub fn timeout_ms(&self) -> u32 {
        self.timeout.unwrap_or(10_000).clamp(1, 60_000)
    }
}

#[derive(Clone, Debug, Default, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct NotificationConfig {
    pub apprise_api_server: Option<String>,
    pub time_zone: Option<String>,
    pub grace_period: Option<i64>,
    #[serde(default)]
    pub skip_notification_ids: Vec<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MaintenanceConfig {
    #[serde(default)]
    pub monitors: Vec<String>,
    pub title: Option<String>,
    pub body: String,
    pub start: i64,
    pub end: Option<i64>,
    pub color: Option<String>,
}

impl MaintenanceConfig {
    pub fn active_at(&self, now: i64) -> bool {
        now >= self.start && self.end.map(|end| now <= end).unwrap_or(true)
    }

    pub fn applies_to(&self, monitor_id: &str) -> bool {
        self.monitors.is_empty() || self.monitors.iter().any(|id| id == monitor_id)
    }
}
