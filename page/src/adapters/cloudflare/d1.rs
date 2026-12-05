use serde::Deserialize;
use status_core::MonitorState;
use worker::{Env, Result};

#[derive(Deserialize)]
struct StateRow {
    state_json: String,
}

pub(crate) async fn load_state(env: &Env) -> Result<Option<MonitorState>> {
    let db = env.d1("DB")?;
    let row = db
        .prepare("SELECT state_json FROM status WHERE id = ?1")
        .bind(&[wasm_bindgen::JsValue::from_f64(1.0)])?
        .first::<StateRow>(None)
        .await?;
    row.map(|row| serde_json::from_str(&row.state_json).map_err(Into::into))
        .transpose()
}
