mod domain;

pub use domain::config::{
    Config, MaintenanceConfig, MonitorConfig, NotificationConfig, PageConfig, PageLink,
};
pub use domain::state::{
    CertificateCheck, CertificateStatus, Incident, LatencyRecord, LatencySeries, MonitorResult,
    MonitorState, PublicMonitorStatus, PublicStatus,
};

#[cfg(test)]
#[path = "domain/tests.rs"]
mod tests;
