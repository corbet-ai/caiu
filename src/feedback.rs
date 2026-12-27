//! Source-order failure feedback over `runs.jsonl` and `results.jsonl`.
//!
//! Reports per-offer first-pass rates, and the streak of first attempts that got no answer
//! for a reason lying with the offer (`SKIP_AFTER_CONSECUTIVE_FAILURES = 3`), without ranking
//! or optimisation. A run that got an answer ends the streak, whatever the check said. A
//! dropped offer is skipped for a pause, then it may be tried again.

use std::collections::BTreeMap;
use std::path::Path;
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::Result;
use serde::Serialize;

use crate::report::{
    Answer, BrokenLine, answer, is_judged, is_start_failed, load_entries, resolve_identity,
};

/// Skip recommendation threshold: three first attempts in a row without an answer.
pub const SKIP_AFTER_CONSECUTIVE_FAILURES: usize = 3;

/// How long a dropped offer is first left alone, unless its failure named a longer wait.
pub const SKIP_PAUSE_SECONDS: u64 = 3600;

/// Every try after a pause that fails too doubles the pause, up to this.
pub const SKIP_PAUSE_MAX_SECONDS: u64 = 86_400;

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
    /// Seconds since 1970 until which a dropped offer is left alone; `None` while its streak
    /// is short of the threshold.
    pub skip_until: Option<u64>,
    pub last_outcome: Option<bool>,
}

impl OfferFeedback {
    /// True while the offer is dropped and its pause runs. After the pause it may be tried:
    /// an answer ends the drop, another failure of the offer starts a pause twice as long.
    pub fn should_skip(&self) -> bool {
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |since| since.as_secs());
        self.skip_until.is_some_and(|until| now < until)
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
    let (mut entries, broken) = (runs.entries, runs.broken);
    // The streak and the pause go by time; lines without one keep the order of the files.
    entries.sort_by_key(|e| e.ts.unwrap_or(0));

    #[derive(Default)]
    struct Acc {
        account: String,
        model: String,
        first_attempts: usize,
        first_passes: usize,
        consecutive_first_attempt_failures: usize,
        skip_until: Option<u64>,
        pause: u64,
        last_outcome: Option<bool>,
    }

    let mut groups: BTreeMap<(String, String, String), Acc> = BTreeMap::new();
    for e in entries {
        // A run that has not ended counts nowhere.
        if e.inflight || is_start_failed(&e) {
            continue;
        }
        let (kind, tier, offer, account) = resolve_identity(&e);
        let slot = groups.entry((kind, tier, offer)).or_default();
        slot.account = account;
        slot.model = e.model.clone();

        let first = e.attempt.unwrap_or(1) == 1;
        match answer(&e) {
            // At any attempt: a try made after another offer failed counts too.
            Answer::Given => {
                slot.consecutive_first_attempt_failures = 0;
                slot.skip_until = None;
            }
            Answer::Failed => {
                slot.consecutive_first_attempt_failures += usize::from(first);
                if slot.consecutive_first_attempt_failures >= SKIP_AFTER_CONSECUTIVE_FAILURES {
                    let named = e
                        .error
                        .as_ref()
                        .and_then(|error| error.get("retry_after_secs")?.as_u64());
                    // Only a try made after the pause was over doubles it: runs that
                    // fail side by side are one failure of the offer, not several tries.
                    let ts = e.ts.unwrap_or(0);
                    slot.pause = match slot.skip_until {
                        None => SKIP_PAUSE_SECONDS,
                        Some(until) if ts >= until => (slot.pause * 2).min(SKIP_PAUSE_MAX_SECONDS),
                        Some(_) => slot.pause,
                    };
                    let until = ts.saturating_add(named.unwrap_or(0).max(slot.pause));
                    slot.skip_until = slot.skip_until.max(Some(until));
                }
            }
            Answer::Unknown => {}
        }
        if first && is_judged(&e) {
            slot.first_attempts += 1;
            slot.last_outcome = Some(e.pass);
            slot.first_passes += usize::from(e.pass);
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
                .then_some((acc.first_passes as f64 / acc.first_attempts as f64) * 100.0),
            consecutive_first_attempt_failures: acc.consecutive_first_attempt_failures,
            skip_until: acc.skip_until,
            last_outcome: acc.last_outcome,
        })
        .collect();
    Ok((rows, broken))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fail_fail_fail_pass_resets_streak_and_is_not_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.jsonl");
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_secs();
        let line = |order: u64, end: &str| {
            format!(
                r#"{{"ts":{},"kind":"act","tier":"fast","offer":"acc1/m1/a1","order_id":"o-{order}","model":"m1","attempt":1,"seconds":1.0,{end}}}"#,
                now - 10 + order
            ) + "\n"
        };
        let failed = r#""pass":false,"error":{"kind":"timed_out"}"#;
        let mut text: String = (1..=3).map(|order| line(order, failed)).collect();
        let read = |text: &str| {
            std::fs::write(&runs, text).unwrap();
            feedback(&runs, &dir.path().join("missing.jsonl")).unwrap()
        };
        assert!(read(&text)[0].should_skip());

        text.push_str(&line(4, r#""pass":true"#));
        let rows = read(&text);
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert!(!row.should_skip());
        assert_eq!(row.skip_until, None);
        assert_eq!(row.consecutive_first_attempt_failures, 0);
        assert_eq!(row.last_outcome, Some(true));
        assert_eq!(row.first_attempts, 4);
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
