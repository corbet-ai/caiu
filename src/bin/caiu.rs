use std::path::PathBuf;
use std::process::ExitCode;

use caiu::{report, table};

fn print_usage() {
    eprintln!(
        "Usage:\n  caiu --version\n  caiu report [--runs PATH] [--results PATH] [--events PATH] [--json]"
    );
}

struct ReportArgs {
    runs: PathBuf,
    results: PathBuf,
    events: PathBuf,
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
        json: false,
    };

    while let Some(arg) = args.next() {
        let (flag, inline) = match arg.split_once('=') {
            Some((k, v)) => (k, Some(v)),
            None => (arg.as_str(), None),
        };
        match flag {
            "--runs" => parsed.runs = parse_flag_value(flag, inline, &mut args)?,
            "--results" => parsed.results = parse_flag_value(flag, inline, &mut args)?,
            "--events" => parsed.events = parse_flag_value(flag, inline, &mut args)?,
            "--json" if inline.is_none() => parsed.json = true,
            other => return Err(format!("unknown argument: {other}")),
        }
    }

    Ok(parsed)
}

fn run_report(args: ReportArgs) -> ExitCode {
    let rows = match report::summarize_with_events(&args.runs, &args.results, &args.events) {
        Ok(rows) => rows,
        Err(err) => {
            eprintln!("caiu: {err:#}");
            return ExitCode::from(1);
        }
    };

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
                format!("{:.1}s", r.median_seconds),
                fmt_cost(r.cost_per_passed_gate),
                fmt_cost(r.cost_per_landed_order),
                r.landed_orders.to_string(),
                format!("{:.1}", r.review_rounds_per_order),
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
                "landed",
                "rounds/order",
            ],
            &table_rows
        )
    );
    ExitCode::SUCCESS
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    match args.next().as_deref() {
        Some("--version") if args.next().is_none() => {
            println!("caiu {}", env!("CARGO_PKG_VERSION"));
            ExitCode::SUCCESS
        }
        Some("report") => match parse_report_args(args) {
            Ok(parsed) => run_report(parsed),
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
