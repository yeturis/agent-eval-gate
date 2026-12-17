use agent_eval_gate::*;

fn fixture(text: &str) -> Suite {
    serde_json::from_str(text).unwrap()
}

fn suite() -> Suite {
    fixture(include_str!("../fixtures/passing.json"))
}

fn semantic() -> Suite {
    fixture(include_str!("../fixtures/semantic.json"))
}

fn config() -> JudgeConfig {
    JudgeConfig {
        model: "judge-v1".into(),
        rubric_version: "shipping-v1".into(),
        minimum_samples: 3,
        minimum_agreement: 0.8,
        minimum_confidence: 0.9,
        maximum_calls: 2,
        minimum_kappa: None,
        calibration: JudgeCalibration {
            model: "judge-v1".into(),
            rubric_version: "shipping-v1".into(),
            samples: 3,
            agreement: 0.9,
            kappa: None,
        },
    }
}

#[test]
fn optional_runtime_kappa_gate_blocks_missing_or_low_evidence() {
    let mut config = config();
    config.minimum_kappa = Some(0.7);
    let mut judge = JudgeStub {
        calls: 0,
        result: Status::Pass,
        confidence: 1.0,
    };
    assert_eq!(
        evaluate(&semantic(), Some(&mut judge), Some(&config)).status,
        Status::NeedsReview
    );
    assert_eq!(judge.calls, 0);
    config.calibration.kappa = Some(0.8);
    assert_eq!(
        evaluate(&semantic(), Some(&mut judge), Some(&config)).status,
        Status::Pass
    );
    assert_eq!(judge.calls, 1);
}

struct JudgeStub {
    calls: usize,
    result: Status,
    confidence: f64,
}

impl Judge for JudgeStub {
    fn evaluate(
        &mut self,
        _case: &str,
        _rubric: &str,
        _trace: &Trace,
    ) -> Result<JudgeResult, String> {
        self.calls += 1;
        Ok(JudgeResult {
            status: self.result.clone(),
            confidence: self.confidence,
        })
    }
}

#[test]
fn deterministic_suite_costs_zero_and_checks_exact_data_and_trajectory() {
    let suite = suite();
    assert!(validate(&suite).is_ok());
    let mut judge = JudgeStub {
        calls: 0,
        result: Status::Fail,
        confidence: 1.0,
    };
    let report = evaluate(&suite, Some(&mut judge), Some(&config()));
    assert_eq!(report.status, Status::Pass);
    assert_eq!(report.judge_calls, 0);
    assert_eq!(judge.calls, 0);
    assert_eq!(report.cases[0].verdicts.len(), 5);
}

#[test]
fn mismatching_truth_and_trajectory_fail_and_tag_candidates() {
    let suite = fixture(include_str!("../fixtures/failing.json"));
    let mut report = evaluate(&suite, None, None);
    attribution(&mut report, &suite);
    assert_eq!(report.status, Status::Fail);
    let verdicts = &report.cases[0].verdicts;
    assert_eq!(verdicts[0].candidates[0], Fault::Instructions);
    assert_eq!(verdicts[1].candidates[0], Fault::Instructions);
    assert!(verdicts[1].candidates.contains(&Fault::Data));
}

#[test]
fn exact_call_detects_extra_arguments_and_wrong_positions() {
    let mut suite = suite();
    suite.cases[0].trace.calls[1]
        .arguments
        .insert("extra".into(), serde_json::json!(true));
    assert_eq!(evaluate(&suite, None, None).status, Status::Fail);
    suite.cases[0].trace.calls.reverse();
    assert_eq!(evaluate(&suite, None, None).status, Status::Fail);
}

#[test]
fn missing_evidence_fails_instead_of_matching_missing_output() {
    let mut suite = suite();
    suite.cases[0].trace.evidence.clear();
    suite.cases[0].trace.output.remove("fee");
    let report = evaluate(&suite, None, None);
    assert_eq!(report.status, Status::Fail);
    assert!(
        report.cases[0].verdicts[4]
            .detail
            .contains("evidence field")
    );
}

#[test]
fn calibrated_semantic_case_calls_judge_only_for_semantic_assertions() {
    let mut suite = suite();
    suite.cases.extend(semantic().cases);
    let mut judge = JudgeStub {
        calls: 0,
        result: Status::Pass,
        confidence: 0.95,
    };
    let report = evaluate(&suite, Some(&mut judge), Some(&config()));
    assert_eq!(report.status, Status::Pass);
    assert_eq!(report.judge_calls, 1);
    assert_eq!(judge.calls, 1);
    assert_eq!(report.cases[1].verdicts[0].judge_confidence, Some(0.95));
}

#[test]
fn invalid_or_unmatched_calibration_is_not_used() {
    let suite = semantic();
    for mutate in 0..5 {
        let mut config = config();
        match mutate {
            0 => config.calibration.model = "old-judge".into(),
            1 => config.calibration.rubric_version = "old-rubric".into(),
            2 => config.calibration.samples = 1,
            3 => config.calibration.agreement = 0.5,
            _ => config.minimum_samples = 0,
        }
        let mut judge = JudgeStub {
            calls: 0,
            result: Status::Pass,
            confidence: 1.0,
        };
        let report = evaluate(&suite, Some(&mut judge), Some(&config));
        assert_eq!(report.status, Status::NeedsReview);
        assert_eq!(judge.calls, 0);
        assert_eq!(report.semantic_pending, 1);
    }
}

#[test]
fn low_confidence_or_invalid_confidence_cannot_pass() {
    for confidence in [0.5, f64::NAN, f64::INFINITY] {
        let mut judge = JudgeStub {
            calls: 0,
            result: Status::Pass,
            confidence,
        };
        let report = evaluate(&semantic(), Some(&mut judge), Some(&config()));
        assert_eq!(report.status, Status::NeedsReview);
        assert_eq!(report.judge_calls, 1);
    }
}

#[test]
fn judge_fail_is_not_hidden_and_budget_is_global() {
    let mut suite = semantic();
    suite.cases.push(suite.cases[0].clone());
    suite.cases[1].id = "second".into();
    suite.cases.push(suite.cases[0].clone());
    suite.cases[2].id = "third".into();
    let mut judge = JudgeStub {
        calls: 0,
        result: Status::Fail,
        confidence: 1.0,
    };
    let mut config = config();
    config.maximum_calls = 1;
    let report = evaluate(&suite, Some(&mut judge), Some(&config));
    assert_eq!(report.status, Status::Fail);
    assert_eq!(report.judge_calls, 1);
    assert_eq!(report.semantic_pending, 2);
}

#[test]
fn suite_validation_rejects_empty_cases_and_duplicate_ids() {
    let mut suite = suite();
    suite.cases.push(suite.cases[0].clone());
    assert!(validate(&suite).is_err());
    suite.cases.clear();
    assert!(validate(&suite).is_err());
}

#[test]
fn classifier_detects_instruction_paths_including_copilot_and_deduplicates() {
    let paths = [
        "prompts/system.md",
        ".github/copilot-instructions.md",
        "tools/search.rs",
        "data/order.csv",
        "models/router.rs",
        ".github/workflows/eval.yml",
        "README.md",
    ];
    assert_eq!(
        classify_changes(&paths.map(str::to_owned)),
        vec![
            Change::Instructions,
            Change::Tool,
            Change::Data,
            Change::Model,
            Change::Evaluation
        ]
    );
}

#[test]
fn report_comparison_keeps_faults_as_candidates_until_counterfactual_confirmation() {
    let baseline_suite = suite();
    let baseline = evaluate(&baseline_suite, None, None);
    let mut current_suite = fixture(include_str!("../fixtures/failing.json"));
    current_suite.cases[0].id = "shipping-order".into();
    let current = evaluate(&current_suite, None, None);

    let candidates = attribute_reports(&baseline, &current, &current_suite, &[]);
    assert!(
        candidates
            .findings
            .iter()
            .any(|finding| finding.fault == Fault::Instructions
                && finding.level == AttributionLevel::Candidate)
    );
    let probe = CounterfactualProbe {
        id: "revert-instructions".into(),
        case_id: "shipping-order".into(),
        assertion_index: 0,
        fault: Fault::Instructions,
        without_change_status: Status::Pass,
        detail: Some("baseline instruction used without the proposed edit".into()),
    };
    let confirmed = attribute_reports(&baseline, &current, &current_suite, &[probe]);
    let instruction = confirmed
        .findings
        .iter()
        .find(|finding| finding.fault == Fault::Instructions && finding.assertion_index == 0)
        .unwrap();
    assert_eq!(instruction.level, AttributionLevel::Confirmed);
    assert_eq!(instruction.evidence.baseline_status, Some(Status::Pass));
    assert_eq!(
        instruction
            .evidence
            .counterfactual
            .as_ref()
            .unwrap()
            .without_change_status,
        Status::Pass
    );
}

#[test]
fn counterfactual_cannot_confirm_a_failure_that_already_existed() {
    let baseline_suite = fixture(include_str!("../fixtures/failing.json"));
    let baseline = evaluate(&baseline_suite, None, None);
    let current = evaluate(&baseline_suite, None, None);
    let probe = CounterfactualProbe {
        id: "unrelated-revert".into(),
        case_id: "shipping-order".into(),
        assertion_index: 0,
        fault: Fault::Instructions,
        without_change_status: Status::Pass,
        detail: None,
    };
    let report = attribute_reports(&baseline, &current, &baseline_suite, &[probe]);
    assert!(
        report
            .findings
            .iter()
            .all(|finding| finding.level == AttributionLevel::Candidate)
    );
}

#[test]
fn attribution_matches_baseline_assertions_after_reordering() {
    let baseline_suite = suite();
    let mut baseline = evaluate(&baseline_suite, None, None);
    baseline.cases[0].verdicts.reverse();
    let mut current_suite = fixture(include_str!("../fixtures/failing.json"));
    current_suite.cases[0].id = "shipping-order".into();
    let current = evaluate(&current_suite, None, None);
    let probe = CounterfactualProbe {
        id: "reordered-revert".into(),
        case_id: "shipping-order".into(),
        assertion_index: 0,
        fault: Fault::Instructions,
        without_change_status: Status::Pass,
        detail: None,
    };

    let report = attribute_reports(&baseline, &current, &current_suite, &[probe]);
    let finding = report
        .findings
        .iter()
        .find(|item| item.fault == Fault::Instructions)
        .unwrap();
    assert_eq!(finding.level, AttributionLevel::Confirmed);
    assert_eq!(finding.evidence.baseline_status, Some(Status::Pass));
}

#[test]
fn local_benchmark_reports_deterministic_and_judge_tiers_without_network() {
    let suite = fixture(include_str!("../fixtures/benchmark.json"));
    let config: JudgeConfig =
        serde_json::from_str(include_str!("../fixtures/benchmark-judge.json")).unwrap();
    let mut judge = judge::FixtureJudge;
    let report = benchmark(
        &suite,
        Some(&mut judge),
        Some(&config),
        2,
        BenchmarkJudgeMode::LocalFixture,
    )
    .unwrap();
    assert_eq!(report.scope, "local fixture; not a production benchmark");
    assert_eq!(report.deterministic.iterations, 2);
    assert_eq!(report.deterministic.cases, 2);
    assert_eq!(report.deterministic.verdicts, 4);
    assert_eq!(report.deterministic.pass, 2);
    assert_eq!(report.deterministic.judge_calls, 0);
    assert_eq!(report.judge.cases, 2);
    assert_eq!(report.judge.verdicts, 2);
    assert_eq!(report.judge.pass, 2);
    assert_eq!(report.judge.judge_calls, 2);
}

#[test]
fn cli_exit_codes_distinguish_failure_and_review() {
    let exe = env!("CARGO_BIN_EXE_agent-eval-gate");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for (name, expected) in [
        ("passing.json", 0),
        ("failing.json", 1),
        ("semantic.json", 2),
        ("missing.json", 3),
    ] {
        let status = std::process::Command::new(exe)
            .arg(root.join("fixtures").join(name))
            .output()
            .unwrap()
            .status;
        assert_eq!(status.code(), Some(expected), "{name}");
    }
}

#[test]
fn cli_benchmark_uses_the_checked_in_offline_fixture() {
    let exe = env!("CARGO_BIN_EXE_agent-eval-gate");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    let output = std::process::Command::new(exe)
        .current_dir(root)
        .args([
            "benchmark",
            "fixtures/benchmark.json",
            "--judge-config",
            "fixtures/benchmark-judge.json",
            "--iterations",
            "2",
        ])
        .output()
        .unwrap();
    assert!(output.status.success());
    let value: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    assert!(value["statistics"]["deterministic"]["tasks"].is_array());
    assert_eq!(value["statistics"]["deterministic"]["k"], 2);
    let report: BenchmarkReport = serde_json::from_slice(&output.stdout).unwrap();
    assert_eq!(report.judge_mode, BenchmarkJudgeMode::LocalFixture);
    assert!(report.scope.contains("not a production benchmark"));
    assert_eq!(report.deterministic.judge_calls, 0);
    assert_eq!(report.judge.judge_calls, 2);
}

#[test]
fn cli_statistical_commands_use_only_checked_in_local_fixtures() {
    let exe = env!("CARGO_BIN_EXE_agent-eval-gate");
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR"));
    for (command, fixture) in [
        ("compare", "compare.json"),
        ("consistency", "consistency.json"),
        ("mix", "mix.json"),
    ] {
        let output = std::process::Command::new(exe)
            .current_dir(root)
            .arg(command)
            .arg(root.join("fixtures").join(fixture))
            .output()
            .unwrap();
        assert!(output.status.success(), "{command}");
        let _: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    }
}
