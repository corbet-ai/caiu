//! Structured error classification: fixed enum kinds plus optional exit code or unparsable byte
//! length. Never carries free text from a harness, observer, or model.
//!
//! Vendored from `caih` for wire compatibility; the canonical home for these types is `caih`
//! (`cai/h/`), and this local copy will be deduplicated once that repository lands.

use std::fmt;

use serde::{Deserialize, Serialize};

/// Closed set of error categories recorded in JSONL logs, observation caches, and stdout.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ErrorKind {
    StartFailed,
    TimedOut,
    NonZeroExit,
    KilledBySignal,
    RateLimit,
    PaymentRequired,
    QuotaExceeded,
    AuthError,
    NetworkError,
    HarnessError,
    Unparsable,
    GateFailed,
    GateTimedOut,
    GateStartFailed,
    ObserverMissingBinary,
    ObserverMisconfigured,
    ObserverTaskFailed,
    ObserverProviderMissing,
    ObserverGroupMissing,
    ObserverProviderError,
    ObserverRefreshFailed,
}

impl ErrorKind {
    pub fn as_str(self) -> &'static str {
        match self {
            ErrorKind::StartFailed => "start_failed",
            ErrorKind::TimedOut => "timed_out",
            ErrorKind::NonZeroExit => "non_zero_exit",
            ErrorKind::KilledBySignal => "killed_by_signal",
            ErrorKind::RateLimit => "rate_limit",
            ErrorKind::PaymentRequired => "payment_required",
            ErrorKind::QuotaExceeded => "quota_exceeded",
            ErrorKind::AuthError => "auth_error",
            ErrorKind::NetworkError => "network_error",
            ErrorKind::HarnessError => "harness_error",
            ErrorKind::Unparsable => "unparsable",
            ErrorKind::GateFailed => "gate_failed",
            ErrorKind::GateTimedOut => "gate_timed_out",
            ErrorKind::GateStartFailed => "gate_start_failed",
            ErrorKind::ObserverMissingBinary => "observer_missing_binary",
            ErrorKind::ObserverMisconfigured => "observer_misconfigured",
            ErrorKind::ObserverTaskFailed => "observer_task_failed",
            ErrorKind::ObserverProviderMissing => "observer_provider_missing",
            ErrorKind::ObserverGroupMissing => "observer_group_missing",
            ErrorKind::ObserverProviderError => "observer_provider_error",
            ErrorKind::ObserverRefreshFailed => "observer_refresh_failed",
        }
    }

    pub fn is_specific(self) -> bool {
        matches!(
            self,
            ErrorKind::RateLimit
                | ErrorKind::PaymentRequired
                | ErrorKind::QuotaExceeded
                | ErrorKind::AuthError
                | ErrorKind::NetworkError
        )
    }

    /// True when the source reported that this offer is exhausted or rate-limited right now.
    pub fn is_exhaustion(self) -> bool {
        matches!(
            self,
            ErrorKind::QuotaExceeded | ErrorKind::RateLimit | ErrorKind::PaymentRequired
        )
    }
}

impl fmt::Display for ErrorKind {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// Structured error record: enum kind plus optional process exit code or unparsable byte length.
/// Contains no string fields by construction.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct ErrorInfo {
    pub kind: ErrorKind,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub exit_code: Option<i32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub length: Option<usize>,
}

impl ErrorInfo {
    pub const fn new(kind: ErrorKind) -> Self {
        Self {
            kind,
            exit_code: None,
            length: None,
        }
    }

    pub const fn with_exit_code(kind: ErrorKind, exit_code: Option<i32>) -> Self {
        Self {
            kind,
            exit_code,
            length: None,
        }
    }

    pub const fn unparsable(length: usize) -> Self {
        Self {
            kind: ErrorKind::Unparsable,
            exit_code: None,
            length: Some(length),
        }
    }
}

impl fmt::Display for ErrorInfo {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.kind.as_str())?;
        if let Some(code) = self.exit_code {
            write!(f, " (exit {code})")?;
        }
        if let Some(len) = self.length {
            write!(f, " (len={len})")?;
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn start_failed_serializes_as_snake_case() {
        let info = ErrorInfo::new(ErrorKind::StartFailed);
        assert_eq!(
            serde_json::to_value(info).unwrap(),
            serde_json::json!({"kind": "start_failed"})
        );
    }

    #[test]
    fn unparsable_and_exit_code_wire_shape() {
        let unparsable = ErrorInfo::unparsable(42);
        assert_eq!(
            serde_json::to_value(unparsable).unwrap(),
            serde_json::json!({"kind": "unparsable", "length": 42})
        );
        assert_eq!(unparsable.to_string(), "unparsable (len=42)");

        let exited = ErrorInfo::with_exit_code(ErrorKind::NonZeroExit, Some(2));
        assert_eq!(
            serde_json::to_value(exited).unwrap(),
            serde_json::json!({"kind": "non_zero_exit", "exit_code": 2})
        );
        assert_eq!(exited.to_string(), "non_zero_exit (exit 2)");
    }
}
