use std::{
    io::Write,
    process::{Command, Stdio},
};

use serde_json::{Value, json};
use tempfile::NamedTempFile;

use crate::{Judge, JudgeResult, Trace};

#[derive(Clone, Copy, Debug, Default)]
pub struct FixtureJudge;

impl Judge for FixtureJudge {
    fn evaluate(
        &mut self,
        case_id: &str,
        _rubric: &str,
        trace: &Trace,
    ) -> Result<JudgeResult, String> {
        trace
            .evidence
            .get("fixture_judge")
            .cloned()
            .ok_or_else(|| format!("case {case_id} is missing evidence.fixture_judge"))
            .and_then(|value| {
                serde_json::from_value(value)
                    .map_err(|error| format!("invalid fixture judge result for {case_id}: {error}"))
            })
    }
}

pub struct HttpJudge {
    endpoint: String,
    token_env: Option<String>,
    model: String,
    rubric_version: String,
}

impl HttpJudge {
    pub fn new(
        endpoint: &str,
        token_env: Option<String>,
        model: &str,
        rubric_version: &str,
    ) -> Result<Self, String> {
        if !(endpoint.starts_with("https://") || endpoint.starts_with("http://")) {
            return Err("judge endpoint must use http:// or https://".into());
        }
        Ok(Self {
            endpoint: endpoint.into(),
            token_env,
            model: model.into(),
            rubric_version: rubric_version.into(),
        })
    }
}

impl Judge for HttpJudge {
    fn evaluate(
        &mut self,
        case_id: &str,
        rubric: &str,
        trace: &Trace,
    ) -> Result<JudgeResult, String> {
        let prompt = format!(
            "Evaluate this rubric using the supplied trace. Return only a JSON object with status (pass, fail, or needs_review) and confidence (0 to 1).\nRubric: {rubric}\nTrace: {}",
            serde_json::to_string(trace).map_err(|e| e.to_string())?
        );
        let request = json!({"model":self.model,"rubric_version":self.rubric_version,"case_id":case_id,"rubric":rubric,"trace":trace,"messages":[{"role":"user","content":prompt}],"response_format":{"type":"json_object"}});
        let mut file = NamedTempFile::new().map_err(|e| e.to_string())?;
        serde_json::to_writer(&mut file, &request).map_err(|e| e.to_string())?;
        file.flush().map_err(|e| e.to_string())?;
        let mut command = Command::new("curl");
        command.args([
            "--silent",
            "--show-error",
            "--fail-with-body",
            "--max-time",
            "15",
            "--proto",
            "=http,https",
            "--request",
            "POST",
            "--header",
            "Content-Type: application/json",
            "--data-binary",
        ]);
        command.arg(format!("@{}", file.path().display()));
        let token = self
            .token_env
            .as_ref()
            .map(|key| {
                std::env::var(key)
                    .map_err(|_| format!("judge token environment variable {key} is unavailable"))
            })
            .transpose()?;
        if token.is_some() {
            command.args(["--header", "@-"]);
        }
        command
            .arg(&self.endpoint)
            .stdin(if token.is_some() {
                Stdio::piped()
            } else {
                Stdio::null()
            })
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        let mut child = command
            .spawn()
            .map_err(|e| format!("cannot start curl: {e}"))?;
        if let Some(token) = token {
            if token.contains(['\r', '\n']) {
                return Err("judge token contains a newline".into());
            }
            let mut stdin = child.stdin.take().ok_or("curl stdin unavailable")?;
            writeln!(stdin, "Authorization: Bearer {token}").map_err(|e| e.to_string())?;
        }
        let output = child.wait_with_output().map_err(|e| e.to_string())?;
        if !output.status.success() {
            return Err(format!(
                "judge HTTP failed: {}",
                String::from_utf8_lossy(&output.stderr)
            ));
        }
        let value: Value = serde_json::from_slice(&output.stdout).map_err(|e| e.to_string())?;
        if value.get("status").is_some() {
            return serde_json::from_value(value).map_err(|e| e.to_string());
        }
        let content = value
            .pointer("/choices/0/message/content")
            .and_then(Value::as_str)
            .ok_or("judge returned neither status nor OpenAI-compatible content")?;
        serde_json::from_str(content).map_err(|e| e.to_string())
    }
}
