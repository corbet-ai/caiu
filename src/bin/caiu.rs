use std::path::PathBuf;
use std::process::ExitCode;

use caiu::{feedback, judged, report, table};
use serde::Serialize;

fn print_usage() {
    eprintln!(
        "Usage:\n  caiu --version\n  caiu report [--runs PATH] [--results PATH] [--events PATH] [--outcomes PATH] [--json]\n  caiu judged [--runs PATH] [--results PATH] [--events PATH] [--json]\n  caiu skip [--runs PATH] [--results PATH] [--json] [--all]"
    );
}

struct ReportArgs {
    runs: PathBuf,
    results: PathBuf,
    events: PathBuf,
    /// Outcomes kept apart from the verdicts.
    outcomes: Option<PathBuf>,
    /// The paths the caller gave.
    named: Vec<PathBuf>,
    json: bool,
}

fn parse_flag_value(
    flag: &str,
    inline: Option<&str>,
    args: &mut impl Iterator<Item = String>,
) -> Result<PathBuf, String> {
    if let Some(val) = inline {
        if val.is_empty() {
            return Err(format!("{flag} requires a path"));
        }
        return Ok(PathBuf::from(val));
    }
    args.next()
        .map(PathBuf::from)
        .ok_or_else(|| format!("{flag} requires a path"))
}

fn parse_report_args(mut args: impl Iterator<Item = String>) -> Result<ReportArgs, String> {
    let mut parsed = ReportArgs {
        runs: PathBuf::from("runs.jsonl"),
        results: PathBuf::from("results.jsonl"),
        events: PathBuf::from("events.jsonl"),
        outcomes: None,
        named: Vec::new(),
        json: false,
    };

    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (arg.as_str(), None),
        };
        match flag {
            "--runs" | "--results" | "--events" | "--outcomes" => {
                let path = parse_flag_value(flag, inline, &mut args)?;
                parsed.named.push(path.clone());
                match flag {
                    "--runs" => parsed.runs = path,
                    "--results" => parsed.results = path,
                    "--events" => parsed.events = path,
                    _ => parsed.outcomes = Some(path),
                }
            }
            "--json" if inline.is_none() => parsed.json = true,
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    Ok(parsed)
}

fn warn_broken(broken: &[report::BrokenLine]) {
    for line in broken {
        eprintln!(
            "caiu: {}:{}: broken line, in no figure: {}",
            line.path.display(),
            line.line,
            line.reason
        );
    }
    if !broken.is_empty() {
        eprintln!("caiu: {} broken line(s)", broken.len());
    }
}

/// A file the caller names and that is not there is read as empty, which must not go unsaid:
/// without its outcomes every landing reads as unconfirmed. The default files may be absent.
fn warn_missing(named: &[PathBuf]) {
    for path in named {
        if !path.exists() {
            eprintln!(
                "caiu: {}: no such file, so nothing is read from it",
                path.display()
            );
        }
    }
}

/// Everything the report left out or took in an old way, on standard error.
fn warn_left_out(summary: &report::Summary) {
    warn_broken(&summary.broken_lines);
    if summary.old_form_runs > 0 {
        eprintln!(
            "caiu: {} run line(s) of the old form (order_id without slice_id and request_id)",
            summary.old_form_runs
        );
    }
    if summary.old_form_events > 0 {
        eprintln!(
            "caiu: {} event line(s) from before the three ids; an old outcome proves no landing",
            summary.old_form_events
        );
    }
    if summary.conflicting_landings > 0 {
        eprintln!(
            "caiu: {} request(s) have landings with different commits; each counts as one landing",
            summary.conflicting_landings
        );
    }
    let unbound: usize = summary
        .rows
        .iter()
        .map(|r| r.unbound_verdicts)
        .sum::<usize>()
        + summary.unbound_verdicts_without_row;
    if unbound > 0 {
        eprintln!(
            "caiu: {unbound} verdict(s) bound to no commit range, {} of them in no row: \
             they are in no other figure",
            summary.unbound_verdicts_without_row
        );
    }
    if summary.never_landed_without_row > 0 {
        eprintln!(
            "caiu: {} attempt(s) that did not land are in no row",
            summary.never_landed_without_row
        );
    }
    let disagreements: usize = summary
        .rows
        .iter()
        .map(|r| r.disagreements_started_here)
        .sum();
    if disagreements > 0 {
        eprintln!("caiu: {disagreements} piece(s) have a FIX beside a LAND or a landing");
    }
    for (what, unjoined) in [
        ("verdict", &summary.unjoined_verdicts),
        ("outcome", &summary.unjoined_outcomes),
    ] {
        for (reason, count) in unjoined {
            eprintln!("caiu: {count} {what}(s) not counted: {reason}");
        }
    }
}

fn run_report(args: ReportArgs) -> ExitCode {
    warn_missing(&args.named);
    let mut events = vec![args.events.as_path()];
    events.extend(args.outcomes.as_deref());
    let summary = match report::summarize_sources(&args.runs, &args.results, &events) {
        Ok(summary) => summary,
        Err(err) => {
            eprintln!("caiu: {err:#}");
            return ExitCode::from(1);
        }
    };

    warn_left_out(&summary);
    if summary.runs_without_piece > 0 {
        eprintln!(
            "caiu: {} review, check or other run(s) belong to no piece with a build attempt; \
             their cost is in no piece",
            summary.runs_without_piece
        );
    }
    let rows = summary.rows;
    let unknown: usize = rows.iter().map(|r| r.runs_unknown).sum();
    if unknown > 0 {
        eprintln!("caiu: {unknown} run(s) never ended and are past their time limit");
    }

    if args.json {
        match serde_json::to_string_pretty(&rows) {
            Ok(out) => {
                println!("{out}");
                return ExitCode::SUCCESS;
            }
            Err(err) => {
                eprintln!("caiu: {err:#}");
                return ExitCode::from(1);
            }
        }
    }

    if rows.is_empty() {
        println!("no runs recorded");
        return ExitCode::SUCCESS;
    }

    let table_rows: Vec<Vec<String>> = rows
        .iter()
        .map(|r| {
            let fp = match r.first_pass_rate {
                Some(pct) => format!("{pct:.0}% ({}/{})", r.first_passes, r.first_attempts),
                None if r.attempts == 0 && r.runs_in_flight > 0 => "N/A (in flight)".into(),
                None if r.attempts == 0 => "N/A (never ended)".into(),
                None if r.runs_not_judged > 0 => "N/A (not judged)".into(),
                None => "N/A (retry only)".into(),
            };
            let fmt_cost = |v: Option<f64>| match v {
                Some(c) => format!("{c:.4}"),
                None => "-".into(),
            };
            vec![
                r.kind.clone(),
                r.tier.clone(),
                r.offer.clone(),
                r.attempts.to_string(),
                fp,
                // no run of the row has ended: there is no time to show
                r.median_seconds
                    .map_or_else(|| "-".into(), |s| format!("{s:.1}s")),
                fmt_cost(r.cost_per_passed_gate),
                if r.cost_per_landed_when_started_here_incomplete {
                    format!(
                        "{} (incomplete, {} left out)",
                        fmt_cost(r.cost_per_landed_when_started_here),
                        r.closed_pieces_cost_unknown_started_here
                    )
                } else {
                    fmt_cost(r.cost_per_landed_when_started_here)
                },
                fmt_cost(r.review_cost_per_landed_when_started_here),
                r.pieces_started_here.to_string(),
                r.landed_when_started_here.to_string(),
                r.costed_landed_when_started_here.to_string(),
                r.open_pieces_started_here.to_string(),
                r.passed_unconfirmed_when_started_here.to_string(),
                fmt_cost(r.cost_of_closed_pieces_started_here),
                fmt_cost(r.cost_of_open_pieces_started_here),
                r.closed_pieces_cost_unknown_started_here.to_string(),
                r.open_pieces_cost_unknown_started_here.to_string(),
                r.disagreements_started_here.to_string(),
                r.landed_orders.to_string(),
                r.never_landed.to_string(),
                format!("{:.1}", r.review_rounds_per_order),
                r.unbound_verdicts.to_string(),
                r.verdicts_by_order_id.to_string(),
                r.pieces_by_order_id.to_string(),
                r.runs_without_step.to_string(),
                r.runs_not_judged.to_string(),
                r.runs_in_flight.to_string(),
                r.runs_unknown.to_string(),
            ]
        })
        .collect();

    print!(
        "{}",
        table::render(
            &[
                "kind",
                "tier",
                "offer",
                "attempts",
                "first-pass",
                "median s",
                "cost/pass",
                "cost/landed",
                "review/landed",
                "started-here",
                "landed-started-here",
                "costed-landed",
                "open",
                "passed-unconfirmed",
                "closed-cost",
                "open-cost",
                "closed-unknown",
                "open-unknown",
                "disagreements",
                "landed",
                "never-landed",
                "rounds/order",
                "unbound-verdicts",
                "verdicts-by-order-id",
                "pieces-by-order-id",
                "no-step",
                "not-judged",
                "in-flight",
                "unknown",
            ],
            &table_rows
        )
    );
    ExitCode::SUCCESS
}

/// Per kind of piece and model: how many pieces the gates let pass.
fn run_judged(args: ReportArgs) -> ExitCode {
    warn_missing(&args.named);
    let mut events = vec![args.events.as_path()];
    events.extend(args.outcomes.as_deref());
    let said = match judged::judged(&args.runs, &args.results, &events) {
        Ok(said) => said,
        Err(err) => {
            eprintln!("caiu: {err:#}");
            return ExitCode::from(1);
        }
    };
    warn_broken(&said.broken_lines);
    if said.unknown_requests > 0 {
        eprintln!(
            "caiu: {} judged line(s) name a request that no run has",
            said.unknown_requests
        );
    }
    if args.json {
        match serde_json::to_string_pretty(&said.rows) {
            Ok(out) => println!("{out}"),
            Err(err) => {
                eprintln!("caiu: {err:#}");
                return ExitCode::from(1);
            }
        }
    } else if said.rows.is_empty() {
        println!("no piece judged");
    } else {
        print!("{}", judged::render(&said.rows));
    }
    ExitCode::SUCCESS
}

struct SkipArgs {
    runs: PathBuf,
    results: PathBuf,
    /// The paths the caller gave.
    named: Vec<PathBuf>,
    json: bool,
    all: bool,
}

fn parse_skip_args(mut args: impl Iterator<Item = String>) -> Result<SkipArgs, String> {
    let mut parsed = SkipArgs {
        runs: PathBuf::from("runs.jsonl"),
        results: PathBuf::from("results.jsonl"),
        named: Vec::new(),
        json: false,
        all: false,
    };

    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (arg.as_str(), None),
        };
        match flag {
            "--runs" | "--results" => {
                let path = parse_flag_value(flag, inline, &mut args)?;
                parsed.named.push(path.clone());
                if flag == "--runs" {
                    parsed.runs = path;
                } else {
                    parsed.results = path;
                }
            }
            "--json" if inline.is_none() => parsed.json = true,
            "--all" if inline.is_none() => parsed.all = true,
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    Ok(parsed)
}

#[derive(Serialize)]
struct SkipJsonRow<'a> {
    #[serde(flatten)]
    feedback: &'a feedback::OfferFeedback,
    skip: bool,
}

fn run_skip(args: SkipArgs) -> ExitCode {
    warn_missing(&args.named);
    let rows = match feedback::feedback_reading(&args.runs, &args.results) {
        Ok((rows, broken)) => {
            warn_broken(&broken);
            rows
        }
        Err(err) => {
            eprintln!("caiu: {err:#}");
            return ExitCode::from(1);
        }
    };

    let selected: Vec<&feedback::OfferFeedback> = rows
        .iter()
        .filter(|r| args.all || r.should_skip())
        .collect();

    if args.json {
        let payload: Vec<SkipJsonRow<'_>> = selected
            .into_iter()
            .map(|r| SkipJsonRow {
                feedback: r,
                skip: r.should_skip(),
            })
            .collect();
        match serde_json::to_string_pretty(&payload) {
            Ok(out) => {
                println!("{out}");
                return ExitCode::SUCCESS;
            }
            Err(err) => {
                eprintln!("caiu: {err:#}");
                return ExitCode::from(1);
            }
        }
    }

    if selected.is_empty() {
        println!("no offers to skip");
        return ExitCode::SUCCESS;
    }

    for r in selected {
        let rate = match r.first_pass_rate {
            Some(pct) => format!("{pct:.0}% ({}/{})", r.first_passes, r.first_attempts),
            None => "N/A".into(),
        };
        if args.all {
            println!(
                "{}  first-pass {}  consecutive failures {}  skip {}",
                r.offer,
                rate,
                r.consecutive_first_attempt_failures,
                r.should_skip()
            );
        } else {
            println!(
                "{}  first-pass {}  consecutive failures {}",
                r.offer, rate, r.consecutive_first_attempt_failures
            );
        }
    }
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--version") if args.next().is_none() => {
            println!("caiu {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some(command @ ("report" | "judged")) => match parse_report_args(args) {
            Ok(parsed) if command == "judged" => run_judged(parsed),
            Ok(parsed) => run_report(parsed),
            Err(msg) => {
                eprintln!("caiu: {msg}");
                print_usage();
                ExitCode::from(2)
            }
        },
        Some("skip") => match parse_skip_args(args) {
            Ok(parsed) => run_skip(parsed),
            Err(msg) => {
                eprintln!("caiu: {msg}");
                print_usage();
                ExitCode::from(2)
            }
        },
        _ => {
            print_usage();
            ExitCode::from(2)
        }
    }
}
