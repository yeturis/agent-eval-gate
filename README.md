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

## Semantic judges

Use the Rust `Judge` trait if you need a semantic evaluator. The CLI itself does not connect to a model; an unconfigured semantic assertion returns `needs_review`. You can inspect judge config from the CLI with `--judge-config <config.json>`, but without a judge adapter the result remains `needs_review`.

Judge configuration requires a model ID, rubric version, a matching calibration record, a minimum sample count and agreement score, a minimum per-verdict confidence, and a suite-wide call budget. Calibration is caller-supplied; the SDK does not claim a model is calibrated by default or measure agreement for you. It rejects mismatched model/rubric, insufficient samples or agreement, low or invalid confidence, and exhausted budgets. Judge failures are explicit; judge-reported failure is not proof of root cause. The caller supplies a trusted judge adapter and owns any model costs or data disclosure.

For a fail-closed CI policy, treat exit `2` as blocking until a human reviews the case. The example semantic fixture demonstrates this without an adapter. The gate's evidence assertion only checks a field against supplied evidence; it does not prove the evidence itself was collected from an authoritative or fresh source. Use [Agent Audit](https://github.com/yeturis/agent-audit) for that boundary, [Business Policy Lookup](https://github.com/yeturis/business-policy-lookup) for policy selection, or the companion Verified Workflow Replay kit for guarded replay.

[MIT license](LICENSE).
