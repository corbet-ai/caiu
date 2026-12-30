use std::process::Command;

use caiu::feedback::{
    SKIP_AFTER_CONSECUTIVE_FAILURES, SKIP_PAUSE_MAX_SECONDS, SKIP_PAUSE_SECONDS, feedback,
};
use caiu::report::summarize;

#[test]
fn three_trailing_first_attempt_failures_interleaved_triggers_skip() {
    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs.jsonl");
    let results = dir.path().join("results.jsonl");

    std::fs::write(
        &runs,
        concat!(
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"free","offer":"free/m1/k1","order_id":"o-1","model":"m1","attempt":1,"pass":true,"seconds":2.0}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"go","offer":"go/m2/k2","order_id":"o-2","model":"m2","attempt":1,"pass":true,"seconds":1.5}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"free","offer":"free/m1/k1","order_id":"o-3","model":"m1","attempt":1,"pass":false,"error":{"kind":"timed_out"},"seconds":3.0}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"go","offer":"go/m2/k2","order_id":"o-4","model":"m2","attempt":1,"pass":true,"seconds":1.2}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"free","offer":"free/m1/k1","order_id":"o-5","model":"m1","attempt":1,"pass":false,"error":{"kind":"timed_out"},"seconds":3.1}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"go","offer":"go/m2/k2","order_id":"o-6","model":"m2","attempt":1,"pass":false,"error":{"kind":"timed_out"},"seconds":1.4}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"free","offer":"free/m1/k1","order_id":"o-7","model":"m1","attempt":1,"pass":false,"error":{"kind":"timed_out"},"seconds":3.2}"#,
            "\n",
        ),
    )
    .unwrap();

    let rows = feedback(&runs, &results).unwrap();
    assert_eq!(rows.len(), 2);

    let dead = rows.iter().find(|r| r.offer == "free/m1/k1").unwrap();
    assert_eq!(SKIP_AFTER_CONSECUTIVE_FAILURES, 3);
    assert!(dead.should_skip());
    assert_eq!(dead.consecutive_first_attempt_failures, 3);
    assert_eq!(dead.first_attempts, 4);
    assert_eq!(dead.first_passes, 1);
    assert!((dead.first_pass_rate.unwrap() - 25.0).abs() < 1e-9);
    assert_eq!(dead.last_outcome, Some(false));

    let healthy = rows.iter().find(|r| r.offer == "go/m2/k2").unwrap();
    assert!(!healthy.should_skip());
    assert_eq!(healthy.consecutive_first_attempt_failures, 1);
    assert_eq!(healthy.last_outcome, Some(false));

    // Matches report::summarize first-pass counts.
    let summary = summarize(&runs, &results).unwrap();
    for fb in &rows {
        let rep = summary
            .iter()
            .find(|s| {
                (s.kind.as_str(), s.tier.as_str(), s.offer.as_str())
                    == (fb.kind.as_str(), fb.tier.as_str(), fb.offer.as_str())
            })
            .unwrap();
        assert_eq!(fb.first_attempts, rep.first_attempts);
        assert_eq!(fb.first_passes, rep.first_passes);
        assert_eq!(fb.first_pass_rate, rep.first_pass_rate);
    }
}

#[test]
fn start_failed_and_collapsed_inflight_lines_do_not_inflate_streak() {
    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs.jsonl");
    let results = dir.path().join("results.jsonl");

    // Mirrors step2b shapes:
    // - o-1: inflight intent + completed fail -> collapses to 1 fail
    // - o-2: start_failed on same offer -> excluded (does not count as a failure)
    // - o-3: completed fail -> total 2 consecutive failures (must NOT skip yet)
    std::fs::write(
        &runs,
        concat!(
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":1,"inflight":true,"pass":false,"seconds":0.0,"cost":null,"winner":false}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":1,"pass":false,"error":{"kind":"timed_out"},"seconds":2.0,"cost":null,"winner":false}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-2","model":"m1","attempt":1,"pass":false,"seconds":0.0,"cost":null,"winner":false,"error":{"kind":"start_failed"}}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-3","model":"m1","attempt":1,"pass":false,"error":{"kind":"timed_out"},"seconds":2.5,"cost":null,"winner":false}"#,
            "\n",
        ),
    )
    .unwrap();

    let rows = feedback(&runs, &results).unwrap();
    assert_eq!(rows.len(), 1);
    let row = &rows[0];
    assert_eq!(row.first_attempts, 2);
    assert_eq!(row.consecutive_first_attempt_failures, 2);
    assert!(!row.should_skip());
    assert_eq!(row.last_outcome, Some(false));
}

#[test]
fn retry_attempt_failures_never_count_toward_streak() {
    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs.jsonl");
    let results = dir.path().join("results.jsonl");

    std::fs::write(
        &runs,
        concat!(
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":1,"pass":false,"error":{"kind":"timed_out"},"seconds":1.0}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":2,"pass":false,"error":{"kind":"timed_out"},"seconds":1.0}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-2","model":"m1","attempt":1,"pass":false,"error":{"kind":"timed_out"},"seconds":1.0}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-2","model":"m1","attempt":2,"pass":false,"error":{"kind":"timed_out"},"seconds":1.0}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"deep","account":"acc2","offer":"acc2/m2/a2","order_id":"o-3","model":"m2","attempt":2,"pass":false,"error":{"kind":"timed_out"},"seconds":1.0}"#,
            "\n",
        ),
    )
    .unwrap();

    let rows = feedback(&runs, &results).unwrap();
    assert_eq!(rows.len(), 2);

    let primary = rows.iter().find(|r| r.offer == "acc1/m1/a1").unwrap();
    assert_eq!(primary.first_attempts, 2);
    assert_eq!(primary.consecutive_first_attempt_failures, 2);
    assert!(!primary.should_skip());

    let retry_only = rows.iter().find(|r| r.offer == "acc2/m2/a2").unwrap();
    assert_eq!(retry_only.first_attempts, 0);
    assert_eq!(retry_only.first_pass_rate, None);
    assert_eq!(retry_only.consecutive_first_attempt_failures, 0);
    assert_eq!(retry_only.last_outcome, None);
    assert!(!retry_only.should_skip());
}

#[test]
fn skip_cli_empty_and_live_and_json_and_all() {
    let empty_dir = tempfile::tempdir().unwrap();
    let empty_out = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .arg("skip")
        .current_dir(empty_dir.path())
        .output()
        .expect("caiu skip runs");
    assert!(empty_out.status.success());
    assert_eq!(
        String::from_utf8(empty_out.stdout).unwrap().trim(),
        "no offers to skip"
    );

    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs.jsonl");
    let results = dir.path().join("results.jsonl");
    std::fs::write(
        &runs,
        concat!(
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"dead","offer":"dead/m1/k1","order_id":"o-1","model":"m1","attempt":1,"pass":false,"error":{"kind":"timed_out"},"seconds":1.0}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"alive","offer":"alive/m2/k2","order_id":"o-2","model":"m2","attempt":1,"pass":true,"seconds":1.0}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"dead","offer":"dead/m1/k1","order_id":"o-3","model":"m1","attempt":1,"pass":false,"error":{"kind":"timed_out"},"seconds":1.0}"#,
            "\n",
            r#"{"ts":4000000000,"kind":"act","tier":"fast","account":"dead","offer":"dead/m1/k1","order_id":"o-4","model":"m1","attempt":1,"pass":false,"error":{"kind":"timed_out"},"seconds":1.0}"#,
            "\n",
        ),
    )
    .unwrap();

    let text_out = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .args([
            "skip",
            "--runs",
            runs.to_str().unwrap(),
            "--results",
            results.to_str().unwrap(),
        ])
        .output()
        .expect("caiu skip text runs");
    assert!(text_out.status.success());
    let stdout = String::from_utf8(text_out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 1, "expected only dead offer, got:\n{stdout}");
    assert!(lines[0].contains("dead/m1/k1"), "{stdout}");
    assert!(lines[0].contains("first-pass 0%"), "{stdout}");
    assert!(lines[0].contains("consecutive failures 3"), "{stdout}");
    assert!(!stdout.contains("alive/m2/k2"), "{stdout}");

    let json_out = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .args([
            "skip",
            "--runs",
            runs.to_str().unwrap(),
            "--results",
            results.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("caiu skip --json runs");
    assert!(json_out.status.success());
    let arr: Vec<serde_json::Value> = serde_json::from_slice(&json_out.stdout).unwrap();
    assert_eq!(arr.len(), 1);
    assert_eq!(arr[0]["offer"], "dead/m1/k1");
    assert_eq!(arr[0]["consecutive_first_attempt_failures"], 3);
    assert_eq!(arr[0]["skip"], true);

    let json_all_out = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .args([
            "skip",
            "--runs",
            runs.to_str().unwrap(),
            "--results",
            results.to_str().unwrap(),
            "--json",
            "--all",
        ])
        .output()
        .expect("caiu skip --json --all runs");
    assert!(json_all_out.status.success());
    let all_arr: Vec<serde_json::Value> = serde_json::from_slice(&json_all_out.stdout).unwrap();
    assert_eq!(all_arr.len(), 2);
    let alive_row = all_arr
        .iter()
        .find(|r| r["offer"] == "alive/m2/k2")
        .unwrap();
    assert_eq!(alive_row["skip"], false);
    assert_eq!(alive_row["consecutive_first_attempt_failures"], 0);
    let dead_row = all_arr.iter().find(|r| r["offer"] == "dead/m1/k1").unwrap();
    assert_eq!(dead_row["skip"], true);

    // Passing after three failures resets streak -> `no offers to skip`.
    std::fs::OpenOptions::new()
        .append(true)
        .open(&runs)
        .and_then(|mut f| {
            use std::io::Write;
            writeln!(
                f,
                r#"{{"ts":4000000000,"kind":"act","tier":"fast","account":"dead","offer":"dead/m1/k1","order_id":"o-5","model":"m1","attempt":1,"pass":true,"seconds":1.0}}"#
            )
        })
        .unwrap();
    let recovered_out = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .args([
            "skip",
            "--runs",
            runs.to_str().unwrap(),
            "--results",
            results.to_str().unwrap(),
        ])
        .output()
        .expect("caiu skip recovered runs");
    assert!(recovered_out.status.success());
    assert_eq!(
        String::from_utf8(recovered_out.stdout).unwrap().trim(),
        "no offers to skip"
    );
}

/// One ended attempt of the offer `a/m/1`, `ago` seconds old.
fn line(ago: u64, attempt: u8, extra: &str) -> String {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    format!(
        r#"{{"ts":{},"kind":"act","tier":"fast","account":"a","offer":"a/m/1","model":"m","attempt":{attempt},"seconds":1.0,{extra}}}"#,
        now - ago
    )
}

fn failure(kind: &str) -> String {
    format!(r#""pass":false,"error":{{"kind":"{kind}"}}"#)
}

/// The streak and whether the offer is skipped, for these lines.
fn streak(lines: &[String]) -> (usize, bool) {
    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs.jsonl");
    std::fs::write(&runs, format!("{}\n", lines.join("\n"))).unwrap();
    let rows = feedback(&runs, &dir.path().join("none.jsonl")).unwrap();
    rows.first().map_or((0, false), |row| {
        (row.consecutive_first_attempt_failures, row.should_skip())
    })
}

#[test]
fn only_failures_of_the_offer_make_the_streak() {
    for kind in [
        "timed_out",
        "rate_limit",
        "payment_required",
        "quota_exceeded",
        "auth_error",
        "network_error",
        "provider_error",
        "harness_error",
        "non_zero_exit",
        "cut_off",
        "empty",
        "unparsable",
    ] {
        let lines = [(); 3].map(|()| line(10, 1, &failure(kind)));
        assert_eq!(streak(&lines), (3, true), "{kind}");
    }
    // ours, or not to be told: they neither count nor end a streak
    for kind in [
        "unsupported",
        "killed_by_signal",
        "refused",
        "observer_task_failed",
        "a_kind_added_later",
    ] {
        let mut lines = vec![line(10, 1, &failure("timed_out"))];
        lines.extend((0..3).map(|_| line(9, 1, &failure(kind))));
        assert_eq!(streak(&lines), (1, false), "{kind}");
    }
}

#[test]
fn an_answer_ends_the_streak_whatever_the_check_said() {
    for answered in [
        r#""pass":true"#.to_owned(),
        // a finished job: no gate here
        r#""step":"build","pass":false"#.to_owned(),
        r#""pass":false,"gate":"fail""#.to_owned(),
        failure("gate_timed_out"),
        failure("gate_start_failed"),
    ] {
        for attempt in [1, 2] {
            let mut lines = [(); 3]
                .map(|()| line(10, 1, &failure("timed_out")))
                .to_vec();
            lines.push(line(5, attempt, &answered));
            assert_eq!(streak(&lines), (0, false), "{answered} at {attempt}");
        }
    }
}

#[test]
fn a_run_that_has_not_ended_counts_nowhere() {
    let running = r#""pass":false,"inflight":true"#;
    let lines = [(); 3].map(|()| line(10, 1, running));
    assert_eq!(streak(&lines), (0, false));
}

#[test]
fn a_dropped_offer_gets_a_try_after_the_pause() {
    let old = [(); 3].map(|()| line(SKIP_PAUSE_SECONDS + 60, 1, &failure("timed_out")));
    assert_eq!(streak(&old), (3, false), "the pause is over");

    // the try fails, at whatever attempt it was made: a new pause
    for attempt in [1, 2] {
        let mut lines = old.to_vec();
        lines.push(line(5, attempt, &failure("timed_out")));
        assert!(streak(&lines).1, "attempt {attempt}");
    }
    // the try answers: the drop is over
    let mut lines = old.to_vec();
    lines.push(line(5, 1, r#""pass":true"#));
    assert_eq!(streak(&lines), (0, false));

    // a failure that names a longer wait is waited for
    let waited = format!(
        r#""pass":false,"error":{{"kind":"rate_limit","retry_after_secs":{}}}"#,
        3 * SKIP_PAUSE_SECONDS
    );
    let lines = [(); 3].map(|()| line(SKIP_PAUSE_SECONDS + 60, 1, &waited));
    assert_eq!(streak(&lines), (3, true));
}

/// `skip_until`, for failures of the offer at these times, then `after` lines.
fn until(times: &[u64], after: &[String]) -> Option<u64> {
    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs.jsonl");
    let mut lines: Vec<String> = times
        .iter()
        .map(|ts| {
            format!(
                r#"{{"ts":{ts},"kind":"act","tier":"fast","account":"a","offer":"a/m/1","model":"m","seconds":1.0,"pass":false,"error":{{"kind":"timed_out"}}}}"#
            )
        })
        .collect();
    lines.extend_from_slice(after);
    std::fs::write(&runs, format!("{}\n", lines.join("\n"))).unwrap();
    feedback(&runs, &dir.path().join("none.jsonl")).unwrap()[0].skip_until
}

#[test]
fn a_try_that_fails_too_doubles_the_pause_up_to_a_day() {
    const HOUR: u64 = SKIP_PAUSE_SECONDS;
    assert_eq!((HOUR, SKIP_PAUSE_MAX_SECONDS), (3600, 24 * 3600));
    let mut times = vec![10, 10, 10];
    assert_eq!(until(&times, &[]), Some(10 + HOUR));
    // each try is made when the last pause is over
    for pause in [2, 4, 8, 16, 24, 24] {
        let try_at = until(&times, &[]).unwrap();
        times.push(try_at);
        assert_eq!(until(&times, &[]), Some(try_at + pause * HOUR), "{pause}");
    }
    // failures while a pause runs are no tries: the pause is renewed, not doubled
    assert_eq!(until(&[10, 10, 10, 20, 30], &[]), Some(30 + HOUR));
    // an answer sets it back
    let answer = r#"{"ts":20000,"kind":"act","tier":"fast","account":"a","offer":"a/m/1","model":"m","seconds":1.0,"pass":true}"#;
    let again = |ts: u64| {
        format!(
            r#"{{"ts":{ts},"kind":"act","tier":"fast","account":"a","offer":"a/m/1","model":"m","seconds":1.0,"pass":false,"error":{{"kind":"timed_out"}}}}"#
        )
    };
    let after = [
        answer.to_owned(),
        again(30_000),
        again(30_000),
        again(30_000),
    ];
    assert_eq!(until(&[10, 10, 10, 10 + HOUR], &after), Some(30_000 + HOUR));
}

#[test]
fn a_named_wait_is_not_cut_short_by_a_later_failure() {
    let limit = r#"{"ts":10,"kind":"act","tier":"fast","account":"a","offer":"a/m/1","model":"m","seconds":1.0,"pass":false,"error":{"kind":"rate_limit","retry_after_secs":36000}}"#;
    let later = r#"{"ts":11,"kind":"act","tier":"fast","account":"a","offer":"a/m/1","model":"m","seconds":1.0,"pass":false,"error":{"kind":"timed_out"}}"#;
    assert_eq!(
        until(&[10, 10], &[limit.into(), later.into()]),
        Some(36_010)
    );
}
