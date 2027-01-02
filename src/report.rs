//! `caiu report`: per kind, tier and offer — attempts, true first-pass rate (attempt 1 only),
//! median seconds, cost per passed gate, and (joined with verdict and outcome events) what it
//! costs to START a piece with this offer until it lands, and review rounds per piece.
//!
//! Only an outcome the factory reported proves a landing: a `LAND` verdict is a reviewer's
//! word, counted apart as "passed, landing not confirmed" while no outcome says. A verdict
//! counts only when it is bound to a commit range ([`VerdictEvent::is_bound`]); the others are
//! counted in `unbound_verdicts` and nowhere else. A piece is
//! closed when it landed or the factory said `slice_closed`; only closed pieces enter the
//! cost per landed piece.
//!
//! An "order" in the report's columns is one piece that lands: a slice (`slice_id`), with
//! every run at it, or for records without a slice id the `order_id`. A verdict is joined
//! to a run by `request_id`, else by `order_id`.
//!
//! A journal never fails as a whole for one line: what cannot be used is counted and named
//! in [`Summary`].

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::fmt;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use anyhow::{Context, Result};
use caie::{Event, OutcomeEvent, VerdictEvent, counting_outcomes, load_events, mark_disagreements};
use serde::{Deserialize, Serialize};

use crate::Step;
use crate::error::ErrorKind;

#[derive(Debug, Deserialize)]
pub(crate) struct Entry {
    #[serde(default)]
    pub(crate) ts: Option<u64>,
    #[serde(default)]
    pub(crate) step: Option<Step>,
    #[serde(default)]
    pub(crate) reviews: Option<String>,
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
    #[serde(default)]
    pub(crate) maker: Option<String>,
    pub(crate) model: String,
    #[serde(default)]
    pub(crate) tokens_in: Option<u64>,
    #[serde(default)]
    pub(crate) tokens_out: Option<u64>,
    #[serde(default)]
    pub(crate) tokens_cached: Option<u64>,
    #[serde(default)]
    pub(crate) cost: Option<f64>,
    /// `None` on eval `results.jsonl` rows (single-attempt evaluations count as attempt 1).
    #[serde(default)]
    pub(crate) attempt: Option<u8>,
    pub(crate) pass: bool,
    #[serde(default)]
    pub(crate) gate: Option<serde_json::Value>,
    pub(crate) seconds: f64,
    #[serde(default)]
    pub(crate) winner: bool,
    #[serde(default)]
    pub(crate) inflight: bool,
    #[serde(default)]
    pub(crate) time_limit_secs: Option<u64>,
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
    /// `None` when an offer only appeared on retry attempts (attempt >= 2) or in runs
    /// nobody judged.
    pub first_pass_rate: Option<f64>,
    /// Finished runs that say nothing about the work: nobody judged them, or they never came to
    /// it (a limit, the line, a reason of ours). In `attempts`, the median and the costs, in
    /// neither side of the first-pass rate.
    pub runs_not_judged: usize,
    /// Runs with no line saying they ended and still within their time limit: taken to be
    /// running. Like the unknown ones they are in none of the figures of the row's own runs;
    /// a piece they belong to has an unknown cost.
    pub runs_in_flight: usize,
    /// Runs with no line saying they ended and older than their time limit: nobody knows how
    /// they ended. A crash shows here.
    pub runs_unknown: usize,
    /// `None` when no run of the row has ended.
    pub median_seconds: Option<f64>,
    /// Sum of reported costs (`null` costs contribute nothing and are counted separately).
    pub total_cost: Option<f64>,
    pub cost_known_attempts: usize,
    /// Mean reported cost per gate-passing attempt; `None` when no pass reported a cost.
    pub cost_per_passed_gate: Option<f64>,
    /// Pieces the factory reported landed whose landing attempt is in this row.
    pub landed_orders: usize,
    /// Attempts of this row whose counting outcome says they did not land, one per request.
    pub never_landed: usize,
    /// Pieces whose first build attempt is in this row. The fields down to
    /// `review_rounds_per_order` are over these pieces, whoever finished them.
    pub pieces_started_here: usize,
    /// Of those, the ones the factory reported landed.
    pub landed_when_started_here: usize,
    /// Of the landed ones, those whose cost is fully reported: what
    /// `cost_per_landed_when_started_here` is divided by, and rests on.
    pub costed_landed_when_started_here: usize,
    /// Pieces started here that are not closed: not landed, and not given up by the factory.
    pub open_pieces_started_here: usize,
    /// Of the open ones, those whose latest verdict is `LAND` with no outcome for that
    /// attempt: passed, landing not confirmed.
    pub passed_unconfirmed_when_started_here: usize,
    /// Everything spent on the closed pieces started here, every run at them included,
    /// given-up pieces too; `None` when no closed piece has a fully reported cost.
    pub cost_of_closed_pieces_started_here: Option<f64>,
    /// What the open pieces have cost so far; `None` as above.
    pub cost_of_open_pieces_started_here: Option<f64>,
    /// Closed pieces left out of the amount and of both figures, because a run at them
    /// reported no cost or was killed.
    pub closed_pieces_cost_unknown_started_here: usize,
    /// Open pieces left out of what the open ones cost, for the same reason.
    pub open_pieces_cost_unknown_started_here: usize,
    /// `cost_of_closed_pieces_started_here` divided by the number of those pieces that
    /// landed. `None` when none did, and when fewer closed pieces have a known cost than
    /// an unknown one.
    pub cost_per_landed_when_started_here: Option<f64>,
    /// Closed pieces are missing from that figure because their cost is unknown: do not
    /// rank offers by it without reading this.
    pub cost_per_landed_when_started_here_incomplete: bool,
    /// The part of that figure that review runs cost; `None` when the journal holds no
    /// review run of any closed piece.
    pub review_cost_per_landed_when_started_here: Option<f64>,
    /// Pieces where a `FIX` stands beside a `LAND` or a landing on one request that has an
    /// outcome: the mark is the outcome's, so two verdicts alone are not counted.
    pub disagreements_started_here: usize,
    /// Bound verdicts (LAND + FIX) per piece started here.
    pub review_rounds_per_order: f64,
    /// Verdicts on the pieces started here that are bound to no commit range: in no other
    /// figure.
    pub unbound_verdicts: usize,
    /// Verdict events of this row joined by `order_id` because the runs or the verdict
    /// carry no request id (records from before request ids).
    pub verdicts_by_order_id: usize,
    /// Pieces of this row counted by `order_id` because their runs carry no slice id.
    pub pieces_by_order_id: usize,
    /// Runs of this row that carry no `step` and are counted as build attempts.
    pub runs_without_step: usize,
    /// Ended runs of this row that looked at other work (`step` is `review`): a quality gate or
    /// a reviewer asked a model. They are in `attempts` and in the costs as well; this says how
    /// much of the row is checking.
    pub review_runs: usize,
}

/// The rows of a report, and everything that could not be given to one of them.
#[derive(Debug, Clone, PartialEq)]
pub struct Summary {
    pub rows: Vec<SummaryRow>,
    /// Bound verdicts that count in no row, by reason.
    pub unjoined_verdicts: BTreeMap<Unjoined, usize>,
    /// Outcomes that count in no row, by reason.
    pub unjoined_outcomes: BTreeMap<Unjoined, usize>,
    /// Runs of a step other than build that belong to no piece with a build attempt: their
    /// cost is in their own row, but in no piece.
    pub runs_without_piece: usize,
    /// Run lines of the old form: an `order_id` without `slice_id` and `request_id`.
    pub old_form_runs: usize,
    /// Event lines from before the three ids. An old verdict is bound to no commit range and
    /// counts as unbound; an old outcome proves no landing.
    pub old_form_events: usize,
    /// Unbound verdicts that belong to no piece of any row.
    pub unbound_verdicts_without_row: usize,
    /// Attempts that did not land whose run is in no row, or cannot be told from its
    /// siblings because the runs carry no request id.
    pub never_landed_without_row: usize,
    /// Lines of any of the journals that could not be read: they are in no figure.
    pub broken_lines: Vec<BrokenLine>,
    /// Requests with landing reports that name different commits. Each is one landing.
    pub conflicting_landings: usize,
}

/// Why a verdict or an outcome counts in no row.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum Unjoined {
    /// No build run carries its order.
    NoRun,
    /// Its piece has only runs that never started.
    NeverStarted,
    /// Its order has several pieces, or only other requests: none can be said to be meant.
    Unclear,
    /// It names no order, as a review outside a job does, and no request a run names.
    NoOrder,
}

impl fmt::Display for Unjoined {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(match self {
            Self::NoRun => "no build run carries the order",
            Self::NeverStarted => "the piece has only runs that never started",
            Self::Unclear => "the order has several pieces or only other requests",
            Self::NoOrder => "it names no order and no request a run names",
        })
    }
}

/// A line of a journal that could not be read.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BrokenLine {
    pub path: PathBuf,
    /// Counted from 1.
    pub line: usize,
    pub reason: String,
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

/// What the run files hold.
#[derive(Default)]
pub(crate) struct Runs {
    pub(crate) entries: Vec<Entry>,
    pub(crate) old_form: usize,
    pub(crate) broken: Vec<BrokenLine>,
}

/// The journal's lock shared with other readers, `None` when no writer has made it yet:
/// reading creates no file.
fn lock_shared(journal: &Path) -> Result<Option<File>> {
    let mut name = journal.as_os_str().to_owned();
    name.push(".lock");
    let path = PathBuf::from(name);
    let file = match File::open(&path) {
        Ok(file) => file,
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(err) => return Err(err).with_context(|| format!("cannot open {}", path.display())),
    };
    file.lock_shared()
        .with_context(|| format!("cannot lock {}", path.display()))?;
    Ok(Some(file))
}

/// Run `read` while no writer of `journal` is at work. A first writer may make the lock
/// file while an unlocked read is under way: then it is read again, under the lock.
fn under_shared_lock<T>(journal: &Path, mut read: impl FnMut() -> Result<T>) -> Result<T> {
    let held = lock_shared(journal)?;
    let got = read()?;
    if held.is_none()
        && let Some(_held) = lock_shared(journal)?
    {
        return read();
    }
    Ok(got)
}

fn read_jsonl(path: &Path, out: &mut Runs) -> Result<()> {
    // The writer locks beside the file a link leads to.
    let real = identity(path);
    let bytes = under_shared_lock(&real, || match std::fs::read(&real) {
        Ok(bytes) => Ok(bytes),
        Err(err) if err.kind() == std::io::ErrorKind::NotFound => Ok(Vec::new()),
        Err(err) => Err(err).with_context(|| format!("cannot read {}", path.display())),
    })?;
    for (idx, line) in bytes.split(|&byte| byte == b'\n').enumerate() {
        if line.trim_ascii().is_empty() {
            continue;
        }
        match serde_json::from_slice::<Entry>(line) {
            Ok(mut entry) => {
                // No run costs less than nothing: such a figure says nothing.
                entry.cost = entry.cost.filter(|cost| *cost >= 0.0);
                let without = |id| non_empty(id).is_none();
                out.old_form += usize::from(
                    !without(&entry.order_id)
                        && (without(&entry.slice_id) || without(&entry.request_id)),
                );
                out.entries.push(entry);
            }
            Err(err) => out.broken.push(BrokenLine {
                path: path.to_owned(),
                line: idx + 1,
                reason: err.to_string(),
            }),
        }
    }
    Ok(())
}

fn median(mut values: Vec<f64>) -> Option<f64> {
    values.sort_by(|a, b| a.total_cmp(b));
    let n = values.len();
    if n == 0 {
        return None;
    }
    Some(if n % 2 == 1 {
        values[n / 2]
    } else {
        (values[n / 2 - 1] + values[n / 2]) / 2.0
    })
}

pub(crate) fn is_start_failed(e: &Entry) -> bool {
    e.error
        .as_ref()
        .and_then(|v| v.get("kind"))
        .and_then(|v| v.as_str())
        == Some("start_failed")
}

/// What a run that has ended says about whether its offer answers at all.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Answer {
    /// It gave an answer; what the answer was worth is for the gate and the first-pass rate.
    Given,
    /// It gave none, and that lies with the offer.
    Failed,
    /// No answer, for a reason of ours, or one that cannot be told: it says nothing.
    Unknown,
}

fn error_kind(e: &Entry) -> Option<ErrorKind> {
    let kind = e.error.as_ref()?.get("kind")?;
    serde_json::from_value(kind.clone()).ok()
}

pub(crate) fn answer(e: &Entry) -> Answer {
    if e.pass {
        return Answer::Given;
    }
    if e.error.is_none() {
        return Answer::Given;
    }
    match error_kind(e) {
        Some(
            ErrorKind::TimedOut
            | ErrorKind::RateLimit
            | ErrorKind::PaymentRequired
            | ErrorKind::QuotaExceeded
            | ErrorKind::AuthError
            | ErrorKind::NetworkError
            | ErrorKind::ProviderError
            | ErrorKind::HarnessError
            | ErrorKind::NonZeroExit
            | ErrorKind::CutOff
            | ErrorKind::Empty
            | ErrorKind::Unparsable,
        ) => Answer::Failed,
        // The check failed, not the offer.
        Some(ErrorKind::GateFailed | ErrorKind::GateTimedOut | ErrorKind::GateStartFailed) => {
            Answer::Given
        }
        Some(
            ErrorKind::StartFailed
            | ErrorKind::KilledBySignal
            | ErrorKind::Unsupported
            // The filter may be too strict, or the order one that nobody should fill.
            | ErrorKind::Refused
            | ErrorKind::ObserverMissingBinary
            | ErrorKind::ObserverMisconfigured
            | ErrorKind::ObserverTaskFailed
            | ErrorKind::ObserverProviderMissing
            | ErrorKind::ObserverGroupMissing
            | ErrorKind::ObserverProviderError
            | ErrorKind::ObserverRefreshFailed
            | ErrorKind::Other(_),
        )
        | None => Answer::Unknown,
    }
}

/// Whether a run says how good the work of its offer is; only such a run counts in the
/// first-pass rate. A run that has not ended is not asked: it counts nowhere.
pub(crate) fn is_judged(e: &Entry) -> bool {
    if e.pass {
        return true;
    }
    match error_kind(e) {
        Some(
            ErrorKind::GateFailed
            | ErrorKind::GateTimedOut
            | ErrorKind::TimedOut
            | ErrorKind::HarnessError
            | ErrorKind::NonZeroExit
            | ErrorKind::CutOff
            | ErrorKind::Refused
            | ErrorKind::Empty
            | ErrorKind::Unparsable,
        ) => true,
        // It never came to work that could be good or bad: the plan was used up, the key or the
        // bill refused, the provider or the line down, or the reason was ours. Whether an offer
        // can be had is the question of the streak ([`answer`]). Held against the work as well, it
        // would make the offers that are asked most, and so run dry first, look like the worst.
        Some(_) => false,
        // A finished run of a named step without a gate was judged by nobody here: the factory
        // checks a job itself. Records without a step keep counting.
        None => e.error.is_some() || e.gate.is_some() || e.step.is_none(),
    }
}

/// After this long a run without an end, whose line names no time limit, is not running.
pub const UNNAMED_TIME_LIMIT_SECS: u64 = 86_400;

/// Whether an unfinished run is older than it may get: it will not end any more.
fn is_overdue(e: &Entry, now: u64) -> bool {
    now.saturating_sub(e.ts.unwrap_or(0)) > e.time_limit_secs.unwrap_or(UNNAMED_TIME_LIMIT_SECS)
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

fn is_build(e: &Entry) -> bool {
    matches!(e.step, None | Some(Step::Build))
}

/// The file a path leads to, however it is spelt, so that none is read twice. A journal that
/// does not exist yet is followed through a dangling symlink and placed in its resolved directory.
fn identity(path: &Path) -> PathBuf {
    if let Ok(real) = std::fs::canonicalize(path) {
        return real;
    }
    let mut path = path.to_path_buf();
    // As many links as the kernel follows; a loop fails at open.
    for _ in 0..40 {
        let Ok(target) = std::fs::read_link(&path) else {
            break;
        };
        path = path.parent().unwrap_or(Path::new("")).join(target);
    }
    let (Some(dir), Some(name)) = (path.parent(), path.file_name()) else {
        return path;
    };
    let dir = if dir.as_os_str().is_empty() {
        Path::new(".")
    } else {
        dir
    };
    match std::fs::canonicalize(dir) {
        Ok(dir) => dir.join(name),
        Err(_) => path,
    }
}

/// Load `runs_path` and `results_path`, collapsing in-flight intent lines with the later
/// line that ends them.
pub(crate) fn load_entries(runs_path: &Path, results_path: &Path) -> Result<Runs> {
    let mut runs = Runs::default();
    read_jsonl(runs_path, &mut runs)?;
    if identity(results_path) != identity(runs_path) {
        read_jsonl(results_path, &mut runs)?;
    }
    let raw_entries = std::mem::take(&mut runs.entries);

    // An intent line is ended by ONE later line of the same (ids, kind, tier, attempt,
    // offer, step), completed or `start_failed`, and each such line ends one intent only:
    // a killed run must not vanish behind a run before or a retry after it. A review must
    // not stand in for a build. An intent line left alone is that attempt's only record.
    // Two requests each have their own attempt 1.
    type AttemptKey = ((String, String, String), (String, String, String), u8, Step);
    let attempt_key = |e: &Entry| -> Option<AttemptKey> {
        let step = e.step.unwrap_or(Step::Build);
        let (kind, tier, offer, _) = resolve_identity(e);
        run_ids(e).map(|ids| (ids, (kind, tier, offer), e.attempt.unwrap_or(1), step))
    };
    // Backwards: the ends that have not yet found their intent line.
    let mut unmatched: HashMap<AttemptKey, usize> = HashMap::new();
    let mut ended = vec![false; raw_entries.len()];
    for (at, e) in raw_entries.iter().enumerate().rev() {
        let Some(key) = attempt_key(e) else {
            continue;
        };
        let count = unmatched.entry(key).or_default();
        if !e.inflight {
            *count += 1;
        } else if *count > 0 {
            *count -= 1;
            ended[at] = true;
        }
    }
    runs.entries = raw_entries
        .into_iter()
        .zip(ended)
        .filter_map(|(e, ended)| (!ended).then_some(e))
        .collect();
    Ok(runs)
}

/// Aggregate `runs_path` and `results_path` by `(kind, tier, offer)`, joining verdicts and
/// outcomes from `events_path` (may be missing). First-pass rate is strictly scoped to
/// `attempt == 1`. [`summarize_joined`] also says what was left out.
pub fn summarize_with_events(
    runs_path: &Path,
    results_path: &Path,
    events_path: &Path,
) -> Result<Vec<SummaryRow>> {
    Ok(summarize_joined(runs_path, results_path, events_path)?.rows)
}

/// [`summarize_with_events`], also counting what no row could take.
pub fn summarize_joined(
    runs_path: &Path,
    results_path: &Path,
    events_path: &Path,
) -> Result<Summary> {
    summarize_sources(runs_path, results_path, &[events_path])
}

/// What a run used, as far as its harness said.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Used<'a> {
    pub kind: Option<&'a str>,
    pub model: &'a str,
    /// Tokens read for the first time.
    pub read: u64,
    /// Tokens the provider still held from an earlier question.
    pub read_again: u64,
    pub written: u64,
}

/// [`summarize_joined`] with the cost of each run worked out by `price` from what it used. The
/// harness's own figure is passed over: a harness knows the prices of its own maker and counts
/// every other model by those, which for a small one comes out many times too high.
pub fn summarize_priced(
    runs_path: &Path,
    results_path: &Path,
    events_path: &Path,
    price: impl Fn(&Used) -> Option<f64>,
) -> Result<Summary> {
    let mut runs = load_entries(runs_path, results_path)?;
    for entry in &mut runs.entries {
        let said = entry.tokens_in.is_some() || entry.tokens_out.is_some();
        let used = Used {
            kind: entry.kind.as_deref(),
            model: &entry.model,
            read: entry.tokens_in.unwrap_or(0),
            read_again: entry.tokens_cached.unwrap_or(0),
            written: entry.tokens_out.unwrap_or(0),
        };
        entry.cost = if said { price(&used) } else { None };
    }
    summarize_loaded(runs, &[events_path])
}

/// [`summarize_joined`] over several event files, for verdicts and outcomes kept apart. They
/// are read as one journal in the order given (a file named twice is read once): for one
/// request the outcome of a later file counts over that of an earlier one.
pub fn summarize_sources(
    runs_path: &Path,
    results_path: &Path,
    event_paths: &[&Path],
) -> Result<Summary> {
    summarize_loaded(load_entries(runs_path, results_path)?, event_paths)
}

fn summarize_loaded(mut runs: Runs, event_paths: &[&Path]) -> Result<Summary> {
    let mut lines = Vec::new();
    let mut read = BTreeSet::new();
    for path in event_paths {
        if !read.insert(identity(path)) {
            continue;
        }
        for event in load_events(path)? {
            match event {
                Event::Broken(broken) => runs.broken.push(BrokenLine {
                    path: path.to_path_buf(),
                    line: broken.line,
                    reason: broken.reason,
                }),
                event => lines.push(event),
            }
        }
    }
    // Only a verdict bound to a commit range counts. `load_events` marked each file with all
    // of its verdicts, and a verdict and its outcome may lie in two files: the marks are made
    // again from the bound ones.
    let mut unbound = Vec::new();
    let mut old_unbound = 0;
    lines.retain_mut(|event| {
        let old = matches!(event, Event::OldVerdict(_));
        match event {
            Event::Verdict(verdict) | Event::OldVerdict(verdict) if !verdict.is_bound() => {
                old_unbound += usize::from(old);
                unbound.push(verdict.clone());
                false
            }
            Event::Outcome(outcome) => {
                outcome.disagreement = false;
                true
            }
            _ => true,
        }
    });
    mark_disagreements(&mut lines);
    let mut commits: BTreeMap<&str, BTreeSet<&str>> = BTreeMap::new();
    for event in &lines {
        if let Event::Outcome(outcome) = event
            && let Some(commit) = &outcome.landed_commit
        {
            commits
                .entry(&outcome.request_id)
                .or_default()
                .insert(commit);
        }
    }
    let conflicting_landings = commits.values().filter(|c| c.len() > 1).count();
    let mut events = Events {
        outcomes: counting_outcomes(&lines).into_values().cloned().collect(),
        unbound,
        old_form: old_unbound,
        ..Events::default()
    };
    for event in lines {
        match event {
            Event::Verdict(verdict) => events.verdicts.push(verdict),
            Event::OldVerdict(verdict) => {
                events.old_form += 1;
                events.verdicts.push(verdict);
            }
            Event::OldOutcome(_) => events.old_form += 1,
            // What a gate says about a piece is counted per model: see `crate::judged`.
            Event::Outcome(_) | Event::Judged(_) | Event::Broken(_) => {}
        }
    }
    Ok(Summary {
        conflicting_landings,
        ..aggregate(runs, &events)
    })
}

/// What the event files hold.
#[derive(Default)]
struct Events {
    /// Bound to a commit range.
    verdicts: Vec<VerdictEvent>,
    unbound: Vec<VerdictEvent>,
    /// The one that counts for each request.
    outcomes: Vec<OutcomeEvent>,
    old_form: usize,
}

fn aggregate(runs: Runs, events: &Events) -> Summary {
    let entries = runs.entries;
    let now = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |since| since.as_secs());
    /// The row of a run and how much the run says it did the work: see `rank`.
    type Held = Option<(u8, RowKey)>;
    /// One build attempt at a piece: where a verdict that names it counts.
    struct Request {
        piece: Piece,
        /// Row of its winning attempt, else of its last that gave an answer, else of its
        /// first that started.
        row: Held,
    }
    #[derive(Default)]
    struct PieceAgg {
        /// `((ts, file order), row)` of the first build attempt that started.
        start: Option<((u64, usize), RowKey)>,
        /// As [`Request::row`], over all build runs of the piece.
        row: Held,
        has_requests: bool,
        cost: Option<f64>,
        cost_incomplete: bool,
        /// Reviews' share of `cost`; `None` without a review run.
        review_cost: Option<f64>,
        rounds: usize,
        unbound: usize,
        by_order_id: usize,
        /// The latest verdict.
        latest: Option<Judged>,
        /// The latest `LAND` verdict whose attempt has a row.
        last_land: Option<((u64, usize), RowKey)>,
        /// Requests the factory reported an outcome for, and whether the one that counts
        /// closes the slice.
        reported: BTreeMap<String, bool>,
        /// The first landing by `(ts, request)`, whatever the order of the lines: the row
        /// of the attempt it names.
        landed: Option<((u64, String), Option<RowKey>)>,
        disagreement: bool,
    }
    /// What the latest verdict of a piece said, and of which attempt.
    struct Judged {
        at: (u64, usize),
        land: bool,
        request: Option<String>,
    }
    impl PieceAgg {
        /// Every run that started costs money, refused ones and reviews included. A cost
        /// nobody reported, or a killed run's, leaves the total unknown (never 0.0).
        fn charge(&mut self, e: &Entry) {
            match e.cost.filter(|_| !e.inflight) {
                Some(c) => {
                    *self.cost.get_or_insert(0.0) += c;
                    if e.step == Some(Step::Review) {
                        *self.review_cost.get_or_insert(0.0) += c;
                    }
                }
                None => self.cost_incomplete = true,
            }
        }
    }
    let mut pieces: BTreeMap<Piece, PieceAgg> = BTreeMap::new();
    let mut requests: BTreeMap<String, Request> = BTreeMap::new();
    let mut in_order: BTreeMap<String, BTreeSet<Piece>> = BTreeMap::new();
    for (idx, e) in entries.iter().enumerate().filter(|(_, e)| is_build(e)) {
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
        // 2: it won. 1: it ended with an answer. 0: it only started.
        let rank = if !e.inflight && e.winner {
            2
        } else {
            u8::from(!e.inflight && answer(e) == Answer::Given)
        };
        let takes = |held: &Held| {
            started
                && held
                    .as_ref()
                    .is_none_or(|(had, _)| rank > *had || (rank == *had && rank > 0))
        };
        let agg = pieces.entry(piece.clone()).or_default();
        if takes(&agg.row) {
            agg.row = Some((rank, row.clone()));
        }
        if started {
            // A run without a time is not the earliest one.
            let at = (e.ts.unwrap_or(u64::MAX), idx);
            if agg.start.as_ref().is_none_or(|(first, _)| at < *first) {
                agg.start = Some((at, row.clone()));
            }
            agg.charge(e);
        }
        if let Some(request_id) = non_empty(&e.request_id) {
            agg.has_requests = true;
            let request = requests
                .entry(request_id.to_owned())
                .or_insert(Request { piece, row: None });
            if takes(&request.row) {
                request.row = Some((rank, row));
            }
        }
    }

    let row_of = |held: &Held| held.as_ref().map(|(_, row)| row.clone());

    // Reviews, checks and the rest add their cost to the piece: of the attempt they say
    // they reviewed, else of their own ids.
    let mut runs_without_piece = 0;
    for e in entries
        .iter()
        .filter(|e| !is_build(e) && !is_start_failed(e))
    {
        let reviewed = non_empty(&e.reviews)
            .and_then(|id| requests.get(id))
            .map(|r| r.piece.clone());
        match reviewed
            .or_else(|| piece_of(e))
            .and_then(|p| pieces.get_mut(&p))
            // A piece that never started is in no figure, so nothing charged to it is.
            .filter(|agg| agg.start.is_some())
        {
            Some(agg) => agg.charge(e),
            None => runs_without_piece += 1,
        }
    }

    // Why nothing could take a verdict or an outcome of this order.
    let unjoined = |order_id: &str| {
        if in_order.contains_key(order_id) {
            Unjoined::Unclear
        } else {
            Unjoined::NoRun
        }
    };
    // Only runs from before request ids can be meant by a request no run names.
    let old_runs = |pieces: &BTreeMap<Piece, PieceAgg>, order_id: &str| {
        let order = Piece::Order(order_id.to_owned());
        pieces
            .get(&order)
            .is_some_and(|p| !p.has_requests)
            .then_some(order)
    };

    // A verdict counts for the piece of the request it names; else its slice, else the
    // order id decides. The latest verdict of a piece (max ts; ties broken by file order)
    // is the one that says whether it passed: a later FIX overrides an earlier LAND.
    let none = BTreeSet::new();
    let slice_of = |pieces: &BTreeMap<Piece, PieceAgg>, order_id: &str, slice_id: &str| {
        let slice = Piece::Slice(order_id.to_owned(), slice_id.to_owned());
        pieces.contains_key(&slice).then_some(slice)
    };
    // The piece a verdict belongs to, the row of the attempt it names, and whether only the
    // order id led there.
    let place = |pieces: &BTreeMap<Piece, PieceAgg>,
                 v: &VerdictEvent|
     -> Result<(Piece, Option<RowKey>, bool), Unjoined> {
        let named = v.request_id.as_ref().and_then(|id| requests.get(id));
        let order_id = v.order_id.as_deref();
        let (piece, row, by_order_id) = match (named, order_id) {
            (Some(request), _) => (Some(request.piece.clone()), row_of(&request.row), false),
            (None, None) => return Err(Unjoined::NoOrder),
            (None, Some(order_id)) => {
                let slice = v
                    .slice_id
                    .as_deref()
                    .and_then(|slice_id| slice_of(pieces, order_id, slice_id));
                match (slice, &v.slice_id, &v.request_id) {
                    (Some(slice), _, _) => (Some(slice), None, false),
                    (None, None, None) => {
                        let siblings = in_order.get(order_id).unwrap_or(&none);
                        let only = siblings.first().filter(|_| siblings.len() == 1);
                        (only.cloned(), None, true)
                    }
                    (None, _, _) => (old_runs(pieces, order_id), None, true),
                }
            }
        };
        match piece.and_then(|p| Some((pieces.get(&p)?.start.is_some(), p))) {
            Some((true, piece)) => Ok((piece, row, by_order_id)),
            Some((false, _)) => Err(Unjoined::NeverStarted),
            None => Err(unjoined(order_id.unwrap_or_default())),
        }
    };

    let mut unbound_verdicts_without_row = 0;
    for v in &events.unbound {
        match place(&pieces, v) {
            Ok((piece, ..)) => pieces.entry(piece).or_default().unbound += 1,
            Err(_) => unbound_verdicts_without_row += 1,
        }
    }
    let mut unjoined_verdicts = BTreeMap::new();
    for (idx, v) in events.verdicts.iter().enumerate() {
        let (piece, row, by_order_id) = match place(&pieces, v) {
            Ok(placed) => placed,
            Err(reason) => {
                *unjoined_verdicts.entry(reason).or_default() += 1;
                continue;
            }
        };
        let agg = pieces.entry(piece).or_default();
        agg.rounds += 1;
        agg.by_order_id += usize::from(by_order_id);
        let at = (v.ts, idx);
        if agg.latest.as_ref().is_none_or(|l| at >= l.at) {
            agg.latest = Some(Judged {
                at,
                land: v.verdict == "LAND",
                request: v.request_id.clone(),
            });
        }
        if v.verdict == "LAND"
            && let Some(row) = row
            && agg.last_land.as_ref().is_none_or(|(prev, _)| at >= *prev)
        {
            agg.last_land = Some((at, row));
        }
    }

    // An outcome belongs to the piece of its request, else of its order and slice.
    let mut unjoined_outcomes = BTreeMap::new();
    let mut never_landed: BTreeMap<RowKey, usize> = BTreeMap::new();
    let mut never_landed_without_row = 0;
    for o in &events.outcomes {
        let named = requests.get(&o.request_id);
        let piece = named
            .map(|request| request.piece.clone())
            .or_else(|| slice_of(&pieces, &o.order_id, &o.slice_id))
            .or_else(|| old_runs(&pieces, &o.order_id));
        let Some(agg) = piece.and_then(|p| pieces.get_mut(&p)) else {
            *unjoined_outcomes.entry(unjoined(&o.order_id)).or_default() += 1;
            continue;
        };
        if agg.start.is_none() {
            *unjoined_outcomes.entry(Unjoined::NeverStarted).or_default() += 1;
            continue;
        }
        agg.reported.insert(o.request_id.clone(), o.closes_slice());
        if o.landed_commit.is_none() {
            match named.and_then(|request| row_of(&request.row)) {
                Some(row) => *never_landed.entry(row).or_default() += 1,
                None => never_landed_without_row += 1,
            }
        }
        agg.disagreement |= o.disagreement;
        if o.landed_commit.is_some() {
            // A landing without a time is not the earliest one.
            let at = (o.ts.unwrap_or(u64::MAX), o.request_id.clone());
            if agg.landed.as_ref().is_none_or(|(first, _)| at < *first) {
                agg.landed = Some((at, named.and_then(|request| row_of(&request.row))));
            }
        }
    }

    #[derive(Default)]
    struct Acc {
        total_runs: usize,
        total_passed: usize,
        first_attempts: usize,
        first_passes: usize,
        not_judged: usize,
        in_flight: usize,
        unknown: usize,
        secs: Vec<f64>,
        cost_sum: f64,
        cost_known: usize,
        passed_cost_sum: f64,
        passed_cost_known: usize,
        account: String,
        model: String,
        runs_without_step: usize,
        review_runs: usize,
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
        if e.inflight {
            if is_overdue(&e, now) {
                slot.unknown += 1;
            } else {
                slot.in_flight += 1;
            }
            continue;
        }
        slot.total_runs += 1;
        slot.runs_without_step += usize::from(e.step.is_none());
        slot.review_runs += usize::from(e.step == Some(Step::Review));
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
        if !is_judged(&e) {
            slot.not_judged += 1;
        } else if attempt == 1 {
            slot.first_attempts += 1;
            if e.pass {
                slot.first_passes += 1;
            }
        }
        slot.secs.push(e.seconds);
    }

    // What a piece cost, and how it went, belongs to the offer it was STARTED with: the row
    // of its first build attempt. So the figure answers what starting there costs, and an
    // offer that repairs another's failure is not blamed for it. Only `landed` stays with
    // the row that landed it.
    #[derive(Default, Clone, Copy)]
    struct RowPieces {
        landed: usize,
        started: usize,
        rounds: usize,
        unbound: usize,
        verdicts_by_order_id: usize,
        pieces_by_order_id: usize,
        landed_started: usize,
        open: usize,
        unconfirmed: usize,
        disagreements: usize,
        closed_cost: Option<f64>,
        open_cost: Option<f64>,
        closed_cost_unknown: usize,
        open_cost_unknown: usize,
        /// Landed pieces among those in `closed_cost`.
        landed_cost_known: usize,
        closed_cost_known: usize,
        review_cost: f64,
        reviewed: bool,
    }
    let mut by_row: BTreeMap<RowKey, RowPieces> = BTreeMap::new();
    for (piece, agg) in pieces {
        // A piece with no build attempt that started is in no row's piece figures.
        let Some((_, start)) = agg.start else {
            continue;
        };
        let landed = agg.landed.is_some();
        // A landing closes a piece by itself; else only the factory knows.
        let closed = landed || agg.reported.values().any(|&closed| closed);
        // Passed, and the factory has said nothing of the attempt that passed.
        let unconfirmed = !closed
            && agg.latest.as_ref().is_some_and(|l| {
                l.land
                    && match &l.request {
                        Some(request) => !agg.reported.contains_key(request),
                        None => agg.reported.is_empty(),
                    }
            });
        if let Some((_, named)) = agg.landed {
            // A FIX names an attempt that did not pass: it did not land the piece.
            let judged = agg.last_land.map(|(_, row)| row);
            if let Some(row) = named.or(judged).or_else(|| row_of(&agg.row)) {
                by_row.entry(row).or_default().landed += 1;
            }
        }
        let r = by_row.entry(start).or_default();
        r.started += 1;
        r.rounds += agg.rounds;
        r.unbound += agg.unbound;
        r.verdicts_by_order_id += agg.by_order_id;
        r.pieces_by_order_id += usize::from(matches!(piece, Piece::Order(_)));
        r.landed_started += usize::from(landed);
        r.open += usize::from(!closed);
        r.unconfirmed += usize::from(unconfirmed);
        r.disagreements += usize::from(agg.disagreement);
        let Some(cost) = agg.cost.filter(|_| !agg.cost_incomplete) else {
            if closed {
                r.closed_cost_unknown += 1;
            } else {
                r.open_cost_unknown += 1;
            }
            continue;
        };
        if closed {
            *r.closed_cost.get_or_insert(0.0) += cost;
            r.closed_cost_known += 1;
            r.landed_cost_known += usize::from(landed);
            r.review_cost += agg.review_cost.unwrap_or(0.0);
            r.reviewed |= agg.review_cost.is_some();
        } else {
            *r.open_cost.get_or_insert(0.0) += cost;
        }
    }

    let rows = groups
        .into_iter()
        .map(|(row, acc)| {
            let p = by_row.get(&row).copied().unwrap_or_default();
            let never_landed = never_landed.get(&row).copied().unwrap_or_default();
            let (kind, tier, offer) = row;
            // An offer whose costs are mostly unknown must not look cheap: no figure then.
            let figured = p.landed_cost_known > 0 && p.closed_cost_known >= p.closed_cost_unknown;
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
                    .then_some((acc.first_passes as f64 / acc.first_attempts as f64) * 100.0),
                runs_not_judged: acc.not_judged,
                runs_in_flight: acc.in_flight,
                runs_unknown: acc.unknown,
                median_seconds: median(acc.secs),
                total_cost: (acc.cost_known > 0).then_some(acc.cost_sum),
                cost_known_attempts: acc.cost_known,
                cost_per_passed_gate: (acc.passed_cost_known > 0)
                    .then_some(acc.passed_cost_sum / acc.passed_cost_known as f64),
                landed_orders: p.landed,
                never_landed,
                pieces_started_here: p.started,
                landed_when_started_here: p.landed_started,
                costed_landed_when_started_here: p.landed_cost_known,
                open_pieces_started_here: p.open,
                passed_unconfirmed_when_started_here: p.unconfirmed,
                cost_of_closed_pieces_started_here: p.closed_cost,
                cost_of_open_pieces_started_here: p.open_cost,
                closed_pieces_cost_unknown_started_here: p.closed_cost_unknown,
                open_pieces_cost_unknown_started_here: p.open_cost_unknown,
                cost_per_landed_when_started_here: p
                    .closed_cost
                    .filter(|_| figured)
                    .map(|cost| cost / p.landed_cost_known as f64),
                cost_per_landed_when_started_here_incomplete: p.closed_cost_unknown > 0,
                review_cost_per_landed_when_started_here: (p.reviewed && figured)
                    .then_some(p.review_cost / p.landed_cost_known as f64),
                disagreements_started_here: p.disagreements,
                review_rounds_per_order: if p.started > 0 {
                    p.rounds as f64 / p.started as f64
                } else {
                    0.0
                },
                unbound_verdicts: p.unbound,
                verdicts_by_order_id: p.verdicts_by_order_id,
                pieces_by_order_id: p.pieces_by_order_id,
                runs_without_step: acc.runs_without_step,
                review_runs: acc.review_runs,
            }
        })
        .collect();
    Summary {
        rows,
        unjoined_verdicts,
        unjoined_outcomes,
        runs_without_piece,
        old_form_runs: runs.old_form,
        old_form_events: events.old_form,
        unbound_verdicts_without_row,
        never_landed_without_row,
        broken_lines: runs.broken,
        conflicting_landings: 0,
    }
}

/// Back-compatible summary without verdict events.
pub fn summarize(runs_path: &Path, results_path: &Path) -> Result<Vec<SummaryRow>> {
    let runs = load_entries(runs_path, results_path)?;
    Ok(aggregate(runs, &Events::default()).rows)
}

#[cfg(test)]
mod tests {
    use super::*;
    use caie::{VerdictEvent, append_verdict};

    pub(super) fn verdict(order: &str, verdict: &str, by: &str, ts: u64) -> VerdictEvent {
        let mut event = VerdictEvent::new(verdict, by, ts).unwrap();
        event.order_id = Some(order.to_owned());
        event.slice_id = Some("s".to_owned());
        event.request_id = Some(by.to_owned());
        event.base = Some("1".repeat(40));
        event.tip = Some("2".repeat(40));
        event.maker = Some("maker".to_owned());
        event.session_id = Some(format!("se-{ts}"));
        event
    }

    /// The factory's report that this order's piece landed.
    pub(super) fn land(events: &Path, order: &str, request: &str) {
        let report = format!(
            r#"{{"version":1,"order_id":"{order}","slice_id":"s","request_id":"{request}","landed_commit":"3333333333333333333333333333333333333333"}}"#
        );
        caie::record_outcome(events, &OutcomeEvent::from_report(&report).unwrap(), 99).unwrap();
    }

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
        append_verdict(
            &events,
            &super::tests::verdict("o-1", "FIX", "r1@git.example.org", 10),
        )
        .unwrap();
        append_verdict(
            &events,
            &super::tests::verdict("o-1", "LAND", "r1@git.example.org", 20),
        )
        .unwrap();
        append_verdict(
            &events,
            &super::tests::verdict("o-2", "LAND", "r2@git.example.org", 30),
        )
        .unwrap();
        land(&events, "o-1", "r1");
        land(&events, "o-2", "r2");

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
            (row.cost_per_landed_when_started_here.unwrap() - 2.0).abs() < 1e-9,
            "{row:?}"
        );
        assert!((row.review_rounds_per_order - 1.5).abs() < 1e-9, "{row:?}");
    }

    #[test]
    fn a_price_from_outside_replaces_what_the_harness_says() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.jsonl");
        let line = |model: &str, tokens: &str| {
            format!(
                r#"{{"kind":"k","bucket":"b","source":"s","model":"{model}","attempt":1,"pass":true,"seconds":1.0,"cost":9.0{tokens}}}"#
            )
        };
        let used = r#","tokens_in":100,"tokens_out":20,"tokens_cached":7"#;
        let lines = [
            line("known", used),
            line("known", r#","tokens_in":null,"tokens_out":null"#),
            line("strange", used),
        ];
        std::fs::write(&runs, lines.join("\n")).unwrap();
        let none = dir.path().join("missing.jsonl");
        let price = |used: &Used| {
            assert_eq!((used.kind, used.read, used.read_again), (Some("k"), 100, 7));
            (used.model == "known").then_some(used.written as f64)
        };
        let rows = summarize_priced(&runs, &none, &none, price).unwrap().rows;
        let costs = |model: &str| {
            let row = rows.iter().find(|row| row.model == model).unwrap();
            (row.attempts, row.total_cost, row.cost_known_attempts)
        };
        // A run that says nothing of its tokens has no cost, and neither has an unknown model.
        assert_eq!(costs("known"), (2, Some(20.0), 1));
        assert_eq!(costs("strange"), (1, None, 0));
        let own = summarize_joined(&runs, &none, &none).unwrap().rows;
        assert_eq!(
            own.iter().filter_map(|row| row.total_cost).sum::<f64>(),
            27.0
        );
    }

    #[test]
    fn a_broken_line_is_named_with_its_number_and_the_rest_is_read() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.jsonl");
        std::fs::write(
            &runs,
            concat!(
                "{not json}\n",
                r#"{"bucket":"b","source":"s","model":"m","pass":true,"seconds":1.0}"#,
                "\n"
            ),
        )
        .unwrap();
        let none = dir.path().join("missing.jsonl");
        let summary = summarize_joined(&runs, &none, &none).unwrap();
        assert_eq!(summary.rows[0].attempts, 1);
        assert_eq!(summary.broken_lines.len(), 1);
        assert_eq!(
            (&summary.broken_lines[0].path, summary.broken_lines[0].line),
            (&runs, 1)
        );
    }

    #[test]
    fn a_read_the_first_writer_overtook_is_made_again_under_lock() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("runs.jsonl");
        let lock_path = dir.path().join("runs.jsonl.lock");
        let mut reads = 0;
        let got = under_shared_lock(&path, || {
            reads += 1;
            if reads == 1 {
                let file = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&lock_path)
                    .unwrap();
                file.lock().unwrap();
            } else {
                assert!(
                    std::fs::OpenOptions::new()
                        .append(true)
                        .open(&lock_path)
                        .unwrap()
                        .try_lock()
                        .is_err(),
                    "shared lock must be held on retry"
                );
            }
            Ok(reads)
        });
        assert_eq!(got.unwrap(), 2);
        assert_eq!(reads, 2);

        let mut reads = 0;
        assert_eq!(
            under_shared_lock(&path, || {
                reads += 1;
                Ok(7)
            })
            .unwrap(),
            7
        );
        assert_eq!(reads, 1);

        let mut reads = 0;
        under_shared_lock(&dir.path().join("other.jsonl"), || {
            reads += 1;
            Ok(())
        })
        .unwrap();
        assert_eq!(reads, 1);
    }
}

#[cfg(test)]
mod step2b_tests {
    use super::*;
    use caie::append_verdict;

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
                r#"{"kind":"act","tier":"fast","account":"priv-acc","offer":"priv-acc/m-fast/priv-ok","order_id":"o-1","model":"m-fast","attempt":2,"inflight":true,"pass":false,"seconds":0.0,"cost":null,"winner":false}"#,
                "\n",
                r#"{"kind":"act","tier":"fast","account":"priv-acc","offer":"priv-acc/m-fast/priv-ok","order_id":"o-1","model":"m-fast","attempt":2,"pass":true,"seconds":2.0,"cost":1.5,"winner":true}"#,
                "\n",
            ),
        )
        .unwrap();
        append_verdict(
            &events,
            &super::tests::verdict("o-1", "FIX", "r1@git.example.org", 10),
        )
        .unwrap();
        append_verdict(
            &events,
            &super::tests::verdict("o-1", "LAND", "r1@git.example.org", 20),
        )
        .unwrap();
        append_verdict(
            &events,
            &super::tests::verdict("o-1", "FIX", "r2@git.example.org", 30),
        )
        .unwrap();
        let rows = summarize_with_events(&runs, &dir.path().join("none.jsonl"), &events).unwrap();
        let winner = rows
            .iter()
            .find(|r| r.offer == "priv-acc/m-fast/priv-ok")
            .unwrap();
        let loser = rows
            .iter()
            .find(|r| r.offer == "free-acc/auto/run-429")
            .unwrap();
        // Latest verdict is FIX: not landed, credited to nobody; rounds on the offer the
        // piece was started with.
        assert_eq!(winner.landed_orders, 0, "{winner:?}");
        assert_eq!(loser.landed_orders, 0, "{loser:?}");
        assert!(loser.review_rounds_per_order > 0.0, "{loser:?}");
        assert_eq!(winner.review_rounds_per_order, 0.0, "{winner:?}");
        assert_eq!(loser.pieces_started_here, 1, "{loser:?}");
        // Intent line collapsed: winner attempts == 1 (not inflated by the inflight row).
        assert_eq!(winner.attempts, 1, "{winner:?}");
        assert_eq!(winner.runs_unknown, 0, "{winner:?}");
        // A landing goes to the attempt it names, whoever started the piece.
        super::tests::land(&events, "o-1", "r9");
        let rows = summarize_with_events(&runs, &dir.path().join("none.jsonl"), &events).unwrap();
        let landed: Vec<_> = rows
            .iter()
            .map(|r| (r.offer.as_str(), r.landed_orders))
            .collect();
        assert_eq!(
            landed,
            [("free-acc/auto/run-429", 0), ("priv-acc/m-fast/priv-ok", 1)]
        );
    }

    #[test]
    fn a_start_failed_candidate_does_not_shadow_the_unfinished_next_one() {
        let dir = tempfile::tempdir().unwrap();
        let runs = dir.path().join("runs.jsonl");
        let events = dir.path().join("events.jsonl");
        std::fs::write(
            &runs,
            concat!(
                r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":1,"pass":false,"seconds":0.0,"cost":null,"winner":false,"inflight":false,"error":{"kind":"start_failed"}}"#,
                "\n",
                r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":1,"pass":false,"seconds":0.0,"cost":null,"winner":false,"inflight":true}"#,
                "\n",
            ),
        )
        .unwrap();
        let rows = summarize_with_events(&runs, &dir.path().join("none.jsonl"), &events).unwrap();
        assert_eq!(
            rows.len(),
            1,
            "a later unfinished line must survive an earlier start_failed: {rows:?}"
        );
        assert_eq!(rows[0].offer, "acc1/m1/a1");
        assert_eq!((rows[0].attempts, rows[0].runs_unknown), (0, 1));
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
            &super::tests::verdict("o-mix", "LAND", "r1@git.example.org", 10),
        )
        .unwrap();
        super::tests::land(&events, "o-mix", "r1");
        let rows = summarize_with_events(&runs, &dir.path().join("none.jsonl"), &events).unwrap();
        assert_eq!(rows.len(), 1);
        assert_eq!(
            rows[0].cost_per_landed_when_started_here, None,
            "null attempt cost must not be treated as 0.0: {:?}",
            rows[0]
        );
    }
}
