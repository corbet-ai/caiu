use std::process::Command;

use caiu::feedback::{SKIP_AFTER_CONSECUTIVE_FAILURES, feedback};
use caiu::report::summarize;

#[test]
fn three_trailing_first_attempt_failures_interleaved_triggers_skip() {
    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs.jsonl");
    let results = dir.path().join("results.jsonl");

    std::fs::write(
        &runs,
        concat!(
            r#"{"kind":"act","tier":"fast","account":"free","offer":"free/m1/k1","order_id":"o-1","model":"m1","attempt":1,"pass":true,"seconds":2.0}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"go","offer":"go/m2/k2","order_id":"o-2","model":"m2","attempt":1,"pass":true,"seconds":1.5}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"free","offer":"free/m1/k1","order_id":"o-3","model":"m1","attempt":1,"pass":false,"seconds":3.0}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"go","offer":"go/m2/k2","order_id":"o-4","model":"m2","attempt":1,"pass":true,"seconds":1.2}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"free","offer":"free/m1/k1","order_id":"o-5","model":"m1","attempt":1,"pass":false,"seconds":3.1}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"go","offer":"go/m2/k2","order_id":"o-6","model":"m2","attempt":1,"pass":false,"seconds":1.4}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"free","offer":"free/m1/k1","order_id":"o-7","model":"m1","attempt":1,"pass":false,"seconds":3.2}"#,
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
            r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":1,"inflight":true,"pass":false,"seconds":0.0,"cost":null,"winner":false}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":1,"pass":false,"seconds":2.0,"cost":null,"winner":false}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-2","model":"m1","attempt":1,"pass":false,"seconds":0.0,"cost":null,"winner":false,"error":{"kind":"start_failed"}}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-3","model":"m1","attempt":1,"pass":false,"seconds":2.5,"cost":null,"winner":false}"#,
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
            r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":1,"pass":false,"seconds":1.0}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":2,"pass":false,"seconds":1.0}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-2","model":"m1","attempt":1,"pass":false,"seconds":1.0}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-2","model":"m1","attempt":2,"pass":false,"seconds":1.0}"#,
            "\n",
            r#"{"kind":"act","tier":"deep","account":"acc2","offer":"acc2/m2/a2","order_id":"o-3","model":"m2","attempt":2,"pass":false,"seconds":1.0}"#,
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
            r#"{"kind":"act","tier":"fast","account":"dead","offer":"dead/m1/k1","order_id":"o-1","model":"m1","attempt":1,"pass":false,"seconds":1.0}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"alive","offer":"alive/m2/k2","order_id":"o-2","model":"m2","attempt":1,"pass":true,"seconds":1.0}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"dead","offer":"dead/m1/k1","order_id":"o-3","model":"m1","attempt":1,"pass":false,"seconds":1.0}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"dead","offer":"dead/m1/k1","order_id":"o-4","model":"m1","attempt":1,"pass":false,"seconds":1.0}"#,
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
                r#"{{"kind":"act","tier":"fast","account":"dead","offer":"dead/m1/k1","order_id":"o-5","model":"m1","attempt":1,"pass":true,"seconds":1.0}}"#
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
