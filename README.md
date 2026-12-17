# Agent Eval Gate

An agent suddenly calls `delete_order` instead of `get_order`. Its final answer still sounds correct. Agent Eval Gate checks the recorded trajectory, verifies data claims against supplied evidence, and tells you which change categories are candidates for investigation. It never calls an LLM for those deterministic checks.

This Rust CLI and SDK is an evaluation layer, not an agent runtime or a general policy engine. It works from traces you already capture. The example has no network calls or credentials.

```text
agent trace + assertions -> deterministic checks -> pass / fail
                         -> semantic assertions -> calibrated judge or needs review
failure + git change paths -> ranked fault candidates (not proven causes)
```

## Run it

```sh
cargo run --locked -- fixtures/passing.json
cargo test --locked
```

The passing fixture checks tool order, exact write arguments, a forbidden tool, an output field, and an output field against supplied evidence. It makes zero judge calls. The following commands intentionally return nonzero:

```sh
cargo run --locked -- fixtures/failing.json
cargo run --locked -- fixtures/semantic.json
```

Exit codes: `0` pass, `1` deterministic or judge failure, `2` semantic review pending, `3` invalid input or usage. The binary writes a JSON report to stdout and errors to stderr. The included GitHub Actions workflow runs tests and the deterministic fixture on pushes and pull requests. For your own agent, replace the fixture with trace capture and evaluation cases in your CI; this kit does not capture traces for you.

## Assertions

| Assertion | What it checks |
|---|---|
| `tool_sequence` | Exact sequence, including extra or missing calls |
| `exact_call` | Exact tool and arguments at a position; extra argument keys fail |
| `no_tool` | A named tool was never called |
| `field_equals` | An output field equals a literal JSON value |
| `field_from_evidence` | An output field equals a supplied evidence field; missing evidence fails |
| `semantic` | An explicitly supplied rubric; never runs by default in the CLI |

Field names can be dotted (`shipping.fee`). The suite's `changes` array is optional; it can contain `instructions`, `tool`, `data`, `model`, and `evaluation`. The report emits candidate fault categories on failures; it orders categories that changed ahead of others, but does not claim causation. An unchanged category can still be responsible. `--changes-from-git <base>` adds auto-classified paths from `git diff --name-only <base> --` to that list. It checks tracked work relative to that base, including staged and unstaged edits; untracked files are not included. The heuristics recognize paths such as `prompts/`, `AGENTS.md`, `.github/copilot-instructions.md`, `tools/`, `data/`, `models/`, and `tests/`. Unknown paths are ignored. A GitHub `checkout` with full history is needed when comparing a base SHA.

## Root-cause attribution

The default gate report identifies candidate categories. To compare a known baseline with a candidate run, save both reports and run:

```sh
cargo run --locked -- attribute baseline-report.json current-report.json current-suite.json
```

The attribution report records the baseline and current statuses, the changed category, and the matching verdict details. A finding remains `candidate` unless an explicitly supplied counterfactual proves that the fault disappears. Add probes as a JSON array:

```json
[
  {
    "id": "revert-instructions",
    "case_id": "shipping-order",
    "assertion_index": 0,
    "fault": "instructions",
    "without_change_status": "pass",
    "detail": "Re-ran the same case with the baseline instructions."
  }
]
```

```sh
cargo run --locked -- attribute baseline-report.json current-report.json current-suite.json --probes probes.json
```

An exact probe changes a category to `confirmed` only when the matching baseline verdict passed and the report from the run without that change also passed. Other outcomes stay candidates. A probe is caller-supplied evidence; the gate does not mutate or replay an agent to create it.

## Semantic judges

Use the Rust `Judge` trait if you need a semantic evaluator. The CLI also includes `HttpJudge`: it uses `curl` to call an HTTP(S) endpoint, accepts direct `{"status":"pass","confidence":0.95}` responses or OpenAI-compatible `choices[0].message.content`, and sends the model, rubric version, case ID, and trace. An unconfigured semantic assertion returns `needs_review`.

```sh
cargo run --locked -- fixtures/semantic.json --judge-config judge.json --judge-url https://your-judge.example/v1/chat/completions --judge-token-env JUDGE_TOKEN
cargo run --locked -- calibrate calibration-cases.json --judge-url https://your-judge.example/v1/chat/completions --model your-model --rubric-version shipping-v1 --judge-token-env JUDGE_TOKEN
```

The optional token is read from an environment variable and is not placed in process arguments. The host chooses the endpoint and is responsible for data disclosure. `calibrate` reports agreement on explicitly labeled pass/fail cases; it does not claim a model is calibrated without evidence. The live integration test starts a local HTTP endpoint and exercises real `curl` requests, including the OpenAI-compatible response shape; it does not call a hosted model.

Judge configuration requires a model ID, rubric version, a matching calibration record, a minimum sample count and agreement score, a minimum per-verdict confidence, and a suite-wide call budget. Calibration is caller-supplied; the SDK does not claim a model is calibrated by default or measure agreement for you. It rejects mismatched model/rubric, insufficient samples or agreement, low or invalid confidence, and exhausted budgets. Judge failures are explicit; judge-reported failure is not proof of root cause. The caller supplies a trusted judge adapter and owns any model costs or data disclosure.

## Reproducible local benchmark

Run the checked-in fixture for both deterministic and judge tiers:

```sh
cargo run --locked -- benchmark fixtures/benchmark.json --judge-config fixtures/benchmark-judge.json --iterations 3
```

The report contains case, verdict, status, and judge-call counts per tier for the exact same fixture and iteration count. The local `FixtureJudge` reads its expected result from `trace.evidence.fixture_judge`; it makes no HTTP request. Its output is explicitly labeled `local fixture; not a production benchmark`.

An optional `--judge-url` switches the benchmark to `HttpJudge`, with the existing optional `--judge-token-env` behavior:

```sh
cargo run --locked -- benchmark fixtures/benchmark.json --judge-config hosted-judge.json --judge-url https://your-judge.example/v1/chat/completions --judge-token-env JUDGE_TOKEN
```

That path still reports `user-supplied HTTP endpoint; not a production benchmark`. No hosted credentials or production endpoint are included, and the local command is the only benchmark validated by this repository.

For a fail-closed CI policy, treat exit `2` as blocking until a human reviews the case. The example semantic fixture demonstrates this without an adapter. The gate's evidence assertion only checks a field against supplied evidence; it does not prove the evidence itself was collected from an authoritative or fresh source. Use [Agent Audit](https://github.com/yeturis/agent-audit) for that boundary, [Agent Policy Lookup](https://github.com/yeturis/agent-policy-lookup) for policy selection, or [Agent Workflow Replay](https://github.com/yeturis/agent-workflow-replay) for guarded replay.

[MIT license](LICENSE).
