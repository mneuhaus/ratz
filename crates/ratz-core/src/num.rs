//! Small numeric helpers shared by the readers and the night figures.

/// The percentile used throughout the project: sort, then pick the sample at
/// `round((n - 1) * p / 100)`. Rounding is ties-to-even, the same rule Python's
/// `round()` uses, so the figures line up with the reference scripts.
///
/// Returns 0.0 for an empty slice, as the reference does.
pub fn percentile(values: &[f64], p: f64) -> f64 {
    if values.is_empty() {
        return 0.0;
    }
    let mut sorted: Vec<f64> = values.to_vec();
    sorted.sort_by(|a, b| a.partial_cmp(b).unwrap_or(std::cmp::Ordering::Equal));
    let index = (((sorted.len() - 1) as f64) * p / 100.0).round_ties_even() as usize;
    sorted[index.min(sorted.len() - 1)]
}

/// Percentile of an already sorted slice, so a caller that sorts once can take several.
pub fn percentile_sorted(sorted: &[f64], p: f64) -> f64 {
    if sorted.is_empty() {
        return 0.0;
    }
    let index = (((sorted.len() - 1) as f64) * p / 100.0).round_ties_even() as usize;
    sorted[index.min(sorted.len() - 1)]
}

/// Round to `places` decimals, ties to even, as the reference scripts' `round()` does.
pub fn round_to(value: f64, places: u32) -> f64 {
    let factor = 10f64.powi(places as i32);
    (value * factor).round_ties_even() / factor
}

/// Largest value, or 0.0 for an empty slice.
pub fn max_or_zero(values: &[f64]) -> f64 {
    values
        .iter()
        .copied()
        .fold(None::<f64>, |acc, v| Some(acc.map_or(v, |a| a.max(v))))
        .unwrap_or(0.0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn percentile_picks_the_reference_index() {
        let values: Vec<f64> = (0..=10).map(f64::from).collect();
        assert_eq!(percentile(&values, 0.0), 0.0);
        assert_eq!(percentile(&values, 50.0), 5.0);
        assert_eq!(percentile(&values, 95.0), 10.0);
        assert_eq!(percentile(&[], 50.0), 0.0);
    }

    #[test]
    fn percentile_rounds_ties_to_even() {
        // (n - 1) * p / 100 lands exactly on .5 here: 3 * 50 / 100 = 1.5 -> 2 (even).
        let values = vec![0.0, 1.0, 2.0, 3.0];
        assert_eq!(percentile(&values, 50.0), 2.0);
        // 5 * 50 / 100 = 2.5 -> 2 (even), not 3.
        let values = vec![0.0, 1.0, 2.0, 3.0, 4.0, 5.0];
        assert_eq!(percentile(&values, 50.0), 2.0);
    }

    #[test]
    fn round_to_is_ties_to_even() {
        // 0.125 is exactly representable, so the tie is real and goes to the even digit.
        assert_eq!(round_to(0.125, 2), 0.12);
        assert_eq!(round_to(0.375, 2), 0.38);
        // 0.135 is not: its binary value sits just above the tie and rounds up anyway.
        assert_eq!(round_to(0.135, 2), 0.14);
        assert_eq!(round_to(1.005, 2), 1.0);
    }
}
