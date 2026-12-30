//! `caiu`: the usage journal (`runs.jsonl`, one line per attempt, locked append) and
//! first-pass reporting per kind, tier and offer, with the verdict join; and what quality gates
//! say about the pieces, per kind of piece and model.
//!
//! The journal holds one JSON line per attempt. Token counts and cost are `null` when
//! the harness reports none and are never invented. Records carry structured fields
//! only, never free text.

pub mod feedback;
pub mod judged;
pub mod report;
pub mod table;

use std::path::Path;

use anyhow::Result;
use serde::{Deserialize, Serialize};

/// The error record of a run line. Its shape is `caih`'s.
pub mod error {
    pub use caih::{ErrorInfo, ErrorKind};
}

use crate::error::ErrorInfo;

/// What one run did towards its piece.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Step {
    Build,
    Review,
    Check,
    Other,
}

/// One line of `runs.jsonl`. Keeps compatibility with existing `bucket`/`source`/`model` rows
/// while adding optional `kind`/`tier`/`account`/`pool`/`pools` fields.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct RunRecord {
    pub ts: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub kind: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tier: Option<String>,
    pub bucket: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub account: Option<String>,
    pub source: String,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pool: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pools: Vec<String>,
    pub attempt: u8,
    /// What was asked for: the factory's order, or for a run of its own one `cai job climb`.
    /// A line with an `order_id` and without `slice_id` and `request_id` is of the old form.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub order_id: String,
    /// The one piece of the order that lands. Rounds and cost per landed piece are counted
    /// by it; records without it are counted by `order_id`.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub slice_id: String,
    /// The one attempt at the piece. A verdict that names the same request is joined by it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub request_id: String,
    /// What this run did. A record without it counts as a build attempt.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub step: Option<Step>,
    /// On a review run: the `request_id` of the attempt it reviewed (the run itself has its
    /// own). A verdict on the piece names that one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub reviews: String,
    /// Declared offer key (`account/model/access`).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub offer: String,
    /// Harness card id that launched this attempt.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub harness: String,
    /// Maker of the offer, as its vendor sheet names it.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub maker: String,
    /// How secret the order was: `public`, `private` or `confidential`. Secret work goes to few
    /// models only, so theirs is other work than that of the rest, and results of two models
    /// compare within one zone. Empty in records that are older than the field.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub zone: String,
    /// The order asked for this very model. Without it the model was the first in the declared
    /// order that could take the work. Whoever names a model may do so for the hard pieces.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub named: bool,
    /// Attempt start, RFC 3339 UTC.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub started_at: String,
    /// Harness process exit code when it exited normally.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    /// Gate result: `pass`, `fail`, or absent when the gate never ran.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate: Option<String>,
    pub pass: bool,
    pub seconds: f64,
    // Token counts always serialize (null when the harness reports none): one consistent
    // shape for every journal line, never omitted on some rows and present on others.
    #[serde(default)]
    pub tokens_in: Option<u64>,
    #[serde(default)]
    pub tokens_out: Option<u64>,
    #[serde(default)]
    pub tokens_cached: Option<u64>,
    /// Cost in USD only when the harness reports it; `null` otherwise, never invented.
    #[serde(default)]
    pub cost: Option<f64>,
    /// True on the winning (gate-passing) attempt of an order.
    #[serde(default)]
    pub winner: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub gate_exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<ErrorInfo>,
    /// In-flight intent line written BEFORE the harness spawns (fsynced): if `cai` dies
    /// mid-run, this line is the attempt's record. `caiu report` collapses it with the
    /// completed line of the same `(order_id, attempt)` and never double-counts it.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub inflight: bool,
    /// The most the whole run may take, its gate included, in seconds from `ts`. On the
    /// in-flight line it tells a run that is still going from one that will never end.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub time_limit_secs: Option<u64>,
}

/// Append one `RunRecord` JSON line to `path` through [`caih::append_record`], the writer
/// `caih` uses for its own journal: writers take turns under `<path>.lock`, an unfinished
/// last line is moved to `<path>.torn` first, the line is fsynced, and the journal is left as
/// it was when that fails. The file and its directory are created when missing.
pub fn append(path: &Path, record: &RunRecord) -> Result<()> {
    caih::append_record(path, &serde_json::to_string(record)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::error::ErrorKind;

    #[test]
    fn append_creates_lock_and_preserves_null_token_and_cost_fields() {
        let dir = tempfile::tempdir().unwrap();
        let journal = dir.path().join("nested").join("runs.jsonl");
        let rec = RunRecord {
            ts: 100,
            kind: Some("act".into()),
            tier: Some("fast".into()),
            bucket: "act".into(),
            account: Some("acc".into()),
            source: "acc".into(),
            model: "m1".into(),
            pool: None,
            pools: vec![],
            attempt: 1,
            order_id: "o-1".into(),
            slice_id: String::new(),
            request_id: String::new(),
            step: None,
            reviews: String::new(),
            offer: "acc/m1/a1".into(),
            harness: String::new(),
            maker: String::new(),
            zone: "public".into(),
            named: true,
            started_at: String::new(),
            exit_code: None,
            gate: None,
            pass: false,
            seconds: 1.5,
            tokens_in: None,
            tokens_out: None,
            tokens_cached: None,
            cost: None,
            winner: false,
            gate_exit_code: None,
            error: Some(ErrorInfo::new(ErrorKind::StartFailed)),
            inflight: false,
            time_limit_secs: None,
        };
        append(&journal, &rec).unwrap();
        assert!(dir.path().join("nested").join("runs.jsonl.lock").exists());

        let text = std::fs::read_to_string(&journal).unwrap();
        let lines: Vec<&str> = text.lines().collect();
        assert_eq!(lines.len(), 1);
        let value: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
        let obj = value.as_object().unwrap();
        assert!(obj.contains_key("tokens_in") && obj["tokens_in"].is_null());
        assert!(obj.contains_key("tokens_out") && obj["tokens_out"].is_null());
        assert!(obj.contains_key("tokens_cached") && obj["tokens_cached"].is_null());
        assert!(obj.contains_key("cost") && obj["cost"].is_null());
        assert!(!obj.contains_key("inflight"));
        assert!(!obj.contains_key("slice_id"));
        assert!(!obj.contains_key("request_id"));
        assert!(!obj.contains_key("step"));
        assert!(!obj.contains_key("reviews"));
        assert!(!obj.contains_key("pools"));
        assert_eq!(obj["error"]["kind"], "start_failed");
        assert!(obj["zone"] == "public" && obj["named"] == true);

        let parsed: RunRecord = serde_json::from_str(lines[0]).unwrap();
        assert_eq!(parsed, rec);

        // A writer that died mid-line: its bytes are moved aside, not glued to the next line.
        let torn = br#"{"ts":101,"kind":"ac"#;
        std::fs::OpenOptions::new()
            .append(true)
            .open(&journal)
            .and_then(|mut file| std::io::Write::write_all(&mut file, torn))
            .unwrap();
        append(&journal, &rec).unwrap();
        let after = std::fs::read_to_string(&journal).unwrap();
        assert_eq!(after, format!("{0}\n{0}\n", lines[0]));
        let aside = std::fs::read(dir.path().join("nested").join("runs.jsonl.torn")).unwrap();
        assert_eq!(aside.trim_ascii_end(), torn);
    }

    /// The journal's wire shape of an error, whatever `caih` does to its types.
    #[test]
    fn an_error_is_written_as_its_kind_and_a_number() {
        for (info, wire) in [
            (
                ErrorInfo::unparsable(42),
                serde_json::json!({"kind": "unparsable", "length": 42}),
            ),
            (
                ErrorInfo::with_exit_code(ErrorKind::NonZeroExit, Some(2)),
                serde_json::json!({"kind": "non_zero_exit", "exit_code": 2}),
            ),
        ] {
            assert_eq!(serde_json::to_value(info).unwrap(), wire);
        }
    }
}
