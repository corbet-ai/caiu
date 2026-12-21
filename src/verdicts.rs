//! Verdict events (`LAND`/`FIX`) appended per order and joined by `caiu report`.
//!
//! Vendored from `caie` for wire compatibility; the canonical home for these types and
//! helpers is `caie` (`cai/e/`), and this local copy will be deduplicated once that repository
//! lands.

use std::io::Write;
use std::path::Path;

use anyhow::{Context, Result, bail};
use serde::{Deserialize, Serialize};

/// A reviewer verdict on one order: `LAND` (accepted) or `FIX` (needs another round).
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct VerdictEvent {
    pub order_id: String,
    pub verdict: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub by: String,
    pub ts: u64,
}

impl VerdictEvent {
    pub fn new(order_id: &str, verdict: &str, by: &str, ts: u64) -> Result<Self> {
        if order_id.trim().is_empty() {
            bail!("verdict order id must not be empty");
        }
        if verdict != "LAND" && verdict != "FIX" {
            bail!("verdict must be LAND or FIX, got {verdict:?}");
        }
        Ok(Self {
            order_id: order_id.to_owned(),
            verdict: verdict.to_owned(),
            by: by.to_owned(),
            ts,
        })
    }
}

/// Append one verdict event as a JSON line (fsynced, creating parent directories).
pub fn append_verdict(path: &Path, event: &VerdictEvent) -> Result<()> {
    VerdictEvent::new(&event.order_id, &event.verdict, &event.by, event.ts)?;
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        std::fs::create_dir_all(parent)
            .with_context(|| format!("cannot create {}", parent.display()))?;
    }
    let mut f = std::fs::OpenOptions::new()
        .create(true)
        .append(true)
        .open(path)
        .with_context(|| format!("cannot open {}", path.display()))?;
    let mut line = serde_json::to_string(event)?;
    line.push('\n');
    f.write_all(line.as_bytes())?;
    f.sync_all()
        .with_context(|| format!("cannot sync {}", path.display()))?;
    Ok(())
}

/// Load all verdict events from `path` (empty when the file does not exist).
pub fn load_verdicts(path: &Path) -> Result<Vec<VerdictEvent>> {
    if !path.exists() {
        return Ok(Vec::new());
    }
    let text =
        std::fs::read_to_string(path).with_context(|| format!("cannot read {}", path.display()))?;
    let mut out = Vec::new();
    for (idx, line) in text.lines().enumerate() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let event: VerdictEvent = serde_json::from_str(trimmed)
            .with_context(|| format!("{}:{}: malformed JSON line", path.display(), idx + 1))?;
        VerdictEvent::new(&event.order_id, &event.verdict, &event.by, event.ts)?;
        out.push(event);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn append_and_load_roundtrip_and_bad_verdict_rejected() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("events.jsonl");
        append_verdict(
            &path,
            &VerdictEvent::new("o-1", "LAND", "rev-a", 100).unwrap(),
        )
        .unwrap();
        append_verdict(
            &path,
            &VerdictEvent::new("o-1", "FIX", "rev-b", 110).unwrap(),
        )
        .unwrap();
        let rows = load_verdicts(&path).unwrap();
        assert_eq!(rows.len(), 2);
        assert_eq!(rows[0].verdict, "LAND");
        assert!(VerdictEvent::new("o-1", "MAYBE", "x", 1).is_err());
        assert!(
            load_verdicts(&dir.path().join("missing.jsonl"))
                .unwrap()
                .is_empty()
        );
    }
}
