use std::process::Command;

use caie::{VerdictEvent, append_verdict};

#[test]
fn report_empty_temp_dir_prints_no_runs_recorded_and_exits_0() {
    let dir = tempfile::tempdir().unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .arg("report")
        .current_dir(dir.path())
        .output()
        .expect("caiu report runs");
    assert!(
        output.status.success(),
        "empty report must exit 0, stderr: {}",
        String::from_utf8_lossy(&output.stderr)
    );
    assert_eq!(
        String::from_utf8(output.stdout).unwrap().trim(),
        "no runs recorded"
    );
}

#[test]
fn report_table_and_json_cover_landed_and_retry_only_offers() {
    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs.jsonl");
    let results = dir.path().join("results.jsonl");
    let events = dir.path().join("events.jsonl");

    std::fs::write(
        &runs,
        concat!(
            r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":1,"pass":false,"seconds":4.0,"cost":0.5,"winner":false}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-1","model":"m1","attempt":2,"pass":true,"seconds":6.0,"cost":1.5,"winner":true}"#,
            "\n",
            r#"{"kind":"act","tier":"fast","account":"acc1","offer":"acc1/m1/a1","order_id":"o-2","model":"m1","attempt":1,"pass":true,"seconds":2.0,"cost":1.0,"winner":true}"#,
            "\n",
            r#"{"kind":"act","tier":"deep","account":"acc2","offer":"acc2/m2/a2","order_id":"o-3","model":"m2","attempt":2,"pass":true,"seconds":8.0,"cost":null,"winner":true}"#,
            "\n",
        ),
    )
    .unwrap();

    append_verdict(
        &events,
        &VerdictEvent::new("o-1", "FIX", "rev-a", 10).unwrap(),
    )
    .unwrap();
    append_verdict(
        &events,
        &VerdictEvent::new("o-1", "LAND", "rev-a", 20).unwrap(),
    )
    .unwrap();

    let text_out = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .args([
            "report",
            "--runs",
            runs.to_str().unwrap(),
            "--results",
            results.to_str().unwrap(),
            "--events",
            events.to_str().unwrap(),
        ])
        .output()
        .expect("caiu report text runs");
    assert!(
        text_out.status.success(),
        "report text must exit 0, stderr: {}",
        String::from_utf8_lossy(&text_out.stderr)
    );
    let stdout = String::from_utf8(text_out.stdout).unwrap();
    let lines: Vec<&str> = stdout.lines().collect();
    assert_eq!(lines.len(), 3, "expected header + 2 rows, got:\n{stdout}");

    for col in [
        "kind",
        "tier",
        "offer",
        "attempts",
        "first-pass",
        "median s",
        "cost/pass",
        "cost/landed",
        "landed",
        "rounds/order",
    ] {
        assert!(
            lines[0].contains(col),
            "header missing {col:?} in {:?}",
            lines[0]
        );
    }
    assert!(stdout.contains("50% (1/2)"), "missing 50% (1/2):\n{stdout}");
    assert!(
        stdout.contains("N/A (retry only)"),
        "missing N/A (retry only):\n{stdout}"
    );

    let json_out = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .args([
            "report",
            "--runs",
            runs.to_str().unwrap(),
            "--results",
            results.to_str().unwrap(),
            "--events",
            events.to_str().unwrap(),
            "--json",
        ])
        .output()
        .expect("caiu report --json runs");
    assert!(json_out.status.success(), "--json must exit 0");
    let parsed: serde_json::Value =
        serde_json::from_slice(&json_out.stdout).expect("stdout must be valid JSON");
    let arr = parsed.as_array().expect("JSON output must be an array");
    assert_eq!(arr.len(), 2);

    let expected_keys = [
        "kind",
        "tier",
        "offer",
        "account",
        "model",
        "attempts",
        "total_runs",
        "total_passed",
        "first_attempts",
        "first_passes",
        "first_pass_rate",
        "median_seconds",
        "total_cost",
        "cost_known_attempts",
        "cost_per_passed_gate",
        "landed_orders",
        "cost_per_landed_order",
        "review_rounds_per_order",
    ];
    for item in arr {
        let obj = item.as_object().expect("row must be an object");
        for key in expected_keys {
            assert!(obj.contains_key(key), "JSON row missing key {key}: {item}");
        }
    }

    let first_row = arr
        .iter()
        .find(|r| r["offer"] == "acc1/m1/a1")
        .expect("first offer row");
    assert_eq!(first_row["landed_orders"], 1);
    assert_eq!(first_row["first_pass_rate"], 50.0);

    let retry_row = arr
        .iter()
        .find(|r| r["offer"] == "acc2/m2/a2")
        .expect("retry-only offer row");
    assert!(retry_row["first_pass_rate"].is_null());
    assert!(retry_row["total_cost"].is_null());
    assert!(retry_row["cost_per_passed_gate"].is_null());
    assert!(retry_row["cost_per_landed_order"].is_null());
}

#[test]
fn report_malformed_jsonl_prints_file_and_line_and_exits_1() {
    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs.jsonl");
    std::fs::write(&runs, "{not json}\n").unwrap();
    let output = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .args(["report", "--runs", runs.to_str().unwrap()])
        .output()
        .expect("caiu report runs");
    assert_eq!(output.status.code(), Some(1), "malformed JSON must exit 1");
    let stderr = String::from_utf8(output.stderr).unwrap();
    assert!(
        stderr.contains("runs.jsonl:1"),
        "error must name file and line, got: {stderr}"
    );
}

/// One offer serving two kinds: a verdict counts in the row of the order it was given for.
#[test]
fn verdicts_stay_in_the_kind_tier_offer_row_of_their_order() {
    let dir = tempfile::tempdir().unwrap();
    let runs = dir.path().join("runs.jsonl");
    let events = dir.path().join("events.jsonl");
    let line = |kind: &str, tier: &str, order: &str, pass: bool, cost: f64| {
        format!(
            r#"{{"kind":"{kind}","tier":"{tier}","account":"acc","offer":"acc/m1/a1","order_id":"{order}","model":"m1","attempt":1,"pass":{pass},"seconds":1.0,"cost":{cost},"winner":{pass}}}"#
        )
    };
    let journal = [
        line("act", "fast", "o-1", true, 1.0),
        line("rote", "fast", "o-2", false, 2.0),
        line("act", "deep", "o-3", true, 4.0),
    ]
    .join("\n");
    std::fs::write(&runs, format!("{journal}\n")).unwrap();
    for (order, verdict, ts) in [
        ("o-1", "LAND", 10),
        ("o-2", "FIX", 20),
        ("o-2", "FIX", 30),
        ("o-3", "FIX", 40),
    ] {
        append_verdict(
            &events,
            &VerdictEvent::new(order, verdict, "rev", ts).unwrap(),
        )
        .unwrap();
    }

    let rows = caiu::report::summarize_with_events(&runs, &dir.path().join("none.jsonl"), &events)
        .unwrap();
    let got: Vec<(&str, &str, usize, Option<f64>, f64)> = rows
        .iter()
        .map(|r| {
            (
                r.kind.as_str(),
                r.tier.as_str(),
                r.landed_orders,
                r.cost_per_landed_order,
                r.review_rounds_per_order,
            )
        })
        .collect();
    assert_eq!(
        got,
        vec![
            ("act", "deep", 0, None, 1.0),
            ("act", "fast", 1, Some(1.0), 1.0),
            ("rote", "fast", 0, None, 2.0),
        ]
    );
}

/// One report row: `(kind, attempts, landed, cost per landed, rounds per piece,
/// verdicts by order id, pieces by order id)`.
type Row = (String, u64, u64, Option<f64>, f64, u64, u64);

/// Journal and events files of one test, and the report the binary makes of them.
struct Journal(tempfile::TempDir);

impl Journal {
    fn new(runs: &[String], events: &[String]) -> Self {
        let dir = tempfile::tempdir().unwrap();
        for (name, lines) in [("runs.jsonl", runs), ("events.jsonl", events)] {
            std::fs::write(dir.path().join(name), format!("{}\n", lines.join("\n"))).unwrap();
        }
        Self(dir)
    }

    /// The report's rows and standard error.
    fn report(&self) -> (Vec<Row>, String) {
        let out = Command::new(env!("CARGO_BIN_EXE_caiu"))
            .args(["report", "--json"])
            .current_dir(self.0.path())
            .output()
            .expect("caiu report runs");
        let stderr = String::from_utf8(out.stderr).unwrap();
        assert!(out.status.success(), "{stderr}");
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
        let count = |r: &serde_json::Value, name: &str| r[name].as_u64().unwrap();
        let rows = rows
            .iter()
            .map(|r| {
                (
                    r["kind"].as_str().unwrap().to_owned(),
                    count(r, "attempts"),
                    count(r, "landed_orders"),
                    r["cost_per_landed_order"].as_f64(),
                    r["review_rounds_per_order"].as_f64().unwrap(),
                    count(r, "verdicts_by_order_id"),
                    count(r, "pieces_by_order_id"),
                )
            })
            .collect();
        (rows, stderr)
    }
}

/// `"name":"value",`, or nothing for an empty value.
fn field(name: &str, value: &str) -> String {
    if value.is_empty() {
        String::new()
    } else {
        format!(r#""{name}":"{value}","#)
    }
}

/// One attempt line; `kind` names the report row, `ids` is `(order, slice, request)`.
fn run(kind: &str, (order, slice, request): (&str, &str, &str), extra: &str) -> String {
    let ids = [
        ("order_id", order),
        ("slice_id", slice),
        ("request_id", request),
    ]
    .map(|(name, value)| field(name, value))
    .concat();
    format!(
        r#"{{"kind":"{kind}","tier":"fast","account":"acc","offer":"acc/m1/a1",{ids}"model":"m1","attempt":1,"seconds":1.0,{extra}}}"#
    )
}

fn verdict(order: &str, verdict: &str, ts: u64, request: &str) -> String {
    let request = field("request_id", request);
    format!(r#"{{"order_id":"{order}",{request}"verdict":"{verdict}","by":"rev","ts":{ts}}}"#)
}

/// Passed its gate at this cost.
fn passed(cost: u32) -> String {
    format!(r#""pass":true,"winner":true,"cost":{cost}"#)
}

/// Failed its gate at this cost.
fn failed(cost: u32) -> String {
    format!(r#""pass":false,"winner":false,"cost":{cost}"#)
}

fn row(
    kind: &str,
    attempts: u64,
    landed: u64,
    cost: Option<f64>,
    rounds: f64,
    by_order_id: (u64, u64),
) -> Row {
    let kind = kind.to_owned();
    (
        kind,
        attempts,
        landed,
        cost,
        rounds,
        by_order_id.0,
        by_order_id.1,
    )
}

#[test]
fn cost_per_landed_piece_holds_every_attempt_at_it() {
    let journal = Journal::new(
        &[
            // refused by the review, then failed its gate, then landed
            run("act", ("o-1", "s-1", "req-1"), &passed(1)),
            run("act", ("o-1", "s-1", "req-2"), &failed(2)),
            run("act", ("o-1", "s-1", "req-3"), &passed(4)),
        ],
        &[
            verdict("o-1", "FIX", 10, "req-1"),
            verdict("o-1", "LAND", 20, "req-3"),
        ],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(rows, [row("act", 3, 1, Some(7.0), 2.0, (0, 0))], "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
}

#[test]
fn the_piece_goes_to_the_row_that_landed_it_with_the_cost_of_all_rows() {
    let journal = Journal::new(
        &[
            run("cheap", ("o-1", "s-1", "req-1"), &passed(1)),
            run("dear", ("o-1", "s-1", "req-2"), &passed(8)),
            // a later attempt that nobody judged takes nothing over
            run("late", ("o-1", "s-1", "req-3"), &passed(16)),
        ],
        &[
            verdict("o-1", "FIX", 10, "req-1"),
            verdict("o-1", "LAND", 20, "req-2"),
        ],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(
        rows,
        [
            row("cheap", 1, 0, None, 0.0, (0, 0)),
            row("dear", 1, 1, Some(25.0), 2.0, (0, 0)),
            row("late", 1, 0, None, 0.0, (0, 0)),
        ],
        "{stderr}"
    );
}

#[test]
fn slices_are_counted_apart_also_when_two_orders_name_one_alike() {
    let journal = Journal::new(
        &[
            run("act", ("o-1", "s-1", "req-1"), &passed(1)),
            run("plan", ("o-1", "s-2", "req-2"), &passed(2)),
            run("rote", ("o-2", "s-1", "req-3"), &passed(4)),
        ],
        &[
            verdict("o-1", "LAND", 10, "req-1"),
            verdict("o-1", "FIX", 20, "req-2"),
            verdict("o-2", "LAND", 30, "req-3"),
        ],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(
        rows,
        [
            row("act", 1, 1, Some(1.0), 1.0, (0, 0)),
            row("plan", 1, 0, None, 1.0, (0, 0)),
            row("rote", 1, 1, Some(4.0), 1.0, (0, 0)),
        ],
        "{stderr}"
    );
}

#[test]
fn order_id_is_the_fallback_for_old_records_and_the_report_says_so() {
    let journal = Journal::new(
        &[
            // old runs, verdict that already names its request
            run("act", ("o-1", "", ""), &failed(1)),
            run("act", ("o-1", "", ""), &passed(2)),
            // new run, verdict from before request ids
            run("plan", ("o-2", "s-2", "req-2"), &passed(4)),
            // both old
            run("rote", ("o-3", "", ""), &passed(8)),
        ],
        &[
            verdict("o-1", "LAND", 10, "req-1"),
            verdict("o-2", "LAND", 20, ""),
            verdict("o-3", "FIX", 30, ""),
            verdict("o-3", "LAND", 40, ""),
        ],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(
        rows,
        [
            row("act", 2, 1, Some(3.0), 1.0, (1, 1)),
            row("plan", 1, 1, Some(4.0), 1.0, (1, 0)),
            row("rote", 1, 1, Some(8.0), 2.0, (2, 1)),
        ],
        "{stderr}"
    );
}

#[test]
fn a_verdict_that_fits_several_pieces_or_another_request_counts_nowhere() {
    let journal = Journal::new(
        &[
            run("act", ("o-1", "s-1", "req-1"), &passed(1)),
            run("rote", ("o-1", "s-2", "req-2"), &passed(2)),
        ],
        &[
            verdict("o-1", "LAND", 10, ""),
            verdict("o-1", "LAND", 20, "req-9"),
            verdict("o-absent", "LAND", 30, ""),
        ],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(
        rows,
        [
            row("act", 1, 0, None, 0.0, (0, 0)),
            row("rote", 1, 0, None, 0.0, (0, 0)),
        ],
        "{stderr}"
    );
    assert!(
        stderr.contains("2 verdict(s) match no single run"),
        "{stderr}"
    );
}

#[test]
fn a_killed_attempt_is_counted_and_leaves_the_cost_of_its_piece_unknown() {
    let journal = Journal::new(
        &[
            run(
                "act",
                ("o-1", "s-1", "req-1"),
                r#""pass":false,"winner":false,"inflight":true"#,
            ),
            run("act", ("o-1", "s-1", "req-2"), &passed(2)),
        ],
        &[verdict("o-1", "LAND", 10, "req-2")],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(rows, [row("act", 2, 1, None, 1.0, (0, 0))], "{stderr}");
}

#[test]
fn an_outcome_line_among_the_verdicts_is_read_past() {
    let journal = Journal::new(
        &[run("act", ("o-1", "s-1", "req-1"), &passed(1))],
        &[
            verdict("o-1", "LAND", 10, "req-1"),
            r#"{"version":1,"event":"outcome","order_id":"o-1","slice_id":"s-1","request_id":"req-1","not_landed_reason":"the check was red","ts":20}"#
                .to_owned(),
        ],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(rows, [row("act", 1, 1, Some(1.0), 1.0, (0, 0))], "{stderr}");
}
