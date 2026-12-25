use serde_json::{Value, json};

pub fn sorted(samples: &[f64]) -> Vec<f64> {
    let mut values: Vec<f64> = samples.iter().copied().filter(|v| v.is_finite()).collect();
    values.sort_by(f64::total_cmp);
    values
}

pub fn quantile_sorted(values: &[f64], q: f64) -> Option<f64> {
    let n = values.len();
    if n == 0 {
        return None;
    }
    let position = q.clamp(0.0, 1.0) * (n - 1) as f64;
    let low = position.floor() as usize;
    let high = position.ceil() as usize;
    let weight = position - low as f64;
    Some(values[low] + (values[high] - values[low]) * weight)
}

pub fn quantile(samples: &[f64], q: f64) -> Option<f64> {
    quantile_sorted(&sorted(samples), q)
}

pub fn median(samples: &[f64]) -> Option<f64> {
    quantile(samples, 0.5)
}

pub fn mean(samples: &[f64]) -> Option<f64> {
    let values = sorted(samples);
    (!values.is_empty()).then(|| values.iter().sum::<f64>() / values.len() as f64)
}

pub fn mad(samples: &[f64]) -> Option<f64> {
    if sorted(samples).len() < 2 {
        return None;
    }
    let center = median(samples)?;
    let deviations: Vec<f64> = samples.iter().filter(|v| v.is_finite()).map(|v| (v - center).abs()).collect();
    median(&deviations)
}

pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Rng(seed.max(1))
    }

    pub fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }

    pub fn below(&mut self, n: usize) -> usize {
        if n == 0 { 0 } else { (self.next_u64() % n as u64) as usize }
    }

    pub fn shuffle<T>(&mut self, items: &mut [T]) {
        for i in (1..items.len()).rev() {
            let j = self.below(i + 1);
            items.swap(i, j);
        }
    }
}

pub fn bootstrap_median_ci(samples: &[f64], resamples: usize, seed: u64) -> Option<(f64, f64)> {
    let values = sorted(samples);
    if values.len() < 2 {
        return None;
    }
    let mut rng = Rng::new(seed);
    let mut medians = Vec::with_capacity(resamples);
    let mut draw = vec![0.0; values.len()];
    for _ in 0..resamples {
        for slot in draw.iter_mut() {
            *slot = values[rng.below(values.len())];
        }
        medians.push(median(&draw)?);
    }
    let medians = sorted(&medians);
    Some((quantile_sorted(&medians, 0.025)?, quantile_sorted(&medians, 0.975)?))
}

pub const P95_MIN_SAMPLES: usize = 20;
pub const BOOTSTRAP_RESAMPLES: usize = 2000;
pub const BOOTSTRAP_SEED: u64 = 0x5eed_0b5e;

pub fn summary(samples: &[f64]) -> Value {
    let values = sorted(samples);
    let ci = bootstrap_median_ci(&values, BOOTSTRAP_RESAMPLES, BOOTSTRAP_SEED);
    json!({
        "n": values.len(),
        "median": median(&values),
        "p95": quantile_sorted(&values, 0.95).filter(|_| values.len() >= P95_MIN_SAMPLES),
        "min": values.first(),
        "max": values.last(),
        "mean": mean(&values),
        "mad": mad(&values),
        "ci95": ci.map(|(low, high)| json!([low, high])),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn median_of_odd_and_even_counts() {
        assert_eq!(median(&[3.0, 1.0, 2.0]), Some(2.0));
        assert_eq!(median(&[4.0, 1.0, 3.0, 2.0]), Some(2.5));
        assert_eq!(median(&[]), None);
    }

    #[test]
    fn quantiles_interpolate_between_ranks() {
        let values: Vec<f64> = (1..=101).map(f64::from).collect();
        assert_eq!(quantile(&values, 0.95), Some(96.0));
        assert_eq!(quantile(&values, 0.0), Some(1.0));
        assert_eq!(quantile(&values, 1.0), Some(101.0));
        assert_eq!(quantile(&[10.0, 20.0], 0.95), Some(19.5));
    }

    #[test]
    fn non_finite_samples_are_ignored() {
        assert_eq!(median(&[f64::NAN, 1.0, 3.0, f64::INFINITY]), Some(2.0));
    }

    #[test]
    fn mad_is_the_median_absolute_deviation() {
        assert_eq!(mad(&[1.0, 1.0, 2.0, 2.0, 4.0, 6.0, 9.0]), Some(1.0));
    }

    #[test]
    fn bootstrap_interval_contains_the_median_and_is_deterministic() {
        let values: Vec<f64> = (0..40).map(|i| 100.0 + f64::from(i % 7) * 3.0).collect();
        let (low, high) = bootstrap_median_ci(&values, 500, 7).unwrap();
        let center = median(&values).unwrap();
        assert!(low <= center && center <= high, "{low} {center} {high}");
        assert_eq!(bootstrap_median_ci(&values, 500, 7), Some((low, high)));
        assert_eq!(bootstrap_median_ci(&[5.0], 500, 7), None);
    }

    #[test]
    fn a_constant_sample_has_a_zero_width_interval() {
        assert_eq!(bootstrap_median_ci(&[4.0; 10], 200, 1), Some((4.0, 4.0)));
    }

    #[test]
    fn shuffle_is_a_permutation() {
        let mut items: Vec<u32> = (0..20).collect();
        Rng::new(42).shuffle(&mut items);
        let mut back = items.clone();
        back.sort_unstable();
        assert_eq!(back, (0..20).collect::<Vec<_>>());
        assert_ne!(items, (0..20).collect::<Vec<_>>());
    }

    #[test]
    fn summary_reports_every_field() {
        let value = summary(&[1.0, 2.0, 3.0, 4.0, 5.0]);
        assert_eq!(value["n"], 5);
        assert_eq!(value["median"], 3.0);
        assert_eq!(value["min"], 1.0);
        assert_eq!(value["max"], 5.0);
        assert!(value["ci95"].is_array());
        assert!(summary(&[]).get("median").is_some_and(Value::is_null));
    }

    #[test]
    fn a_spread_needs_enough_samples() {
        let one = summary(&[7.0]);
        assert_eq!(one["median"], 7.0);
        assert!(one["mad"].is_null() && one["ci95"].is_null() && one["p95"].is_null());
        assert!(summary(&[1.0; 19])["p95"].is_null());
        assert_eq!(summary(&[1.0; 20])["p95"], 1.0);
    }
}
