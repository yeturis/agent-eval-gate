use std::env;
use std::fs;
use std::path::Path;
use std::process::Command;
use std::process::ExitCode;

use agent_eval_gate::{
    JudgeConfig, Status, Suite, attribution, classify_changes, evaluate, validate,
};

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

fn run() -> Result<Status, String> {
    let args: Vec<_> = env::args().skip(1).collect();
    if args.len() == 1 && (args[0] == "--help" || args[0] == "-h") {
        println!(
            "agent-eval-gate <suite.json> [--judge-config <config.json>] [--changes-from-git <base>]"
        );
        println!(
            "The CLI runs deterministic checks only; semantic assertions need review without a judge adapter."
        );
        return Ok(Status::Pass);
    }
    if args.is_empty() {
        return Err("usage: agent-eval-gate <suite.json> [--judge-config <config.json>] [--changes-from-git <base>]".into());
    }
    let mut suite: Suite = read(&args[0])?;
    validate(&suite)?;
    let mut config: Option<JudgeConfig> = None;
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
            option => return Err(format!("unknown or incomplete option: {option}")),
        }
    }
    let mut report = evaluate(&suite, None, config.as_ref());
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
