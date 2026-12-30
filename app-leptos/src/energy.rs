use hackdose_server_shared::DataPoint;

use crate::time::Span;

/// Longer periods without readings are treated as missing data
const MAX_GAP_MILLIS: i64 = 5 * 60 * 1000;
const MILLIS_PER_HOUR: f64 = 3_600_000.0;

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Summary {
    pub import_wh: f64,
    pub export_wh: f64,
    /// Part of the timeframe for which there are readings
    pub covered_millis: i64,
}

impl Summary {
    pub fn net_wh(&self) -> f64 {
        self.import_wh - self.export_wh
    }

    pub fn average_watts(&self) -> Option<f64> {
        (self.covered_millis > 0)
            .then(|| self.net_wh() / (self.covered_millis as f64 / MILLIS_PER_HOUR))
    }
}

fn millis(point: &DataPoint) -> i64 {
    point.date.timestamp_millis()
}

fn is_connected(a: &DataPoint, b: &DataPoint) -> bool {
    (1..=MAX_GAP_MILLIS).contains(&(millis(b) - millis(a)))
}

/// Integrates the power linearly interpolated between the readings. Positive
/// power is drawn from the grid, negative power is fed into it.
pub fn summarize(points: &[DataPoint], span: Span) -> Summary {
    let mut summary = Summary::default();
    for pair in points.windows(2) {
        let (a, b) = (&pair[0], &pair[1]);
        if !is_connected(a, b) {
            continue;
        }
        let (start, end) = (millis(a).max(span.from), millis(b).min(span.to));
        if start >= end {
            continue;
        }
        let slope = (b.value - a.value) as f64 / (millis(b) - millis(a)) as f64;
        let power = |t: i64| a.value as f64 + slope * (t - millis(a)) as f64;
        let (p, q) = (power(start), power(end));
        let hours = (end - start) as f64 / MILLIS_PER_HOUR;

        if p * q >= 0.0 {
            let energy = (p + q) / 2.0 * hours;
            summary.import_wh += energy.max(0.0);
            summary.export_wh += (-energy).max(0.0);
        } else {
            // The line crosses zero: one triangle on each side
            let first = p / 2.0 * hours * (p / (p - q));
            let second = q / 2.0 * hours * (q / (q - p));
            summary.import_wh += first.max(second);
            summary.export_wh -= first.min(second);
        }
        summary.covered_millis += end - start;
    }
    summary
}

/// Readings within the timeframe and the ones directly next to it
pub fn visible(points: &[DataPoint], span: Span) -> &[DataPoint] {
    let start = points.partition_point(|p| millis(p) < span.from);
    let end = points.partition_point(|p| millis(p) <= span.to);
    &points[start.saturating_sub(1)..(end + 1).min(points.len()).max(start)]
}

pub fn nearest(points: &[DataPoint], time: i64) -> Option<&DataPoint> {
    let index = points.partition_point(|p| millis(p) < time);
    points[index.saturating_sub(1)..(index + 1).min(points.len())]
        .iter()
        .min_by_key(|p| (millis(p) - time).abs())
}

/// Splits the readings at gaps and reduces each part to the extreme values per
/// bucket, so that peaks stay visible.
pub fn downsample(points: &[DataPoint], span: Span, buckets: usize) -> Vec<Vec<DataPoint>> {
    let bucket_millis = (span.millis() / buckets.max(1) as i64).max(1);
    points
        .chunk_by(is_connected)
        .map(|part| {
            part.chunk_by(|a, b| millis(a) / bucket_millis == millis(b) / bucket_millis)
                .flat_map(|bucket| {
                    let min = bucket.iter().min_by_key(|p| p.value);
                    let max = bucket.iter().max_by_key(|p| p.value);
                    let mut extremes: Vec<_> = min.into_iter().chain(max).copied().collect();
                    extremes.sort_by_key(millis);
                    extremes.dedup();
                    extremes
                })
                .collect()
        })
        .collect()
}

#[cfg(test)]
mod test {
    use super::*;
    use chrono::DateTime;

    const MINUTE: i64 = 60_000;

    fn points(values: &[(i64, i32)]) -> Vec<DataPoint> {
        values
            .iter()
            .map(|(minute, value)| DataPoint {
                date: DateTime::from_timestamp_millis(minute * MINUTE).unwrap(),
                value: *value,
            })
            .collect()
    }

    fn assert_close(actual: f64, expected: f64) {
        assert!((actual - expected).abs() < 1e-6, "{actual} != {expected}");
    }

    #[test]
    fn integrates_constant_power() {
        let data = points(&(0..=60).map(|m| (m, 1200)).collect::<Vec<_>>());
        let summary = summarize(&data, Span::new(0, 60 * MINUTE));
        assert_close(summary.import_wh, 1200.0);
        assert_close(summary.export_wh, 0.0);
        assert_close(summary.average_watts().unwrap(), 1200.0);
    }

    #[test]
    fn separates_import_and_export_at_zero_crossing() {
        let summary = summarize(&points(&[(0, 600), (4, -600)]), Span::new(0, 4 * MINUTE));
        assert_close(summary.import_wh, 10.0);
        assert_close(summary.export_wh, 10.0);
        assert_close(summary.net_wh(), 0.0);
    }

    #[test]
    fn only_counts_selected_timeframe() {
        let summary = summarize(
            &points(&[(0, 0), (4, 1200)]),
            Span::new(2 * MINUTE, 4 * MINUTE),
        );
        assert_close(summary.import_wh, 30.0);
        assert_eq!(summary.covered_millis, 2 * MINUTE);
    }

    #[test]
    fn leaves_out_gaps() {
        let data = points(&[(0, 600), (1, 600), (30, 600), (31, 600)]);
        let summary = summarize(&data, Span::new(0, 60 * MINUTE));
        assert_close(summary.import_wh, 20.0);
        assert_eq!(summary.covered_millis, 2 * MINUTE);
    }

    #[test]
    fn downsampling_keeps_peaks_and_gaps() {
        let mut data: Vec<_> = (0..100).map(|m| (m, 0)).collect();
        data[42].1 = 3000;
        data.push((200, -5));
        let parts = downsample(&points(&data), Span::new(0, 200 * MINUTE), 10);
        assert_eq!(parts.len(), 2);
        assert!(parts[0].len() <= 20);
        assert!(parts[0].iter().any(|p| p.value == 3000));
    }

    #[test]
    fn finds_visible_and_nearest_readings() {
        let data = points(&[(0, 0), (1, 1), (2, 2), (3, 3), (4, 4)]);
        let span = Span::new(2 * MINUTE, 2 * MINUTE + 1);
        assert_eq!(visible(&data, span), &data[1..4]);
        assert!(visible(&[], span).is_empty());
        assert_eq!(nearest(&data, 3 * MINUTE + 1).unwrap().value, 3);
        assert_eq!(nearest(&data, 99 * MINUTE).unwrap().value, 4);
        assert!(nearest(&[], 0).is_none());
    }
}
