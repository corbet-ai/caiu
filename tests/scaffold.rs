use std::process::Command;

#[test]
fn version_output_shape() {
    let output = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .arg("--version")
        .output()
        .expect("caiu binary runs");
    assert!(output.status.success(), "--version must exit 0");
    let stdout = String::from_utf8(output.stdout).expect("--version prints UTF-8");
    assert_eq!(stdout.trim(), format!("caiu {}", env!("CARGO_PKG_VERSION")));
}

#[test]
fn crate_doc_contract_present() {
    let source = std::fs::read_to_string(concat!(env!("CARGO_MANIFEST_DIR"), "/src/lib.rs"))
        .expect("crate source is readable");
    assert!(
        source.contains("one JSON line per attempt"),
        "crate doc must state the journal contract"
    );
    assert!(
        source.contains("never invented"),
        "crate doc must state that token and cost are never invented"
    );
}

#[test]
fn no_args_prints_usage_and_exits_2() {
    let output = Command::new(env!("CARGO_BIN_EXE_caiu"))
        .output()
        .expect("caiu binary runs");
    assert_eq!(output.status.code(), Some(2), "no args must exit 2");
    assert!(output.stdout.is_empty(), "no args must not write to stdout");
    let stderr = String::from_utf8(output.stderr).expect("stderr is UTF-8");
    assert!(
        stderr.contains("Usage:"),
        "no args must print usage to stderr, got: {stderr}"
    );
}
