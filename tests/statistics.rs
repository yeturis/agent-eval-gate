use std::collections::BTreeMap;

use agent_eval_gate::{
    CalibrationCase, Judge, JudgeResult, Status, Trace,
    stats::{
        Attempt, BinaryOutcome, CaseMixKind, CompareInput, ConsistencyInput, MixInput,
        MixObservation, PairedObservation, calibrate_detailed, case_mix, compare, consistency,
        parse_compare_json, parse_consistency_json, parse_mix_json, require_minimum_kappa,
    },
};

fn paired(baseline: bool, current: bool, cluster: Option<&str>) -> PairedObservation {
    PairedObservation {
        id: None,
        baseline: if baseline {
            BinaryOutcome::Pass
        } else {
            BinaryOutcome::Fail
        },
        current: if current {
            BinaryOutcome::Pass
        } else {
            BinaryOutcome::Fail
        },
        cluster_id: cluster.map(str::to_owned),
        weight: None,
    }
}

#[test]
fn independent_paired_comparison_uses_exact_mcnemar_and_reports_exclusions() {
    let mut observations = vec![
        paired(false, true, None),
        paired(false, true, None),
        paired(false, true, None),
        paired(false, true, None),
        paired(true, true, None),
        paired(false, false, None),
    ];
    observations.push(PairedObservation {
        id: Some("abstention".into()),
        baseline: BinaryOutcome::Fail,
        current: BinaryOutcome::Abstain,
        cluster_id: None,
        weight: None,
    });
    let report = compare(&CompareInput::from_observations(observations)).unwrap();
    assert_eq!(report.eligible, 6);
    assert_eq!(report.excluded, 1);
    assert_eq!(report.current_only_pass, 4);
    assert_eq!(report.baseline_only_pass, 0);
    assert!((report.delta - 2.0 / 3.0).abs() < 1e-12);
    assert!((report.mcnemar.unwrap() - 0.125).abs() < 1e-12);
    assert!(!report.significant);
    assert!(report.delta_confidence_interval.lower <= report.delta);
    assert_eq!(report.clusters, 0);
}

#[test]
fn clustered_comparison_uses_reproducible_cluster_bootstrap() {
    let mut observations = Vec::new();
    for cluster in ["a", "b", "c", "d"] {
        observations.push(paired(false, true, Some(cluster)));
        observations.push(paired(true, true, Some(cluster)));
    }
    let input = CompareInput {
        observations,
        confidence: 0.9,
        bootstrap_replicates: 500,
        seed: 7,
    };
    let first = compare(&input).unwrap();
    let second = compare(&input).unwrap();
    assert_eq!(
        first.delta_confidence_interval,
        second.delta_confidence_interval
    );
    assert_eq!(first.clusters, 4);
    assert_eq!(
        first.delta_confidence_interval.method,
        "clustered percentile bootstrap"
    );
    assert_eq!(first.mcnemar, None);
}

#[test]
fn exact_mcnemar_marks_large_discordant_change_as_significant() {
    let observations = (0..8).map(|_| paired(false, true, None)).collect();
    let report = compare(&CompareInput::from_observations(observations)).unwrap();
    assert!((report.mcnemar.unwrap() - 0.0078125).abs() < 1e-12);
    assert!(report.significant);
}

#[test]
fn weighted_comparison_does_not_claim_unweighted_exact_significance() {
    let mut observations = vec![paired(false, true, None), paired(true, true, None)];
    observations[0].weight = Some(2.0);
    let report = compare(&CompareInput::from_observations(observations)).unwrap();
    assert_eq!(report.mcnemar, None);
    assert_eq!(
        report.delta_confidence_interval.method,
        "weighted paired percentile bootstrap"
    );
}

#[test]
fn comparison_rejects_invalid_and_zero_total_weights() {
    let mut invalid = paired(false, true, None);
    invalid.weight = Some(f64::NAN);
    assert!(
        compare(&CompareInput::from_observations(vec![invalid]))
            .unwrap_err()
            .contains("finite")
    );

    let mut zero = paired(false, true, None);
    zero.weight = Some(0.0);
    assert!(
        compare(&CompareInput::from_observations(vec![zero]))
            .unwrap_err()
            .contains("positive")
    );
}

#[test]
fn consistency_reports_unbiased_pass_power_k_and_pass_at_k_denominators() {
    let attempts = [
        ("a", BinaryOutcome::Pass),
        ("a", BinaryOutcome::Pass),
        ("a", BinaryOutcome::Fail),
        ("b", BinaryOutcome::Pass),
        ("b", BinaryOutcome::Abstain),
        ("c", BinaryOutcome::Fail),
        ("c", BinaryOutcome::Fail),
    ]
    .into_iter()
    .map(|(task_id, result)| Attempt {
        task_id: task_id.into(),
        attempt_id: None,
        result,
        weight: None,
    })
    .collect();
    let report = consistency(&ConsistencyInput { attempts, k: 2 }).unwrap();
    assert_eq!(report.eligible_task_denominator, 2);
    assert_eq!(report.excluded_task_denominator, 1);
    assert_eq!(report.eligible_attempt_denominator, 6);
    assert_eq!(report.excluded_attempt_denominator, 1);
    assert!((report.tasks[0].pass_power_k.unwrap() - 1.0 / 3.0).abs() < 1e-12);
    assert_eq!(report.tasks[0].pass_at_k, Some(1.0));
    assert_eq!(report.tasks[2].pass_at_k, Some(0.0));
}

#[test]
fn consistency_rejects_incoherent_task_weights_and_handles_large_attempts() {
    let mut attempts = (0..1_200)
        .map(|index| Attempt {
            task_id: "large".into(),
            attempt_id: Some(index.to_string()),
            result: if index == 0 {
                BinaryOutcome::Pass
            } else {
                BinaryOutcome::Fail
            },
            weight: Some(1.0),
        })
        .collect::<Vec<_>>();
    let report = consistency(&ConsistencyInput {
        attempts: attempts.clone(),
        k: 2,
    })
    .unwrap();
    assert!(report.tasks[0].pass_power_k.unwrap().is_finite());
    assert_eq!(report.tasks[0].pass_power_k, Some(0.0));

    attempts[1].weight = Some(2.0);
    assert!(
        consistency(&ConsistencyInput { attempts, k: 2 })
            .unwrap_err()
            .contains("consistent")
    );
}

#[test]
fn mix_reports_positive_negative_edge_and_target_weights() {
    let production_weights = BTreeMap::from([
        (CaseMixKind::Positive, 0.2),
        (CaseMixKind::Negative, 0.5),
        (CaseMixKind::Edge, 0.3),
    ]);
    let observations = [
        (CaseMixKind::Positive, Some(BinaryOutcome::Pass)),
        (CaseMixKind::Positive, Some(BinaryOutcome::Pass)),
        (CaseMixKind::Negative, Some(BinaryOutcome::Fail)),
        (CaseMixKind::Edge, Some(BinaryOutcome::Pass)),
        (CaseMixKind::Edge, Some(BinaryOutcome::Abstain)),
    ]
    .into_iter()
    .map(|(case_mix, result)| MixObservation {
        id: None,
        case_mix,
        result,
        weight: None,
    })
    .collect();
    let report = case_mix(&MixInput {
        observations,
        production_weights,
    })
    .unwrap();
    assert_eq!(report.cases, 5);
    assert_eq!(report.eligible, 4);
    assert_eq!(report.excluded, 1);
    assert_eq!(report.buckets[2].pass_rate, Some(1.0));
    assert!((report.weighted_pass_rate.unwrap() - 0.5).abs() < 1e-12);
    assert!(report.production_weights_applied);
}

struct CalibrationJudge;

impl Judge for CalibrationJudge {
    fn evaluate(
        &mut self,
        case_id: &str,
        _rubric: &str,
        _trace: &Trace,
    ) -> Result<JudgeResult, String> {
        let (status, confidence) = match case_id {
            "one" => (Status::Pass, 0.9),
            "two" => (Status::Fail, 0.9),
            "three" => (Status::Pass, 0.9),
            "four" => (Status::NeedsReview, 0.9),
            "one-more" => (Status::Pass, 0.9),
            _ => (Status::Pass, f64::NAN),
        };
        Ok(JudgeResult { status, confidence })
    }
}

fn calibration_case(id: &str, expected: Status, raters: Option<Vec<&str>>) -> CalibrationCase {
    let mut evidence = BTreeMap::new();
    if let Some(raters) = raters {
        evidence.insert(
            "inter_rater_labels".into(),
            serde_json::to_value(raters).unwrap(),
        );
    }
    CalibrationCase {
        id: id.into(),
        rubric: "judge the result".into(),
        trace: Trace {
            calls: vec![],
            output: BTreeMap::new(),
            evidence,
        },
        expected,
    }
}

#[test]
fn detailed_calibration_reports_kappa_abstentions_invalid_and_inter_rater_agreement() {
    let cases = vec![
        calibration_case("one", Status::Pass, Some(vec!["pass", "pass"])),
        calibration_case("two", Status::Pass, Some(vec!["pass", "fail"])),
        calibration_case("three", Status::Fail, Some(vec!["fail", "fail"])),
        calibration_case("four", Status::Fail, Some(vec!["fail", "abstain"])),
        calibration_case("five", Status::Fail, None),
        calibration_case("skipped", Status::NeedsReview, None),
    ];
    let report =
        calibrate_detailed(&mut CalibrationJudge, "judge-v2", "rubric-v2", &cases).unwrap();
    assert_eq!(report.samples, 6);
    assert_eq!(report.eligible, 3);
    assert_eq!(report.abstentions, 2);
    assert_eq!(report.invalid, 1);
    assert_eq!(report.excluded, 3);
    assert!((report.raw_agreement - 1.0 / 3.0).abs() < 1e-12);
    assert!(report.cohen_kappa.is_some());
    assert_eq!(report.inter_rater.as_ref().unwrap().eligible_pairs, 3);
    assert!(
        (report.inter_rater.as_ref().unwrap().raw_agreement.unwrap() - 2.0 / 3.0).abs() < 1e-12
    );
    assert!(require_minimum_kappa(&report, -1.0).is_ok());
    assert!(require_minimum_kappa(&report, 1.0).is_err());
}

#[test]
fn degenerate_kappa_is_not_treated_as_unbounded_evidence() {
    let cases = vec![
        calibration_case("one", Status::Pass, None),
        calibration_case("one-more", Status::Pass, None),
    ];
    let report =
        calibrate_detailed(&mut CalibrationJudge, "judge-v2", "rubric-v2", &cases).unwrap();
    assert_eq!(report.cohen_kappa, None);
    assert!(require_minimum_kappa(&report, 0.0).is_err());
}

#[test]
fn calibration_rejects_empty_identity_metadata() {
    let cases = vec![calibration_case("one", Status::Pass, None)];
    assert!(calibrate_detailed(&mut CalibrationJudge, " ", "rubric", &cases).is_err());
    assert!(calibrate_detailed(&mut CalibrationJudge, "judge", "\t", &cases).is_err());
}

#[test]
fn local_fixture_parsers_accept_arrays_and_wrappers() {
    let compare =
        parse_compare_json(r#"[{"baseline":"pass","current":"fail","cluster_id":"a"}]"#).unwrap();
    assert_eq!(compare.observations.len(), 1);
    let consistency =
        parse_consistency_json(r#"{"k":2,"records":[{"task_id":"a","outcome":true}]}"#).unwrap();
    assert_eq!(consistency.k, 2);
    let mix = parse_mix_json(r#"{"cases":[{"id":"e","label":"edge"}]}"#).unwrap();
    assert_eq!(mix.observations.len(), 1);
}
