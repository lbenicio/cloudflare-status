pub(crate) fn now_seconds() -> i64 {
    (worker::Date::now().as_millis() / 1000) as i64
}

pub(crate) fn now_millis() -> u64 {
    worker::Date::now().as_millis()
}

pub(crate) fn elapsed_millis(started: u64) -> u32 {
    now_millis().saturating_sub(started).min(u32::MAX as u64) as u32
}
