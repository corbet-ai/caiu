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

    append_verdict(&events, &judged("o-1", "FIX", "rev-a@git.example.org", 10)).unwrap();
    append_verdict(&events, &judged("o-1", "LAND", "rev-a@git.example.org", 20)).unwrap();
    land(&events, "o-1");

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
        "pieces_started_here",
        "landed_when_started_here",
        "open_pieces_started_here",
        "passed_unconfirmed_when_started_here",
        "cost_of_closed_pieces_started_here",
        "cost_of_open_pieces_started_here",
        "closed_pieces_cost_unknown_started_here",
        "open_pieces_cost_unknown_started_here",
        "disagreements_started_here",
        "cost_per_landed_when_started_here",
        "cost_per_landed_when_started_here_incomplete",
        "review_cost_per_landed_when_started_here",
        "review_rounds_per_order",
        "runs_without_step",
        "review_runs",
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
    assert!(retry_row["cost_per_landed_when_started_here"].is_null());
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
        append_verdict(&events, &judged(order, verdict, "rev@git.example.org", ts)).unwrap();
    }
    land(&events, "o-1");

    let rows = caiu::report::summarize_with_events(&runs, &dir.path().join("none.jsonl"), &events)
        .unwrap();
    let got: Vec<(&str, &str, usize, Option<f64>, f64)> = rows
        .iter()
        .map(|r| {
            (
                r.kind.as_str(),
                r.tier.as_str(),
                r.landed_orders,
                r.cost_per_landed_when_started_here,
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

/// A bound verdict of the order, for the piece `s` and a request of its own.
fn judged(order: &str, verdict: &str, by: &str, ts: u64) -> VerdictEvent {
    let mut event = VerdictEvent::new(verdict, by, ts).unwrap();
    event.order_id = Some(order.to_owned());
    event.slice_id = Some("s".to_owned());
    event.request_id = Some(format!("req-{order}"));
    event.base = Some("1".repeat(40));
    event.tip = Some("2".repeat(40));
    event.maker = Some("maker".to_owned());
    event.session_id = Some(format!("se-{ts}"));
    event
}

/// The factory's report of one attempt: landed, or never.
fn outcome(order: &str, slice: &str, request: &str, landed: bool) -> String {
    let end = if landed {
        r#""landed_commit":"3333333333333333333333333333333333333333""#
    } else {
        r#""not_landed_reason":"the check was red""#
    };
    format!(
        r#"{{"version":1,"event":"outcome","order_id":"{order}","slice_id":"{slice}","request_id":"{request}",{end},"ts":99}}"#
    )
}

/// Append a landed report for `order` to the events file.
fn land(events: &std::path::Path, order: &str) {
    let report = outcome(order, "s", &format!("req-{order}"), true);
    let report = caie::OutcomeEvent::from_report(&report).unwrap();
    caie::record_outcome(events, &report, 99).unwrap();
}

/// One report row: `(kind, attempts, landed when started here, its cost, rounds per piece,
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

    /// The rows as the binary prints them.
    fn json(&self) -> Vec<serde_json::Value> {
        serde_json::from_slice(&self.run().stdout).unwrap()
    }

    fn run(&self) -> std::process::Output {
        let out = Command::new(env!("CARGO_BIN_EXE_caiu"))
            .args(["report", "--json"])
            .current_dir(self.0.path())
            .output()
            .expect("caiu report runs");
        assert!(
            out.status.success(),
            "{}",
            String::from_utf8_lossy(&out.stderr)
        );
        out
    }

    /// The report's rows and standard error.
    fn report(&self) -> (Vec<Row>, String) {
        let stderr = String::from_utf8(self.run().stderr).unwrap();
        let rows = self.json();
        let count = |r: &serde_json::Value, name: &str| r[name].as_u64().unwrap();
        let rows = rows
            .iter()
            .map(|r| {
                (
                    r["kind"].as_str().unwrap().to_owned(),
                    count(r, "attempts"),
                    count(r, "landed_when_started_here"),
                    r["cost_per_landed_when_started_here"].as_f64(),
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

/// A verdict line: bound to a commit range when it names a request, else from before the
/// request ids and bound to nothing.
fn verdict(order: &str, verdict: &str, ts: u64, request: &str) -> String {
    let bound = if request.is_empty() {
        String::new()
    } else {
        format!(
            r#""request_id":"{request}","base":"{}","tip":"{}","maker":"maker","session_id":"se-{ts}","#,
            "1".repeat(40),
            "2".repeat(40)
        )
    };
    format!(r#"{{"order_id":"{order}",{bound}"verdict":"{verdict}","by":"rev","ts":{ts}}}"#)
}

/// A verdict that names its request but no commit range.
fn unbound_verdict(order: &str, slice: &str, word: &str, ts: u64, request: &str) -> String {
    format!(
        r#"{{"order_id":"{order}","slice_id":"{slice}","request_id":"{request}","verdict":"{word}","by":"rev","ts":{ts}}}"#
    )
}

/// A verdict of a job: it names its slice as well.
fn job_verdict(order: &str, slice: &str, word: &str, ts: u64, request: &str) -> String {
    verdict(order, word, ts, request).replacen('{', &format!(r#"{{"slice_id":"{slice}","#), 1)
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
            job_verdict("o-1", "s-1", "FIX", 10, "req-1"),
            job_verdict("o-1", "s-1", "LAND", 20, "req-3"),
            outcome("o-1", "s-1", "req-3", true),
        ],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(rows, [row("act", 3, 1, Some(7.0), 2.0, (0, 0))], "{stderr}");
    assert!(stderr.is_empty(), "{stderr}");
}

#[test]
fn the_cost_of_a_piece_goes_to_the_offer_it_was_started_with() {
    let journal = Journal::new(
        &[
            // cheap starts, is refused, dear repairs it; a later attempt nobody judged
            run("cheap", ("o-1", "s-1", "req-1"), &passed(1)),
            run("dear", ("o-1", "s-1", "req-2"), &passed(8)),
            run("late", ("o-1", "s-1", "req-3"), &passed(16)),
        ],
        &[
            verdict("o-1", "FIX", 10, "req-1"),
            verdict("o-1", "LAND", 20, "req-2"),
            outcome("o-1", "s-1", "req-2", true),
        ],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(
        rows,
        [
            row("cheap", 1, 1, Some(25.0), 2.0, (0, 0)),
            row("dear", 1, 0, None, 0.0, (0, 0)),
            row("late", 1, 0, None, 0.0, (0, 0)),
        ],
        "{stderr}"
    );
    // Who landed it stays visible, and so does what each row's own runs cost.
    let own: Vec<(u64, f64)> = journal
        .json()
        .iter()
        .map(|r| {
            (
                r["landed_orders"].as_u64().unwrap(),
                r["total_cost"].as_f64().unwrap(),
            )
        })
        .collect();
    assert_eq!(own, [(0, 1.0), (1, 8.0), (0, 16.0)]);
}

#[test]
fn the_first_build_attempt_is_the_earliest_one_that_started() {
    let journal = Journal::new(
        &[
            run(
                "missing",
                ("o-1", "s-1", "req-0"),
                r#""ts":1,"pass":false,"error":{"kind":"start_failed"}"#,
            ),
            run(
                "check",
                ("o-1", "s-1", "req-9"),
                &format!(r#""ts":2,"step":"check",{}"#, passed(1)),
            ),
            // written after the second one: it took longer
            run(
                "second",
                ("o-1", "s-1", "req-2"),
                &format!(r#""ts":4,{}"#, passed(2)),
            ),
            run(
                "first",
                ("o-1", "s-1", "req-1"),
                &format!(r#""ts":3,{}"#, failed(4)),
            ),
        ],
        &[
            verdict("o-1", "LAND", 10, "req-2"),
            outcome("o-1", "s-1", "req-2", true),
        ],
    );
    let started: Vec<(String, u64, Option<f64>)> = journal
        .json()
        .iter()
        .map(|r| {
            (
                r["kind"].as_str().unwrap().to_owned(),
                r["pieces_started_here"].as_u64().unwrap(),
                r["cost_per_landed_when_started_here"].as_f64(),
            )
        })
        .collect();
    assert_eq!(
        started,
        [
            ("check".to_owned(), 0, None),
            ("first".to_owned(), 1, Some(7.0)),
            ("second".to_owned(), 0, None),
        ]
    );
}

/// `"step":"review","reviews":"…",` before the outcome of a review run.
fn review(of: &str, outcome: &str) -> String {
    format!(r#""step":"review","reviews":"{of}",{outcome}"#)
}

#[test]
fn a_review_run_is_part_of_the_cost_and_also_shown_on_its_own() {
    let built = |outcome: &str| format!(r#""step":"build",{outcome}"#);
    let journal = Journal::new(
        &[
            run("act", ("o-1", "s-1", "req-1"), &built(&passed(1))),
            run(
                "review",
                ("o-1", "s-1", "rev-1"),
                &review("req-1", &passed(10)),
            ),
            run("act", ("o-1", "s-1", "req-2"), &built(&passed(2))),
            // no ids of the piece: the reviewed attempt says which it is
            run("review", ("", "", "rev-2"), &review("req-2", &passed(20))),
        ],
        &[
            job_verdict("o-1", "s-1", "FIX", 10, "req-1"),
            job_verdict("o-1", "s-1", "LAND", 20, "req-2"),
            outcome("o-1", "s-1", "req-2", true),
        ],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(
        rows,
        [
            row("act", 2, 1, Some(33.0), 2.0, (0, 0)),
            row("review", 2, 0, None, 0.0, (0, 0)),
        ],
        "{stderr}"
    );
    assert!(stderr.is_empty(), "{stderr}");
    let json = journal.json();
    assert_eq!(json[0]["review_cost_per_landed_when_started_here"], 30.0);
    assert_eq!(json[0]["runs_without_step"], 0);
    let reviews = [&json[0]["review_runs"], &json[1]["review_runs"]];
    assert_eq!(reviews, [0, 2]);
}

#[test]
fn records_without_a_step_count_as_build_attempts_and_the_report_says_how_many() {
    let journal = Journal::new(
        &[
            run("act", ("o-1", "s-1", "req-1"), &failed(1)),
            run("act", ("o-1", "s-1", "req-2"), &passed(2)),
        ],
        &[
            verdict("o-1", "LAND", 10, "req-2"),
            outcome("o-1", "s-1", "req-2", true),
        ],
    );
    let json = journal.json();
    assert_eq!(json[0]["runs_without_step"], 2);
    assert_eq!(json[0]["cost_per_landed_when_started_here"], 3.0);
    // No review run journaled: no review cost is made up.
    assert!(json[0]["review_cost_per_landed_when_started_here"].is_null());
}

#[test]
fn a_review_of_nothing_that_was_built_is_reported_as_belonging_to_no_piece() {
    let journal = Journal::new(
        &[run(
            "review",
            ("o-1", "s-1", "rev-1"),
            &review("req-9", &passed(1)),
        )],
        &[],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(rows, [row("review", 1, 0, None, 0.0, (0, 0))], "{stderr}");
    assert!(
        stderr.contains("1 review, check or other run(s)"),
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
            outcome("o-1", "s-1", "req-1", true),
            outcome("o-2", "s-1", "req-3", true),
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
            verdict("o-3", "FIX", 30, "req-3"),
            verdict("o-3", "LAND", 40, "req-3"),
            outcome("o-1", "s", "req-1", true),
            outcome("o-2", "s-2", "req-2", true),
            outcome("o-3", "s", "req-3", true),
        ],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(
        rows,
        [
            row("act", 2, 1, Some(3.0), 1.0, (1, 1)),
            row("plan", 1, 1, Some(4.0), 0.0, (0, 0)),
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
            verdict("o-1", "LAND", 10, "req-7"),
            verdict("o-1", "LAND", 20, "req-9"),
            verdict("o-absent", "LAND", 30, "req-8"),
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
        stderr.contains("2 verdict(s) not counted: the order has several pieces"),
        "{stderr}"
    );
    assert!(
        stderr.contains("1 verdict(s) not counted: no build run carries the order"),
        "{stderr}"
    );
}

#[test]
fn an_unfinished_attempt_is_no_attempt_yet_and_leaves_the_cost_of_its_piece_unknown() {
    let journal = Journal::new(
        &[
            run(
                "act",
                ("o-1", "s-1", "req-1"),
                r#""pass":false,"winner":false,"inflight":true"#,
            ),
            run("act", ("o-1", "s-1", "req-2"), &passed(2)),
        ],
        &[
            verdict("o-1", "LAND", 10, "req-2"),
            outcome("o-1", "s-1", "req-2", true),
        ],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(rows, [row("act", 1, 1, None, 1.0, (0, 0))], "{stderr}");
    // no time and no limit on the line: long past any run
    assert_eq!(column(&journal.json(), "runs_unknown")[0].1, 1);
}

#[test]
fn only_an_outcome_proves_a_landing() {
    // Per case: the row, its verdicts and outcomes, then (landed, passed unconfirmed).
    let journal = Journal::new(
        &[
            run("passed", ("o-1", "s-1", "req-1"), &passed(1)),
            run("refused", ("o-2", "s-2", "req-2"), &passed(2)),
            run("overruled", ("o-3", "s-3", "req-3"), &passed(4)),
            run("retried", ("o-4", "s-4", "req-4"), &passed(8)),
            run("retried", ("o-4", "s-4", "req-5"), &passed(16)),
            run("silent", ("o-5", "s-5", "req-6"), &passed(32)),
        ],
        &[
            // a LAND nobody reported anything about
            verdict("o-1", "LAND", 10, "req-1"),
            // a LAND, and the factory says it never landed
            verdict("o-2", "LAND", 20, "req-2"),
            outcome("o-2", "s-2", "req-2", false),
            // the factory landed it, whatever the latest verdict says
            verdict("o-3", "FIX", 30, "req-3"),
            outcome("o-3", "s-3", "req-3", true),
            // the first attempt never landed; nothing is known of the second
            outcome("o-4", "s-4", "req-4", false),
            verdict("o-4", "LAND", 40, "req-5"),
            // landed with no verdict in the journal
            outcome("o-5", "s-5", "req-6", true),
        ],
    );
    let got: Vec<(String, u64, u64, Option<f64>)> = journal
        .json()
        .iter()
        .map(|r| {
            (
                r["kind"].as_str().unwrap().to_owned(),
                r["landed_orders"].as_u64().unwrap(),
                r["passed_unconfirmed_when_started_here"].as_u64().unwrap(),
                r["cost_per_landed_when_started_here"].as_f64(),
            )
        })
        .collect();
    let of = |kind: &str, landed, unconfirmed, cost| (kind.to_owned(), landed, unconfirmed, cost);
    assert_eq!(
        got,
        [
            of("overruled", 1, 0, Some(4.0)),
            of("passed", 0, 1, None),
            of("refused", 0, 0, None),
            of("retried", 0, 1, None),
            of("silent", 1, 0, Some(32.0)),
        ]
    );
}

#[test]
fn nothing_is_dropped_without_being_counted_and_named() {
    let journal = Journal::new(
        &[
            run(
                "act",
                ("o-1", "s-1", "req-1"),
                r#""pass":false,"error":{"kind":"start_failed"}"#,
            ),
            run("act", ("o-2", "s-2", "req-2"), &passed(1)),
        ],
        &[
            verdict("o-1", "LAND", 10, "req-1"),
            verdict("o-7", "LAND", 20, "req-7"),
            verdict("o-2", "LAND", 30, "req-9"),
            outcome("o-1", "s-1", "req-1", true),
            outcome("o-8", "s-8", "req-8", true),
        ],
    );
    let (_, stderr) = journal.report();
    for line in [
        "1 verdict(s) not counted: no build run carries the order",
        "1 verdict(s) not counted: the piece has only runs that never started",
        "1 verdict(s) not counted: the order has several pieces or only other requests",
        "1 outcome(s) not counted: no build run carries the order",
        "1 outcome(s) not counted: the piece has only runs that never started",
    ] {
        assert!(stderr.contains(line), "missing {line:?} in {stderr}");
    }
}

#[test]
fn old_and_broken_run_lines_are_counted_and_the_report_goes_on() {
    let journal = Journal::new(
        &[
            run("act", ("o-1", "", ""), &passed(1)),
            "{not json}".to_owned(),
            r#"{"ts":1,"model":"m1"}"#.to_owned(),
            run("act", ("o-2", "s-2", "req-2"), &passed(2)),
            // a run outside a job has no ids and is not of the old form
            run("act", ("", "", ""), &passed(4)),
        ],
        &[],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(rows, [row("act", 3, 0, None, 0.0, (0, 1))], "{stderr}");
    for part in [
        "runs.jsonl:2: broken line",
        "runs.jsonl:3: broken line",
        "2 broken line(s)",
        "1 run line(s) of the old form",
    ] {
        assert!(stderr.contains(part), "missing {part:?} in {stderr}");
    }
}

/// The factory's report that it gave the slice up.
fn given_up(order: &str, slice: &str, request: &str) -> String {
    outcome(order, slice, request, false).replacen(r#""ts""#, r#""slice_closed":true,"ts""#, 1)
}

/// `name` of every row, by kind.
fn column(rows: &[serde_json::Value], name: &str) -> Vec<(String, serde_json::Value)> {
    rows.iter()
        .map(|r| (r["kind"].as_str().unwrap().to_owned(), r[name].clone()))
        .collect()
}

#[test]
fn closed_pieces_given_up_ones_included_are_paid_by_the_landed_ones() {
    let journal = Journal::new(
        &[
            run("act", ("o-1", "s-1", "req-1"), &passed(1)),
            run("act", ("o-2", "s-2", "req-2"), &failed(9)),
            run("act", ("o-3", "s-3", "req-3"), &failed(100)),
            // nothing this offer started ever landed
            run("plan", ("o-4", "s-4", "req-4"), &failed(9)),
            // a killed attempt: nobody knows what this piece cost
            run(
                "rote",
                ("o-5", "s-5", "req-5"),
                r#""pass":false,"inflight":true"#,
            ),
        ],
        &[
            outcome("o-1", "s-1", "req-1", true),
            given_up("o-2", "s-2", "req-2"),
            // never landed, but nothing says that was the end
            outcome("o-3", "s-3", "req-3", false),
            given_up("o-4", "s-4", "req-4"),
            given_up("o-5", "s-5", "req-5"),
        ],
    );
    let rows = journal.json();
    let act = &rows[0];
    assert_eq!(act["cost_per_landed_when_started_here"], 10.0);
    assert_eq!(act["cost_of_closed_pieces_started_here"], 10.0);
    assert_eq!(act["cost_of_open_pieces_started_here"], 100.0);
    assert_eq!(act["open_pieces_started_here"], 1);
    let plan = &rows[1];
    assert!(plan["cost_per_landed_when_started_here"].is_null());
    assert_eq!(plan["cost_of_closed_pieces_started_here"], 9.0);
    let rote = &rows[2];
    assert!(rote["cost_of_closed_pieces_started_here"].is_null());
    assert_eq!(rote["closed_pieces_cost_unknown_started_here"], 1);
    assert_eq!(rote["open_pieces_cost_unknown_started_here"], 0);
}

#[test]
fn a_later_report_of_the_same_request_says_the_slice_is_closed() {
    let journal = Journal::new(
        &[run("act", ("o-1", "s-1", "req-1"), &failed(3))],
        &[
            outcome("o-1", "s-1", "req-1", false),
            given_up("o-1", "s-1", "req-1"),
        ],
    );
    let rows = journal.json();
    assert_eq!(rows[0]["open_pieces_started_here"], 0);
    assert_eq!(rows[0]["cost_of_closed_pieces_started_here"], 3.0);
}

#[test]
fn a_fix_beside_a_landing_is_marked() {
    let journal = Journal::new(
        &[run("act", ("o-1", "s-1", "req-1"), &passed(1))],
        &[
            job_verdict("o-1", "s-1", "FIX", 10, "req-1"),
            outcome("o-1", "s-1", "req-1", true),
        ],
    );
    let (_, stderr) = journal.report();
    let rows = journal.json();
    assert_eq!(rows[0]["landed_orders"], 1);
    assert_eq!(rows[0]["disagreements_started_here"], 1);
    assert!(stderr.contains("1 piece(s) have a FIX beside"), "{stderr}");
}

#[test]
fn of_two_landings_the_order_of_the_lines_changes_nothing() {
    let runs = [
        run("first", ("o-1", "s-1", "req-1"), &passed(1)),
        run("second", ("o-1", "s-1", "req-2"), &passed(2)),
    ];
    let early = outcome("o-1", "s-1", "req-2", true).replacen(r#""ts":99"#, r#""ts":50"#, 1);
    let late = outcome("o-1", "s-1", "req-1", true);
    let landed = |events: &[String]| column(&Journal::new(&runs, events).json(), "landed_orders");
    let one = landed(&[early.clone(), late.clone()]);
    assert_eq!(one, landed(&[late, early]));
    assert_eq!(one[1], ("second".to_owned(), 1.into()), "{one:?}");
}

#[test]
fn a_review_line_does_not_stand_in_for_a_killed_build_with_the_same_ids() {
    let journal = Journal::new(
        &[
            run(
                "act",
                ("o-1", "s-1", "req-1"),
                r#""step":"build","pass":false,"inflight":true"#,
            ),
            run("act", ("o-1", "s-1", "req-1"), &review("req-1", &passed(5))),
        ],
        &[outcome("o-1", "s-1", "req-1", true)],
    );
    let (_, stderr) = journal.report();
    assert!(!stderr.contains("not counted"), "{stderr}");
    let rows = journal.json();
    // the review is an attempt, the unfinished build beside it is not dropped by it
    assert_eq!(rows[0]["attempts"], 1);
    assert_eq!(rows[0]["runs_unknown"], 1);
    assert_eq!(rows[0]["landed_orders"], 1);
}

#[test]
fn old_and_broken_event_lines_are_counted_and_the_report_goes_on() {
    let journal = Journal::new(
        &[run("act", ("o-1", "", ""), &passed(1))],
        &[
            "{not json}".to_owned(),
            verdict("o-1", "LAND", 10, ""),
            r#"{"version":1,"event":"outcome","landed_commit":"3333333333333333333333333333333333333333"}"#
                .to_owned(),
        ],
    );
    let (rows, stderr) = journal.report();
    // The old verdict is bound to no commit range; the old outcome proves no landing.
    assert_eq!(rows, [row("act", 1, 0, None, 0.0, (0, 1))], "{stderr}");
    assert_eq!(column(&journal.json(), "unbound_verdicts")[0].1, 1);
    for part in [
        "events.jsonl:1: broken line",
        "2 event line(s) from before the three ids",
    ] {
        assert!(stderr.contains(part), "missing {part:?} in {stderr}");
    }
}

#[test]
fn a_verdict_and_an_outcome_say_the_same_in_either_order() {
    let runs = [
        run("refused", ("o-1", "s-1", "req-1"), &passed(1)),
        run("overruled", ("o-2", "s-2", "req-2"), &passed(2)),
    ];
    let mut events = vec![
        job_verdict("o-1", "s-1", "LAND", 10, "req-1"),
        outcome("o-1", "s-1", "req-1", false),
        job_verdict("o-2", "s-2", "FIX", 20, "req-2"),
        outcome("o-2", "s-2", "req-2", true),
    ];
    let said = |events: &[String]| {
        let rows = Journal::new(&runs, events).json();
        [
            "landed_orders",
            "passed_unconfirmed_when_started_here",
            "disagreements_started_here",
        ]
        .map(|name| column(&rows, name))
    };
    let one = said(&events);
    events.reverse();
    assert_eq!(one, said(&events));
    let [landed, unconfirmed, disagreed] = one;
    let of = |overruled: u64, refused: u64| {
        vec![
            ("overruled".to_owned(), overruled.into()),
            ("refused".to_owned(), refused.into()),
        ]
    };
    assert_eq!(landed, of(1, 0));
    assert_eq!(unconfirmed, of(0, 0));
    assert_eq!(disagreed, of(1, 0));
}

#[test]
fn two_attempts_at_a_given_up_piece_are_closed_once_and_both_paid() {
    let journal = Journal::new(
        &[
            run("act", ("o-1", "s-1", "req-1"), &failed(1)),
            run("act", ("o-1", "s-1", "req-2"), &failed(2)),
        ],
        &[
            outcome("o-1", "s-1", "req-1", false),
            given_up("o-1", "s-1", "req-2"),
        ],
    );
    let rows = journal.json();
    assert_eq!(rows[0]["pieces_started_here"], 1);
    assert_eq!(rows[0]["open_pieces_started_here"], 0);
    assert_eq!(rows[0]["cost_of_closed_pieces_started_here"], 3.0);
}

#[test]
fn a_landing_is_never_taken_back_by_a_later_line() {
    let journal = Journal::new(
        &[run("act", ("o-1", "s-1", "req-1"), &passed(1))],
        &[
            outcome("o-1", "s-1", "req-1", true),
            outcome("o-1", "s-1", "req-1", false),
        ],
    );
    let rows = journal.json();
    assert_eq!(rows[0]["landed_orders"], 1);
    assert_eq!(rows[0]["cost_per_landed_when_started_here"], 1.0);
}

#[test]
fn a_broken_last_run_line_without_a_newline_is_named_too() {
    let journal = Journal::new(&[run("act", ("o-1", "s-1", "req-1"), &passed(1))], &[]);
    let runs = journal.0.path().join("runs.jsonl");
    let mut text = std::fs::read_to_string(&runs).unwrap();
    text.push_str(r#"{"ts":9,"mod"#);
    std::fs::write(&runs, text).unwrap();
    let (rows, stderr) = journal.report();
    assert_eq!(rows.len(), 1, "{stderr}");
    assert!(stderr.contains("runs.jsonl:2: broken line"), "{stderr}");
}

#[test]
fn verdicts_and_outcomes_may_lie_in_two_files() {
    let journal = Journal::new(
        &[run("act", ("o-1", "s-1", "req-1"), &passed(1))],
        &[job_verdict("o-1", "s-1", "FIX", 10, "req-1")],
    );
    let dir = journal.0.path();
    let outcomes = dir.join("outcomes.jsonl");
    std::fs::write(
        &outcomes,
        format!("{}\n{{no\n", outcome("o-1", "s-1", "req-1", true)),
    )
    .unwrap();
    let events = dir.join("events.jsonl");
    let summary = caiu::report::summarize_sources(
        &dir.join("runs.jsonl"),
        &dir.join("none.jsonl"),
        &[&events, &outcomes, &events],
    )
    .unwrap();
    let row = &summary.rows[0];
    assert_eq!(
        (
            row.landed_orders,
            row.disagreements_started_here,
            row.review_rounds_per_order
        ),
        (1, 1, 1.0)
    );
    assert_eq!(summary.broken_lines.len(), 1);
    assert_eq!(
        (&summary.broken_lines[0].path, summary.broken_lines[0].line),
        (&outcomes, 2)
    );
}

#[test]
fn unknown_costs_mark_the_figure_and_take_it_away_when_they_are_the_most() {
    let killed = r#""pass":false,"inflight":true"#;
    // Per row: one landed piece at 2, then this many given-up pieces of unknown cost.
    let mut runs = Vec::new();
    let mut events = Vec::new();
    for (kind, unknown) in [("none", 0), ("one", 1), ("two", 2)] {
        let order = format!("o-{kind}");
        let request = format!("req-{kind}");
        runs.push(run(kind, (&order, "s-0", &request), &passed(2)));
        events.push(outcome(&order, "s-0", &request, true));
        for n in 1..=unknown {
            let (slice, request) = (format!("s-{n}"), format!("req-{kind}-{n}"));
            runs.push(run(kind, (&order, &slice, &request), killed));
            events.push(given_up(&order, &slice, &request));
        }
    }
    let journal = Journal::new(&runs, &events);
    let rows = journal.json();
    let of = |name: &str| column(&rows, name);
    let kinds = |a: serde_json::Value, b: serde_json::Value, c: serde_json::Value| {
        vec![
            ("none".to_owned(), a),
            ("one".to_owned(), b),
            ("two".to_owned(), c),
        ]
    };
    assert_eq!(
        of("cost_per_landed_when_started_here"),
        kinds(2.0.into(), 2.0.into(), serde_json::Value::Null)
    );
    assert_eq!(
        of("cost_per_landed_when_started_here_incomplete"),
        kinds(false.into(), true.into(), true.into())
    );
    let text = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .arg("report")
        .current_dir(journal.0.path())
        .output()
        .unwrap();
    let text = String::from_utf8(text.stdout).unwrap();
    assert!(text.contains("2.0000 (incomplete, 1 left out)"), "{text}");
    assert!(text.contains("- (incomplete, 2 left out)"), "{text}");
}

#[test]
fn two_landings_with_different_commits_are_one_piece_with_a_warning() {
    let journal = Journal::new(
        &[run("act", ("o-1", "s-1", "req-1"), &passed(1))],
        &[
            outcome("o-1", "s-1", "req-1", true),
            outcome("o-1", "s-1", "req-1", true).replace("3333", "4444"),
        ],
    );
    let (rows, stderr) = journal.report();
    assert_eq!(rows, [row("act", 1, 1, Some(1.0), 0.0, (0, 0))], "{stderr}");
    assert!(
        stderr.contains("1 request(s) have landings with different commits"),
        "{stderr}"
    );
}

#[test]
fn the_command_reads_outcomes_from_their_own_file() {
    let journal = Journal::new(&[run("act", ("o-1", "s-1", "req-1"), &passed(1))], &[]);
    let outcomes = outcome("o-1", "s-1", "req-1", true);
    std::fs::write(journal.0.path().join("out.jsonl"), outcomes).unwrap();
    let out = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .args(["report", "--json", "--outcomes", "out.jsonl"])
        .current_dir(journal.0.path())
        .output()
        .unwrap();
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows[0]["landed_orders"], 1);
}

#[test]
fn an_unbound_verdict_is_counted_apart_and_nowhere_else() {
    let marked = outcome("o-2", "s-2", "req-2", true).replacen('{', r#"{"disagreement":true,"#, 1);
    let journal = Journal::new(
        &[
            run("passed", ("o-1", "s-1", "req-1"), &passed(1)),
            run("landed", ("o-2", "s-2", "req-2"), &passed(2)),
        ],
        &[
            unbound_verdict("o-1", "s-1", "LAND", 10, "req-1"),
            // beside a landing: with a bound FIX this would be a disagreement
            unbound_verdict("o-2", "s-2", "FIX", 20, "req-2"),
            marked,
            unbound_verdict("o-9", "s-9", "FIX", 30, "req-9"),
        ],
    );
    let rows = journal.json();
    for (name, landed, passed) in [
        ("unbound_verdicts", 1, 1),
        ("passed_unconfirmed_when_started_here", 0, 0),
        ("disagreements_started_here", 0, 0),
        ("verdicts_by_order_id", 0, 0),
    ] {
        assert_eq!(
            column(&rows, name),
            [
                ("landed".to_owned(), landed.into()),
                ("passed".to_owned(), passed.into()),
            ],
            "{name}"
        );
    }
    for row in &rows {
        assert_eq!(row["review_rounds_per_order"], 0.0, "{row}");
    }
    let stderr = String::from_utf8(journal.run().stderr).unwrap();
    assert!(
        stderr.contains("3 verdict(s) bound to no commit range, 1 of them in no row"),
        "{stderr}"
    );
    assert!(!stderr.contains("not counted"), "{stderr}");
}

#[test]
fn an_attempt_that_did_not_land_counts_once_in_its_own_row() {
    let journal = Journal::new(
        &[
            run("first", ("o-1", "s-1", "req-1"), &failed(1)),
            run("second", ("o-1", "s-1", "req-2"), &passed(2)),
        ],
        &[
            outcome("o-1", "s-1", "req-1", false),
            // the same attempt again, now closing the slice
            given_up("o-1", "s-1", "req-1"),
            outcome("o-1", "s-1", "req-2", true),
            // an attempt no run line names
            outcome("o-1", "s-1", "req-3", false),
        ],
    );
    assert_eq!(
        column(&journal.json(), "never_landed"),
        [
            ("first".to_owned(), 1.into()),
            ("second".to_owned(), 0.into()),
        ]
    );
    let stderr = String::from_utf8(journal.run().stderr).unwrap();
    assert!(
        stderr.contains("1 attempt(s) that did not land are in no row"),
        "{stderr}"
    );
}

#[test]
fn a_named_file_that_is_not_there_is_said_and_one_named_twice_is_read_once() {
    let journal = Journal::new(
        &[run("act", ("o-1", "s-1", "req-1"), &passed(1))],
        &[job_verdict("o-1", "s-1", "LAND", 10, "req-1")],
    );
    let report = |args: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_caiu"))
            .args(["report", "--json"])
            .args(args)
            .current_dir(journal.0.path())
            .output()
            .unwrap();
        assert!(out.status.success(), "{out:?}");
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
        (rows, String::from_utf8(out.stderr).unwrap())
    };

    let (_, stderr) = report(&["--outcomes", "typo.jsonl"]);
    assert!(stderr.contains("typo.jsonl: no such file"), "{stderr}");
    // the default files may be absent without a word
    let (_, stderr) = report(&[]);
    assert!(!stderr.contains("no such file"), "{stderr}");

    for same in [
        ["--outcomes", "./events.jsonl"],
        ["--results", "./runs.jsonl"],
    ] {
        let (rows, _) = report(&same);
        assert_eq!(rows[0]["attempts"], 1, "{same:?}");
        assert_eq!(rows[0]["review_rounds_per_order"], 1.0, "{same:?}");
    }
}

#[test]
fn the_landed_pieces_a_cost_rests_on_are_counted() {
    let journal = Journal::new(
        &[
            run("act", ("o-1", "s-1", "req-1"), &passed(2)),
            run("act", ("o-2", "s-2", "req-2"), &passed(4)),
            run(
                "act",
                ("o-3", "s-3", "req-3"),
                r#""pass":true,"winner":true"#,
            ),
        ],
        &[
            outcome("o-1", "s-1", "req-1", true),
            outcome("o-2", "s-2", "req-2", true),
            outcome("o-3", "s-3", "req-3", true),
        ],
    );
    let rows = journal.json();
    assert_eq!(rows[0]["landed_when_started_here"], 3);
    assert_eq!(rows[0]["costed_landed_when_started_here"], 2);
    assert_eq!(rows[0]["cost_per_landed_when_started_here"], 3.0);
}

#[test]
fn a_finished_job_nobody_judged_is_no_failed_first_attempt() {
    let job = |request: &str, extra: &str| {
        run(
            "act",
            ("o-1", request, request),
            &format!(r#""step":"build","pass":false,"cost":1{extra}"#),
        )
    };
    let skip = |runs: &[String]| {
        let journal = Journal::new(runs, &[]);
        let out = Command::new(env!("CARGO_BIN_EXE_caiu"))
            .args(["skip", "--json", "--all"])
            .current_dir(journal.0.path())
            .output()
            .unwrap();
        let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
        (rows[0].clone(), journal.json().remove(0))
    };

    let (offer, row) = skip(&[job("r-1", ""), job("r-2", ""), job("r-3", "")]);
    assert_eq!(
        (&offer["first_attempts"], &offer["skip"]),
        (&0.into(), &false.into())
    );
    assert_eq!(row["runs_not_judged"], 3);
    assert_eq!(row["attempts"], 3);
    assert_eq!(row["total_cost"], 3.0);
    assert_eq!(row["first_attempts"], 0);
    assert!(row["first_pass_rate"].is_null(), "{row}");

    // a gate and an error are judgements; a run that has not finished is none
    let (offer, row) = skip(&[
        job("r-1", r#","gate":"fail""#),
        job("r-2", r#","error":{"kind":"timed_out"}"#),
        job("r-3", ""),
        job("r-4", r#","inflight":true"#),
    ]);
    assert_eq!(offer["first_attempts"], 2);
    assert_eq!(row["first_attempts"], 2);
    assert_eq!(row["runs_not_judged"], 1);
    assert_eq!(row["runs_unknown"], 1);
}

#[test]
fn a_limit_or_a_dead_line_says_nothing_about_the_work() {
    let first = |request: &str, kind: &str| {
        run(
            "act",
            ("o-1", request, request),
            &format!(r#""pass":false,"error":{{"kind":"{kind}"}}"#),
        )
    };
    for kind in [
        "rate_limit",
        "quota_exceeded",
        "payment_required",
        "auth_error",
        "network_error",
        "provider_error",
        "killed_by_signal",
        "unsupported",
        "gate_start_failed",
        "a_kind_added_later",
    ] {
        let passed = run("act", ("o-1", "r-1", "r-1"), r#""pass":true"#);
        let journal = Journal::new(&[passed, first("r-2", kind)], &[]);
        let row = journal.json().remove(0);
        assert_eq!(row["first_pass_rate"], 100.0, "{kind}: {row}");
        assert_eq!(row["runs_not_judged"], 1, "{kind}: {row}");
        assert_eq!(row["attempts"], 2, "{kind}: {row}");
    }
    for kind in [
        "gate_failed",
        "gate_timed_out",
        "timed_out",
        "harness_error",
        "non_zero_exit",
        "cut_off",
        "refused",
        "empty",
        "unparsable",
    ] {
        let passed = run("act", ("o-1", "r-1", "r-1"), r#""pass":true"#);
        let journal = Journal::new(&[passed, first("r-2", kind)], &[]);
        let row = journal.json().remove(0);
        assert_eq!(row["first_pass_rate"], 50.0, "{kind}: {row}");
        assert_eq!(row["runs_not_judged"], 0, "{kind}: {row}");
    }
}

#[test]
fn a_run_without_an_end_is_running_within_its_limit_and_unknown_past_it() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let open = |request: &str, age: u64, limit: &str| {
        run(
            "act",
            ("o-1", request, request),
            &format!(r#""ts":{},"pass":false,"inflight":true{limit}"#, now - age),
        )
    };
    let start_failed = r#""pass":false,"error":{"kind":"start_failed"}"#;
    let journal = Journal::new(
        &[
            open("r-1", 100, r#","time_limit_secs":900"#),
            open("r-2", 1000, r#","time_limit_secs":900"#),
            open("r-3", 100, ""),
            open("r-4", 90_000, ""),
            // a start that failed after its intent line: ended, neither of the two
            open("r-5", 1000, r#","time_limit_secs":900"#),
            run("act", ("o-1", "r-5", "r-5"), start_failed),
        ],
        &[],
    );
    let rows = journal.json();
    assert_eq!(rows[0]["runs_in_flight"], 2, "{rows:?}");
    assert_eq!(rows[0]["runs_unknown"], 2, "{rows:?}");
    assert_eq!(rows[0]["attempts"], 0);
    assert_eq!(rows[0]["first_attempts"], 0);
    let stderr = String::from_utf8(journal.run().stderr).unwrap();
    assert!(stderr.contains("2 run(s) never ended"), "{stderr}");
}

#[test]
fn a_row_with_no_ended_run_shows_no_rate_and_no_time() {
    let now = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap()
        .as_secs();
    let open = |kind: &str, ts: u64| {
        run(
            kind,
            ("o-1", kind, kind),
            &format!(r#""ts":{ts},"pass":false,"inflight":true"#),
        )
    };
    let journal = Journal::new(&[open("running", now), open("dead", 1)], &[]);
    let out = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .arg("report")
        .current_dir(journal.0.path())
        .output()
        .unwrap();
    let text = String::from_utf8(out.stdout).unwrap();
    for (kind, rate) in [
        ("running", "N/A (in flight)"),
        ("dead", "N/A (never ended)"),
    ] {
        let line = text.lines().find(|line| line.starts_with(kind)).unwrap();
        assert!(line.contains(rate), "{line}");
        assert!(!line.contains("0.0s"), "{line}");
    }
}

/// One build line at piece `(o-1, s)` by the offer `offer`.
fn by(offer: &str, request: &str, extra: &str) -> String {
    format!(
        r#"{{"kind":"act","tier":"fast","offer":"{offer}","order_id":"o-1","slice_id":"s","request_id":"{request}","model":"m","seconds":1.0,{extra}}}"#
    )
}

/// `field` of the row of `offer`.
fn of(journal: &Journal, offer: &str, field: &str) -> serde_json::Value {
    let rows = journal.json();
    let row = rows.iter().find(|r| r["offer"] == offer);
    row.unwrap_or_else(|| panic!("no row {offer}: {rows:?}"))[field].clone()
}

const INTENT: &str = r#""pass":false,"inflight":true,"ts":1"#;

#[test]
fn a_killed_run_is_not_hidden_by_another_run_with_its_ids() {
    let done = r#""pass":true,"cost":1.0"#;
    for (case, lines) in [
        (
            "after a finished one",
            vec![by("a", "r", done), by("a", "r", INTENT)],
        ),
        (
            "before a retry",
            vec![
                by("a", "r", INTENT),
                by("a", "r", INTENT),
                by("a", "r", done),
            ],
        ),
    ] {
        let journal = Journal::new(&lines, &[outcome("o-1", "s", "r", true)]);
        assert_eq!(of(&journal, "a", "runs_unknown"), 1, "{case}");
        assert!(
            of(&journal, "a", "cost_per_landed_when_started_here").is_null(),
            "{case}"
        );
    }
    // Another kind's completion is another run's.
    let other = by("a", "r", done).replace(r#""kind":"act""#, r#""kind":"plan""#);
    let journal = Journal::new(&[by("a", "r", INTENT), other], &[]);
    assert_eq!(
        column(&journal.json(), "runs_unknown")[0],
        ("act".to_owned(), 1.into())
    );
    // The right case: each intent line is ended by its own completion.
    let journal = Journal::new(
        &[
            by("a", "r", INTENT),
            by("a", "r", done),
            by("a", "r", INTENT),
            by("a", "r", done),
        ],
        &[],
    );
    assert_eq!(of(&journal, "a", "runs_unknown"), 0);
    assert_eq!(of(&journal, "a", "attempts"), 2);
}

#[test]
fn a_fallback_that_answered_gets_the_landing_not_the_attempt_that_failed() {
    let timed_out = r#""pass":false,"error":{"kind":"timed_out"}"#;
    let answered = r#""pass":false"#;
    for lines in [
        vec![by("a", "r", timed_out), by("b", "r", answered)],
        vec![by("a", "r", INTENT), by("b", "r", answered)],
        // and a later failure does not take it from the one that answered
        vec![by("b", "r", answered), by("a", "r", timed_out)],
        // nor a later unjudged answer from the winner
        vec![
            by("b", "r", r#""pass":true,"winner":true"#),
            by("a", "r", answered),
        ],
    ] {
        for (landed, field) in [(true, "landed_orders"), (false, "never_landed")] {
            let journal = Journal::new(&lines, &[outcome("o-1", "s", "r", landed)]);
            assert_eq!(of(&journal, "b", field), 1, "{lines:?}");
            assert_eq!(of(&journal, "a", field), 0, "{lines:?}");
        }
    }
}

#[test]
fn a_refused_attempt_is_not_credited_with_a_landing_of_an_unknown_request() {
    let lines = [
        by("a", "r-1", r#""pass":true,"winner":true"#),
        by("b", "r-2", r#""pass":false"#),
    ];
    let journal = Journal::new(
        &lines,
        &[
            job_verdict("o-1", "s", "LAND", 10, "r-1"),
            job_verdict("o-1", "s", "FIX", 20, "r-2"),
            outcome("o-1", "s", "r-9", true),
        ],
    );
    assert_eq!(of(&journal, "a", "landed_orders"), 1);
    assert_eq!(of(&journal, "b", "landed_orders"), 0);

    // Without winner:true, a later FIX must not hide the earlier LAND verdict.
    let unjudged = [
        by("a", "r-1", r#""step":"build","pass":false"#),
        by("b", "r-2", r#""step":"build","pass":false"#),
    ];
    let journal = Journal::new(
        &unjudged,
        &[
            job_verdict("o-1", "s", "LAND", 10, "r-1"),
            job_verdict("o-1", "s", "FIX", 20, "r-2"),
            outcome("o-1", "s", "r-9", true),
        ],
    );
    assert_eq!(of(&journal, "a", "landed_orders"), 1);
    assert_eq!(of(&journal, "b", "landed_orders"), 0);

    // Right case: a later LAND credits that attempt.
    let journal = Journal::new(
        &unjudged,
        &[
            job_verdict("o-1", "s", "LAND", 10, "r-1"),
            job_verdict("o-1", "s", "FIX", 20, "r-2"),
            job_verdict("o-1", "s", "LAND", 30, "r-2"),
            outcome("o-1", "s", "r-9", true),
        ],
    );
    assert_eq!(of(&journal, "a", "landed_orders"), 0);
    assert_eq!(of(&journal, "b", "landed_orders"), 1);
}

#[test]
fn a_run_without_a_time_is_not_the_first_one_of_a_piece() {
    let stamped_a = by("a", "r-1", r#""ts":1000,"pass":false"#);
    let unstamped_b = by("b", "r-2", r#""pass":false"#);
    for lines in [
        [stamped_a.clone(), unstamped_b.clone()],
        [unstamped_b, stamped_a],
    ] {
        let journal = Journal::new(&lines, &[]);
        assert_eq!(of(&journal, "a", "pieces_started_here"), 1, "{lines:?}");
        assert_eq!(of(&journal, "b", "pieces_started_here"), 0, "{lines:?}");
    }

    // Two unstamped runs keep file order; two stamped runs use the earlier timestamp.
    let journal = Journal::new(
        &[
            by("a", "r-1", r#""pass":false"#),
            by("b", "r-2", r#""pass":false"#),
        ],
        &[],
    );
    assert_eq!(of(&journal, "a", "pieces_started_here"), 1);
    assert_eq!(of(&journal, "b", "pieces_started_here"), 0);

    let journal = Journal::new(
        &[
            by("b", "r-2", r#""ts":2000,"pass":false"#),
            by("a", "r-1", r#""ts":1000,"pass":false"#),
        ],
        &[],
    );
    assert_eq!(of(&journal, "a", "pieces_started_here"), 1);
    assert_eq!(of(&journal, "b", "pieces_started_here"), 0);
}

#[test]
fn a_start_failed_or_inflight_winner_does_not_capture_the_piece() {
    let started_a = by("a", "r-1", r#""pass":false"#);
    let bad_winner = r#""winner":true,"error":{"kind":"start_failed"}"#;
    let inflight_winner = r#""pass":false,"inflight":true,"winner":true,"ts":1"#;
    for (label, extra, req) in [
        ("start_failed other req", bad_winner, "r-2"),
        ("start_failed same req", bad_winner, "r-1"),
        ("inflight winner other req", inflight_winner, "r-2"),
        ("inflight winner same req", inflight_winner, "r-1"),
    ] {
        for (landed, field) in [(true, "landed_orders"), (false, "never_landed")] {
            let journal = Journal::new(
                &[started_a.clone(), by("b", req, extra)],
                &[outcome("o-1", "s", "r-1", landed)],
            );
            assert_eq!(of(&journal, "a", field), 1, "{label} {field}");
            assert!(
                journal
                    .json()
                    .iter()
                    .all(|r| r["offer"] != "b" || r[field] == 0),
                "{label} {field}: {:?}",
                journal.json()
            );
        }
    }

    // Right case: a started, finished winner takes the piece.
    for (landed, field) in [(true, "landed_orders"), (false, "never_landed")] {
        let journal = Journal::new(
            &[
                started_a.clone(),
                by("b", "r-1", r#""pass":true,"winner":true"#),
            ],
            &[outcome("o-1", "s", "r-1", landed)],
        );
        assert_eq!(of(&journal, "b", field), 1, "{field}");
        assert_eq!(of(&journal, "a", field), 0, "{field}");
    }
}

#[test]
fn a_dangling_symlink_waits_for_the_targets_lock() {
    let dir = tempfile::tempdir().unwrap();
    let real_dir = dir.path().join("real");
    std::fs::create_dir(&real_dir).unwrap();
    let target = real_dir.join("runs.jsonl");
    let link = dir.path().join("runs.jsonl");
    std::os::unix::fs::symlink(&target, &link).unwrap();

    let lock_path = real_dir.join("runs.jsonl.lock");
    let lock = std::fs::File::create(&lock_path).unwrap();
    lock.lock().unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .args(["report", "--json"])
        .current_dir(dir.path())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(250));
    let line = by("a", "r", r#""pass":true"#);
    std::fs::write(&target, format!("{line}\n")).unwrap();
    lock.unlock().unwrap();
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    assert!(!dir.path().join("runs.jsonl.lock").exists());
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows.len(), 1, "{stderr}");

    // Existing symlink target also waits on the target's lock.
    let (head, rest) = line.split_at(10);
    std::fs::write(&target, head).unwrap();
    lock.lock().unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .args(["report", "--json"])
        .current_dir(dir.path())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(250));
    std::fs::write(&target, format!("{head}{rest}\n")).unwrap();
    lock.unlock().unwrap();
    let out = child.wait_with_output().unwrap();
    let stderr = String::from_utf8_lossy(&out.stderr);
    assert!(out.status.success(), "{stderr}");
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows.len(), 1, "{stderr}");
}

#[test]
fn a_landing_without_a_time_is_not_the_earliest_one() {
    let lines = [
        by("a", "r-1", r#""pass":true"#),
        by("b", "r-2", r#""pass":true"#),
    ];
    let unstamped = outcome("o-1", "s", "r-2", true).replace(r#","ts":99"#, "");
    let journal = Journal::new(&lines, &[unstamped, outcome("o-1", "s", "r-1", true)]);
    assert_eq!(of(&journal, "a", "landed_orders"), 1);
    assert_eq!(of(&journal, "b", "landed_orders"), 0);
}

#[test]
fn a_review_of_a_piece_that_never_started_is_said_to_be_in_no_piece() {
    let journal = Journal::new(
        &[
            by("a", "r", r#""pass":false,"error":{"kind":"start_failed"}"#),
            by(
                "rev",
                "x",
                r#""pass":true,"step":"review","reviews":"r","cost":5.0"#,
            ),
        ],
        &[],
    );
    let stderr = String::from_utf8(journal.run().stderr).unwrap();
    assert!(
        stderr.contains("1 review, check or other run(s)"),
        "{stderr}"
    );
}

#[test]
fn an_unreported_time_or_an_impossible_cost_is_unknown() {
    let journal = Journal::new(
        &[
            by("open", "r-1", INTENT),
            by("minus", "r-2", r#""pass":true,"winner":true,"cost":-1.0"#),
        ],
        &[outcome("o-1", "s", "r-2", true)],
    );
    assert!(of(&journal, "open", "median_seconds").is_null());
    assert_eq!(of(&journal, "minus", "median_seconds"), 1.0);
    assert!(of(&journal, "minus", "total_cost").is_null());
    assert!(of(&journal, "minus", "cost_per_passed_gate").is_null());
}

#[test]
fn the_report_waits_for_a_writer_to_finish_its_line() {
    let line = by("a", "r", r#""pass":true"#);
    let (head, rest) = line.split_at(10);
    let journal = Journal::new(&[], &[]);
    let runs = journal.0.path().join("runs.jsonl");
    std::fs::write(&runs, head).unwrap();
    let lock = std::fs::File::create(journal.0.path().join("runs.jsonl.lock")).unwrap();
    lock.lock().unwrap();
    let child = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .args(["report", "--json"])
        .current_dir(journal.0.path())
        .stdout(std::process::Stdio::piped())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .unwrap();
    std::thread::sleep(std::time::Duration::from_millis(500));
    std::fs::write(&runs, format!("{head}{rest}\n")).unwrap();
    lock.unlock().unwrap();
    let out = child.wait_with_output().unwrap();
    let rows: Vec<serde_json::Value> = serde_json::from_slice(&out.stdout).unwrap();
    assert_eq!(rows.len(), 1, "{}", String::from_utf8_lossy(&out.stderr));
}

/// The gate's lines and the runs meet in one table; a line about nobody's request is named.
#[test]
fn judged_says_what_each_model_makes_well() {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(
        dir.path().join("runs.jsonl"),
        concat!(
            r#"{"kind":"act","account":"acc","maker":"mk","model":"m1","request_id":"r-1","attempt":1,"pass":true,"winner":true,"seconds":1.0}"#,
            "\n",
        ),
    )
    .unwrap();
    let gate = "2".repeat(40);
    let line = |digest: &str, request: &str| {
        let line = serde_json::json!({"event": "judged", "version": 1,
            "gate": {"name": "web/gate", "commit": gate}, "judge": "code",
            "piece": {"place": "web", "type": "page", "digest": format!("sha256:{}", digest.repeat(64))},
            "result": "passed", "request_id": request});
        caie::JudgedEvent::from_value(line).unwrap()
    };
    let events = dir.path().join("events.jsonl");
    caie::record_judged(&events, &[line("a", "r-1"), line("b", "r-9")], 1).unwrap();
    let judged = |json: &[&str]| {
        let out = Command::new(env!("CARGO_BIN_EXE_caiu"))
            .current_dir(dir.path())
            .arg("judged")
            .args(json)
            .output()
            .unwrap();
        assert!(out.status.success());
        let [stdout, stderr] = [out.stdout, out.stderr].map(|o| String::from_utf8(o).unwrap());
        (stdout, stderr)
    };
    let (table, said) = judged(&[]);
    assert!(table.contains("web page  -    m1       1 of 1"), "{table}");
    assert!(table.contains("web page  -    unknown  1 of 1"), "{table}");
    assert!(said.contains("1 judged line(s) name a request that no run has"));
    let rows: serde_json::Value = serde_json::from_str(&judged(&["--json"]).0).unwrap();
    assert_eq!(rows[1]["model"], "m1");
    assert_eq!(rows[1]["type"], "page");
}
