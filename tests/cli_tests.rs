use std::io::Write;
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct Run {
    code: Option<i32>,
    stdout: String,
    stderr: String,
}

/// Run the CLI. `stdin` is the text piped in, or `None` for a closed stdin
/// (like an agent or CI job). A run that takes longer than 10 seconds is
/// killed and the test fails, so a hang can never pass silently.
fn run(args: &[&str], stdin: Option<&str>) -> Run {
    let mut child = Command::new(env!("CARGO_BIN_EXE_data-authenticator"))
        .args(args)
        .stdin(if stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .expect("start CLI");

    if let Some(text) = stdin {
        let mut pipe = child.stdin.take().expect("stdin pipe");
        pipe.write_all(text.as_bytes()).expect("write stdin");
    }

    let started = Instant::now();

    loop {
        if child.try_wait().expect("poll child").is_some() {
            break;
        }

        if started.elapsed() > Duration::from_secs(10) {
            let _ = child.kill();
            panic!("CLI hung for more than 10 seconds: {args:?}");
        }

        std::thread::sleep(Duration::from_millis(20));
    }

    let output = child.wait_with_output().expect("collect output");

    Run {
        code: output.status.code(),
        stdout: String::from_utf8_lossy(&output.stdout).to_string(),
        stderr: String::from_utf8_lossy(&output.stderr).to_string(),
    }
}

const HEADER: &str = "patient_id,name,age,blood_group,date\n";

fn temp_path(name: &str) -> std::path::PathBuf {
    std::env::temp_dir().join(format!("da_cli_{}_{name}", std::process::id()))
}

#[test]
fn help_command_displays_usage() {
    let result = run(&["help"], None);

    assert_eq!(result.code, Some(0));
    assert!(result.stdout.contains("DATA AUTHENTICATOR"));
    assert!(result.stdout.contains("validate"));
}

#[test]
fn version_matches_cargo_toml() {
    let result = run(&["--version"], None);

    assert_eq!(result.code, Some(0));
    assert!(result.stdout.contains(env!("CARGO_PKG_VERSION")));
}

#[test]
fn validate_command_reports_sample_rows() {
    let result = run(&["validate", "sample-data/patients.csv", "--all"], None);

    assert_eq!(result.code, Some(2));
    assert!(result.stdout.contains("Records scanned"));
    assert!(result.stdout.contains("Duplicate patient IDs"));
}

#[test]
fn validate_never_hangs_without_a_terminal() {
    // Regression test: with closed stdin and no --all the menu used to
    // repeat forever. It must now print the issues and exit with code 2.
    let result = run(&["validate", "sample-data/patients.csv"], None);

    assert_eq!(result.code, Some(2));
    assert!(result.stdout.contains("HOW TO FIX"));
    assert!(!result.stdout.contains("Select a view"));
}

#[test]
fn flags_may_come_before_the_filename() {
    let result = run(
        &["validate", "--json", "--redact", "sample-data/patients.csv"],
        None,
    );

    assert_eq!(result.code, Some(2));
    assert!(result.stdout.contains("\"status\":\"fail\""));
    assert!(result.stdout.contains("\"redacted\":true"));
    assert!(!result.stdout.contains("P003"));
}

#[test]
fn stdin_with_semicolon_delimiter_is_detected() {
    let csv = "patient_id;name;age;blood_group;date\nP1;Ann;30;A+;2020-01-01\n";
    let result = run(&["validate", "-", "--json"], Some(csv));

    assert_eq!(result.code, Some(0));
    assert!(result.stdout.contains("\"status\":\"pass\""));
}

#[test]
fn unique_key_id_and_date_allows_repeat_visits() {
    let csv = format!("{HEADER}P1,Ann,30,A+,2020-01-01\nP1,Ann,30,A+,2020-02-01\n");

    let default_mode = run(&["validate", "-", "--json"], Some(&csv));
    assert_eq!(default_mode.code, Some(2));

    let by_date = run(
        &["validate", "-", "--json", "--unique", "id+date"],
        Some(&csv),
    );
    assert_eq!(by_date.code, Some(0));
}

#[test]
fn redacted_report_contains_no_raw_patient_ids() {
    let output = temp_path("report.txt");
    let output_text = output.to_string_lossy().to_string();

    let result = run(
        &[
            "report",
            "sample-data/patients.csv",
            &output_text,
            "--redact",
        ],
        None,
    );

    assert_eq!(result.code, Some(0));

    let content = std::fs::read_to_string(&output).expect("read report");
    let _ = std::fs::remove_file(&output);

    assert!(content.contains("ID#1"));
    assert!(!content.contains("P001"));
    assert!(!content.contains("P003"));
}

#[test]
fn bad_usage_exits_with_code_one() {
    assert_eq!(run(&["validate", "x.csv", "--bogus"], None).code, Some(1));
    assert_eq!(run(&["validate"], None).code, Some(1));
    assert_eq!(run(&["nonsense"], None).code, Some(1));

    let missing = run(&["validate", "no_such_file.csv"], None);
    assert_eq!(missing.code, Some(1));
    assert!(missing.stderr.contains("Could not open CSV"));
}

#[test]
fn context_describes_non_interactive_behavior() {
    let result = run(&["context"], None);

    assert_eq!(result.code, Some(0));
    assert!(result.stdout.contains("EXIT_CODES"));
    assert!(result.stdout.contains("NON_INTERACTIVE"));
}

#[test]
fn limit_caps_listed_issues_but_not_the_counts() {
    let result = run(
        &[
            "validate",
            "sample-data/patients.csv",
            "--json",
            "--limit",
            "2",
        ],
        None,
    );

    assert_eq!(result.code, Some(2));
    assert!(result.stdout.contains("\"issues_shown\":2"));
    assert!(result.stdout.contains("\"truncated\":true"));
    assert!(result.stdout.contains("\"total_issues\":7"));
    assert_eq!(result.stdout.matches("\"fix_hint\"").count(), 2);

    let bad = run(
        &["validate", "sample-data/patients.csv", "--limit", "x"],
        None,
    );
    assert_eq!(bad.code, Some(1));
}

#[test]
fn fix_accepts_a_bare_output_filename() {
    // Regression test: "fix in.csv out.csv" (no directory part) used to fail
    // with "Could not resolve output directory ''".
    let dir = temp_path("bare_output_dir");
    std::fs::create_dir_all(&dir).expect("create temp dir");
    std::fs::write(
        dir.join("in.csv"),
        format!("{HEADER} P1 ,Ann,30, a+ ,2024/02/29\n"),
    )
    .expect("write input");

    let output = Command::new(env!("CARGO_BIN_EXE_data-authenticator"))
        .args(["fix", "in.csv", "out.csv"])
        .current_dir(&dir)
        .stdin(Stdio::null())
        .output()
        .expect("run CLI");

    assert_eq!(output.status.code(), Some(0));

    let fixed = std::fs::read_to_string(dir.join("out.csv")).expect("output");
    let _ = std::fs::remove_dir_all(&dir);

    assert!(fixed.contains("P1,Ann,30,A+,2024-02-29"));
}
