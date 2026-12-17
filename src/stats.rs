use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize, de::Deserializer};
use serde_json::Value;

use crate::{CalibrationCase, Judge, Status, judge::FixtureJudge};

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BinaryOutcome {
    Pass,
    Fail,
    #[default]
    Invalid,
    Abstain,
}

impl BinaryOutcome {
    pub fn as_bool(self) -> Option<bool> {
        match self {
            Self::Pass => Some(true),
            Self::Fail => Some(false),
            Self::Invalid | Self::Abstain => None,
        }
    }

    pub fn from_status(status: &Status) -> Self {
        match status {
            Status::Pass => Self::Pass,
            Status::Fail => Self::Fail,
            Status::NeedsReview => Self::Abstain,
        }
    }
}

impl<'de> Deserialize<'de> for BinaryOutcome {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        let value = Value::deserialize(deserializer)?;
        Ok(match value {
            Value::Bool(pass) => {
                if pass {
                    Self::Pass
                } else {
                    Self::Fail
                }
            }
            Value::Number(number) if number.as_i64() == Some(1) => Self::Pass,
            Value::Number(number) if number.as_i64() == Some(0) => Self::Fail,
            Value::String(label) => match label.to_ascii_lowercase().as_str() {
                "pass" | "positive" | "true" => Self::Pass,
                "fail" | "negative" | "false" => Self::Fail,
                "needs_review" | "abstain" | "abstention" | "skip" => Self::Abstain,
                _ => Self::Invalid,
            },
            _ => Self::Invalid,
        })
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct PairedObservation {
    #[serde(default)]
    pub id: Option<String>,
    pub baseline: BinaryOutcome,
    pub current: BinaryOutcome,
    #[serde(default)]
    pub cluster_id: Option<String>,
    #[serde(default)]
    pub weight: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CompareInput {
    #[serde(default, alias = "records", alias = "pairs")]
    pub observations: Vec<PairedObservation>,
    #[serde(default = "default_confidence")]
    pub confidence: f64,
    #[serde(default = "default_bootstrap_replicates")]
    pub bootstrap_replicates: usize,
    #[serde(default = "default_seed")]
    pub seed: u64,
}

fn default_confidence() -> f64 {
    0.95
}

fn default_bootstrap_replicates() -> usize {
    2_000
}

fn default_seed() -> u64 {
    0xA11CE
}

impl CompareInput {
    pub fn from_observations(observations: Vec<PairedObservation>) -> Self {
        Self {
            observations,
            confidence: default_confidence(),
            bootstrap_replicates: default_bootstrap_replicates(),
            seed: default_seed(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
pub struct ConfidenceInterval {
    pub lower: f64,
    pub upper: f64,
    pub confidence: f64,
    pub method: &'static str,
}

#[derive(Clone, Debug, Serialize)]
pub struct CompareReport {
    pub observations: usize,
    pub eligible: usize,
    pub excluded: usize,
    pub baseline_pass: usize,
    pub current_pass: usize,
    pub baseline_rate: f64,
    pub current_rate: f64,
    pub delta: f64,
    pub delta_confidence_interval: ConfidenceInterval,
    pub concordant_pass: usize,
    pub concordant_fail: usize,
    pub baseline_only_pass: usize,
    pub current_only_pass: usize,
    pub mcnemar: Option<f64>,
    pub significant: bool,
    pub clusters: usize,
    pub scope: String,
}

fn normal_quantile(p: f64) -> f64 {
    let a = [
        -39.69683028665376,
        220.9460984245205,
        -275.9285104469687,
        138.357751867269,
        -30.66479806614716,
        2.506628277459239,
    ];
    let b = [
        -54.47609879822406,
        161.5858368580409,
        -155.6989798598866,
        66.80131188771972,
        -13.28068155288572,
    ];
    let c = [
        -0.007784894002430293,
        -0.3223964580411365,
        -2.400758277161838,
        -2.549732539343734,
        4.374664141464968,
        2.938163982698783,
    ];
    let d = [
        0.007784695709041462,
        0.3224671290700398,
        2.445134137142996,
        3.754408661907416,
    ];
    if !(0.0..=1.0).contains(&p) {
        return f64::NAN;
    }
    if p == 0.0 {
        return f64::NEG_INFINITY;
    }
    if p == 1.0 {
        return f64::INFINITY;
    }
    let low = p < 0.02425;
    let high = p > 0.97575;
    if low || high {
        let q = if low {
            (-2.0 * p.ln()).sqrt()
        } else {
            (-2.0 * (1.0 - p).ln()).sqrt()
        };
        let numerator = (((((c[0] * q + c[1]) * q + c[2]) * q + c[3]) * q + c[4]) * q) + c[5];
        let denominator = ((((d[0] * q + d[1]) * q + d[2]) * q + d[3]) * q) + 1.0;
        let result = numerator / denominator;
        return if low { result } else { -result };
    }
    let q = p - 0.5;
    let r = q * q;
    let numerator = (((((a[0] * r + a[1]) * r + a[2]) * r + a[3]) * r + a[4]) * r + a[5]) * q;
    let denominator = ((((b[0] * r + b[1]) * r + b[2]) * r + b[3]) * r + b[4]) * r + 1.0;
    numerator / denominator
}

fn log_factorial(n: usize) -> f64 {
    (2..=n).map(|value| (value as f64).ln()).sum()
}

fn binomial_log_probability(n: usize, k: usize) -> f64 {
    log_factorial(n) - log_factorial(k) - log_factorial(n - k) - n as f64 * std::f64::consts::LN_2
}

fn exact_mcnemar(current_only: usize, baseline_only: usize) -> Option<f64> {
    let n = current_only + baseline_only;
    if n == 0 {
        return None;
    }
    let tail: f64 = (0..=current_only.min(baseline_only))
        .map(|k| binomial_log_probability(n, k).exp())
        .sum();
    Some((2.0 * tail).min(1.0))
}

fn percentile(mut values: Vec<f64>, quantile: f64) -> f64 {
    values.sort_by(f64::total_cmp);
    let index = quantile * (values.len().saturating_sub(1) as f64);
    let low = index.floor() as usize;
    let high = index.ceil() as usize;
    values[low] + (values[high] - values[low]) * (index - low as f64)
}

fn random_unit(state: &mut u64) -> f64 {
    *state = state
        .wrapping_add(0x9E37_79B9_7F4A_7C15)
        .wrapping_mul(0xDA3E_39CB_94B9_5BFB)
        .rotate_left(13);
    let bits = (*state >> 11) as f64 * (1.0 / ((1_u64 << 53) as f64));
    bits - bits.floor()
}

fn compare_pair_lists(
    observations: &[PairedObservation],
) -> (f64, f64, f64, usize, usize, usize, usize) {
    let mut baseline = 0.0;
    let mut current = 0.0;
    let mut weight = 0.0;
    let (mut both_pass, mut both_fail, mut baseline_only, mut current_only) = (0, 0, 0, 0);
    for observation in observations {
        let (Some(before), Some(after)) = (
            observation.baseline.as_bool(),
            observation.current.as_bool(),
        ) else {
            continue;
        };
        let sample_weight = observation
            .weight
            .filter(|weight| weight.is_finite() && *weight >= 0.0)
            .unwrap_or(1.0);
        weight += sample_weight;
        if before {
            baseline += sample_weight;
        }
        if after {
            current += sample_weight;
        }
        match (before, after) {
            (true, true) => both_pass += 1,
            (false, false) => both_fail += 1,
            (true, false) => baseline_only += 1,
            (false, true) => current_only += 1,
        }
    }
    let baseline_rate = if weight > 0.0 { baseline / weight } else { 0.0 };
    let current_rate = if weight > 0.0 { current / weight } else { 0.0 };
    (
        baseline_rate,
        current_rate,
        current_rate - baseline_rate,
        both_pass,
        both_fail,
        baseline_only,
        current_only,
    )
}

pub fn compare(input: &CompareInput) -> Result<CompareReport, String> {
    if !(0.0..1.0).contains(&input.confidence) {
        return Err("confidence must be greater than zero and less than one".into());
    }
    if input.bootstrap_replicates < 2 {
        return Err("bootstrap replicates must be at least two".into());
    }
    if input
        .observations
        .iter()
        .filter_map(|observation| observation.weight)
        .any(|weight| !weight.is_finite() || weight < 0.0)
    {
        return Err("comparison weights must be finite and nonnegative".into());
    }
    let eligible: Vec<_> = input
        .observations
        .iter()
        .filter(|observation| {
            observation.baseline.as_bool().is_some() && observation.current.as_bool().is_some()
        })
        .cloned()
        .collect();
    if eligible.is_empty() {
        return Err("comparison requires at least one paired binary observation".into());
    }
    let total_weight = eligible
        .iter()
        .map(|observation| observation.weight.unwrap_or(1.0))
        .sum::<f64>();
    if !total_weight.is_finite() || total_weight <= 0.0 {
        return Err("comparison requires finite positive total weight".into());
    }
    let (baseline_rate, current_rate, delta, both_pass, both_fail, baseline_only, current_only) =
        compare_pair_lists(&eligible);
    let baseline_pass = eligible
        .iter()
        .filter(|item| item.baseline == BinaryOutcome::Pass)
        .count();
    let current_pass = eligible
        .iter()
        .filter(|item| item.current == BinaryOutcome::Pass)
        .count();
    let has_clusters = eligible
        .iter()
        .any(|observation| observation.cluster_id.is_some());
    let weighted = eligible
        .iter()
        .any(|observation| observation.weight.is_some_and(|weight| weight != 1.0));
    let mcnemar = (!has_clusters && !weighted)
        .then(|| exact_mcnemar(current_only, baseline_only))
        .flatten();
    let tail = (1.0 - input.confidence) / 2.0;
    let z = normal_quantile(1.0 - tail);
    let delta_confidence_interval = if has_clusters || weighted {
        let mut groups: BTreeMap<String, Vec<PairedObservation>> = BTreeMap::new();
        for (index, observation) in eligible.iter().cloned().enumerate() {
            groups
                .entry(
                    observation
                        .cluster_id
                        .clone()
                        .unwrap_or_else(|| format!("independent-{index}")),
                )
                .or_default()
                .push(observation);
        }
        let clusters: Vec<_> = groups.values().collect();
        if clusters.len() < 2 {
            return Err("clustered comparison requires at least two clusters".into());
        }
        let mut state = input.seed;
        let mut estimates = Vec::with_capacity(input.bootstrap_replicates);
        for _ in 0..input.bootstrap_replicates {
            let mut sampled = Vec::new();
            for _ in 0..clusters.len() {
                let index = (random_unit(&mut state) * clusters.len() as f64) as usize;
                sampled.extend(clusters[index].iter().cloned());
            }
            estimates.push(compare_pair_lists(&sampled).2);
        }
        ConfidenceInterval {
            lower: percentile(estimates.clone(), tail),
            upper: percentile(estimates, 1.0 - tail),
            confidence: input.confidence,
            method: if has_clusters {
                "clustered percentile bootstrap"
            } else {
                "weighted paired percentile bootstrap"
            },
        }
    } else {
        let n = eligible.len() as f64;
        let differences: Vec<_> = eligible
            .iter()
            .map(|item| {
                f64::from(item.current.as_bool().expect("eligible current"))
                    - f64::from(item.baseline.as_bool().expect("eligible baseline"))
            })
            .collect();
        let variance = if n > 1.0 {
            differences
                .iter()
                .map(|difference| (difference - delta).powi(2))
                .sum::<f64>()
                / (n - 1.0)
        } else {
            0.0
        };
        let margin = z * (variance / n).sqrt();
        ConfidenceInterval {
            lower: (delta - margin).clamp(-1.0, 1.0),
            upper: (delta + margin).clamp(-1.0, 1.0),
            confidence: input.confidence,
            method: "paired normal approximation",
        }
    };
    let clusters = if has_clusters {
        eligible
            .iter()
            .enumerate()
            .map(|(index, item)| {
                item.cluster_id
                    .clone()
                    .unwrap_or_else(|| format!("independent-{index}"))
            })
            .collect::<BTreeSet<_>>()
            .len()
    } else {
        0
    };
    Ok(CompareReport {
        observations: input.observations.len(),
        eligible: eligible.len(),
        excluded: input.observations.len() - eligible.len(),
        baseline_pass,
        current_pass,
        baseline_rate,
        current_rate,
        delta,
        delta_confidence_interval,
        concordant_pass: both_pass,
        concordant_fail: both_fail,
        baseline_only_pass: baseline_only,
        current_only_pass: current_only,
        mcnemar,
        significant: if has_clusters || weighted {
            delta_confidence_interval.lower > 0.0 || delta_confidence_interval.upper < 0.0
        } else {
            mcnemar.is_some_and(|p| p < 1.0 - input.confidence)
        },
        clusters,
        scope: if has_clusters {
            "paired comparison with cluster-resampled confidence interval".into()
        } else if weighted {
            "weighted paired comparison with percentile bootstrap".into()
        } else {
            "paired independent-case comparison with exact McNemar p-value".into()
        },
    })
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Attempt {
    pub task_id: String,
    #[serde(default)]
    pub attempt_id: Option<String>,
    #[serde(alias = "status", alias = "outcome")]
    pub result: BinaryOutcome,
    #[serde(default)]
    pub weight: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConsistencyInput {
    #[serde(default, alias = "records")]
    pub attempts: Vec<Attempt>,
    #[serde(default = "default_k")]
    pub k: usize,
}

fn default_k() -> usize {
    1
}

fn log_combinations(n: usize, k: usize) -> f64 {
    if k > n {
        return f64::NEG_INFINITY;
    }
    let k = k.min(n - k);
    (0..k)
        .map(|index| ((n - index) as f64 / (index + 1) as f64).ln())
        .sum()
}

fn combination_ratio(successes: usize, attempts: usize, k: usize) -> f64 {
    (log_combinations(successes, k) - log_combinations(attempts, k)).exp()
}

#[derive(Clone, Debug, Serialize)]
pub struct TaskConsistency {
    pub task_id: String,
    pub attempts: usize,
    pub eligible_attempts: usize,
    pub excluded_attempts: usize,
    pub pass_attempts: usize,
    pub eligible: bool,
    pub pass_power_k: Option<f64>,
    pub pass_at_k: Option<f64>,
    pub production_weight: f64,
}

#[derive(Clone, Debug, Serialize)]
pub struct ConsistencyReport {
    pub k: usize,
    pub tasks: Vec<TaskConsistency>,
    pub eligible_task_denominator: usize,
    pub excluded_task_denominator: usize,
    pub eligible_attempt_denominator: usize,
    pub excluded_attempt_denominator: usize,
    pub pass_power_k: Option<f64>,
    pub pass_at_k: Option<f64>,
}

pub fn consistency(input: &ConsistencyInput) -> Result<ConsistencyReport, String> {
    if input.k == 0 {
        return Err("k must be greater than zero".into());
    }
    if input.attempts.is_empty() {
        return Err("consistency requires at least one attempt".into());
    }
    let mut grouped: BTreeMap<&str, Vec<&Attempt>> = BTreeMap::new();
    for attempt in &input.attempts {
        if attempt.task_id.trim().is_empty() {
            return Err("task_id must be nonempty".into());
        }
        if attempt
            .weight
            .is_some_and(|weight| !weight.is_finite() || weight < 0.0)
        {
            return Err(format!(
                "invalid production weight for task {}",
                attempt.task_id
            ));
        }
        grouped.entry(&attempt.task_id).or_default().push(attempt);
    }
    let mut tasks = Vec::new();
    for (task_id, attempts) in grouped {
        let task_weight = attempts
            .first()
            .map(|attempt| attempt.weight.unwrap_or(1.0))
            .unwrap_or(1.0);
        if attempts
            .iter()
            .any(|attempt| attempt.weight.unwrap_or(1.0) != task_weight)
        {
            return Err(format!(
                "production weight must be consistent for task {task_id}"
            ));
        }
        let valid: Vec<_> = attempts
            .iter()
            .copied()
            .filter(|attempt| attempt.result.as_bool().is_some())
            .collect();
        let passes = valid
            .iter()
            .filter(|attempt| attempt.result == BinaryOutcome::Pass)
            .count();
        let eligible = valid.len() >= input.k;
        let pass_power_k = eligible.then(|| {
            if passes < input.k {
                0.0
            } else {
                combination_ratio(passes, valid.len(), input.k)
            }
        });
        let pass_at_k = eligible.then(|| {
            if valid.len() - passes < input.k {
                1.0
            } else {
                1.0 - combination_ratio(valid.len() - passes, valid.len(), input.k)
            }
        });
        tasks.push(TaskConsistency {
            task_id: task_id.into(),
            attempts: attempts.len(),
            eligible_attempts: valid.len(),
            excluded_attempts: attempts.len() - valid.len(),
            pass_attempts: passes,
            eligible,
            pass_power_k,
            pass_at_k,
            production_weight: task_weight,
        });
    }
    let eligible: Vec<_> = tasks.iter().filter(|task| task.eligible).collect();
    let weight: f64 = eligible.iter().map(|task| task.production_weight).sum();
    if !weight.is_finite() {
        return Err("total eligible task production weight must be finite".into());
    }
    let aggregate = |selector: fn(&TaskConsistency) -> Option<f64>| {
        if eligible.is_empty() || weight <= 0.0 {
            None
        } else {
            Some(
                eligible
                    .iter()
                    .filter_map(|task| selector(task).map(|value| value * task.production_weight))
                    .sum::<f64>()
                    / weight,
            )
        }
    };
    Ok(ConsistencyReport {
        k: input.k,
        eligible_task_denominator: eligible.len(),
        excluded_task_denominator: tasks.len() - eligible.len(),
        eligible_attempt_denominator: tasks.iter().map(|task| task.eligible_attempts).sum(),
        excluded_attempt_denominator: tasks.iter().map(|task| task.excluded_attempts).sum(),
        pass_power_k: aggregate(|task| task.pass_power_k),
        pass_at_k: aggregate(|task| task.pass_at_k),
        tasks,
    })
}

#[derive(Clone, Copy, Debug, Eq, Ord, PartialEq, PartialOrd, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CaseMixKind {
    Positive,
    Negative,
    Edge,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MixObservation {
    #[serde(default)]
    pub id: Option<String>,
    #[serde(alias = "label", alias = "category")]
    pub case_mix: CaseMixKind,
    #[serde(default)]
    pub result: Option<BinaryOutcome>,
    #[serde(default)]
    pub weight: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct MixInput {
    #[serde(default, alias = "records", alias = "cases")]
    pub observations: Vec<MixObservation>,
    #[serde(default)]
    pub production_weights: BTreeMap<CaseMixKind, f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MixBucket {
    pub case_mix: CaseMixKind,
    pub cases: usize,
    pub eligible: usize,
    pub excluded: usize,
    pub evaluated: usize,
    pub pass: usize,
    pub pass_rate: Option<f64>,
    pub observed_share: f64,
    pub production_weight: Option<f64>,
    pub production_weighted_share: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct MixReport {
    pub cases: usize,
    pub eligible: usize,
    pub excluded: usize,
    pub buckets: Vec<MixBucket>,
    pub production_weights_applied: bool,
    pub weighted_pass_rate: Option<f64>,
}

pub fn case_mix(input: &MixInput) -> Result<MixReport, String> {
    if input.observations.is_empty() {
        return Err("case-mix analysis requires at least one case".into());
    }
    let configured = input.production_weights.clone();
    if configured
        .values()
        .any(|value| !value.is_finite() || *value < 0.0)
    {
        return Err("production weights must be finite and nonnegative".into());
    }
    for observation in &input.observations {
        if observation
            .weight
            .is_some_and(|weight| !weight.is_finite() || weight < 0.0)
        {
            return Err("case weights must be finite and nonnegative".into());
        }
    }
    let weight_total: f64 = configured.values().sum();
    if !configured.is_empty() && (!weight_total.is_finite() || weight_total <= 0.0) {
        return Err("production weights must have a finite positive total".into());
    }
    let eligible: Vec<_> = input
        .observations
        .iter()
        .filter(|item| item.result.is_none_or(|result| result.as_bool().is_some()))
        .collect();
    let observed_weight: f64 = eligible.iter().map(|item| item.weight.unwrap_or(1.0)).sum();
    if !observed_weight.is_finite() {
        return Err("total case weight must be finite".into());
    }
    let mut buckets = Vec::new();
    for kind in [
        CaseMixKind::Positive,
        CaseMixKind::Negative,
        CaseMixKind::Edge,
    ] {
        let observations: Vec<_> = input
            .observations
            .iter()
            .filter(|item| item.case_mix == kind)
            .collect();
        let mix_eligible: Vec<_> = observations
            .iter()
            .copied()
            .filter(|item| item.result.is_none_or(|result| result.as_bool().is_some()))
            .collect();
        let evaluated: Vec<_> = mix_eligible
            .iter()
            .copied()
            .filter(|item| item.result.is_some())
            .collect();
        let passes = evaluated
            .iter()
            .filter(|item| item.result == Some(BinaryOutcome::Pass))
            .count();
        let evaluated_weight: f64 = evaluated
            .iter()
            .map(|item| item.weight.unwrap_or(1.0))
            .sum();
        let passed_weight: f64 = evaluated
            .iter()
            .filter(|item| item.result == Some(BinaryOutcome::Pass))
            .map(|item| item.weight.unwrap_or(1.0))
            .sum();
        buckets.push(MixBucket {
            case_mix: kind,
            cases: observations.len(),
            eligible: mix_eligible.len(),
            excluded: observations.len() - mix_eligible.len(),
            evaluated: evaluated.len(),
            pass: passes,
            pass_rate: (evaluated_weight > 0.0).then(|| passed_weight / evaluated_weight),
            observed_share: if observed_weight == 0.0 {
                0.0
            } else {
                mix_eligible
                    .iter()
                    .map(|item| item.weight.unwrap_or(1.0))
                    .sum::<f64>()
                    / observed_weight
            },
            production_weight: configured.get(&kind).copied(),
            production_weighted_share: configured.get(&kind).map(|weight| weight / weight_total),
        });
    }
    let weighted_pass_rate = if configured.is_empty() {
        None
    } else {
        let mut numerator = 0.0;
        let mut denominator = 0.0;
        for bucket in &buckets {
            if let (Some(rate), Some(weight)) = (bucket.pass_rate, bucket.production_weight) {
                numerator += rate * weight;
                denominator += weight;
            }
        }
        (denominator > 0.0).then(|| numerator / denominator)
    };
    Ok(MixReport {
        cases: input.observations.len(),
        eligible: eligible.len(),
        excluded: input.observations.len() - eligible.len(),
        buckets,
        production_weights_applied: !configured.is_empty(),
        weighted_pass_rate,
    })
}

#[derive(Clone, Debug, Serialize)]
pub struct InterRaterReport {
    pub raters: usize,
    pub eligible_pairs: usize,
    pub raw_agreement: Option<f64>,
    pub cohen_kappa: Option<f64>,
}

#[derive(Clone, Debug, Serialize)]
pub struct DetailedCalibrationReport {
    pub model: String,
    pub rubric_version: String,
    pub samples: usize,
    pub eligible: usize,
    pub excluded: usize,
    pub abstentions: usize,
    pub invalid: usize,
    pub raw_agreement: f64,
    pub cohen_kappa: Option<f64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub inter_rater: Option<InterRaterReport>,
}

pub fn kappa(expected: &[BinaryOutcome], actual: &[BinaryOutcome]) -> Option<f64> {
    if expected.is_empty() || expected.len() != actual.len() {
        return None;
    }
    let pairs: Vec<_> = expected
        .iter()
        .zip(actual)
        .filter_map(|(left, right)| Some((left.as_bool()?, right.as_bool()?)))
        .collect();
    if pairs.is_empty() {
        return None;
    }
    let n = pairs.len() as f64;
    let observed = pairs
        .iter()
        .filter(|(expected, actual)| expected == actual)
        .count() as f64
        / n;
    let expected_pass = pairs.iter().filter(|(expected, _)| *expected).count() as f64 / n;
    let actual_pass = pairs.iter().filter(|(_, actual)| *actual).count() as f64 / n;
    let chance = expected_pass * actual_pass + (1.0 - expected_pass) * (1.0 - actual_pass);
    if (1.0 - chance).abs() < f64::EPSILON {
        None
    } else {
        Some((observed - chance) / (1.0 - chance))
    }
}

fn rater_labels(case: &CalibrationCase) -> Vec<BinaryOutcome> {
    let Some(labels) = case.trace.evidence.get("inter_rater_labels") else {
        return Vec::new();
    };
    labels
        .as_array()
        .map(|values| {
            values
                .iter()
                .filter_map(|value| serde_json::from_value::<BinaryOutcome>(value.clone()).ok())
                .collect()
        })
        .unwrap_or_default()
}

pub fn calibrate_detailed(
    judge: &mut dyn Judge,
    model: &str,
    rubric_version: &str,
    cases: &[CalibrationCase],
) -> Result<DetailedCalibrationReport, String> {
    if cases.is_empty() {
        return Err("calibration requires at least one case".into());
    }
    if model.trim().is_empty() {
        return Err("calibration model must be nonempty".into());
    }
    if rubric_version.trim().is_empty() {
        return Err("calibration rubric version must be nonempty".into());
    }
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    let mut abstentions = 0;
    let mut invalid = 0;
    let mut inter_rater_expected = Vec::new();
    let mut inter_rater_actual = Vec::new();
    let mut rater_count = 0;
    for case in cases {
        let labels = rater_labels(case);
        rater_count = rater_count.max(labels.len());
        for (index, first) in labels.iter().enumerate() {
            for second in labels.iter().skip(index + 1) {
                inter_rater_expected.push(*first);
                inter_rater_actual.push(*second);
            }
        }
        let expected_label = BinaryOutcome::from_status(&case.expected);
        if expected_label == BinaryOutcome::Abstain {
            abstentions += 1;
            continue;
        }
        let result = judge.evaluate(&case.id, &case.rubric, &case.trace)?;
        if !result.confidence.is_finite() || !(0.0..=1.0).contains(&result.confidence) {
            invalid += 1;
            continue;
        }
        let actual_label = BinaryOutcome::from_status(&result.status);
        if actual_label == BinaryOutcome::Abstain {
            abstentions += 1;
            continue;
        }
        expected.push(expected_label);
        actual.push(actual_label);
    }
    let agreement = if expected.is_empty() {
        0.0
    } else {
        expected
            .iter()
            .zip(&actual)
            .filter(|(expected, actual)| expected == actual)
            .count() as f64
            / expected.len() as f64
    };
    let inter_eligible = inter_rater_expected
        .iter()
        .zip(&inter_rater_actual)
        .filter(|(left, right)| left.as_bool().is_some() && right.as_bool().is_some())
        .count();
    let inter_rater = (!inter_rater_expected.is_empty()).then(|| InterRaterReport {
        raters: rater_count,
        eligible_pairs: inter_eligible,
        raw_agreement: (inter_eligible > 0).then(|| {
            inter_rater_expected
                .iter()
                .zip(&inter_rater_actual)
                .filter(|(left, right)| left == right && left.as_bool().is_some())
                .count() as f64
                / inter_eligible as f64
        }),
        cohen_kappa: kappa(&inter_rater_expected, &inter_rater_actual),
    });
    Ok(DetailedCalibrationReport {
        model: model.into(),
        rubric_version: rubric_version.into(),
        samples: cases.len(),
        eligible: expected.len(),
        excluded: cases.len() - expected.len(),
        abstentions,
        invalid,
        raw_agreement: agreement,
        cohen_kappa: kappa(&expected, &actual),
        inter_rater,
    })
}

pub fn require_minimum_kappa(
    report: &DetailedCalibrationReport,
    minimum: f64,
) -> Result<(), String> {
    if !minimum.is_finite() || !(-1.0..=1.0).contains(&minimum) {
        return Err("minimum kappa must be finite and between -1 and 1".into());
    }
    match report.cohen_kappa {
        Some(kappa) if kappa >= minimum => Ok(()),
        Some(kappa) => Err(format!(
            "calibration kappa {kappa:.4} is below minimum {minimum:.4}"
        )),
        None => Err("calibration has no eligible binary pairs for kappa".into()),
    }
}

pub fn fixture_calibration_metrics(
    model: &str,
    rubric_version: &str,
    cases: &[CalibrationCase],
) -> Result<DetailedCalibrationReport, String> {
    calibrate_detailed(&mut FixtureJudge, model, rubric_version, cases)
}

pub fn parse_compare_json(text: &str) -> Result<CompareInput, String> {
    parse_input::<CompareInput, PairedObservation>(text, CompareInput::from_observations)
}

fn parse_input<T, R>(text: &str, from_records: impl FnOnce(Vec<R>) -> T) -> Result<T, String>
where
    T: for<'de> Deserialize<'de>,
    R: for<'de> Deserialize<'de>,
{
    if text.trim_start().starts_with('[') {
        let records = serde_json::from_str(text).map_err(|error| error.to_string())?;
        Ok(from_records(records))
    } else {
        serde_json::from_str(text).map_err(|error| error.to_string())
    }
}

pub fn parse_consistency_json(text: &str) -> Result<ConsistencyInput, String> {
    if text.trim_start().starts_with('[') {
        Ok(ConsistencyInput {
            attempts: serde_json::from_str(text).map_err(|error| error.to_string())?,
            k: 1,
        })
    } else {
        serde_json::from_str(text).map_err(|error| error.to_string())
    }
}

pub fn parse_mix_json(text: &str) -> Result<MixInput, String> {
    parse_input::<MixInput, MixObservation>(text, |observations| MixInput {
        observations,
        production_weights: BTreeMap::new(),
    })
}
