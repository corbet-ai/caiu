# caiu

<!-- ccid:security:begin (rendered by ccid render; do not edit by hand) -->
**Security and dependencies:** watched by Renovate (with OSV vulnerability alerts); an update is merged only when its tests pass. See the [security policy](SECURITY.md).
<!-- ccid:security:end -->

Usage for the `cai` family: the run journal and first-pass reporting.

`caiu` provides the usage journal (`RunRecord` + `append` to `runs.jsonl`) and
first-pass reporting (`report::summarize` / `report::summarize_with_events`) per
kind, tier and offer, joined with verdict events. The report gives attempts, the true first-pass rate (attempt 1 only),
median seconds, cost per passed gate, and — joined with verdict and outcome
events — what it costs to start a piece with this offer until it lands, and
review rounds per piece.

A row is one `(kind, tier, offer)`, so an offer serving several kinds or tiers
keeps separate numbers.

`append` writes through `caih::append_record`: writers take turns under
`<journal>.lock`, an unfinished last line (a writer that was killed, a full disk)
is moved to `<journal>.torn` before the next line is written, so no line is glued
to it, and the line is on the disk when `append` returns.

A journal written from this version on may not be readable by a `cai` built
before it: it can hold the error kind `unsupported`, which an older reader may
refuse.

## Three ids

| Id | Means | Used for |
|---|---|---|
| `order_id` | what was asked for | the fallback for old records |
| `slice_id` | one piece that lands | review rounds and cost per landed piece |
| `request_id` | one attempt at the piece | joining a run and its verdict |

Where a name says "order" (`landed_orders`, `review_rounds_per_order`), it counts
**pieces**: a slice of an order, or the whole order for records without a
`slice_id`.

## Which verdicts count

Only a verdict **bound to a commit range** counts, by
[`caie`](https://git.corbet.ch/corbet-ai/caie)'s rule: it carries `base`, `tip`,
`maker`, `session_id` and `request_id`, and `base` differs from `tip`. Every
other verdict, old ones among them, is counted in `unbound_verdicts` and in no
other figure: no review round, no "passed", no disagreement.

A verdict belongs to the piece of the request it names, else of its `slice_id`.
Else:

| Verdict | Runs of its `order_id` | It counts for |
|---|---|---|
| names a request no run names | runs without a slice id, none with a request id | those, by order id |
| names no request and no slice | one piece | that piece, by order id |
| anything else | several pieces, or only other requests | nothing |
| names no order and no request a run names | | nothing |
| any | only runs that never started | nothing |

An outcome belongs to the piece of its request, else of its `order_id` and
`slice_id`, else to the old runs of its order.

## Nothing is dropped silently

On standard error `caiu report` says how many verdicts and outcomes count in no
row, each with its reason (no build run carries the order; the piece has only
runs that never started; the order has several pieces or only other requests; it
names no order and no request a run names), how many pieces carry a disagreement, how many verdicts are
bound to no commit range, and how many attempts that did not land are in no row.

No journal fails as a whole for one line. A line that cannot be read, in the run
files or in `events.jsonl`, is named with its file and number and counted; it is
in no figure, so a cost it held is missing. `caiu skip` names such run lines
too. Lines of the old form are counted: a run line with an `order_id` missing
`slice_id` or `request_id`, and an event line from before the three ids. An old
run is read by order id; an old verdict is bound to no commit range; an old
outcome proves no landing.
`report::summarize_joined` returns all of this to a library caller;
`report::summarize_sources` does the same over several event files, for verdicts
and outcomes kept apart.

## What a model makes well

Quality gates write one line per piece they judge (`caie`'s judged line, in `events.jsonl`).
`caiu judged` joins them to the runs and says, per kind of piece and model, how many passed:

```
piece         for    model  passed  repairs passed  void  why failed             our faults
web page      -      m1     1 of 4  2 of 2          1     contrast 3, too-tall 1  no-answer 1
web page      -      m2     5 of 5  -               0
```

The kind of piece is the family's word and the verdict is its gate's; this crate only counts.

| Rule | Why |
|---|---|
| A piece counts once, however many gates look at it: failed when one fails it, passed when one lets it pass and none fails it | two gates on one page are one page |
| First tries and repairs (`piece.previous`) are apart | a repair has the gate's findings in its order |
| `void` pieces are in no figure of the model; faults of ours are listed beside them | a fault of the order says nothing about the model |
| The model is that of the attempt that won the request, else of its only attempt, else what the gate was told, else `unknown` | never a guess |
| A target ("story", "feed") makes a row of its own | the same bytes can pass for one use and fail for another |

Nothing is ranked. How much a difference between two rows is worth is a question for statistics
over these counts. `judged::judged` gives the same to a library caller.

## What it costs to start with an offer

The cost of a piece is the cost of **all** runs at it: every build attempt, the
refused and failed ones included, on every offer, and the review, check and other
runs. It goes, with the piece's rounds, to the row of the **first build attempt**
that started (earliest `ts`). So an offer that repairs another's failure is not
blamed for it, and a cheap offer that always needs rescue shows.

A piece is **closed** when it landed, or when the factory's outcome says
`slice_closed` (given up or superseded; for one request the last outcome
counts). Else it is open.

`cost_per_landed_when_started_here` = everything spent on the closed pieces
started here, **given-up ones included**, divided by the number of them that
landed.

| Field | Over | Says |
|---|---|---|
| `attempts`, `first_pass_rate`, `total_cost` | the row's own runs | what this offer did itself |
| `landed_orders` | pieces the factory reported landed, by an attempt of this row | who finished them |
| `never_landed` | attempts of this row | attempts whose counting outcome says they did not land, one per request |
| `pieces_started_here` | pieces first built here | |
| `landed_when_started_here` | of those, the ones reported landed | |
| `costed_landed_when_started_here` | of the landed ones, those of known cost | how many pieces the cost per landed rests on |
| `open_pieces_started_here` | of those, the ones not closed | |
| `passed_unconfirmed_when_started_here` | open ones whose latest verdict is `LAND` with no outcome for that attempt | passed, landing not confirmed |
| `cost_of_closed_pieces_started_here` | closed ones | the amount; shown also when nothing landed |
| `cost_of_open_pieces_started_here` | open ones | what they have cost so far; in no cost per landed |
| `closed_pieces_cost_unknown_started_here`, `open_pieces_cost_unknown_started_here` | closed, open | pieces left out of the amounts and figures, because a run at them reported no cost or was killed |
| `cost_per_landed_when_started_here` | closed ones of known cost | their amount divided by the landed ones among them; `null` when none landed, or when fewer closed pieces have a known cost than an unknown one |
| `cost_per_landed_when_started_here_incomplete` | closed ones | `true` when pieces of unknown cost are missing from the figure; do not rank offers without reading it |
| `review_cost_per_landed_when_started_here` | closed ones | the reviews' part of that figure; `null` without a review run |
| `disagreements_started_here` | all | pieces with a `FIX` beside a `LAND` or a landing on one request that has an outcome; two verdicts alone are not counted |
| `review_rounds_per_order` | all | bound verdicts per piece |
| `unbound_verdicts` | all | verdicts bound to no commit range; in no other figure |

The cost of a run is what its harness said. A harness knows the prices of its own maker and
counts every other model by those, so a caller who has a price list uses
`report::summarize_priced`: it works the cost out from the tokens of each run.

A piece of unknown cost is in neither the sum nor the number of landed pieces:
no cost is guessed. In text the figure, or the `-` where there is none, then reads
`(incomplete, N left out)`.

**Only an outcome the factory reported proves a landing.** A `LAND` verdict is a
reviewer's word. A piece is landed when an outcome of one of its attempts carries
a `landed_commit`, whatever the verdicts say; a recorded landing is never taken
back. Reports of one request that name different commits are one landing, and
the report warns. Which report counts for a request is `caie`'s rule. With several, the first by time (then request id) says which row landed it,
whatever the order of the lines.

## Steps

A run record may say what it did: `step` is `build`, `review`, `check` or
`other`. A review run has its own `request_id` and names the attempt it reviewed
in `reviews`; a verdict's `request_id` names that reviewed attempt, never the
review run. A record without `step` counts as a build attempt, and
`runs_without_step` says how many of a row's runs that are. `review_runs` says how
many looked at other work, so that what the quality gates ask of models can be
watched apart from what they are there for. A review, check or
other run of a piece nothing was built for is in no piece; `caiu report` says how
many on standard error.

## Runs nobody judged

A job's run has no gate here: the factory checks the work and reports the
outcome. So a finished run of a named step that carries neither a gate nor an
error, and did not pass, is **not judged**. It counts in `attempts`, the median
and the costs, not in the first-pass rate; for `caiu skip` it is an answer and
ends a failure streak. Records without a step count as before.

Neither is a run judged that never came to work which could be good or bad: a
limit, a refused key or bill, the provider or the line down (`rate_limit`,
`quota_exceeded`, `payment_required`, `auth_error`, `provider_error`,
`network_error`), or a reason of ours (`unsupported`, `killed_by_signal`,
`gate_start_failed`, a kind not known here). Whether an offer can be had is what
`caiu skip` asks, and its streak counts them; the first-pass rate is about the
work alone. A run that took too long (`timed_out`), broke off (`harness_error`,
`non_zero_exit`, `unparsable`) or ended without a whole answer (`cut_off`,
`empty`, `refused`) is judged: nothing usable came of it.

`runs_not_judged` says how many of a row's runs were not judged, of either sort.

A run with no line saying it ended is in none of a row's own figures, neither
the first-pass rate nor the streak. It is taken to be running while it is younger
than its `time_limit_secs` (the whole run, gate included, counted from `ts`), and
`runs_in_flight` says how many such there are. Past it the run is **unknown**:
`runs_unknown` counts it and `caiu report` says so on standard error, so a crash
is not hidden. A line that names no limit is taken to be running for a day
(`UNNAMED_TIME_LIMIT_SECS = 86400`). Either way the piece it belongs to has a
cost that is not known.

## CLI (`caiu report` and `caiu skip`)

```sh
caiu --version
caiu report [--runs PATH] [--results PATH] [--events PATH] [--outcomes PATH] [--json]
caiu skip [--runs PATH] [--results PATH] [--json] [--all]
```

Default paths are `runs.jsonl`, `results.jsonl`, and `events.jsonl` in the
current working directory. `--outcomes` names a second event file, for outcomes
kept apart from the verdicts; there is no default. A file named by a flag and
not there is read as empty, with a warning on standard error; a file named
twice, however its path is spelt, is read once. When no runs or results exist, `caiu report` prints
`no runs recorded` and exits `0` (or `[]` with `--json`).

Text mode renders left-aligned columns:

`kind`, `tier`, `offer`, `attempts`, `first-pass`, `median s`, `cost/pass`, `cost/landed`, `review/landed`, `started-here`, `landed-started-here`, `costed-landed`, `open`, `passed-unconfirmed`,
`closed-cost`, `open-cost`, `closed-unknown`, `open-unknown`, `disagreements`, `landed`, `never-landed`, `rounds/order`, `unbound-verdicts`, `verdicts-by-order-id`, `pieces-by-order-id`, `no-step`, `not-judged`, `in-flight`, `unknown`

`cost/landed` and `review/landed` are the two `..._when_started_here` costs.

`--json` prints a JSON array of `SummaryRow` objects with `null` for unset
optional metrics (`first_pass_rate`, `total_cost`, `cost_per_passed_gate`,
`cost_per_landed_when_started_here`,
`review_cost_per_landed_when_started_here`).

## Source-order skip feedback (`feedback` / `caiu skip`)

`feedback::feedback(runs_path, results_path)` derives per-`(kind, tier, offer)`
`OfferFeedback` from the same collapsed entry stream as `report::summarize`, in
the order of `ts`. The streak asks one thing: does this offer answer at all?
Whether an answer was good is the first-pass rate's matter.

| An ended run | Error kind | The streak |
|---|---|---|
| got an answer | none, or `gate_failed`, `gate_timed_out`, `gate_start_failed` | ends, at any attempt |
| failed, and it lies with the offer | `timed_out`, `rate_limit`, `payment_required`, `quota_exceeded`, `auth_error`, `network_error`, `provider_error`, `harness_error`, `non_zero_exit`, `cut_off`, `empty`, `unparsable` | grows, if it is a first attempt |
| failed for a reason of ours, or one that cannot be told | `unsupported`, `killed_by_signal`, `refused` (a filter: too strict, or right), `observer_*`, any kind not known here | unchanged |

A run that has not ended counts nowhere, and a `start_failed` one does not
either. An older line that records a refusal of ours as `harness_error` cannot be
told from a failure of the offer and counts.

At `SKIP_AFTER_CONSECUTIVE_FAILURES = 3` the offer is **dropped**:
`should_skip()` is true for `SKIP_PAUSE_SECONDS = 3600`, or for the longer wait
its failure names (`retry_after_secs`); `skip_until` says until when. After the
pause the offer may be tried. An answer ends the drop and sets the pause back. A
try that fails too, at any attempt, starts a pause twice as long as the last, up
to `SKIP_PAUSE_MAX_SECONDS = 86400`. A failure that comes while a pause still
runs renews it without doubling. Runs started side by side after a pause are not
held back to one.

`should_skip()` is a recommendation: callers decide what to do with it; no
ranking, scoring, or optimisation lives in `caiu`.

`caiu skip` prints one line per offer with `should_skip()` (`<offer>  first-pass <rate-or-N/A>  consecutive failures <n>`), or `no offers to skip` with exit `0` when none qualify or the journal is empty. `--json` emits an array of the matching `OfferFeedback` objects with a `skip` boolean (`[]` when empty); `--all` includes every offer in the journal.

## The record shape and wire compatibility

One JSON line per attempt in `runs.jsonl`, and one JSON line per verdict or outcome in
`events.jsonl`. Tokens (`tokens_in`, `tokens_out`, `tokens_cached`) and `cost`
are always serialised (`null` when the harness reports none — never invented).
Records carry structured fields only, never free text.

`runs.jsonl` lines are byte-compatible with `cai` and `caih`: field names, `serde` defaults, `skip_serializing_if` attributes and
`snake_case` `ErrorKind` variants (including `"start_failed"`). `slice_id`,
`request_id`, `step`, `reviews`, `zone`, `named` and `time_limit_secs` are new,
optional and written only when set.

`events.jsonl` is read through the [`caie`](https://git.corbet.ch/corbet-ai/caie)
crate, which owns its shape and its file lock.

## What comes from sibling crates

`ErrorKind` and `ErrorInfo` of a run line are
[`caih`](https://git.corbet.ch/corbet-ai/caih)'s (also at `caiu::error`), and
`events.jsonl` is [`caie`](https://git.corbet.ch/corbet-ai/caie)'s.

Not here: no optimiser, no dynamic ranking, no credential storage, no background
polling daemon.

## Scripts in this repository

`token-usage/` holds two small shell tools: `persess.sh` sums one session
transcript's token use for a day, and `loc.sh` counts the lines that landed
in a folder of repositories since a chosen time. See `token-usage/README.md`.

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
