pub(crate) fn now_seconds() -> i64 {
    worker::Date::now().as_millis() as i64 / 1000
}
