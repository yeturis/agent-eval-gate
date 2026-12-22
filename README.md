# Agent Eval Gate

Part of [Agent Kit](https://github.com/yeturis/agent-kit), a model-agnostic catalog of independent agent plugins and SDKs.

An agent suddenly calls `delete_order` instead of `get_order`. Its final answer still sounds correct. Agent Eval Gate checks the recorded trajectory, verifies data claims against supplied evidence, and tells you which change categories are candidates for investigation. It never calls an LLM for those deterministic checks.

This Rust CLI and SDK is an evaluation layer, not an agent runtime or a general policy engine. It works from traces you already capture. The example has no network calls or credentials.

## Choose it when

- CI needs deterministic checks for tool order, exact arguments, forbidden tools, or output fields backed by supplied evidence.
- A semantic rubric needs a calibrated judge or an explicit review result, not an automatic pass.
- A failure needs candidate fault categories and a repeatable comparison. The tool reports candidates, not proven causes; it does not capture traces for you.

Start with `cargo run --locked -- fixtures/passing.json` for a no-model, no-credential evaluation. Use [Agent Golden Eval](https://github.com/yeturis/agent-golden-eval) when you also need rolling cases from live agent traces.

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

## Statistical evaluation

These commands run locally and write JSON reports:

```sh
cargo run --locked -- compare fixtures/compare.json
cargo run --locked -- consistency fixtures/consistency.json --k 3
cargo run --locked -- mix fixtures/mix.json
```

`compare` accepts paired observations with `baseline` and `current` values (`pass`/`fail`, booleans, or numeric 0/1). It excludes abstentions and invalid outcomes, reports both rates and their paired delta, and includes a confidence interval. Explicit weights must be finite and nonnegative, with a finite positive total. Independent cases use a paired-normal confidence interval and an exact two-sided McNemar p-value. When `cluster_id` is present, the confidence interval is a deterministic, seedable percentile bootstrap that resamples whole clusters. The input object can set `confidence`, `bootstrap_replicates`, and `seed`; command-line options override those values.

`consistency` accepts one record per attempt. Its per-task `eligible_attempts` and `excluded_attempts` distinguish binary attempts from abstentions or invalid records. A task is eligible when it has at least `k` valid attempts. The report uses:

- `pass^k`: the unbiased probability that `k` sampled attempts all pass.
- `pass@k`: the unbiased probability that at least one of `k` sampled attempts passes.

The aggregate is an optional production-weighted mean across eligible tasks. Each task must use the same `weight` on all attempts; inconsistent or overflowing aggregate weights are rejected. The report always exposes eligible and excluded task and attempt denominators.

`mix` groups cases into `positive`, `negative`, and `edge`. It reports counts, exclusions, observed shares, and pass rates. An optional `production_weights` object gives the target production share for each group; the report then includes a production-weighted pass rate. Nonfinite totals are rejected. A separate weights file can be passed with `--production-weights`.

The checked-in files exercise only these local fixtures. They are not production validation and do not establish production reliability.

## Semantic judges

Use the Rust `Judge` trait if you need a semantic evaluator. The CLI also includes `HttpJudge`: it uses `curl` to call an HTTP(S) endpoint, accepts direct `{"status":"pass","confidence":0.95}` responses or OpenAI-compatible `choices[0].message.content`, and sends the model, rubric version, case ID, and trace. An unconfigured semantic assertion returns `needs_review`.

```sh
cargo run --locked -- fixtures/semantic.json --judge-config judge.json --judge-url https://your-judge.example/v1/chat/completions --judge-token-env JUDGE_TOKEN
cargo run --locked -- calibrate calibration-cases.json --judge-url https://your-judge.example/v1/chat/completions --model your-model --rubric-version shipping-v1 --judge-token-env JUDGE_TOKEN
```

The optional token is read from an environment variable and is not placed in process arguments. The host chooses the endpoint and is responsible for data disclosure. `calibrate` reports raw agreement, Cohen's kappa, eligible and excluded samples, abstentions, and invalid-confidence results. Cases whose trace evidence contains `inter_rater_labels` also receive pairwise human-agreement metrics. Use `--minimum-kappa <value>` to make the calibration command fail closed when kappa is unavailable or below the supplied value. `kappa` is undefined for degenerate label distributions and is reported as `null`; it is never substituted with perfect agreement.

```sh
agent-eval-gate calibrate calibration-cases.json \
  --judge-url https://your-judge.example/v1/chat/completions \
  --model your-model --rubric-version shipping-v1 \
  --minimum-kappa 0.6
```

The command does not claim that a model is calibrated without this evidence. The live integration test starts a local HTTP endpoint and exercises real `curl` requests, including the OpenAI-compatible response shape; it does not call a hosted model.

Judge configuration requires a model ID, rubric version, a matching calibration record, a minimum sample count and agreement score, a minimum per-verdict confidence, and a suite-wide call budget. Optional `minimum_kappa` requires a matching `calibration.kappa` value and blocks the judge when it is missing or too low. Calibration is caller-supplied; the SDK does not claim a model is calibrated by default. It rejects mismatched model/rubric, insufficient samples or agreement, low or invalid confidence, and exhausted budgets. Judge failures are explicit; judge-reported failure is not proof of root cause. The caller supplies a trusted judge adapter and owns any model costs or data disclosure.

## Reproducible local benchmark

Run the checked-in fixture for both deterministic and judge tiers:

```sh
cargo run --locked -- benchmark fixtures/benchmark.json --judge-config fixtures/benchmark-judge.json --iterations 3
```

The report contains case, verdict, status, and judge-call counts per tier for the exact same fixture and iteration count. It also includes per-task `pass^k` and `pass@k` statistics for `k = iterations`, with eligible and excluded denominators. The local `FixtureJudge` reads its expected result from `trace.evidence.fixture_judge`; it makes no HTTP request. Its output is explicitly labeled `local fixture; not a production benchmark`.

An optional `--judge-url` switches the benchmark to `HttpJudge`, with the existing optional `--judge-token-env` behavior:

```sh
cargo run --locked -- benchmark fixtures/benchmark.json --judge-config hosted-judge.json --judge-url https://your-judge.example/v1/chat/completions --judge-token-env JUDGE_TOKEN
```

That path still reports `user-supplied HTTP endpoint; not a production benchmark`. No hosted credentials or production endpoint are included, and the local fixture command is the only benchmark validated by this repository. No production validation is performed.

For a fail-closed CI policy, treat exit `2` as blocking until a human reviews the case. The example semantic fixture demonstrates this without an adapter. The gate's evidence assertion only checks a field against supplied evidence; it does not prove the evidence itself was collected from an authoritative or fresh source. Use [Agent Audit](https://github.com/yeturis/agent-audit) for that boundary, [Agent Policy Lookup](https://github.com/yeturis/agent-policy-lookup) for policy selection, or [Agent Workflow Replay](https://github.com/yeturis/agent-workflow-replay) for guarded replay.

[MIT license](LICENSE).
