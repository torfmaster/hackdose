use chrono::{DateTime, Local, NaiveDateTime, TimeZone, Utc};

/// Timeframe in milliseconds since the epoch
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Span {
    pub from: i64,
    pub to: i64,
}

impl Span {
    pub fn new(a: i64, b: i64) -> Self {
        Span {
            from: a.min(b),
            to: a.max(b),
        }
    }

    pub fn last(millis: i64) -> Self {
        let now = Utc::now().timestamp_millis();
        Span::new(now - millis, now)
    }

    pub fn millis(&self) -> i64 {
        self.to - self.from
    }
}

fn local(millis: i64) -> DateTime<Local> {
    Local
        .timestamp_millis_opt(millis)
        .earliest()
        .unwrap_or_default()
}

pub fn format_local(millis: i64, format: &str) -> String {
    local(millis).format(format).to_string()
}

/// Value of an `<input type="datetime-local">`
pub fn to_input(millis: i64) -> String {
    format_local(millis, "%Y-%m-%dT%H:%M:%S")
}

pub fn from_input(value: &str) -> Option<i64> {
    // Browsers omit the seconds if they are zero
    let naive = NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M:%S")
        .or_else(|_| NaiveDateTime::parse_from_str(value, "%Y-%m-%dT%H:%M"))
        .ok()?;
    Some(
        Local
            .from_local_datetime(&naive)
            .earliest()?
            .timestamp_millis(),
    )
}

pub fn format_duration(millis: i64) -> String {
    let seconds = millis / 1000;
    let (days, hours, minutes) = (seconds / 86400, seconds / 3600 % 24, seconds / 60 % 60);
    match (days, hours, minutes) {
        (0, 0, 0) => format!("{seconds} s"),
        (0, 0, m) => format!("{m} min {} s", seconds % 60),
        (0, h, m) => format!("{h} h {m} min"),
        (d, h, _) => format!("{d} d {h} h"),
    }
}

/// Round local times at which the time axis is labelled
pub fn time_ticks(span: Span, max_ticks: usize) -> Vec<i64> {
    const MINUTE: i64 = 60_000;
    const HOUR: i64 = 60 * MINUTE;
    let step = [
        MINUTE / 6,
        MINUTE,
        2 * MINUTE,
        5 * MINUTE,
        10 * MINUTE,
        15 * MINUTE,
        30 * MINUTE,
        HOUR,
        2 * HOUR,
        3 * HOUR,
        6 * HOUR,
        12 * HOUR,
        24 * HOUR,
    ]
    .into_iter()
    .find(|step| span.millis() / step <= max_ticks as i64)
    .unwrap_or(48 * HOUR);
    let offset = local(span.from).offset().local_minus_utc() as i64 * 1000;
    let first = (span.from + offset + step - 1).div_euclid(step) * step - offset;
    (first..=span.to).step_by(step as usize).collect()
}
