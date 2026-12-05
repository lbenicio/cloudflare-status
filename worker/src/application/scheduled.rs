use crate::CONFIG_JSON;
use status_core::Config;
use worker::{console_log, Env, Result};

pub(crate) async fn run_scheduled_check(env: Env) -> Result<()> {
    let config: Config = serde_json::from_str(CONFIG_JSON)
        .map_err(|error| worker::Error::RustError(format!("invalid status config: {error}")))?;
    let location = crate::adapters::cloudflare::notifications::worker_location()
        .await
        .unwrap_or_else(|| "UNK".to_string());
    let now = crate::adapters::cloudflare::time::now_seconds();
    let db = env.d1("DB")?;
    let mut state = crate::adapters::cloudflare::storage::read_state(&db).await?;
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
        let result = crate::adapters::cloudflare::monitoring::check_monitor(
            monitor,
            &env,
            &mut certificate_cache,
        )
        .await;
        if result.up {
            state.overall_up += 1;
        } else {
            state.overall_down += 1;
        }

        let changed = state.apply_result(monitor, result.clone(), &location, now);
        status_changed |= changed;
        notification_state_changed |=
            crate::adapters::cloudflare::notifications::notify_if_configured(
                &config, monitor, &result, &mut state, &env, now,
            )
            .await;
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
        crate::adapters::cloudflare::storage::write_state(&db, &state).await?;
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
