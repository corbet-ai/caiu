# caiu

<!-- ccid:security:begin (rendered by ccid render; do not edit by hand) -->
**Security and dependencies:** watched by Renovate (with OSV vulnerability alerts); an update is merged only when its tests pass. See the [security policy](SECURITY.md).
<!-- ccid:security:end -->

Usage for the `cai` family: the run journal and first-pass reporting.

`caiu` provides the usage journal (`RunRecord` + file-locked, fsynced `append` to
`runs.jsonl`) and first-pass reporting (`report::summarize` /
`report::summarize_with_events`) per kind, tier and offer, joined with verdict
events. The report gives attempts, the true first-pass rate (attempt 1 only),
median seconds, cost per passed gate, and — joined with verdict events — cost
per landed order and review rounds per order.

A row is one `(kind, tier, offer)`, so an offer serving several kinds or tiers
keeps separate numbers.

## Three ids

| Id | Means | Used for |
|---|---|---|
| `order_id` | what was asked for | the fallback for old records |
| `slice_id` | one piece that lands | review rounds and cost per landed piece |
| `request_id` | one attempt at the piece | joining a run and its verdict |

The columns that say "order" (`landed_orders`, `cost_per_landed_order`,
`review_rounds_per_order`) count **pieces**: a slice of an order, or the whole
order for records without a `slice_id`.

The cost of a landed piece is the cost of **all** attempts at it, the refused and
failed ones included, on every offer. It is unknown (and left out of the mean)
when any of them reported no cost or was killed. The piece, with its cost and
rounds, belongs to the row of the request its latest verdict judged; without
such a verdict, to the row of its last winning attempt. So an offer whose
attempts another offer had to redo does not carry that cost in its own row.

A verdict counts for the piece of the request it names. Else:

| Verdict | Runs of its `order_id` | It counts for |
|---|---|---|
| names a request no run names | runs without a slice id, none with a request id | those, by order id |
| names no request | one piece | that piece, by order id |
| anything else | several pieces, or only other requests | nothing; `caiu report` says how many on standard error |

The report says when it used `order_id`: `verdicts_by_order_id` and
`pieces_by_order_id` in JSON, the columns `verdicts-by-order-id` and
`pieces-by-order-id` in text.

## CLI (`caiu report` and `caiu skip`)

```sh
caiu --version
caiu report [--runs PATH] [--results PATH] [--events PATH] [--json]
caiu skip [--runs PATH] [--results PATH] [--json] [--all]
```

Default paths are `runs.jsonl`, `results.jsonl`, and `events.jsonl` in the
current working directory. When no runs or results exist, `caiu report` prints
`no runs recorded` and exits `0` (or `[]` with `--json`).

Text mode renders left-aligned columns:

`kind`, `tier`, `offer`, `attempts`, `first-pass`, `median s`, `cost/pass`, `cost/landed`, `landed`, `rounds/order`, `verdicts-by-order-id`, `pieces-by-order-id`

`--json` prints a JSON array of `SummaryRow` objects with `null` for unset
optional metrics (`first_pass_rate`, `total_cost`, `cost_per_passed_gate`,
`cost_per_landed_order`).

## Source-order skip feedback (`feedback` / `caiu skip`)

`feedback::feedback(runs_path, results_path)` derives per-`(kind, tier, offer)`
`OfferFeedback` from the same collapsed entry stream as `report::summarize`:
`start_failed` entries and collapsed in-flight intent lines do not count, and
retry attempts (`attempt >= 2`) never count toward first-pass metrics or the
failure streak.

"Failed three times" means `consecutive_first_attempt_failures >= 3`
(`SKIP_AFTER_CONSECUTIVE_FAILURES = 3`) — three trailing `attempt == 1 && !pass`
entries in journal order for that offer in this journal. A subsequent passing
first attempt resets the streak to `0`.

`OfferFeedback::should_skip()` is a pure data recommendation: callers (such as
`caim` matching) decide what to do with it; no ranking, scoring, or
optimisation lives in `caiu`.

`caiu skip` prints one line per offer with `should_skip()` (`<offer>  first-pass <rate-or-N/A>  consecutive failures <n>`), or `no offers to skip` with exit `0` when none qualify or the journal is empty. `--json` emits an array of the matching `OfferFeedback` objects with a `skip` boolean (`[]` when empty); `--all` includes every offer in the journal.

## The record shape and wire compatibility

One JSON line per attempt in `runs.jsonl`, and one JSON line per verdict in
`events.jsonl`. Tokens (`tokens_in`, `tokens_out`, `tokens_cached`) and `cost`
are always serialised (`null` when the harness reports none — never invented).
Records carry structured fields only, never free text.

`runs.jsonl` lines are byte-compatible with the root `cai` workspace (`cai-u` /
`cai-h`): field names, `serde` defaults, `skip_serializing_if` attributes and
`snake_case` `ErrorKind` variants (including `"start_failed"`). `slice_id` and
`request_id` are new, optional and written only when set.

`events.jsonl` is read through the [`caie`](https://git.corbet.ch/corbet-ai/caie)
crate, which owns its shape and its file lock; outcome lines in it are read past.

## Vendored contracts

`src/error.rs` (`ErrorKind`, `ErrorInfo`) is still a local copy of a wire contract
whose home is `caih`.

Not here: no optimiser, no dynamic ranking, no credential storage, no background
polling daemon.

## Build and checks

```sh
cargo fmt --check
cargo test --locked --all-targets
cargo clippy --all-targets --locked -- -D warnings
```

## Settings and state

Settings and state stay in the `cai` root data dirs and in the infra
`configs/ai.nix`; `caiu` takes explicit paths. The `nixai` deployer deploys a
published release by version and checksum and never compiles.

## Licence

LGPL-3.0-only WITH LGPL-3.0-linking-exception; see `LICENSE` and
`LICENSES/LGPL-3.0-linking-exception.txt`.
