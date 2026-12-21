# caiu

<!-- ccid:security:begin (rendered by ccid render; do not edit by hand) -->
**Security and dependencies:** watched by Renovate (with OSV vulnerability alerts); an update is merged only when its tests pass. See the [security policy](SECURITY.md).
<!-- ccid:security:end -->

Usage for the `cai` family: the run journal and first-pass reporting.

`caiu` carries the code that lives today in `cai/cai/u/`: the usage journal
(`runs.jsonl`, one line per attempt, file-locked append) and first-pass reporting
per kind, tier and offer, joined with verdict events. The report gives attempts,
the true first-pass rate (attempt 1 only), median seconds, cost per passed gate,
and — joined with the verdict events — cost per landed order and review rounds
per order.

This repository is the standalone scaffold (library plus `caiu` binary) with CI
and a release declaration. The moved journal and reporting code lands in the
next slice, which vendors the structured-error and verdict shapes the journal
records locally; a later deduplication against the `caih` and `caie` crates is
recorded here and not done in this slice.

## The record shape

One JSON line per attempt in the journal. Tokens and cost are reported by the
harness or are `null` when it reports none — never invented. Records carry
structured fields only, never free text.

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
