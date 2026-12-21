//! `caiu`: the usage journal (`runs.jsonl`, one line per attempt, file-locked append) and
//! first-pass reporting per kind, tier and offer, with the verdict join.
//!
//! The journal holds one JSON line per attempt. Token counts and cost are `null` when
//! the harness reports none and are never invented. Records carry structured fields
//! only, never free text.

pub mod report;
