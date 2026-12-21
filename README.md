# caiu

<!-- ccid:security:begin (rendered by ccid render; do not edit by hand) -->
**Security and dependencies:** watched by Renovate (with OSV vulnerability alerts); an update is merged only when its tests pass. See the [security policy](SECURITY.md).
<!-- ccid:security:end -->

Usage for the `cai` family: the run journal and first-pass reporting.

`caiu` provides the usage journal (`RunRecord` + file-locked, fsynced `append` to
`runs.jsonl`) and first-pass reporting (`report::summarize` /
`report::summarize_with_events`) per kind, tier and offer, joined with verdict
events. The report gives attempts, the true first-pass rate (attempt 1 only),
median seconds, cost per passed gate, and — joined with verdict and outcome
events — what it costs to start a piece with this offer until it lands, and
review rounds per piece.

A row is one `(kind, tier, offer)`, so an offer serving several kinds or tiers
keeps separate numbers.

## Three ids

| Id | Means | Used for |
|---|---|---|
| `order_id` | what was asked for | the fallback for old records |
| `slice_id` | one piece that lands | review rounds and cost per landed piece |
| `request_id` | one attempt at the piece | joining a run and its verdict |

Where a name says "order" (`landed_orders`, `review_rounds_per_order`), it counts
**pieces**: a slice of an order, or the whole order for records without a
`slice_id`.

A verdict counts for the piece of the request it names. Else:

| Verdict | Runs of its `order_id` | It counts for |
|---|---|---|
| names a request no run names | runs without a slice id, none with a request id | those, by order id |
| names no request | one piece | that piece, by order id |
| anything else | several pieces, or only other requests | nothing |
| any | only runs that never started | nothing |

An outcome belongs to the piece of its request, else of its `order_id` and
`slice_id`, else to the old runs of its order.

## Nothing is dropped silently

On standard error `caiu report` says how many verdicts and outcomes count in no
row, each with its reason (no build run carries the order; the piece has only
runs that never started; the order has several pieces or only other requests).

A journal never fails as a whole for one line of the run files. A line that
cannot be read is named with its file and number and counted; it is in no figure,
so a cost it held is missing. `caiu skip` names such lines too. A line of the old
form, an `order_id` without `slice_id` and `request_id`, is read and counted.
`report::summarize_joined` returns all of this to a library caller.

In `events.jsonl` a line that cannot be read still fails the report: `caie` has
no tolerant read yet.

The report says when it used `order_id`: `verdicts_by_order_id` and
`pieces_by_order_id` in JSON, the columns `verdicts-by-order-id` and
`pieces-by-order-id` in text.

## What it costs to start with an offer

The cost of a piece is the cost of **all** runs at it: every build attempt, the
refused and failed ones included, on every offer, and the review, check and other
runs. It goes, with the piece's rounds, to the row of the **first build attempt**
that started (earliest `ts`). So an offer that repairs another's failure is not
blamed for it, and a cheap offer that always needs rescue shows.

| Field | Over | Says |
|---|---|---|
| `attempts`, `first_pass_rate`, `total_cost` | the row's own runs | what this offer did itself |
| `landed_orders` | pieces the factory reported landed, by an attempt of this row | who finished them |
| `pieces_started_here` | pieces first built here | |
| `landed_when_started_here` | of those, the ones reported landed | |
| `passed_unconfirmed_when_started_here` | of those, the ones whose latest verdict is `LAND` with no outcome for that attempt | passed, landing not confirmed; in no cost per landed |
| `cost_per_landed_when_started_here` | of those, the ones with a fully reported cost | mean cost of one, reviews included |
| `review_cost_per_landed_when_started_here` | the same pieces | the reviews' part of that mean; `null` without a review run |

**Only an outcome the factory reported proves a landing.** A `LAND` verdict is a
reviewer's word. A piece is landed when an outcome of one of its attempts carries
a `landed_commit`, whatever the verdicts say; with a `not_landed_reason` it is
not. While the attempt the latest verdict passed has no outcome, the piece is
counted as passed, landing not confirmed.

A piece's cost is unknown (and left out of the mean) when any run at it reported
no cost or was killed. What pieces that never landed cost is in no per-landed
figure; `pieces_started_here` shows how many did not.

## Steps

A run record may say what it did: `step` is `build`, `review`, `check` or
`other`. A review run has its own `request_id` and names the attempt it reviewed
in `reviews`; a verdict's `request_id` names that reviewed attempt, never the
review run. A record without `step` counts as a build attempt, and
`runs_without_step` says how many of a row's runs that are. A review, check or
other run of a piece nothing was built for is in no piece; `caiu report` says how
many on standard error.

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

`kind`, `tier`, `offer`, `attempts`, `first-pass`, `median s`, `cost/pass`, `cost/landed`, `review/landed`, `started-here`, `landed-started-here`, `passed-unconfirmed`, `landed`, `rounds/order`, `verdicts-by-order-id`, `pieces-by-order-id`, `no-step`

`cost/landed` and `review/landed` are the two `..._when_started_here` costs.

`--json` prints a JSON array of `SummaryRow` objects with `null` for unset
optional metrics (`first_pass_rate`, `total_cost`, `cost_per_passed_gate`,
`cost_per_landed_when_started_here`,
`review_cost_per_landed_when_started_here`).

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
`snake_case` `ErrorKind` variants (including `"start_failed"`). `slice_id`,
`request_id`, `step` and `reviews` are new, optional and written only when set.

`events.jsonl` is read through the [`caie`](https://git.corbet.ch/corbet-ai/caie)
crate, which owns its shape and its file lock.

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
