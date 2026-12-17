use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::process::ExitCode;

use agent_eval_gate::{
    BenchmarkJudgeMode, BenchmarkReport, BenchmarkStatistics, CalibrationCase, CounterfactualProbe,
    Judge, JudgeConfig, Report, Status, Suite, attribute_reports, attribution, benchmark_detailed,
    classify_changes, evaluate,
    judge::{FixtureJudge, HttpJudge},
    stats::{
        CaseMixKind, calibrate_detailed, case_mix, compare, consistency, parse_compare_json,
        parse_consistency_json, parse_mix_json, require_minimum_kappa,
    },
    validate,
};
use serde::Serialize;

fn read<T: serde::de::DeserializeOwned>(path: &str) -> Result<T, String> {
    let text =
        fs::read_to_string(Path::new(path)).map_err(|e| format!("cannot read {path}: {e}"))?;
    serde_json::from_str(&text).map_err(|e| format!("invalid JSON in {path}: {e}"))
}

fn git_changes(base: &str) -> Result<Vec<String>, String> {
    if base.starts_with('-') {
        return Err("git base cannot start with '-'".into());
    }
    let output = Command::new("git")
        .args(["diff", "--name-only", "-z", base, "--"])
        .output()
        .map_err(|error| format!("cannot run git: {error}"))?;
    if !output.status.success() {
        return Err(format!(
            "git diff failed: {}",
            String::from_utf8_lossy(&output.stderr).trim()
        ));
    }
    String::from_utf8(output.stdout)
        .map_err(|error| format!("git returned invalid UTF-8: {error}"))
        .map(|value| {
            value
                .split('\0')
                .filter(|path| !path.is_empty())
                .map(str::to_owned)
                .collect()
        })
}

fn read_text(path: &str) -> Result<String, String> {
    fs::read_to_string(Path::new(path)).map_err(|error| format!("cannot read {path}: {error}"))
}

#[derive(Serialize)]
struct EnrichedBenchmarkReport {
    #[serde(flatten)]
    benchmark: BenchmarkReport,
    statistics: BenchmarkStatistics,
}

fn parse_finite(value: &str, option: &str) -> Result<f64, String> {
    value
        .parse::<f64>()
        .ok()
        .filter(|number| number.is_finite())
        .ok_or_else(|| format!("{option} must be a finite number"))
}

fn run() -> Result<Status, String> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() == 1 && (args[0] == "--help" || args[0] == "-h") {
        println!(
            "agent-eval-gate <suite.json> [--judge-config <config.json>] [--changes-from-git <base>] [--judge-url <url>] [--judge-token-env <name>]"
        );
        println!(
            "agent-eval-gate benchmark <suite.json> --judge-config <config.json> [--iterations <n>] [--judge-url <url>] [--judge-token-env <name>]"
        );
        println!(
            "agent-eval-gate attribute <baseline-report.json> <current-report.json> <current-suite.json> [--probes <probes.json>]"
        );
        println!(
            "agent-eval-gate compare <observations.json> [--confidence <0-1>] [--bootstrap-replicates <n>] [--seed <n>]"
        );
        println!("agent-eval-gate consistency <attempts.json> [--k <n>]");
        println!("agent-eval-gate mix <cases.json> [--production-weights <weights.json>]");
        println!(
            "agent-eval-gate calibrate <cases.json> --judge-url <url> --model <model> --rubric-version <version> [--minimum-kappa <-1..1>]"
        );
        println!(
            "The CLI runs deterministic checks only; semantic assertions need review without a judge adapter."
        );
        return Ok(Status::Pass);
    }
    if args.is_empty() {
        return Err("usage: agent-eval-gate <suite.json> [--judge-config <config.json>] [--changes-from-git <base>]".into());
    }
    if args[0] == "attribute" {
        if args.len() != 4 && args.len() != 6 {
            return Err("usage: agent-eval-gate attribute <baseline-report.json> <current-report.json> <current-suite.json> [--probes <probes.json>]".into());
        }
        let baseline: Report = read(&args[1])?;
        let current: Report = read(&args[2])?;
        let suite: Suite = read(&args[3])?;
        let probes: Vec<CounterfactualProbe> = match args.get(4).map(String::as_str) {
            None => Vec::new(),
            Some("--probes") => read(&args[5])?,
            Some(_) => return Err("invalid attribution option".into()),
        };
        let report = attribute_reports(&baseline, &current, &suite, &probes);
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
        );
        return Ok(Status::Pass);
    }
    if args[0] == "compare" {
        if args.len() < 2 {
            return Err("usage: agent-eval-gate compare <observations.json> [--confidence <0-1>] [--bootstrap-replicates <n>] [--seed <n>]".into());
        }
        let mut input = parse_compare_json(&read_text(&args[1])?)?;
        let mut index = 2;
        while index < args.len() {
            match (args[index].as_str(), args.get(index + 1)) {
                ("--confidence", Some(value)) => {
                    input.confidence = parse_finite(value, "--confidence")?;
                }
                ("--bootstrap-replicates", Some(value)) => {
                    input.bootstrap_replicates = value
                        .parse()
                        .map_err(|_| "--bootstrap-replicates must be an integer".to_string())?;
                }
                ("--seed", Some(value)) => {
                    input.seed = value
                        .parse()
                        .map_err(|_| "--seed must be an integer".to_string())?;
                }
                _ => return Err("invalid compare option".into()),
            }
            index += 2;
        }
        let report = compare(&input)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
        );
        return Ok(Status::Pass);
    }
    if args[0] == "consistency" {
        if args.len() < 2 {
            return Err("usage: agent-eval-gate consistency <attempts.json> [--k <n>]".into());
        }
        let mut input = parse_consistency_json(&read_text(&args[1])?)?;
        let mut index = 2;
        while index < args.len() {
            match (args[index].as_str(), args.get(index + 1)) {
                ("--k", Some(value)) => {
                    input.k = value
                        .parse()
                        .map_err(|_| "--k must be a positive integer".to_string())?;
                }
                _ => return Err("invalid consistency option".into()),
            }
            index += 2;
        }
        let report = consistency(&input)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
        );
        return Ok(Status::Pass);
    }
    if args[0] == "mix" {
        if args.len() < 2 {
            return Err(
                "usage: agent-eval-gate mix <cases.json> [--production-weights <weights.json>]"
                    .into(),
            );
        }
        let mut input = parse_mix_json(&read_text(&args[1])?)?;
        let mut index = 2;
        while index < args.len() {
            match (args[index].as_str(), args.get(index + 1)) {
                ("--production-weights", Some(path)) => {
                    let text = read_text(path)?;
                    let value: serde_json::Value =
                        serde_json::from_str(&text).map_err(|error| error.to_string())?;
                    let weights = value.get("production_weights").cloned().unwrap_or(value);
                    input.production_weights = serde_json::from_value::<
                        std::collections::BTreeMap<CaseMixKind, f64>,
                    >(weights)
                    .map_err(|error| error.to_string())?;
                }
                _ => return Err("invalid mix option".into()),
            }
            index += 2;
        }
        let report = case_mix(&input)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&report).map_err(|error| error.to_string())?
        );
        return Ok(Status::Pass);
    }
    if args[0] == "calibrate" {
        if args.len() < 8 {
            return Err("usage: agent-eval-gate calibrate <cases.json> --judge-url <url> --model <model> --rubric-version <version> [--judge-token-env <name>] [--minimum-kappa <-1..1>]".into());
        }
        let cases: Vec<CalibrationCase> = read(&args[1])?;
        let mut url = None;
        let mut model = None;
        let mut rubric = None;
        let mut token = None;
        let mut minimum_kappa = None;
        let mut index = 2;
        while index < args.len() {
            match (args[index].as_str(), args.get(index + 1)) {
                ("--judge-url", Some(value)) => url = Some(value.as_str()),
                ("--model", Some(value)) => model = Some(value.as_str()),
                ("--rubric-version", Some(value)) => rubric = Some(value.as_str()),
                ("--judge-token-env", Some(value)) => token = Some(value.clone()),
                ("--minimum-kappa", Some(value)) => {
                    minimum_kappa = Some(parse_finite(value, "--minimum-kappa")?);
                }
                _ => return Err("invalid calibration option".into()),
            }
            index += 2;
        }
        let (Some(url), Some(model), Some(rubric)) = (url, model, rubric) else {
            return Err("calibration requires URL, model, and rubric version".into());
        };
        let mut judge = HttpJudge::new(url, token, model, rubric)?;
        let result = calibrate_detailed(&mut judge, model, rubric, &cases)?;
        if let Some(minimum) = minimum_kappa {
            require_minimum_kappa(&result, minimum)?;
        }
        println!(
            "{}",
            serde_json::to_string_pretty(&result).map_err(|e| e.to_string())?
        );
        return Ok(Status::Pass);
    }
    if args[0] == "benchmark" {
        if args.len() < 4 {
            return Err("usage: agent-eval-gate benchmark <suite.json> --judge-config <config.json> [--iterations <n>] [--judge-url <url>] [--judge-token-env <name>]".into());
        }
        let suite: Suite = read(&args[1])?;
        validate(&suite)?;
        let mut config: Option<JudgeConfig> = None;
        let mut url = None;
        let mut token = None;
        let mut iterations = 1;
        let mut index = 2;
        while index < args.len() {
            match (args[index].as_str(), args.get(index + 1)) {
                ("--judge-config", Some(value)) => config = Some(read(value)?),
                ("--judge-url", Some(value)) => url = Some(value.clone()),
                ("--judge-token-env", Some(value)) => token = Some(value.clone()),
                ("--iterations", Some(value)) => {
                    iterations = value
                        .parse()
                        .map_err(|_| "--iterations must be a positive integer".to_string())?;
                }
                _ => return Err("invalid benchmark option".into()),
            }
            index += 2;
        }
        let config = config.ok_or("benchmark requires --judge-config")?;
        if token.is_some() && url.is_none() {
            return Err("--judge-token-env requires --judge-url".into());
        }
        let (mut local, mut hosted): (Option<FixtureJudge>, Option<HttpJudge>) =
            match url.as_deref() {
                Some(endpoint) => (
                    None,
                    Some(HttpJudge::new(
                        endpoint,
                        token,
                        &config.model,
                        &config.rubric_version,
                    )?),
                ),
                None => (Some(FixtureJudge), None),
            };
        let mode = if hosted.is_some() {
            BenchmarkJudgeMode::HostedHttp
        } else {
            BenchmarkJudgeMode::LocalFixture
        };
        let judge: &mut dyn Judge = if let Some(judge) = hosted.as_mut() {
            judge
        } else {
            local.as_mut().ok_or("local fixture judge is unavailable")?
        };
        let (report, statistics) =
            benchmark_detailed(&suite, Some(judge), Some(&config), iterations, mode)?;
        println!(
            "{}",
            serde_json::to_string_pretty(&EnrichedBenchmarkReport {
                benchmark: report,
                statistics,
            })
            .map_err(|error| error.to_string())?
        );
        return Ok(Status::Pass);
    }
    let mut suite: Suite = read(&args[0])?;
    validate(&suite)?;
    let mut config: Option<JudgeConfig> = None;
    let mut url = None;
    let mut token = None;
    let mut index = 1;
    while index < args.len() {
        match args[index].as_str() {
            "--judge-config" if index + 1 < args.len() => {
                config = Some(read(&args[index + 1])?);
                index += 2;
            }
            "--changes-from-git" if index + 1 < args.len() => {
                suite
                    .changes
                    .extend(classify_changes(&git_changes(&args[index + 1])?));
                index += 2;
            }
            "--judge-url" if index + 1 < args.len() => {
                url = Some(args[index + 1].clone());
                index += 2;
            }
            "--judge-token-env" if index + 1 < args.len() => {
                token = Some(args[index + 1].clone());
                index += 2;
            }
            option => return Err(format!("unknown or incomplete option: {option}")),
        }
    }
    if token.is_some() && url.is_none() {
        return Err("--judge-token-env requires --judge-url".into());
    }
    if url.is_some() && config.is_none() {
        return Err("--judge-url requires --judge-config".into());
    }
    let mut http = match (&url, &config) {
        (Some(url), Some(config)) => Some(HttpJudge::new(
            url,
            token,
            &config.model,
            &config.rubric_version,
        )?),
        _ => None,
    };
    let mut report = evaluate(
        &suite,
        http.as_mut()
            .map(|judge| judge as &mut dyn agent_eval_gate::Judge),
        config.as_ref(),
    );
    attribution(&mut report, &suite);
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    );
    Ok(report.status)
}

fn main() -> ExitCode {
    match run() {
        Ok(Status::Pass) => ExitCode::SUCCESS,
        Ok(Status::Fail) => ExitCode::from(1),
        Ok(Status::NeedsReview) => ExitCode::from(2),
        Err(error) => {
            eprintln!("{error}");
            ExitCode::from(3)
        }
    }
}
