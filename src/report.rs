//! `caiu report`: per kind, tier and offer — attempts, true first-pass rate (attempt 1 only),
//! median seconds, cost per passed gate, and (joined with verdict events) cost per LANDED
//! order and review rounds per order.

use std::collections::BTreeMap;
use std::path::Path;

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};

use crate::verdicts::load_verdicts;

#[derive(Debug, Deserialize)]
pub(crate) struct Entry {
    #[serde(default)]
    pub(crate) kind: Option<String>,
    #[serde(default)]
    pub(crate) bucket: Option<String>,
    #[serde(default)]
    pub(crate) tier: Option<String>,
    #[serde(default)]
    pub(crate) account: Option<String>,
    #[serde(default)]
    pub(crate) source: Option<String>,
    #[serde(default)]
    pub(crate) offer: Option<String>,
    #[serde(default)]
    pub(crate) order_id: Option<String>,
    pub(crate) model: String,
    #[serde(default)]
    pub(crate) cost: Option<f64>,
    /// `None` on eval `results.jsonl` rows (single-attempt evaluations count as attempt 1).
    #[serde(default)]
    pub(crate) attempt: Option<u8>,
    pub(crate) pass: bool,
    pub(crate) seconds: f64,
    #[serde(default)]
    pub(crate) winner: bool,
    #[serde(default)]
    pub(crate) inflight: bool,
    #[serde(default)]
    pub(crate) error: Option<serde_json::Value>,
}

/// Aggregated statistics for one `(kind, tier, offer)`.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct SummaryRow {
    pub kind: String,
    pub tier: String,
    pub offer: String,
    pub account: String,
    pub model: String,
    pub attempts: usize,
    pub total_runs: usize,
    pub total_passed: usize,
    pub first_attempts: usize,
    pub first_passes: usize,
    /// `None` when an offer only appeared on retry attempts (attempt >= 2).
    pub first_pass_rate: Option<f64>,
    pub median_seconds: f64,
    /// Sum of reported costs (`null` costs contribute nothing and are counted separately).
    pub total_cost: Option<f64>,
    pub cost_known_attempts: usize,
    /// Mean reported cost per gate-passing attempt; `None` when no pass reported a cost.
    pub cost_per_passed_gate: Option<f64>,
    /// Orders whose winning attempt is in this row and that a reviewer marked `LAND`.
    pub landed_orders: usize,
    /// Mean total reported order cost over landed orders; `None` when no landed order has cost.
    pub cost_per_landed_order: Option<f64>,
    /// Verdict events (LAND + FIX) per order, averaged over this row's orders.
    pub review_rounds_per_order: f64,
}

fn read_jsonl(path: &Path, out: &mut Vec<Entry>) -> Result<()> {
    if !path.exists() {
        return Ok(());
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let entry: Entry = serde_json::from_str(trimmed)
            .with_context(|| format!("{}:{}: malformed JSON line", path.display(), idx + 1))?;
        out.push(entry);
    }
    Ok(())
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_by(|a, b| a.total_cmp(b));
    let n = values.len();
    if n == 0 {
        return 0.0;
    }
    if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    }
}

pub(crate) fn is_start_failed(e: &Entry) -> bool {
    e.error
        .as_ref()
        .and_then(|v| v.get("kind"))
        .and_then(|v| v.as_str())
        == Some("start_failed")
}

pub(crate) fn resolve_identity(e: &Entry) -> (String, String, String, String) {
    let kind = e
        .kind
        .clone()
        .or_else(|| e.bucket.clone())
        .unwrap_or_else(|| "unknown".into());
    let tier = e.tier.clone().unwrap_or_default();
    let account = e
        .account
        .clone()
        .or_else(|| e.source.clone())
        .unwrap_or_else(|| "unknown".into());
    let offer = e
        .offer
        .clone()
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{account}/{}", e.model));
    (kind, tier, offer, account)
}

fn entry_offer_key(e: &Entry) -> String {
    resolve_identity(e).2
}

/// Load `runs_path` and `results_path`, collapsing in-flight intent lines with their
/// matching completed `(order_id, attempt, offer)` line (excluding `start_failed`).
pub(crate) fn load_entries(runs_path: &Path, results_path: &Path) -> Result<Vec<Entry>> {
    let mut raw_entries = Vec::new();
    read_jsonl(runs_path, &mut raw_entries)?;
    read_jsonl(results_path, &mut raw_entries)?;

    // Collapse in-flight intent lines with the completed line of the SAME (order_id, attempt,
    // offer): exclude `start_failed` so a rewound candidate-1 start_failed never shadows
    // candidate-2's killed `inflight: true` attempt. Keep an intent line alone when `cai`
    // died mid-run (it is the attempt's only record, counted once).
    let has_completed: std::collections::HashSet<(String, u8, String)> = raw_entries
        .iter()
        .filter(|e| !e.inflight && !is_start_failed(e))
        .filter_map(|e| {
            e.order_id
                .as_deref()
                .filter(|s| !s.is_empty())
                .map(|id| (id.to_owned(), e.attempt.unwrap_or(1), entry_offer_key(e)))
        })
        .collect();
    Ok(raw_entries
        .into_iter()
        .filter(|e| {
            !(e.inflight
                && e.order_id.as_deref().is_some_and(|id| {
                    has_completed.contains(&(
                        id.to_owned(),
                        e.attempt.unwrap_or(1),
                        entry_offer_key(e),
                    ))
                }))
        })
        .collect())
}

/// Aggregate `runs_path` and `results_path` by `(kind, tier, offer)`, joining verdicts from
/// `events_path` (may be missing). First-pass rate is strictly scoped to `attempt == 1`.
pub fn summarize_with_events(
    runs_path: &Path,
    results_path: &Path,
    events_path: &Path,
) -> Result<Vec<SummaryRow>> {
    let entries = load_entries(runs_path, results_path)?;
    let verdicts = load_verdicts(events_path)?;

    // Order -> (winning row key, total reported cost, verdict rounds, latest verdict landed?)
    // Landed/rounds attribute to the WINNING attempt's (kind, tier, offer), never the first.
    // The whole row key matters: one offer can serve several kinds or tiers.
    // A null attempt cost is unknown (never summed as 0.0); the latest verdict decides LAND:
    // a later FIX overrides an earlier LAND (sticky-LAND is wrong).
    #[derive(Default)]
    struct OrderAgg {
        row: Option<(String, String, String)>,
        cost: Option<f64>,
        cost_incomplete: bool,
        rounds: usize,
        landed: bool,
    }
    let mut orders: BTreeMap<String, OrderAgg> = BTreeMap::new();
    for e in &entries {
        let Some(order_id) = e.order_id.as_deref().filter(|s| !s.is_empty()) else {
            continue;
        };
        let agg = orders.entry(order_id.to_owned()).or_default();
        // Winning attempt's row wins attribution; otherwise first-seen non-start_failed row stands.
        if e.winner || (agg.row.is_none() && !is_start_failed(e)) {
            let (kind, tier, offer, _) = resolve_identity(e);
            agg.row = Some((kind, tier, offer));
        }
        // Only completed, non-start_failed attempts contribute known cost; null stays unknown
        // and flags the order's total cost incomplete (never treated as 0.0).
        if !is_start_failed(e) && !e.inflight {
            match e.cost {
                Some(c) => {
                    agg.cost = Some(agg.cost.unwrap_or(0.0) + c);
                }
                None => {
                    agg.cost_incomplete = true;
                }
            }
        }
    }
    // Latest verdict per order (max ts; ties broken by file order) decides landed.
    let mut latest: BTreeMap<String, (u64, usize, bool)> = BTreeMap::new();
    for (idx, v) in verdicts.iter().enumerate() {
        let slot = latest.entry(v.order_id.clone()).or_insert((0, 0, false));
        if (v.ts, idx) >= (slot.0, slot.1) {
            *slot = (v.ts, idx, v.verdict == "LAND");
        }
    }
    for v in &verdicts {
        let agg = orders.entry(v.order_id.clone()).or_default();
        agg.rounds += 1;
    }
    for (order_id, (_, _, landed)) in &latest {
        orders.entry(order_id.clone()).or_default().landed = *landed;
    }

    #[derive(Default)]
    struct Acc {
        total_runs: usize,
        total_passed: usize,
        first_attempts: usize,
        first_passes: usize,
        secs: Vec<f64>,
        cost_sum: f64,
        cost_known: usize,
        passed_cost_sum: f64,
        passed_cost_known: usize,
        account: String,
        model: String,
    }

    let mut groups: BTreeMap<(String, String, String), Acc> = BTreeMap::new();
    for e in entries {
        // start_failed (missing launcher): journaled, never counted as this offer's
        // failed attempt in the report (attempts, first-pass, median all exclude it).
        let start_failed = is_start_failed(&e);
        if start_failed {
            continue;
        }
        let (kind, tier, offer, account) = resolve_identity(&e);
        let slot = groups.entry((kind, tier, offer)).or_default();
        slot.account = account;
        slot.model = e.model.clone();
        slot.total_runs += 1;
        if e.pass {
            slot.total_passed += 1;
            if let Some(c) = e.cost {
                slot.passed_cost_sum += c;
                slot.passed_cost_known += 1;
            }
        }
        if let Some(c) = e.cost {
            slot.cost_sum += c;
            slot.cost_known += 1;
        }
        let attempt = e.attempt.unwrap_or(1);
        if attempt == 1 {
            slot.first_attempts += 1;
            if e.pass {
                slot.first_passes += 1;
            }
        }
        slot.secs.push(e.seconds);
    }

    // Attach order-level verdict aggregates to the WINNING attempt's (kind, tier, offer) row.
    let mut landed_by_row: BTreeMap<(String, String, String), (usize, f64, usize)> =
        BTreeMap::new();
    let mut rounds_by_row: BTreeMap<(String, String, String), (usize, usize)> = BTreeMap::new();
    for agg in orders.into_values() {
        let Some(row) = agg.row else {
            continue;
        };
        let r = rounds_by_row.entry(row.clone()).or_default();
        r.0 += agg.rounds;
        r.1 += 1;
        if agg.landed {
            let l = landed_by_row.entry(row).or_default();
            l.0 += 1;
            if !agg.cost_incomplete
                && let Some(c) = agg.cost
            {
                l.1 += c;
                l.2 += 1;
            }
        }
    }

    Ok(groups
        .into_iter()
        .map(|(row, acc)| {
            let landed = landed_by_row.get(&row).copied().unwrap_or_default();
            let rounds = rounds_by_row.get(&row).copied().unwrap_or_default();
            let (kind, tier, offer) = row;
            SummaryRow {
                kind,
                tier,
                offer,
                account: acc.account,
                model: acc.model,
                attempts: acc.total_runs,
                total_runs: acc.total_runs,
                total_passed: acc.total_passed,
                first_attempts: acc.first_attempts,
                first_passes: acc.first_passes,
                first_pass_rate: (acc.first_attempts > 0)
                    .then(|| (acc.first_passes as f64 / acc.first_attempts as f64) * 100.0),
                median_seconds: median(acc.secs),
                total_cost: (acc.cost_known > 0).then_some(acc.cost_sum),
                cost_known_attempts: acc.cost_known,
                cost_per_passed_gate: (acc.passed_cost_known > 0)
                    .then(|| acc.passed_cost_sum / acc.passed_cost_known as f64),
                landed_orders: landed.0,
                cost_per_landed_order: (landed.2 > 0).then(|| landed.1 / landed.2 as f64),
                review_rounds_per_order: if rounds.1 > 0 {
                    rounds.0 as f64 / rounds.1 as f64
                } else {
                    0.0
                },
            }
        })
        .collect())
}

/// Back-compatible summary without verdict events.
pub fn summarize(runs_path: &Path, results_path: &Path) -> Result<Vec<SummaryRow>> {
    summarize_with_events(runs_path, results_path, Path::new(""))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::verdicts::{VerdictEvent, append_verdict};

    #[test]
    fn retry_attempts_do_not_inflate_first_pass_rate() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.jsonl");
        let results = dir.path().join("results.jsonl");
        std::fs::write(
            &runs,
            concat!(
                r#"{"ts":1,"bucket":"rote","source":"s1","model":"a","attempt":1,"pass":false,"seconds":5.0}"#,
                "\n",
                r#"{"ts":2,"bucket":"rote","source":"s1","model":"a","attempt":2,"pass":true,"seconds":7.0}"#,
                "\n",
                r#"{"ts":3,"bucket":"rote","source":"s2","model":"b","attempt":2,"pass":true,"seconds":9.0}"#,
                "\n",
            ),
        )
        .unwrap();
        std::fs::write(
            &results,
            concat!(
                r#"{"ts":4,"case":"c","bucket":"rote","source":"s1","model":"a","pass":true,"seconds":11.0,"detail":"exit 0"}"#,
                "\n",
            ),
        )
        .unwrap();

        let rows = summarize(&runs, &results).unwrap();
        assert_eq!(rows.len(), 2);
        let a = rows.iter().find(|r| r.model == "a").unwrap();
        assert_eq!(a.total_runs, 3);
        assert_eq!(a.total_passed, 2);
        assert_eq!(a.first_attempts, 2);
        assert_eq!(a.first_passes, 1);
        assert!((a.first_pass_rate.unwrap() - 50.0).abs() < 1e-6);

        let b = rows.iter().find(|r| r.model == "b").unwrap();
        assert_eq!(b.total_runs, 1);
        assert_eq!(b.first_attempts, 0);
        assert_eq!(b.first_pass_rate, None);
    }

    #[test]
    fn cost_per_gate_and_landed_order_join_verdicts() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.jsonl");
        let events = dir.path().join("events.jsonl");
        std::fs::write(
            &runs,
            concat!(
                r#"{"kind":"act","tier":"fast","account":"acc","offer":"acc/m1/a1","order_id":"o-1","model":"m1","attempt":1,"pass":false,"seconds":5.0,"cost":0.5}"#,
                "\n",
                r#"{"kind":"act","tier":"fast","account":"acc","offer":"acc/m1/a1","order_id":"o-1","model":"m1","attempt":2,"pass":true,"seconds":7.0,"cost":1.5}"#,
                "\n",
                r#"{"kind":"act","tier":"fast","account":"acc","offer":"acc/m1/a1","order_id":"o-2","model":"m1","attempt":1,"pass":true,"seconds":3.0,"cost":null}"#,
                "\n",
            ),
        )
        .unwrap();
        append_verdict(&events, &VerdictEvent::new("o-1", "FIX", "r1", 10).unwrap()).unwrap();
        append_verdict(
            &events,
            &VerdictEvent::new("o-1", "LAND", "r1", 20).unwrap(),
        )
        .unwrap();
        append_verdict(
            &events,
            &VerdictEvent::new("o-2", "LAND", "r2", 30).unwrap(),
        )
        .unwrap();

        let rows = summarize_with_events(&runs, &dir.path().join("none.jsonl"), &events).unwrap();
        assert_eq!(rows.len(), 1);
        let row = &rows[0];
        assert_eq!(row.attempts, 3);
        assert!(
            (row.cost_per_passed_gate.unwrap() - 1.5).abs() < 1e-9,
            "{row:?}"
        );
        assert_eq!(row.landed_orders, 2);
        // o-1 total cost 2.0 landed; o-2 landed with no reported cost -> mean over 1.
        assert!(
            (row.cost_per_landed_order.unwrap() - 2.0).abs() < 1e-9,
            "{row:?}"
        );
        assert!((row.review_rounds_per_order - 1.5).abs() < 1e-9, "{row:?}");
    }

    #[test]
    fn malformed_line_reports_file_and_line_number() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.jsonl");
        std::fs::write(&runs, "{not json}\n").unwrap();
        let err = summarize(&runs, &dir.path().join("missing.jsonl")).unwrap_err();
        assert!(format!("{err:#}").contains("runs.jsonl:1"));
    }
}

#[cfg(test)]
mod step2b_tests {
    use super::*;
    use crate::verdicts::{VerdictEvent, append_verdict};

    #[test]
    fn landed_attributes_to_winning_offer_and_latest_verdict_wins() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.jsonl");
        let events = dir.path().join("events.jsonl");
        std::fs::write(
            &runs,
            concat!(
                r#"{"kind":"act","tier":"fast","account":"free-acc","offer":"free-acc/auto/run-429","order_id":"o-1","model":"auto","attempt":1,"pass":false,"seconds":1.0,"cost":0.5,"winner":false}"#,
                "\n",
                r#"{"kind":"act","tier":"fast","account":"priv-acc","offer":"priv-acc/m-fast/priv-ok","order_id":"o-1","model":"m-fast","attempt":2,"pass":true,"seconds":2.0,"cost":1.5,"winner":true}"#,
                "\n",
                r#"{"kind":"act","tier":"fast","account":"priv-acc","offer":"priv-acc/m-fast/priv-ok","order_id":"o-1","model":"m-fast","attempt":2,"inflight":true,"pass":false,"seconds":0.0,"cost":null,"winner":false}"#,
                "\n",
            ),
        )
        .unwrap();
        append_verdict(&events, &VerdictEvent::new("o-1", "FIX", "r1", 10).unwrap()).unwrap();
        append_verdict(
            &events,
            &VerdictEvent::new("o-1", "LAND", "r1", 20).unwrap(),
        )
        .unwrap();
        append_verdict(&events, &VerdictEvent::new("o-1", "FIX", "r2", 30).unwrap()).unwrap();
        let rows = summarize_with_events(&runs, &dir.path().join("none.jsonl"), &events).unwrap();
        let winner = rows
            .iter()
            .find(|r| r.offer == "priv-acc/m-fast/priv-ok")
            .unwrap();
        let loser = rows
            .iter()
            .find(|r| r.offer == "free-acc/auto/run-429")
            .unwrap();
        // Latest verdict is FIX: not landed, credited to nobody; rounds on the winner only.
        assert_eq!(winner.landed_orders, 0, "{winner:?}");
        assert_eq!(loser.landed_orders, 0, "{loser:?}");
        assert!(winner.review_rounds_per_order > 0.0, "{winner:?}");
        assert_eq!(loser.review_rounds_per_order, 0.0, "{loser:?}");
        // Intent line collapsed: winner attempts == 1 (not inflated by the inflight row).
        assert_eq!(winner.attempts, 1, "{winner:?}");
    }

    #[test]
    fn defect2_start_failed_followed_by_inflight_sigkill_counts_killed_attempt() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.jsonl");
        let events = dir.path().join("events.jsonl");
        std::fs::write(
            &runs,
            concat!(
                r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":1,"pass":false,"seconds":0.0,"cost":null,"winner":false,"inflight":false,"error":{"kind":"start_failed"}}"#,
                "\n",
                r#"{"kind":"act","tier":"fast","account":"acc2","offer":"acc2/m2/a2","order_id":"o-1","model":"m2","attempt":1,"pass":false,"seconds":0.0,"cost":null,"winner":false,"inflight":true}"#,
                "\n",
            ),
        )
        .unwrap();
        let rows = summarize_with_events(&runs, &dir.path().join("none.jsonl"), &events).unwrap();
        assert_eq!(
            rows.len(),
            1,
            "killed candidate 2 inflight attempt must survive start_failed on candidate 1: {rows:?}"
        );
        assert_eq!(rows[0].offer, "acc2/m2/a2");
        assert_eq!(rows[0].attempts, 1);
    }

    #[test]
    fn mixed_reported_and_null_attempt_cost_does_not_treat_null_as_zero() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.jsonl");
        let events = dir.path().join("events.jsonl");
        std::fs::write(
            &runs,
            concat!(
                r#"{"kind":"act","tier":"fast","account":"acc","offer":"acc/m1/a1","order_id":"o-mix","model":"m1","attempt":1,"pass":false,"seconds":1.0,"cost":0.5,"winner":false}"#,
                "\n",
                r#"{"kind":"act","tier":"fast","account":"acc","offer":"acc/m1/a1","order_id":"o-mix","model":"m1","attempt":2,"pass":true,"seconds":2.0,"cost":null,"winner":true}"#,
                "\n",
            ),
        )
        .unwrap();
        append_verdict(
            &events,
            &VerdictEvent::new("o-mix", "LAND", "r1", 10).unwrap(),
        )
        .unwrap();
        let rows = summarize_with_events(&runs, &dir.path().join("none.jsonl"), &events).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].cost_per_landed_order, None,
            "null attempt cost must not be treated as 0.0: {:?}",
            rows[0]
        );
    }
}
