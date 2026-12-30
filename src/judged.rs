//! What the quality gates say: per kind of piece and per model, how many pieces passed.
//!
//! [`crate::report`] answers what an offer does for an order. This answers what a model makes
//! well, in the words of the families that judge: the type of a piece is theirs, and so is the
//! verdict ([`caie::JudgedEvent`]). Nothing is weighed or ranked here. How much a difference
//! between two rows is worth is a question for statistics; these are the counts it needs.
//!
//! What is counted is a piece, not a line. Two gates that look at one page make one observation:
//! it passed when one of them let it pass and none failed it. A first try and a repair are
//! counted apart, for a repair has the findings of the gate in its order and says something
//! else about the model. A piece about which a gate only found faults of our own is `void` and
//! in neither figure.

use std::collections::{BTreeMap, BTreeSet, HashMap};
use std::path::Path;

use anyhow::Result;
use caie::{Cause, Event, JudgedEvent, Judgement, counting_judged, load_events};
use serde::Serialize;

use crate::report::{BrokenLine, Entry, is_start_failed, load_entries};

/// The pieces of one type for one target, by one model.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct JudgedRow {
    /// Whose word the type is.
    pub place: String,
    #[serde(rename = "type")]
    pub piece_type: String,
    /// What the pieces were judged for, where the gate says it.
    pub target: Option<String>,
    pub maker: Option<String>,
    /// `None` where nobody said who made them.
    pub model: Option<String>,
    /// First tries.
    pub passed: usize,
    pub failed: usize,
    /// Pieces that stand for an earlier one.
    pub repairs_passed: usize,
    pub repairs_failed: usize,
    /// Pieces that say nothing about the model.
    pub void: usize,
    /// Why pieces failed, with the number of pieces, the most frequent first.
    pub reasons: Vec<ReasonCount>,
    /// The same for our own faults, in failed pieces too.
    pub our_faults: Vec<ReasonCount>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct ReasonCount {
    pub code: String,
    pub pieces: usize,
}

/// The rows, and what they could not take in.
#[derive(Debug, Default, PartialEq)]
pub struct JudgedReport {
    pub rows: Vec<JudgedRow>,
    /// Lines naming a request that no run has: the model is then the one the gate knew, if any.
    pub unknown_requests: usize,
    pub broken_lines: Vec<BrokenLine>,
}

/// All that is said about one piece for one target.
#[derive(Default)]
struct PieceSaid<'e> {
    lines: Vec<&'e JudgedEvent>,
}

/// Which model made which kind of piece, and how many of them passed: the judged lines of
/// `event_paths`, read as one journal, joined to the runs by `request_id`.
pub fn judged(
    runs_path: &Path,
    results_path: &Path,
    event_paths: &[&Path],
) -> Result<JudgedReport> {
    let runs = load_entries(runs_path, results_path)?;
    let mut report = JudgedReport::default();
    let mut events = Vec::new();
    for path in event_paths {
        for event in load_events(path)? {
            match event {
                Event::Broken(broken) => report.broken_lines.push(BrokenLine {
                    path: path.to_path_buf(),
                    line: broken.line,
                    reason: broken.reason,
                }),
                Event::Judged(_) => events.push(event),
                _ => {}
            }
        }
    }
    let makers = makers(&runs.entries);

    let mut pieces: BTreeMap<_, PieceSaid<'_>> = BTreeMap::new();
    for line in counting_judged(&events) {
        let request = line.request_id.as_deref();
        report.unknown_requests += usize::from(request.is_some_and(|id| !makers.contains_key(id)));
        let piece = &line.piece;
        let which = piece.digest.as_deref().or(piece.id.as_deref());
        let key = (&piece.place, &piece.kind, &line.target, which);
        pieces.entry(key).or_default().lines.push(line);
    }

    let mut rows: BTreeMap<_, (JudgedRow, Counts<'_>)> = BTreeMap::new();
    for ((place, piece_type, target, _), said) in &pieces {
        let (maker, model) = said.made_by(&makers);
        let key = (*place, *piece_type, *target, model, maker);
        let (row, counts) = rows.entry(key).or_insert_with(|| {
            let row = JudgedRow {
                place: (*place).clone(),
                piece_type: (*piece_type).clone(),
                target: (*target).clone(),
                maker: maker.map(str::to_owned),
                model: model.map(str::to_owned),
                ..JudgedRow::default()
            };
            (row, Counts::default())
        });
        let repair = said.lines.iter().any(|line| line.piece.previous.is_some());
        *match (said.result(), repair) {
            (Judgement::Void, _) => &mut row.void,
            (Judgement::Passed, false) => &mut row.passed,
            (Judgement::Failed, false) => &mut row.failed,
            (Judgement::Passed, true) => &mut row.repairs_passed,
            (Judgement::Failed, true) => &mut row.repairs_failed,
        } += 1;
        counts.add(said);
    }
    report.rows = rows
        .into_values()
        .map(|(row, counts)| JudgedRow {
            reasons: most_frequent(counts.model),
            our_faults: most_frequent(counts.ours),
            ..row
        })
        .collect();
    Ok(report)
}

/// The maker and the model of an attempt. A line of an old run may lack the maker.
type Maker<'e> = (Option<&'e str>, Option<&'e str>);

/// Who made the piece of each request: the attempt that won, else the only one there was. Of
/// several that all failed nobody can say which left the piece, so the request is known and its
/// maker is not.
fn makers(runs: &[Entry]) -> HashMap<&str, Maker<'_>> {
    let mut of: HashMap<&str, Vec<&Entry>> = HashMap::new();
    for run in runs.iter().filter(|run| !is_start_failed(run)) {
        if let Some(id) = run.request_id.as_deref().filter(|id| !id.is_empty()) {
            of.entry(id).or_default().push(run);
        }
    }
    of.into_iter()
        .map(|(id, runs)| {
            let winner = runs.iter().copied().rfind(|run| run.winner);
            let only = (runs.len() == 1).then(|| runs[0]);
            (id, winner.or(only).map_or((None, None), maker_of))
        })
        .collect()
}

fn maker_of(run: &Entry) -> Maker<'_> {
    let maker = run.maker.as_deref().filter(|maker| !maker.is_empty());
    (maker, Some(&run.model))
}

impl<'e> PieceSaid<'e> {
    /// One gate that fails a piece outweighs any that let it pass; one that found only faults of
    /// ours does not speak at all.
    fn result(&self) -> Judgement {
        let any = |result| self.lines.iter().any(|line| line.result == result);
        if any(Judgement::Failed) {
            Judgement::Failed
        } else if any(Judgement::Passed) {
            Judgement::Passed
        } else {
            Judgement::Void
        }
    }

    /// The journal knows what was started; what a gate was told comes second.
    fn made_by(&self, makers: &HashMap<&'e str, Maker<'e>>) -> Maker<'e> {
        let from_runs = self.lines.iter().find_map(|line| {
            let made = makers.get(line.request_id.as_deref()?)?;
            made.1.is_some().then_some(*made)
        });
        let from_gate = || {
            let made = self.lines.iter().find_map(|line| line.made_by.as_ref())?;
            Some((made.maker.as_deref(), made.model.as_deref()))
        };
        from_runs.or_else(from_gate).unwrap_or_default()
    }
}

/// At how many pieces each reason stands.
#[derive(Default)]
struct Counts<'e> {
    model: BTreeMap<&'e str, usize>,
    ours: BTreeMap<&'e str, usize>,
}

impl<'e> Counts<'e> {
    fn add(&mut self, said: &PieceSaid<'e>) {
        let reasons: BTreeSet<(bool, &str)> = said
            .lines
            .iter()
            .flat_map(|line| &line.reasons)
            .map(|reason| (reason.cause == Cause::Model, reason.code.as_str()))
            .collect();
        for (model, code) in reasons {
            let counts = if model {
                &mut self.model
            } else {
                &mut self.ours
            };
            *counts.entry(code).or_default() += 1;
        }
    }
}

fn most_frequent(counts: BTreeMap<&str, usize>) -> Vec<ReasonCount> {
    let mut counts: Vec<ReasonCount> = counts
        .into_iter()
        .map(|(code, pieces)| ReasonCount {
            code: code.to_owned(),
            pieces,
        })
        .collect();
    // Stable: reasons of one count stay in the order of their names.
    counts.sort_by_key(|reason| std::cmp::Reverse(reason.pieces));
    counts
}

/// The rows as a table for people.
pub fn render(rows: &[JudgedRow]) -> String {
    let of = |passed: usize, failed: usize| match passed + failed {
        0 => "-".to_owned(),
        all => format!("{passed} of {all}"),
    };
    let why = |reasons: &[ReasonCount]| {
        let each = reasons.iter().take(3);
        each.map(|r| format!("{} {}", r.code, r.pieces))
            .collect::<Vec<_>>()
            .join(", ")
    };
    let table: Vec<Vec<String>> = rows
        .iter()
        .map(|row| {
            vec![
                format!("{} {}", row.place, row.piece_type),
                row.target.clone().unwrap_or_else(|| "-".into()),
                row.model.clone().unwrap_or_else(|| "unknown".into()),
                of(row.passed, row.failed),
                of(row.repairs_passed, row.repairs_failed),
                row.void.to_string(),
                why(&row.reasons),
                why(&row.our_faults),
            ]
        })
        .collect();
    crate::table::render(
        &[
            "piece",
            "for",
            "model",
            "passed",
            "repairs passed",
            "void",
            "why failed",
            "our faults",
        ],
        &table,
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{Value, json};

    struct Journal(tempfile::TempDir);

    impl Journal {
        fn new() -> Self {
            Self(tempfile::tempdir().unwrap())
        }

        fn run(&self, request: &str, model: &str, winner: bool) {
            self.line(
                "runs.jsonl",
                &json!({"ts": 1, "kind": "act", "account": "acc", "maker": "mk", "model": model,
                    "request_id": request, "attempt": 1, "pass": winner, "winner": winner,
                    "seconds": 1.0}),
            );
        }

        /// A judged line of the gate `gate` about the piece `digest`.
        fn judged(&self, gate: &str, digest: char, result: &str, more: Value) {
            let mut line = json!({"event": "judged", "version": 1, "ts": 1,
                "gate": {"name": gate, "commit": "2".repeat(40)}, "judge": "code",
                "piece": {"place": "web", "type": "page",
                    "digest": format!("sha256:{}", digest.to_string().repeat(64))},
                "result": result});
            let more = more.as_object().unwrap().clone();
            for (name, value) in more {
                if name == "previous" {
                    line["piece"][name] = value;
                } else {
                    line[name] = value;
                }
            }
            let line = JudgedEvent::from_value(line).unwrap();
            caie::record_judged(&self.0.path().join("events.jsonl"), &[line], 1).unwrap();
        }

        fn line(&self, file: &str, value: &Value) {
            use std::io::Write as _;
            let path = self.0.path().join(file);
            let mut file = std::fs::File::options()
                .create(true)
                .append(true)
                .open(path)
                .unwrap();
            writeln!(file, "{value}").unwrap();
        }

        fn report(&self) -> JudgedReport {
            let at = |name: &str| self.0.path().join(name);
            judged(
                &at("runs.jsonl"),
                &at("results.jsonl"),
                &[&at("events.jsonl")],
            )
            .unwrap()
        }
    }

    fn why(code: &str, cause: &str) -> Value {
        json!([{"code": code, "cause": cause}])
    }

    #[test]
    fn each_piece_counts_once_for_the_model_that_made_it() {
        let j = Journal::new();
        // The first model failed, the second made the piece.
        j.run("r-1", "m1", false);
        j.run("r-1", "m2", true);
        j.run("r-2", "m2", true);
        // Two gates on one page: one lets it pass, one does not.
        j.judged("looks", 'a', "passed", json!({"request_id": "r-1"}));
        let failed = json!({"request_id": "r-1", "reasons": why("contrast", "model")});
        j.judged("reads", 'a', "failed", failed);
        j.judged("looks", 'b', "passed", json!({"request_id": "r-2"}));
        let report = j.report();
        assert_eq!(report.rows.len(), 1, "{report:?}");
        let row = &report.rows[0];
        assert_eq!(row.model.as_deref(), Some("m2"));
        assert_eq!(row.maker.as_deref(), Some("mk"));
        assert_eq!((row.passed, row.failed, row.void), (1, 1, 0));
        assert_eq!(row.reasons[0].code, "contrast");
        assert!(row.our_faults.is_empty());
    }

    #[test]
    fn a_fault_of_ours_is_in_no_figure_of_the_model() {
        let j = Journal::new();
        j.run("r-1", "m1", true);
        let void = json!({"request_id": "r-1", "reasons": why("no-answer", "ours")});
        j.judged("looks", 'a', "void", void);
        let row = &j.report().rows[0];
        assert_eq!((row.passed, row.failed, row.void), (0, 0, 1));
        assert!(row.reasons.is_empty());
        assert_eq!(row.our_faults[0].code, "no-answer");

        // The gate takes its word back: the later line alone counts.
        let failed = json!({"request_id": "r-1", "reasons": why("contrast", "model")});
        j.judged("looks", 'a', "failed", failed);
        let row = &j.report().rows[0];
        assert_eq!((row.passed, row.failed, row.void), (0, 1, 0));
        assert!(row.our_faults.is_empty());
    }

    #[test]
    fn a_repair_is_no_first_try() {
        let j = Journal::new();
        j.run("r-1", "m1", true);
        j.run("r-2", "m1", true);
        let failed = json!({"request_id": "r-1", "reasons": why("contrast", "model")});
        j.judged("looks", 'a', "failed", failed);
        let first = format!("sha256:{}", "a".repeat(64));
        let repaired = json!({"request_id": "r-2", "previous": first});
        j.judged("looks", 'b', "passed", repaired);
        let row = &j.report().rows[0];
        assert_eq!((row.passed, row.failed), (0, 1));
        assert_eq!((row.repairs_passed, row.repairs_failed), (1, 0));
    }

    #[test]
    fn the_maker_is_never_guessed() {
        let j = Journal::new();
        // Two attempts, no winner: which of them left the piece?
        j.run("r-1", "m1", false);
        j.run("r-1", "m2", false);
        j.judged("looks", 'a', "passed", json!({"request_id": "r-1"}));
        // Nobody says anything.
        j.judged("looks", 'b', "passed", json!({}));
        // The gate knew it, and no run does.
        let made = json!({"request_id": "r-9", "made_by": {"maker": "mk", "model": "m3"}});
        j.judged("looks", 'c', "passed", made);
        let report = j.report();
        let models: Vec<_> = report
            .rows
            .iter()
            .map(|r| (r.model.as_deref(), r.passed))
            .collect();
        assert_eq!(models, [(None, 2), (Some("m3"), 1)]);
        assert_eq!(report.unknown_requests, 1);
    }

    #[test]
    fn one_piece_for_two_targets_stands_in_two_rows() {
        let j = Journal::new();
        j.run("r-1", "m1", true);
        let story = json!({"request_id": "r-1", "target": "story"});
        j.judged("looks", 'a', "passed", story);
        let feed =
            json!({"request_id": "r-1", "target": "feed", "reasons": why("too-tall", "model")});
        j.judged("looks", 'a', "failed", feed);
        let rows = j.report().rows;
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].target.as_deref(), Some("feed"));
        assert_eq!((rows[0].failed, rows[1].passed), (1, 1));
        let table = render(&rows);
        assert!(table.contains("too-tall 1"), "{table}");
    }
}
