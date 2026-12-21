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

## CLI (`caiu report`)

```sh
caiu --version
caiu report [--runs PATH] [--results PATH] [--events PATH] [--json]
```

Default paths are `runs.jsonl`, `results.jsonl`, and `events.jsonl` in the
current working directory. When no runs or results exist, `caiu report` prints
`no runs recorded` and exits `0` (or `[]` with `--json`).

Text mode renders left-aligned columns:

`kind`, `tier`, `offer`, `attempts`, `first-pass`, `median s`, `cost/pass`, `cost/landed`, `landed`, `rounds/order`

`--json` prints a JSON array of `SummaryRow` objects with `null` for unset
optional metrics (`first_pass_rate`, `total_cost`, `cost_per_passed_gate`,
`cost_per_landed_order`).

## The record shape and wire compatibility

One JSON line per attempt in `runs.jsonl`, and one JSON line per verdict in
`events.jsonl`. Tokens (`tokens_in`, `tokens_out`, `tokens_cached`) and `cost`
are always serialised (`null` when the harness reports none — never invented).
Records carry structured fields only, never free text.

`runs.jsonl` and `events.jsonl` lines are byte-compatible with the root `cai`
workspace (`cai-u` / `cai-h` / `cai-e`): field names, `serde` defaults and
`skip_serializing_if` attributes, `snake_case` `ErrorKind` variants (including
`"start_failed"`), and `VerdictEvent` (`order_id`, `verdict` `LAND`|`FIX`, `by`,
`ts`) match the root wire format field-for-field so journals written by either
binary read identically.

## Vendored contracts

To keep `caiu` standalone without path or unreleased dependencies, two small
wire contracts are vendored locally:

- `src/error.rs` (`ErrorKind`, `ErrorInfo`): canonical home is `caih` (`cai/h/`).
- `src/verdicts.rs` (`VerdictEvent`, `append_verdict`, `load_verdicts`):
  canonical home is `caie` (`cai/e/`).

Both local modules will be deduplicated once the `caih` and `caie` repositories
land.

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
