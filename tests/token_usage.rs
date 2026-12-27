//! The shell scripts in `token-usage/`, run on small made-up input.

use std::path::Path;
use std::process::{Command, Output};

/// Run `script` with `args` and only the settings in `env`.
fn script(dir: &Path, name: &str, args: &[&Path], env: &[(&str, &str)]) -> Output {
    let script = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("token-usage")
        .join(name);
    let mut command = Command::new("bash");
    command
        .arg(script)
        .args(args)
        .env("TOKEN_USAGE_SETTINGS", dir.join("no-settings"))
        .env("TOKEN_USAGE_ROOT", dir)
        .env("TOKEN_USAGE_DAY", "2026-01-02");
    for (key, value) in env {
        command.env(key, value);
    }
    command.output().expect("bash runs")
}

fn said(out: &Output) -> (bool, String, String) {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    (out.status.success(), text(&out.stdout), text(&out.stderr))
}

fn message(id: &str, model: &str, output: u32) -> String {
    format!(
        r#"{{"type":"assistant","timestamp":"2026-01-02T03:00:00Z","cwd":"/w","message":{{"id":"{id}","model":"{model}","usage":{{"output_tokens":{output}}}}}}}"#
    ) + "\n"
}

#[test]
fn a_session_counts_each_message_once_at_its_final_usage_per_model() {
    let dir = tempfile::tempdir().unwrap();
    let transcript = dir.path().join("abc.jsonl");
    let text = [
        message("1", "small", 1),
        message("1", "small", 500),
        message("2", "big", 7),
    ]
    .concat();
    std::fs::write(&transcript, &text).unwrap();
    let (ok, out, err) = said(&script(dir.path(), "persess.sh", &[&transcript], &[]));
    assert!(ok, "{err}");
    assert_eq!(
        out,
        "1\tbig\t0\t0\t7\t/w\tabc\n1\tsmall\t0\t0\t500\t/w\tabc\n"
    );

    // A line that cannot be read is an error, not a smaller count.
    std::fs::write(&transcript, text + "{broken\n").unwrap();
    let (ok, out, err) = said(&script(dir.path(), "persess.sh", &[&transcript], &[]));
    assert!(!ok && out.is_empty() && !err.is_empty(), "{out}{err}");
}

#[test]
fn a_failing_setting_command_or_git_log_is_no_zero() {
    let dir = tempfile::tempdir().unwrap();
    let repo = dir.path().join("r");
    let git = |args: &[&str]| {
        let done = Command::new("git")
            .arg("-C")
            .arg(&repo)
            .args(["-c", "user.name=t", "-c", "user.email=t@example.org"])
            .args(args)
            .output()
            .expect("git runs");
        assert!(done.status.success(), "{done:?}");
        String::from_utf8(done.stdout).unwrap().trim().to_owned()
    };
    std::fs::create_dir(&repo).unwrap();
    git(&["init", "-q"]);
    for message in ["one", "two"] {
        git(&["commit", "-q", "--allow-empty", "-m", message]);
    }
    git(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
    let since = [("TOKEN_USAGE_SINCE", "2000-01-01")];

    let (ok, out, err) = said(&script(dir.path(), "loc.sh", &[], &since));
    assert!(ok && out.contains("TOTAL commits 2"), "{out}{err}");

    let failing = [("TOKEN_USAGE_SINCE_COMMAND", "exit 3")];
    let (ok, out, err) = said(&script(dir.path(), "loc.sh", &[], &failing));
    assert!(!ok && !out.contains("TOTAL"), "{out}{err}");

    // The first commit's object is gone: the log stops half way.
    let first = git(&["rev-parse", "HEAD~1"]);
    let object = repo
        .join(".git/objects")
        .join(&first[..2])
        .join(&first[2..]);
    std::fs::remove_file(object).unwrap();
    let (ok, out, err) = said(&script(dir.path(), "loc.sh", &[], &since));
    assert!(!ok && !out.contains("TOTAL"), "{out}{err}");
}
