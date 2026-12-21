//! `caiu report`: per kind, tier and offer — attempts, true first-pass rate (attempt 1 only),
//! median seconds, cost per passed gate, and (joined with verdict events) cost per LANDED
//! order and review rounds per order.
//!
//! An "order" in the report's columns is one piece that lands: a slice (`slice_id`), with
//! every attempt at it, or for records without a slice id the `order_id`. A verdict is
//! joined to a run by `request_id`, else by `order_id`.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;

use anyhow::{Context, Result};
use caie::{VerdictEvent, load_verdicts};
use serde::{Deserialize, Serialize};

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
    #[serde(default)]
    pub(crate) slice_id: Option<String>,
    #[serde(default)]
    pub(crate) request_id: Option<String>,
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
    /// Verdict events of this row joined by `order_id` because the runs or the verdict
    /// carry no request id (records from before request ids).
    pub verdicts_by_order_id: usize,
    /// Pieces of this row counted by `order_id` because their runs carry no slice id.
    pub pieces_by_order_id: usize,
}

/// The rows of a report, and the verdicts that could not be given to one of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub rows: Vec<SummaryRow>,
    /// Verdicts whose order has runs, but no single one they can be said to judge: they
    /// count in no row.
    pub unjoined_verdicts: usize,
}

/// One piece that lands, with every attempt at it: a slice of an order, or for records
/// without a slice id the whole order.
#[derive(Debug, Clone, PartialEq, Eq, Hash, PartialOrd, Ord)]
enum Piece {
    /// `(order_id, slice_id)`: two orders may name a slice alike.
    Slice(String, String),
    Order(String),
}

/// `(kind, tier, offer)` of a report row.
type RowKey = (String, String, String);

fn non_empty(id: &Option<String>) -> Option<&str> {
    id.as_deref().filter(|s| !s.is_empty())
}

fn piece_of(e: &Entry) -> Option<Piece> {
    let order = non_empty(&e.order_id);
    match non_empty(&e.slice_id) {
        Some(slice) => Some(Piece::Slice(
            order.unwrap_or_default().to_owned(),
            slice.to_owned(),
        )),
        None => order.map(|id| Piece::Order(id.to_owned())),
    }
}

/// The three ids of a run, `None` when it carries none.
fn run_ids(e: &Entry) -> Option<(String, String, String)> {
    let [order, slice, request] =
        [&e.order_id, &e.slice_id, &e.request_id].map(|id| non_empty(id).unwrap_or_default());
    (!(order.is_empty() && slice.is_empty() && request.is_empty()))
        .then(|| (order.to_owned(), slice.to_owned(), request.to_owned()))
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

    // Collapse in-flight intent lines with the completed line of the SAME (ids, attempt,
    // offer): exclude `start_failed` so a rewound candidate-1 start_failed never shadows
    // candidate-2's killed `inflight: true` attempt. Keep an intent line alone when `cai`
    // died mid-run (it is the attempt's only record, counted once). Two requests each have
    // their own attempt 1.
    type AttemptKey = ((String, String, String), u8, String);
    let attempt_key = |e: &Entry| -> Option<AttemptKey> {
        run_ids(e).map(|ids| (ids, e.attempt.unwrap_or(1), entry_offer_key(e)))
    };
    let has_completed: std::collections::HashSet<AttemptKey> = raw_entries
        .iter()
        .filter(|e| !e.inflight && !is_start_failed(e))
        .filter_map(attempt_key)
        .collect();
    Ok(raw_entries
        .into_iter()
        .filter(|e| !(e.inflight && attempt_key(e).is_some_and(|k| has_completed.contains(&k))))
        .collect())
}

/// Aggregate `runs_path` and `results_path` by `(kind, tier, offer)`, joining verdicts from
/// `events_path` (may be missing). First-pass rate is strictly scoped to `attempt == 1`.
pub fn summarize_with_events(
    runs_path: &Path,
    results_path: &Path,
    events_path: &Path,
) -> Result<Vec<SummaryRow>> {
    Ok(summarize_joined(runs_path, results_path, events_path)?.rows)
}

/// [`summarize_with_events`], also counting the verdicts no row could take.
pub fn summarize_joined(
    runs_path: &Path,
    results_path: &Path,
    events_path: &Path,
) -> Result<Summary> {
    let entries = load_entries(runs_path, results_path)?;
    let verdicts = load_verdicts(events_path)?;
    Ok(aggregate(entries, &verdicts))
}

fn aggregate(entries: Vec<Entry>, verdicts: &[VerdictEvent]) -> Summary {
    /// One attempt at a piece: where a verdict that names it counts.
    struct Request {
        piece: Piece,
        /// Row of its winning attempt, else of its first that started.
        row: Option<RowKey>,
    }
    #[derive(Default)]
    struct PieceAgg {
        /// Row of the last winning attempt, else of the first that started.
        row: Option<RowKey>,
        has_requests: bool,
        cost: Option<f64>,
        cost_incomplete: bool,
        rounds: usize,
        by_order_id: usize,
        /// `(ts, file order, landed, row of the judged request)` of the latest verdict.
        latest: Option<(u64, usize, bool, Option<RowKey>)>,
    }
    let mut pieces: BTreeMap<Piece, PieceAgg> = BTreeMap::new();
    let mut requests: BTreeMap<String, Request> = BTreeMap::new();
    let mut in_order: BTreeMap<String, BTreeSet<Piece>> = BTreeMap::new();
    for e in &entries {
        let Some(piece) = piece_of(e) else {
            continue;
        };
        if let Some(order_id) = non_empty(&e.order_id) {
            in_order
                .entry(order_id.to_owned())
                .or_default()
                .insert(piece.clone());
        }
        let started = !is_start_failed(e);
        let (kind, tier, offer, _) = resolve_identity(e);
        let row = (kind, tier, offer);
        let takes = |held: &Option<RowKey>| e.winner || (held.is_none() && started);
        let agg = pieces.entry(piece.clone()).or_default();
        if takes(&agg.row) {
            agg.row = Some(row.clone());
        }
        if let Some(request_id) = non_empty(&e.request_id) {
            agg.has_requests = true;
            let request = requests
                .entry(request_id.to_owned())
                .or_insert(Request { piece, row: None });
            if takes(&request.row) {
                request.row = Some(row);
            }
        }
        // Every attempt that started costs money, refused ones included. A cost nobody
        // reported, or a killed attempt's, leaves the piece's total unknown (never 0.0).
        if started {
            match e.cost.filter(|_| !e.inflight) {
                Some(c) => agg.cost = Some(agg.cost.unwrap_or(0.0) + c),
                None => agg.cost_incomplete = true,
            }
        }
    }

    // A verdict counts for the piece of the request it names; else the order id decides.
    // The latest verdict of a piece (max ts; ties broken by file order) says whether it
    // landed: a later FIX overrides an earlier LAND.
    let none = BTreeSet::new();
    let mut unjoined_verdicts = 0;
    for (idx, v) in verdicts.iter().enumerate() {
        let siblings = in_order.get(&v.order_id).unwrap_or(&none);
        let named = v.request_id.as_ref().and_then(|id| requests.get(id));
        let (piece, judged_row) = match (named, &v.request_id) {
            (Some(request), _) => (Some(&request.piece), request.row.clone()),
            // It names a request no run has: only runs from before request ids can be it.
            (None, Some(_)) => {
                let order = Piece::Order(v.order_id.clone());
                let old = pieces.get(&order).is_some_and(|p| !p.has_requests);
                (siblings.get(&order).filter(|_| old), None)
            }
            (None, None) => (siblings.first().filter(|_| siblings.len() == 1), None),
        };
        let Some(agg) = piece.and_then(|p| pieces.get_mut(p)) else {
            unjoined_verdicts += usize::from(!siblings.is_empty());
            continue;
        };
        agg.rounds += 1;
        agg.by_order_id += usize::from(named.is_none());
        if agg
            .latest
            .as_ref()
            .is_none_or(|l| (v.ts, idx) >= (l.0, l.1))
        {
            agg.latest = Some((v.ts, idx, v.verdict == "LAND", judged_row));
        }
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

    // A piece belongs to the row of the request its latest verdict judged; without one, to
    // the row of its last winning attempt. Its whole cost goes with it.
    #[derive(Default, Clone, Copy)]
    struct RowPieces {
        pieces: usize,
        rounds: usize,
        verdicts_by_order_id: usize,
        pieces_by_order_id: usize,
        landed: usize,
        landed_cost: f64,
        landed_cost_known: usize,
    }
    let mut by_row: BTreeMap<RowKey, RowPieces> = BTreeMap::new();
    for (piece, agg) in pieces {
        let judged = agg.latest.as_ref().and_then(|l| l.3.clone());
        let Some(row) = judged.or(agg.row) else {
            continue;
        };
        let r = by_row.entry(row).or_default();
        r.pieces += 1;
        r.rounds += agg.rounds;
        r.verdicts_by_order_id += agg.by_order_id;
        r.pieces_by_order_id += usize::from(matches!(piece, Piece::Order(_)));
        if agg.latest.is_some_and(|l| l.2) {
            r.landed += 1;
            if !agg.cost_incomplete
                && let Some(c) = agg.cost
            {
                r.landed_cost += c;
                r.landed_cost_known += 1;
            }
        }
    }

    let rows = groups
        .into_iter()
        .map(|(row, acc)| {
            let p = by_row.get(&row).copied().unwrap_or_default();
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
                landed_orders: p.landed,
                cost_per_landed_order: (p.landed_cost_known > 0)
                    .then(|| p.landed_cost / p.landed_cost_known as f64),
                review_rounds_per_order: if p.pieces > 0 {
                    p.rounds as f64 / p.pieces as f64
                } else {
                    0.0
                },
                verdicts_by_order_id: p.verdicts_by_order_id,
                pieces_by_order_id: p.pieces_by_order_id,
            }
        })
        .collect();
    Summary {
        rows,
        unjoined_verdicts,
    }
}

/// Back-compatible summary without verdict events.
pub fn summarize(runs_path: &Path, results_path: &Path) -> Result<Vec<SummaryRow>> {
    Ok(aggregate(load_entries(runs_path, results_path)?, &[]).rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use caie::{VerdictEvent, append_verdict};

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
    use caie::{VerdictEvent, append_verdict};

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
