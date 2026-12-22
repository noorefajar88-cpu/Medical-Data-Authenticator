//! Difficult files that happen in real life: Excel exports, blank lines,
//! broken quotes, very large files, and commands that could destroy data.

use std::fs;
use std::path::PathBuf;
use std::process::{Command, Output};

const HEADER: &str = "patient_id,name,age,blood_group,date\n";

/// A fresh, empty folder for one test.
fn folder(name: &str) -> PathBuf {
    let path = std::env::temp_dir().join(format!("da_extreme_{}_{name}", std::process::id()));
    let _ = fs::remove_dir_all(&path);
    fs::create_dir_all(&path).expect("create test folder");
    path
}

fn run(dir: &PathBuf, args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_data-authenticator"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("run binary")
}

fn stdout(output: &Output) -> String {
    String::from_utf8_lossy(&output.stdout).to_string()
}

fn stderr(output: &Output) -> String {
    String::from_utf8_lossy(&output.stderr).to_string()
}

#[test]
fn report_never_overwrites_the_input_or_other_data() {
    let dir = folder("report");
    let csv = format!("{HEADER}P1,Ann,30,A+,2020-01-01\n");
    fs::write(dir.join("a.csv"), &csv).unwrap();
    fs::write(dir.join("b.csv"), &csv).unwrap();

    for output in ["a.csv", "./a.csv", "b.csv"] {
        assert_eq!(
            run(&dir, &["report", "a.csv", output]).status.code(),
            Some(1)
        );
    }

    assert_eq!(fs::read_to_string(dir.join("a.csv")).unwrap(), csv);
    assert_eq!(fs::read_to_string(dir.join("b.csv")).unwrap(), csv);

    // Creating a report and refreshing it later still works.
    for _ in 0..2 {
        assert_eq!(
            run(&dir, &["report", "a.csv", "r.txt"]).status.code(),
            Some(0)
        );
    }
}

#[test]
fn fix_replaces_an_existing_file_only_with_force() {
    let dir = folder("force");
    fs::write(
        dir.join("in.csv"),
        format!("{HEADER}P1,Ann,30,a+,2020-01-01\n"),
    )
    .unwrap();
    fs::write(dir.join("out.csv"), "important").unwrap();

    let refused = run(&dir, &["fix", "in.csv", "out.csv"]);
    assert_eq!(refused.status.code(), Some(1));
    assert!(stderr(&refused).contains("--force"));
    assert_eq!(
        fs::read_to_string(dir.join("out.csv")).unwrap(),
        "important"
    );

    let forced = run(&dir, &["fix", "in.csv", "out.csv", "--force"]);
    assert_eq!(forced.status.code(), Some(0));
    assert!(fs::read_to_string(dir.join("out.csv"))
        .unwrap()
        .contains("A+"));

    // --force must never allow replacing the original.
    let same = run(&dir, &["fix", "in.csv", "in.csv", "--force"]);
    assert_eq!(same.status.code(), Some(1));
}

#[test]
fn row_numbers_match_the_spreadsheet() {
    let dir = folder("rows");
    // Every file has its only problem (age 999) in a known spreadsheet row.
    let cases = [
        ("blank lines", format!("{HEADER}P1,Ann,30,A+,2020-01-01\n\n\nP2,Bob,999,A+,2020-01-01\n"), 5),
        ("windows line ends", format!("{HEADER}\r\n\r\nP2,Bob,999,A+,2020-01-01\r\n"), 4),
        ("blank line before header", format!("\n{HEADER}P2,Bob,999,A+,2020-01-01"), 3),
        ("line break in a name", format!("{HEADER}P1,\"Ann\nWeber\",30,A+,2020-01-01\nP2,Bob,999,A+,2020-01-01\n"), 3),
        ("quotes in a name", format!("{HEADER}P1,\"Ann \"\"Annie\"\"\n\nWeber\",30,A+,2020-01-01\n\nP2,Bob,999,A+,2020-01-01\n"), 4),
        ("inch sign in a name", format!("{HEADER}P1,Ann 5\" tall,30,A+,2020-01-01\n\nP2,Bob,999,A+,2020-01-01\n"), 4),
    ];

    for (name, csv, row) in cases {
        fs::write(dir.join("x.csv"), csv).unwrap();
        let text = stdout(&run(&dir, &["validate", "x.csv", "--json"]));
        assert!(text.contains("\"total_issues\":1,"), "{name}: {text}");
        assert!(text.contains(&format!("\"row\":{row},")), "{name}: {text}");
    }
}

#[test]
fn german_excel_export_can_be_checked_and_fixed() {
    let dir = folder("german");
    // Windows-1252: \xFC is "ü" and \x80 is the euro sign.
    let csv = b"patient_id;name;age;blood_group;date\r\nP1;J\xFCrgen \x80;30;a+;16.10.2026\r\nP2;Ann;31;O-;1.3.2026\r\n";
    fs::write(dir.join("de.csv"), csv).unwrap();

    let checked = run(&dir, &["validate", "de.csv", "--json"]);
    assert_eq!(checked.status.code(), Some(2), "{}", stderr(&checked));

    let fixed = run(&dir, &["fix", "de.csv", "ok.csv"]);
    assert!(stdout(&fixed).contains("Windows-1252 -> UTF-8"));

    let text = fs::read_to_string(dir.join("ok.csv")).unwrap();
    assert!(text.starts_with('\u{feff}'), "Excel needs the BOM");
    assert!(text.contains("P1;Jürgen €;30;A+;2026-10-16"));
    assert!(text.contains("P2;Ann;31;O-;2026-03-01"));

    assert_eq!(run(&dir, &["validate", "ok.csv"]).status.code(), Some(0));
}

#[test]
fn excel_unicode_text_is_supported() {
    let dir = folder("utf16");
    let text = "patient_id\tname\tage\tblood_group\tdate\r\nP1\tZoë\t30\tA+\t2020-01-01\r\n";
    let mut bytes = vec![0xFF, 0xFE];
    bytes.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    fs::write(dir.join("u.txt"), bytes).unwrap();

    assert_eq!(run(&dir, &["validate", "u.txt"]).status.code(), Some(0));
}

#[test]
fn mixed_encodings_are_refused_instead_of_damaged() {
    let dir = folder("mixed");
    let mut bytes = format!("{HEADER}P1,Jürgen,30,A+,2020-01-01\n").into_bytes();
    bytes.extend(b"P2,J\xFCrgen,30,A+,2020-01-01\n");
    fs::write(dir.join("m.csv"), bytes).unwrap();

    let result = run(&dir, &["fix", "m.csv", "out.csv"]);
    assert_eq!(result.status.code(), Some(1));
    assert!(!dir.join("out.csv").exists());
}

#[test]
fn ambiguous_or_impossible_dates_are_not_converted() {
    let dir = folder("dates");
    let rows = "P1,A,1,A+,16.10.26\nP2,B,1,A+,31.02.2026\nP3,C,1,A+,10/11/2026\n";
    fs::write(dir.join("d.csv"), format!("{HEADER}{rows}")).unwrap();

    run(&dir, &["fix", "d.csv", "out.csv"]);
    assert!(fs::read_to_string(dir.join("out.csv"))
        .unwrap()
        .contains(rows));
}

#[test]
fn numbers_with_a_plus_sign_are_invalid() {
    let dir = folder("plus");
    fs::write(
        dir.join("p.csv"),
        format!("{HEADER}P1,Ann,+5,A+,2020-+1-01\n"),
    )
    .unwrap();

    let text = stdout(&run(&dir, &["validate", "p.csv", "--json"]));
    assert!(text.contains("\"invalid_values\":2"), "{text}");
}

#[test]
fn import_respects_the_delimiter_option() {
    let dir = folder("import");
    // The quoted line break is only one record if the delimiter is right.
    fs::write(dir.join("i.csv"), "a,b;c,d\n1;\"x\ny\"\n").unwrap();

    let right = run(&dir, &["import", "i.csv", "--delimiter", ";"]);
    assert!(stdout(&right).contains("Records found: 1"));

    let wrong = run(&dir, &["import", "i.csv", "--delimiter", "banana"]);
    assert_eq!(wrong.status.code(), Some(1));
}

#[test]
fn large_file_keeps_exact_counts_and_rows() {
    let dir = folder("large");
    let mut csv = String::from(HEADER);

    for number in 1..=200_000 {
        let age = if number % 1000 == 0 { 999 } else { 40 };
        csv.push_str(&format!("P{number},Ann Weber,{age},A+,2020-01-01\n"));
    }

    fs::write(dir.join("big.csv"), csv).unwrap();
    let output = run(
        &dir,
        &["validate", "big.csv", "--json", "--redact", "--limit", "1"],
    );
    let text = stdout(&output);

    assert!(text.contains("\"total_records\":200000"));
    assert!(text.contains("\"total_issues\":200,"));
    assert!(text.contains("\"row\":1001,"));
    assert!(text.len() < 1000, "the answer for an agent must stay short");
}
