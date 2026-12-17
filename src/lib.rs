use std::collections::{BTreeMap, BTreeSet};

use serde::{Deserialize, Serialize};
use serde_json::Value;
pub mod judge;
pub mod stats;

pub type Fields = BTreeMap<String, Value>;

#[derive(Clone, Debug, Deserialize, Eq, Ord, PartialEq, PartialOrd, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fault {
    Instructions,
    Tool,
    Data,
    Model,
    Evaluation,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Status {
    Pass,
    Fail,
    NeedsReview,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Assertion {
    ToolSequence {
        expected: Vec<String>,
    },
    ExactCall {
        index: usize,
        tool: String,
        arguments: Fields,
    },
    NoTool {
        tool: String,
    },
    FieldEquals {
        field: String,
        expected: Value,
    },
    FieldFromEvidence {
        field: String,
        evidence: String,
    },
    Semantic {
        rubric: String,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Change {
    Instructions,
    Tool,
    Data,
    Model,
    Evaluation,
}

impl From<&Change> for Fault {
    fn from(change: &Change) -> Self {
        match change {
            Change::Instructions => Self::Instructions,
            Change::Tool => Self::Tool,
            Change::Data => Self::Data,
            Change::Model => Self::Model,
            Change::Evaluation => Self::Evaluation,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Call {
    pub tool: String,
    pub arguments: Fields,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Trace {
    pub calls: Vec<Call>,
    pub output: Fields,
    pub evidence: Fields,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Case {
    pub id: String,
    pub trace: Trace,
    pub assertions: Vec<Assertion>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Suite {
    pub cases: Vec<Case>,
    #[serde(default)]
    pub changes: Vec<Change>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct JudgeResult {
    pub status: Status,
    pub confidence: f64,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct JudgeCalibration {
    pub model: String,
    pub rubric_version: String,
    pub samples: usize,
    #[serde(alias = "raw_agreement")]
    pub agreement: f64,
    #[serde(default, alias = "cohen_kappa")]
    pub kappa: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CalibrationCase {
    pub id: String,
    pub rubric: String,
    pub trace: Trace,
    pub expected: Status,
}

pub fn calibrate(
    judge: &mut dyn Judge,
    model: &str,
    rubric_version: &str,
    cases: &[CalibrationCase],
) -> Result<JudgeCalibration, String> {
    if cases.is_empty()
        || cases
            .iter()
            .any(|case| case.expected == Status::NeedsReview)
    {
        return Err("calibration requires labeled pass/fail cases".into());
    }
    let mut matches = 0;
    let mut expected = Vec::new();
    let mut actual = Vec::new();
    for case in cases {
        let result = judge.evaluate(&case.id, &case.rubric, &case.trace)?;
        if !result.confidence.is_finite() || !(0.0..=1.0).contains(&result.confidence) {
            return Err(format!("invalid judge confidence for {}", case.id));
        }
        if result.status == case.expected {
            matches += 1;
        }
        expected.push(stats::BinaryOutcome::from_status(&case.expected));
        actual.push(stats::BinaryOutcome::from_status(&result.status));
    }
    Ok(JudgeCalibration {
        model: model.into(),
        rubric_version: rubric_version.into(),
        samples: cases.len(),
        agreement: matches as f64 / cases.len() as f64,
        kappa: stats::kappa(&expected, &actual),
    })
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct JudgeConfig {
    pub model: String,
    pub rubric_version: String,
    pub minimum_samples: usize,
    pub minimum_agreement: f64,
    pub minimum_confidence: f64,
    pub maximum_calls: usize,
    #[serde(default)]
    pub minimum_kappa: Option<f64>,
    pub calibration: JudgeCalibration,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Verdict {
    pub assertion: Assertion,
    pub status: Status,
    pub detail: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub candidates: Vec<Fault>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub judge_confidence: Option<f64>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CaseReport {
    pub id: String,
    pub status: Status,
    pub verdicts: Vec<Verdict>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Report {
    pub status: Status,
    pub cases: Vec<CaseReport>,
    pub judge_calls: usize,
    pub semantic_pending: usize,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum AttributionLevel {
    Candidate,
    Confirmed,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CounterfactualProbe {
    pub id: String,
    pub case_id: String,
    pub assertion_index: usize,
    pub fault: Fault,
    pub without_change_status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CounterfactualEvidence {
    pub probe_id: String,
    pub without_change_status: Status,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub detail: Option<String>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RootCauseEvidence {
    pub baseline_status: Option<Status>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub baseline_detail: Option<String>,
    pub current_status: Status,
    pub current_detail: String,
    pub category_changed: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub counterfactual: Option<CounterfactualEvidence>,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RootCauseFinding {
    pub case_id: String,
    pub assertion_index: usize,
    pub fault: Fault,
    pub level: AttributionLevel,
    pub evidence: RootCauseEvidence,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct AttributionReport {
    pub baseline_status: Status,
    pub current_status: Status,
    pub findings: Vec<RootCauseFinding>,
}

#[derive(Clone, Debug, Deserialize, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum BenchmarkJudgeMode {
    LocalFixture,
    HostedHttp,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct BenchmarkTierReport {
    pub iterations: usize,
    pub cases: usize,
    pub verdicts: usize,
    pub pass: usize,
    pub fail: usize,
    pub needs_review: usize,
    pub judge_calls: usize,
}

#[derive(Clone, Debug, Deserialize, PartialEq, Serialize)]
pub struct BenchmarkReport {
    pub scope: String,
    pub judge_mode: BenchmarkJudgeMode,
    pub deterministic: BenchmarkTierReport,
    pub judge: BenchmarkTierReport,
}

#[derive(Clone, Debug, Serialize)]
pub struct BenchmarkStatistics {
    pub deterministic: stats::ConsistencyReport,
    pub judge: stats::ConsistencyReport,
}

pub trait Judge {
    fn evaluate(
        &mut self,
        case_id: &str,
        rubric: &str,
        trace: &Trace,
    ) -> Result<JudgeResult, String>;
}

fn field<'a>(fields: &'a Fields, path: &str) -> Option<&'a Value> {
    let mut segments = path.split('.');
    let first = segments.next()?;
    let mut value = fields.get(first)?;
    for segment in segments {
        value = value.as_object()?.get(segment)?;
    }
    Some(value)
}

fn exact_fields(fields: &Fields, expected: &Fields) -> bool {
    fields == expected
}

fn deterministic(assertion: &Assertion, trace: &Trace) -> (Status, String, Vec<Fault>) {
    use Assertion::*;
    let failed = |message: String, faults: Vec<Fault>| (Status::Fail, message, faults);
    match assertion {
        ToolSequence { expected } => {
            let actual: Vec<_> = trace.calls.iter().map(|call| call.tool.as_str()).collect();
            if actual == expected.iter().map(String::as_str).collect::<Vec<_>>() {
                (Status::Pass, "tool sequence matched".into(), vec![])
            } else {
                failed(
                    format!("expected tools {expected:?}, got {actual:?}"),
                    vec![Fault::Instructions, Fault::Model, Fault::Tool],
                )
            }
        }
        ExactCall {
            index,
            tool,
            arguments,
        } => match trace.calls.get(*index) {
            Some(call) if call.tool == *tool && exact_fields(&call.arguments, arguments) => (
                Status::Pass,
                "tool and exact arguments matched".into(),
                vec![],
            ),
            Some(call) if call.tool != *tool => failed(
                format!("at call {index}: expected tool {tool}, got {}", call.tool),
                vec![Fault::Instructions, Fault::Model, Fault::Tool],
            ),
            Some(_) => failed(
                format!("at call {index}: {tool} arguments differed"),
                vec![Fault::Instructions, Fault::Model, Fault::Data],
            ),
            None => failed(
                format!("missing call {index}: {tool}"),
                vec![Fault::Instructions, Fault::Model, Fault::Tool],
            ),
        },
        NoTool { tool } if trace.calls.iter().any(|call| call.tool == *tool) => failed(
            format!("forbidden tool {tool} was called"),
            vec![Fault::Instructions, Fault::Model],
        ),
        NoTool { .. } => (Status::Pass, "forbidden tool was not called".into(), vec![]),
        FieldEquals {
            field: name,
            expected,
        } => {
            if field(&trace.output, name) == Some(expected) {
                (Status::Pass, "output field matched".into(), vec![])
            } else {
                failed(
                    format!("output field {name} did not equal {expected}"),
                    vec![Fault::Data, Fault::Model, Fault::Instructions],
                )
            }
        }
        FieldFromEvidence {
            field: name,
            evidence,
        } => match (field(&trace.output, name), field(&trace.evidence, evidence)) {
            (Some(actual), Some(expected)) if actual == expected => (
                Status::Pass,
                "output matched supplied evidence".into(),
                vec![],
            ),
            (_, None) => failed(
                format!("evidence field {evidence} is missing"),
                vec![Fault::Data, Fault::Evaluation],
            ),
            (None, Some(_)) => failed(
                format!("output field {name} is missing"),
                vec![Fault::Model, Fault::Instructions, Fault::Data],
            ),
            (Some(_), Some(_)) => failed(
                format!("output field {name} disagreed with evidence {evidence}"),
                vec![Fault::Data, Fault::Model, Fault::Instructions],
            ),
        },
        Semantic { .. } => unreachable!("semantic assertions are routed separately"),
    }
}

fn combine(statuses: impl Iterator<Item = Status>) -> Status {
    let mut result = Status::Pass;
    for status in statuses {
        if status == Status::Fail {
            return status;
        }
        if status == Status::NeedsReview {
            result = status;
        }
    }
    result
}

fn judge_ready(config: &JudgeConfig) -> bool {
    config.calibration.model == config.model
        && config.calibration.rubric_version == config.rubric_version
        && config.calibration.samples >= config.minimum_samples
        && config.calibration.agreement.is_finite()
        && config.calibration.agreement >= config.minimum_agreement
        && config.calibration.agreement <= 1.0
        && config.minimum_agreement.is_finite()
        && (0.0..=1.0).contains(&config.minimum_agreement)
        && config.minimum_confidence.is_finite()
        && (0.0..=1.0).contains(&config.minimum_confidence)
        && config.minimum_samples > 0
        && config.minimum_kappa.is_none_or(|minimum| {
            minimum.is_finite()
                && (-1.0..=1.0).contains(&minimum)
                && config
                    .calibration
                    .kappa
                    .is_some_and(|kappa| kappa.is_finite() && kappa >= minimum)
        })
}

fn evaluate_case(
    case: &Case,
    judge: &mut Option<&mut dyn Judge>,
    config: Option<&JudgeConfig>,
    calls: &mut usize,
    max: usize,
) -> CaseReport {
    let mut verdicts = Vec::new();
    for assertion in &case.assertions {
        if let Assertion::Semantic { rubric } = assertion {
            if let (Some(judge), Some(config)) = (judge.as_mut(), config) {
                if judge_ready(config) && *calls < max {
                    *calls += 1;
                    match judge.evaluate(&case.id, rubric, &case.trace) {
                        Ok(result)
                            if !result.confidence.is_finite()
                                || !(0.0..=1.0).contains(&result.confidence) =>
                        {
                            verdicts.push(Verdict {
                                assertion: assertion.clone(),
                                status: Status::NeedsReview,
                                detail: "judge returned invalid confidence".into(),
                                candidates: vec![Fault::Evaluation],
                                judge_confidence: None,
                            });
                        }
                        Ok(result) if result.status == Status::NeedsReview => {
                            verdicts.push(Verdict {
                                assertion: assertion.clone(),
                                status: Status::NeedsReview,
                                detail: "judge requested review".into(),
                                candidates: vec![],
                                judge_confidence: Some(result.confidence),
                            });
                        }
                        Ok(result) if result.confidence < config.minimum_confidence => {
                            verdicts.push(Verdict {
                                assertion: assertion.clone(),
                                status: Status::NeedsReview,
                                detail: "judge confidence below threshold".into(),
                                candidates: vec![],
                                judge_confidence: Some(result.confidence),
                            });
                        }
                        Ok(result) => {
                            let detail = if result.status == Status::Fail {
                                "judge marked semantic assertion as failed"
                            } else {
                                "judge marked semantic assertion as passed"
                            };
                            let candidates = if result.status == Status::Fail {
                                vec![Fault::Model, Fault::Instructions, Fault::Evaluation]
                            } else {
                                vec![]
                            };
                            verdicts.push(Verdict {
                                assertion: assertion.clone(),
                                status: result.status,
                                detail: detail.into(),
                                candidates,
                                judge_confidence: Some(result.confidence),
                            });
                        }
                        Err(error) => verdicts.push(Verdict {
                            assertion: assertion.clone(),
                            status: Status::NeedsReview,
                            detail: format!("judge unavailable: {error}"),
                            candidates: vec![Fault::Evaluation],
                            judge_confidence: None,
                        }),
                    }
                    continue;
                }
            }
            let detail = match config {
                None => "no semantic judge configured",
                Some(_) if judge.is_none() => "no semantic judge adapter supplied",
                Some(config) if !judge_ready(config) => {
                    "judge calibration does not match requirements"
                }
                Some(_) => "semantic judge call budget exhausted",
            };
            verdicts.push(Verdict {
                assertion: assertion.clone(),
                status: Status::NeedsReview,
                detail: detail.into(),
                candidates: vec![],
                judge_confidence: None,
            });
        } else {
            let (status, detail, candidates) = deterministic(assertion, &case.trace);
            verdicts.push(Verdict {
                assertion: assertion.clone(),
                status,
                detail,
                candidates,
                judge_confidence: None,
            });
        }
    }
    let status = combine(verdicts.iter().map(|verdict| verdict.status.clone()));
    CaseReport {
        id: case.id.clone(),
        status,
        verdicts,
    }
}

pub fn evaluate(
    suite: &Suite,
    mut judge: Option<&mut dyn Judge>,
    config: Option<&JudgeConfig>,
) -> Report {
    let max = config.map_or(0, |config| config.maximum_calls);
    let mut calls = 0;
    let mut cases = Vec::new();
    for case in &suite.cases {
        cases.push(evaluate_case(case, &mut judge, config, &mut calls, max));
    }
    let status = combine(cases.iter().map(|case| case.status.clone()));
    let semantic_pending = cases
        .iter()
        .flat_map(|case| &case.verdicts)
        .filter(|verdict| {
            matches!(verdict.assertion, Assertion::Semantic { .. })
                && verdict.status == Status::NeedsReview
        })
        .count();
    Report {
        status,
        cases,
        judge_calls: calls,
        semantic_pending,
    }
}

pub fn validate(suite: &Suite) -> Result<(), String> {
    let mut ids = BTreeSet::new();
    if suite.cases.is_empty() {
        return Err("suite must have at least one case".into());
    }
    for case in &suite.cases {
        if case.id.trim().is_empty() || !ids.insert(&case.id) {
            return Err(format!("case ID must be nonempty and unique: {}", case.id));
        }
        if case.assertions.is_empty() {
            return Err(format!("case {} must have at least one assertion", case.id));
        }
        for assertion in &case.assertions {
            match assertion {
                Assertion::Semantic { rubric } if rubric.trim().is_empty() => {
                    return Err(format!("case {} has an empty semantic rubric", case.id));
                }
                Assertion::FieldEquals { field, .. }
                | Assertion::FieldFromEvidence { field, .. }
                    if field.is_empty() =>
                {
                    return Err(format!("case {} has an empty output field", case.id));
                }
                Assertion::FieldFromEvidence { evidence, .. } if evidence.is_empty() => {
                    return Err(format!("case {} has an empty evidence field", case.id));
                }
                Assertion::ExactCall { tool, .. } | Assertion::NoTool { tool }
                    if tool.trim().is_empty() =>
                {
                    return Err(format!("case {} has an empty tool", case.id));
                }
                _ => {}
            }
        }
    }
    Ok(())
}

pub fn attribution(report: &mut Report, suite: &Suite) {
    for case in &mut report.cases {
        for verdict in &mut case.verdicts {
            if verdict.status != Status::Fail
                || verdict.candidates.is_empty()
                || suite.changes.is_empty()
            {
                continue;
            }
            let changes: BTreeSet<_> = suite.changes.iter().map(Fault::from).collect();
            verdict
                .candidates
                .sort_by_key(|fault| (!changes.contains(fault), fault.clone()));
        }
    }
}

pub fn attribute_reports(
    baseline: &Report,
    current: &Report,
    current_suite: &Suite,
    probes: &[CounterfactualProbe],
) -> AttributionReport {
    let changes: BTreeSet<_> = current_suite.changes.iter().map(Fault::from).collect();
    let mut findings = Vec::new();
    for current_case in &current.cases {
        let baseline_case = baseline
            .cases
            .iter()
            .find(|case| case.id == current_case.id);
        for (assertion_index, verdict) in current_case.verdicts.iter().enumerate() {
            if verdict.status != Status::Fail {
                continue;
            }
            let baseline_verdict = baseline_case.and_then(|case| {
                let matching: Vec<_> = case
                    .verdicts
                    .iter()
                    .filter(|candidate| candidate.assertion == verdict.assertion)
                    .collect();
                if matching.len() == 1 {
                    matching.first().copied()
                } else {
                    case.verdicts
                        .get(assertion_index)
                        .filter(|candidate| candidate.assertion == verdict.assertion)
                }
            });
            for fault in &verdict.candidates {
                let category_changed = changes.contains(fault);
                if !category_changed {
                    continue;
                }
                let probe = probes.iter().find(|probe| {
                    probe.case_id == current_case.id
                        && probe.assertion_index == assertion_index
                        && probe.fault == *fault
                });
                let confirmed = baseline_verdict
                    .is_some_and(|verdict| verdict.status == Status::Pass)
                    && probe
                        .map(|probe| probe.without_change_status == Status::Pass)
                        .unwrap_or(false);
                findings.push(RootCauseFinding {
                    case_id: current_case.id.clone(),
                    assertion_index,
                    fault: fault.clone(),
                    level: if confirmed {
                        AttributionLevel::Confirmed
                    } else {
                        AttributionLevel::Candidate
                    },
                    evidence: RootCauseEvidence {
                        baseline_status: baseline_verdict.map(|verdict| verdict.status.clone()),
                        baseline_detail: baseline_verdict.map(|verdict| verdict.detail.clone()),
                        current_status: verdict.status.clone(),
                        current_detail: verdict.detail.clone(),
                        category_changed,
                        counterfactual: probe.map(|probe| CounterfactualEvidence {
                            probe_id: probe.id.clone(),
                            without_change_status: probe.without_change_status.clone(),
                            detail: probe.detail.clone(),
                        }),
                    },
                });
            }
        }
    }
    AttributionReport {
        baseline_status: baseline.status.clone(),
        current_status: current.status.clone(),
        findings,
    }
}

fn benchmark_suite(suite: &Suite, semantic: bool) -> Suite {
    Suite {
        cases: suite
            .cases
            .iter()
            .filter_map(|case| {
                let assertions: Vec<_> = case
                    .assertions
                    .iter()
                    .filter(|assertion| matches!(assertion, Assertion::Semantic { .. }) == semantic)
                    .cloned()
                    .collect();
                if assertions.is_empty() {
                    None
                } else {
                    Some(Case {
                        id: case.id.clone(),
                        trace: case.trace.clone(),
                        assertions,
                    })
                }
            })
            .collect(),
        changes: suite.changes.clone(),
    }
}

fn benchmark_tier(report: &Report, totals: &mut BenchmarkTierReport) {
    totals.cases += report.cases.len();
    totals.verdicts += report
        .cases
        .iter()
        .map(|case| case.verdicts.len())
        .sum::<usize>();
    for case in &report.cases {
        match case.status {
            Status::Pass => totals.pass += 1,
            Status::Fail => totals.fail += 1,
            Status::NeedsReview => totals.needs_review += 1,
        }
    }
    totals.judge_calls += report.judge_calls;
}

pub fn benchmark(
    suite: &Suite,
    judge: Option<&mut dyn Judge>,
    config: Option<&JudgeConfig>,
    iterations: usize,
    judge_mode: BenchmarkJudgeMode,
) -> Result<BenchmarkReport, String> {
    benchmark_detailed(suite, judge, config, iterations, judge_mode).map(|(report, _)| report)
}

pub fn benchmark_detailed(
    suite: &Suite,
    mut judge: Option<&mut dyn Judge>,
    config: Option<&JudgeConfig>,
    iterations: usize,
    judge_mode: BenchmarkJudgeMode,
) -> Result<(BenchmarkReport, BenchmarkStatistics), String> {
    if iterations == 0 {
        return Err("benchmark iterations must be greater than zero".into());
    }
    let deterministic_suite = benchmark_suite(suite, false);
    let judge_suite = benchmark_suite(suite, true);
    let mut deterministic = BenchmarkTierReport {
        iterations,
        cases: 0,
        verdicts: 0,
        pass: 0,
        fail: 0,
        needs_review: 0,
        judge_calls: 0,
    };
    let mut judge_tier = deterministic.clone();
    let mut deterministic_attempts = Vec::new();
    let mut judge_attempts = Vec::new();
    for iteration in 0..iterations {
        let deterministic_report = evaluate(&deterministic_suite, None, None);
        benchmark_tier(&deterministic_report, &mut deterministic);
        for case in &deterministic_report.cases {
            deterministic_attempts.push(stats::Attempt {
                task_id: case.id.clone(),
                attempt_id: Some(format!("iteration-{iteration}")),
                result: stats::BinaryOutcome::from_status(&case.status),
                weight: None,
            });
        }
        let report = match judge.as_mut() {
            Some(judge) => evaluate(&judge_suite, Some(&mut **judge), config),
            None => evaluate(&judge_suite, None, config),
        };
        benchmark_tier(&report, &mut judge_tier);
        for case in &report.cases {
            judge_attempts.push(stats::Attempt {
                task_id: case.id.clone(),
                attempt_id: Some(format!("iteration-{iteration}")),
                result: stats::BinaryOutcome::from_status(&case.status),
                weight: None,
            });
        }
    }
    let scope = match judge_mode {
        BenchmarkJudgeMode::LocalFixture => "local fixture; not a production benchmark",
        BenchmarkJudgeMode::HostedHttp => "user-supplied HTTP endpoint; not a production benchmark",
    };
    let statistics = BenchmarkStatistics {
        deterministic: benchmark_consistency(deterministic_attempts, iterations)?,
        judge: benchmark_consistency(judge_attempts, iterations)?,
    };
    Ok((
        BenchmarkReport {
            scope: scope.into(),
            judge_mode,
            deterministic,
            judge: judge_tier,
        },
        statistics,
    ))
}

fn benchmark_consistency(
    attempts: Vec<stats::Attempt>,
    k: usize,
) -> Result<stats::ConsistencyReport, String> {
    if attempts.is_empty() {
        return stats::consistency(&stats::ConsistencyInput {
            attempts: vec![stats::Attempt {
                task_id: "no-cases-in-tier".into(),
                attempt_id: None,
                result: stats::BinaryOutcome::Invalid,
                weight: None,
            }],
            k,
        });
    }
    stats::consistency(&stats::ConsistencyInput { attempts, k })
}

pub fn classify_changes(paths: &[String]) -> Vec<Change> {
    let mut found = BTreeSet::new();
    for path in paths {
        let name = path.replace('\\', "/").to_ascii_lowercase();
        let segments: Vec<_> = name.split('/').collect();
        let filename = segments.last().copied().unwrap_or_default();
        let category = if segments.iter().any(|s| {
            matches!(
                *s,
                "instructions" | "prompts" | "prompt" | "skills" | "rules"
            )
        }) || matches!(
            filename,
            "agents.md"
                | "claude.md"
                | "gemini.md"
                | "copilot-instructions.md"
                | "system.md"
                | "instructions.md"
        ) || filename.ends_with(".prompt.md")
        {
            Change::Instructions
        } else if segments.iter().any(|s| {
            matches!(
                *s,
                "tests" | "test" | "evals" | "eval" | "fixtures" | "snapshots"
            )
        }) || segments
            .windows(2)
            .any(|pair| pair == [".github", "workflows"])
            || filename.starts_with("eval")
            || filename.starts_with("test_")
            || filename.contains(".test.")
        {
            Change::Evaluation
        } else if segments.iter().any(|s| {
            matches!(
                *s,
                "data" | "datasets" | "evidence" | "knowledge" | "corpus"
            )
        }) || filename.ends_with(".csv")
            || filename.ends_with(".jsonl")
        {
            Change::Data
        } else if segments
            .iter()
            .any(|s| matches!(*s, "models" | "model" | "providers" | "adapters"))
            || filename.starts_with("model")
            || filename.starts_with("provider")
        {
            Change::Model
        } else if segments
            .iter()
            .any(|s| matches!(*s, "tools" | "tool" | "mcp" | "integrations" | "api"))
            || filename.starts_with("tool")
            || filename.starts_with("mcp")
        {
            Change::Tool
        } else {
            continue;
        };
        found.insert(match category {
            Change::Instructions => 0,
            Change::Tool => 1,
            Change::Data => 2,
            Change::Model => 3,
            Change::Evaluation => 4,
        });
    }
    found
        .into_iter()
        .map(|index| match index {
            0 => Change::Instructions,
            1 => Change::Tool,
            2 => Change::Data,
            3 => Change::Model,
            _ => Change::Evaluation,
        })
        .collect()
}
