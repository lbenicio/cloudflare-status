use super::{escape_into, Incident, DAY};

pub(super) fn uptime_percent(incidents: &[Incident], now: i64) -> Option<f64> {
    let first = incidents.first()?.start.first().copied()?;
    let monitored = (now - first).max(1) as f64;
    let down = incidents
        .iter()
        .map(|incident| {
            (incident.end.unwrap_or(now).min(now) - incident.start.first().copied().unwrap_or(now))
                .max(0) as f64
        })
        .sum::<f64>();
    Some(((monitored - down) / monitored * 100.0).clamp(0.0, 100.0))
}

pub(super) fn render_history(
    html: &mut String,
    monitor_name: &str,
    incidents: &[Incident],
    now: i64,
) {
    let today = now.div_euclid(DAY) * DAY;
    let monitored_from = incidents
        .first()
        .and_then(|item| item.start.first())
        .copied()
        .unwrap_or(now);
    html.push_str("<div class=\"history-heading\"><span>90-day history</span><span><span>90 days ago</span><span>Today</span></span></div><div class=\"history-bars\" role=\"img\" aria-label=\"");
    escape_into(html, monitor_name);
    html.push_str(" 90-day uptime history\">");
    for ago in (0..90).rev() {
        let start = today - ago * DAY;
        let end = start + DAY;
        let monitored = overlap(start, end, monitored_from, now);
        let mut down = 0;
        for incident in incidents {
            let start_at = incident.start.first().copied().unwrap_or(now);
            let end_at = incident.end.unwrap_or(now);
            down += overlap(start, end, start_at, end_at);
        }
        let percent = if monitored == 0 {
            None
        } else {
            Some(((monitored - down).max(0) as f64 / monitored as f64 * 100.0).clamp(0.0, 100.0))
        };
        let label = format!(
            "{}: {}",
            format_date(start),
            percent
                .map(|value| format!("{value:.2}% uptime"))
                .unwrap_or_else(|| "no data".into())
        );
        let status = match percent {
            Some(value) if value >= 99.999 => "good",
            Some(value) if value > 0.0 => "partial",
            Some(_) => "bad",
            None => "empty",
        };
        html.push_str("<span class=\"day-bar\" data-state=\"");
        html.push_str(status);
        html.push_str("\" title=\"");
        escape_into(html, &label);
        html.push_str("\" aria-label=\"");
        escape_into(html, &label);
        html.push_str("\"></span>");
    }
    html.push_str("</div>");
}

pub(super) fn overlap(start_a: i64, end_a: i64, start_b: i64, end_b: i64) -> i64 {
    (end_a.min(end_b) - start_a.max(start_b)).max(0)
}

pub(super) fn format_date(timestamp: i64) -> String {
    let z = timestamp.div_euclid(DAY) + 719_468;
    let era = if z >= 0 { z } else { z - 146_096 }.div_euclid(146_097);
    let day_of_era = z - era * 146_097;
    let year_of_era =
        (day_of_era - day_of_era / 1_460 + day_of_era / 36_524 - day_of_era / 146_096) / 365;
    let mut year = year_of_era + era * 400;
    let day_of_year = day_of_era - (365 * year_of_era + year_of_era / 4 - year_of_era / 100);
    let month_prime = (5 * day_of_year + 2) / 153;
    let day = day_of_year - (153 * month_prime + 2) / 5 + 1;
    let month = month_prime + if month_prime < 10 { 3 } else { -9 };
    year += i64::from(month <= 2);
    format!("{year:04}-{month:02}-{day:02}")
}

pub(super) fn format_relative_time(timestamp: i64, now: i64) -> String {
    let minutes = (now - timestamp).max(0) / 60;
    if minutes < 1 {
        "just now".into()
    } else if minutes < 60 {
        format!("{minutes} min ago")
    } else if minutes < 24 * 60 {
        format!("{} hr ago", minutes / 60)
    } else {
        format!("{} days ago", minutes / (24 * 60))
    }
}
