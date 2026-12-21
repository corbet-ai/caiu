//! Source-order failure feedback over `runs.jsonl` and `results.jsonl`.
//!
//! Reports per-offer first-pass rates and trailing consecutive first-attempt gate
//! failures (`SKIP_AFTER_CONSECUTIVE_FAILURES = 3`) without ranking or optimisation.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::Result;
use serde::Serialize;

use crate::report::{BrokenLine, is_judged, is_start_failed, load_entries, resolve_identity};

/// Skip recommendation threshold: three consecutive first-attempt gate failures.
pub const SKIP_AFTER_CONSECUTIVE_FAILURES: usize = 3;

/// Per-offer first-attempt feedback derived from the collapsed usage journal.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct OfferFeedback {
    pub kind: String,
    pub tier: String,
    pub offer: String,
    pub account: String,
    pub model: String,
    pub first_attempts: usize,
    pub first_passes: usize,
    pub first_pass_rate: Option<f64>,
    pub consecutive_first_attempt_failures: usize,
    pub last_outcome: Option<bool>,
}

impl OfferFeedback {
    /// Returns true once the offer has failed its gate at least
    /// `SKIP_AFTER_CONSECUTIVE_FAILURES` times in a row on first attempts.
    pub fn should_skip(&self) -> bool {
        self.consecutive_first_attempt_failures >= SKIP_AFTER_CONSECUTIVE_FAILURES
    }
}

/// Derive per-`(kind, tier, offer)` first-attempt feedback from `runs_path` and `results_path`,
/// sorted by `(kind, tier, offer)`.
pub fn feedback(runs_path: &Path, results_path: &Path) -> Result<Vec<OfferFeedback>> {
    Ok(feedback_reading(runs_path, results_path)?.0)
}

/// [`feedback`], also naming the lines that could not be read.
pub fn feedback_reading(
    runs_path: &Path,
    results_path: &Path,
) -> Result<(Vec<OfferFeedback>, Vec<BrokenLine>)> {
    let runs = load_entries(runs_path, results_path)?;
    let (entries, broken) = (runs.entries, runs.broken);

    #[derive(Default)]
    struct Acc {
        account: String,
        model: String,
        first_attempts: usize,
        first_passes: usize,
        consecutive_first_attempt_failures: usize,
        last_outcome: Option<bool>,
    }

    let mut groups: BTreeMap<(String, String, String), Acc> = BTreeMap::new();
    for e in entries {
        if is_start_failed(&e) {
            continue;
        }
        let (kind, tier, offer, account) = resolve_identity(&e);
        let slot = groups.entry((kind, tier, offer)).or_default();
        slot.account = account;
        slot.model = e.model.clone();

        // A run nobody judged neither fails an offer nor clears its streak.
        if e.attempt.unwrap_or(1) == 1 && is_judged(&e) {
            slot.first_attempts += 1;
            slot.last_outcome = Some(e.pass);
            if e.pass {
                slot.first_passes += 1;
                slot.consecutive_first_attempt_failures = 0;
            } else {
                slot.consecutive_first_attempt_failures += 1;
            }
        }
    }

    let rows = groups
        .into_iter()
        .map(|((kind, tier, offer), acc)| OfferFeedback {
            kind,
            tier,
            offer,
            account: acc.account,
            model: acc.model,
            first_attempts: acc.first_attempts,
            first_passes: acc.first_passes,
            first_pass_rate: (acc.first_attempts > 0)
                .then(|| (acc.first_passes as f64 / acc.first_attempts as f64) * 100.0),
            consecutive_first_attempt_failures: acc.consecutive_first_attempt_failures,
            last_outcome: acc.last_outcome,
        })
        .collect();
    Ok((rows, broken))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fail_fail_pass_resets_streak_and_is_not_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.jsonl");
        std::fs::write(
            &runs,
            concat!(
                r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":1,"pass":false,"seconds":1.0}"#,
                "\n",
                r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-2","model":"m1","attempt":1,"pass":false,"seconds":1.0}"#,
                "\n",
                r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-3","model":"m1","attempt":1,"pass":true,"seconds":1.0}"#,
                "\n",
            ),
        )
        .unwrap();

        let rows = feedback(&runs, &dir.path().join("missing.jsonl")).unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert!(!row.should_skip());
        assert_eq!(row.consecutive_first_attempt_failures, 0);
        assert_eq!(row.last_outcome, Some(true));
        assert_eq!(row.first_attempts, 3);
        assert_eq!(row.first_passes, 1);
    }

    #[test]
    fn missing_journals_return_empty_vec() {
        let dir = tempfile::tempdir().unwrap();
        let rows = feedback(
            &dir.path().join("runs.jsonl"),
            &dir.path().join("results.jsonl"),
        )
        .unwrap();
        assert!(rows.is_empty());
    }

    #[test]
    fn sorted_by_kind_tier_offer() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.jsonl");
        std::fs::write(
            &runs,
            concat!(
                r#"{"kind":"plan","tier":"fast","account":"b","offer":"b/m/1","order_id":"o-1","model":"m","attempt":1,"pass":true,"seconds":1.0}"#,
                "\n",
                r#"{"kind":"act","tier":"deep","account":"a","offer":"a/m/2","order_id":"o-2","model":"m","attempt":1,"pass":true,"seconds":1.0}"#,
                "\n",
                r#"{"kind":"act","tier":"fast","account":"a","offer":"a/m/1","order_id":"o-3","model":"m","attempt":1,"pass":true,"seconds":1.0}"#,
                "\n",
            ),
        )
        .unwrap();

        let rows = feedback(&runs, &dir.path().join("missing.jsonl")).unwrap();
        let keys: Vec<(&str, &str, &str)> = rows
            .iter()
            .map(|r| (r.kind.as_str(), r.tier.as_str(), r.offer.as_str()))
            .collect();
        assert_eq!(
            keys,
            vec![
                ("act", "deep", "a/m/2"),
                ("act", "fast", "a/m/1"),
                ("plan", "fast", "b/m/1"),
            ]
        );
    }
}
