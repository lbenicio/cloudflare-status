use serde::Deserialize;
use status_core::MonitorState;
use std::time::Duration;
use wasm_bindgen::JsValue;
use worker::{console_error, Delay, Result};

const STATE_ROW_ID: f64 = 1.0;
const WRITE_RETRIES: usize = 3;

#[derive(Deserialize)]
struct StateRow {
    state_json: String,
}

pub(super) async fn read_state(db: &worker::D1Database) -> Result<MonitorState> {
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

pub(super) async fn write_state(db: &worker::D1Database, state: &MonitorState) -> Result<()> {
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
