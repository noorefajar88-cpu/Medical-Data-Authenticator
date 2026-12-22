//! Tests for `profile`, `join` and `stats`, which work with any CSV file.

use std::fs;
use std::path::PathBuf;
use std::process::Command;

/// A test folder in which the tool can be run.
struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("da_table_{}_{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create test folder");
        Folder(path)
    }

    fn write(&self, name: &str, text: impl AsRef<[u8]>) {
        fs::write(self.0.join(name), text).expect("write test file");
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).expect("read test file")
    }

    /// Run the tool with a command line such as "stats a.csv --json".
    fn run(&self, command: &str) -> (i32, String, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_data-authenticator"))
            .current_dir(&self.0)
            .args(command.split(' '))
            .output()
            .expect("run tool");

        (
            output.status.code().unwrap_or(-1),
            String::from_utf8_lossy(&output.stdout).to_string(),
            String::from_utf8_lossy(&output.stderr).to_string(),
        )
    }

    /// Run a command that must succeed and return its output.
    fn ok(&self, command: &str) -> String {
        let (code, stdout, stderr) = self.run(command);
        assert_eq!(code, 0, "{command}: {stdout}{stderr}");
        stdout
    }
}

fn assert_contains(text: &str, parts: &[&str]) {
    for part in parts {
        assert!(text.contains(part), "missing {part}\nin: {text}");
    }
}

fn shop(name: &str) -> Folder {
    let folder = Folder::new(name);
    folder.write(
        "customers.csv",
        "id,name,city\nC1,Ann,Berlin\nC2,Bob,Passau\nC3,Eve,Berlin\n",
    );
    folder.write(
        "orders.csv",
        "order,customer,amount\n1,C1,10.50\n2,C1,4.50\n3,C2,20\n4,C9,99\n5,,7\n",
    );
    folder
}

#[test]
fn inner_join_combines_files_with_different_key_names() {
    let folder = shop("inner");
    let json = folder.ok("join orders.csv customers.csv --on customer=id -o out.csv --json");

    assert_eq!(
        folder.read("out.csv"),
        "order,customer,amount,name,city\n1,C1,10.50,Ann,Berlin\n2,C1,4.50,Ann,Berlin\n3,C2,20,Bob,Passau\n"
    );
    assert_contains(&json, &[
        "\"status\":\"ok\"",
        "\"output_records\":3",
        "\"left\":{\"records\":5,\"matched\":3,\"unmatched\":2,\"missing_keys\":1,\"duplicate_keys\":1,\"unmatched_rows\":[5,6]}",
        "\"right\":{\"records\":3,\"matched\":2,\"unmatched\":1,\"missing_keys\":0,\"duplicate_keys\":0,\"unmatched_rows\":[4]}",
    ]);
}

#[test]
fn left_join_keeps_rows_without_a_partner() {
    let folder = shop("left");
    folder.ok("join orders.csv customers.csv --on customer=id --type left -o out.csv");
    assert_contains(&folder.read("out.csv"), &["4,C9,99,,\n", "5,,7,,\n"]);
}

#[test]
fn missing_keys_never_match_each_other() {
    let folder = Folder::new("missing");
    folder.write("a.csv", "k,x\n,1\n");
    folder.write("b.csv", "k,y\n,2\n");
    assert_contains(
        &folder.ok("join a.csv b.csv --on k --json"),
        &["\"output_records\":0"],
    );
}

#[test]
fn join_warns_when_sums_would_be_counted_twice() {
    let folder = Folder::new("double");
    folder.write("patients.csv", "id,age\nP1,30\nP1,30\nP2,40\n");
    folder.write("visits.csv", "id,cost\nP1,100\nP2,50\nP2,60\n");
    assert_contains(
        &folder.ok("join patients.csv visits.csv --on id --json"),
        &["\"status\":\"warning\"", "twice"],
    );

    // One patient with many visits is normal and gives no warning.
    folder.write("patients.csv", "id,age\nP1,30\nP2,40\n");
    assert_contains(
        &folder.ok("join patients.csv visits.csv --on id --json"),
        &["\"status\":\"ok\""],
    );
}

#[test]
fn join_points_out_keys_that_differ_only_in_case() {
    let folder = Folder::new("case");
    folder.write("a.csv", "k,x\nP1,1\n");
    folder.write("b.csv", "K,y\np1,2\n");
    assert_contains(
        &folder.ok("join a.csv b.csv --on k --json"),
        &["1 more left row(s) would match with --ignore-case"],
    );
    assert_contains(
        &folder.ok("join a.csv b.csv --on k --ignore-case --json"),
        &["\"output_records\":1"],
    );
}

#[test]
fn joined_columns_with_the_same_name_stay_separate() {
    let folder = Folder::new("names");
    folder.write("a.csv", "id,date,date_right\n1,a,b\n");
    folder.write("b.csv", "id,date\n1,c\n");
    folder.ok("join a.csv b.csv --on id -o out.csv");
    assert_eq!(
        folder.read("out.csv"),
        "id,date,date_right,date_right_right\n1,a,b,c\n"
    );
}

#[test]
fn join_and_stats_protect_existing_files() {
    let folder = shop("protect");
    let before = folder.read("orders.csv");

    for command in [
        "join orders.csv customers.csv --on customer=id -o orders.csv --force",
        "join customers.csv orders.csv --on id=customer -o orders.csv --force",
        "join customers.csv orders.csv --on id=customer -o ./orders.csv",
        "stats orders.csv -o orders.csv --force",
        "stats customers.csv -o orders.csv",
    ] {
        assert_eq!(folder.run(command).0, 1, "{command}");
        assert_eq!(folder.read("orders.csv"), before, "{command}");
    }
}

#[test]
fn join_refuses_an_explosion_of_rows() {
    let folder = Folder::new("explosion");
    folder.write("a.csv", format!("k\n{}", "x\n".repeat(4000)));
    let (code, stdout, _) = folder.run("join a.csv a.csv --on k -o out.csv --json");
    assert_eq!(code, 1);
    assert_contains(&stdout, &["16000000 rows"]);
    assert!(!folder.0.join("out.csv").exists());
}

#[test]
fn stats_calculates_groups_and_reports_what_it_left_out() {
    let folder = Folder::new("stats");
    folder.write("s.csv", "city,amount,day\nBerlin,0.1,2026-01-05\nBerlin,0.2,03.01.2026\nBerlin,abc,\nPassau,-5,2026-02-01\n,,2026-03-01\n");
    let json = folder.ok(
        "stats s.csv --group-by city --sum amount --avg amount --min amount,day --max day --json",
    );

    assert_contains(&json, &[
        "\"fields\":[\"city\",\"count\",\"sum_amount\",\"avg_amount\",\"min_amount\",\"min_day\",\"max_day\"]",
        "[\"Berlin\",3,0.3,0.15,0.1,\"2026-01-03\",\"2026-01-05\"]",
        "[\"Passau\",1,-5,-5,-5,\"2026-02-01\",\"2026-02-01\"]",
        "[\"(missing)\",1,null,null,null,\"2026-03-01\",\"2026-03-01\"]",
        "{\"column\":\"amount\",\"missing\":1,\"not_usable\":1}",
    ]);
}

#[test]
fn german_numbers_are_only_read_when_asked() {
    let folder = Folder::new("comma");
    folder.write("g.csv", "amount\n\"1.234,50\"\n\"0,50\"\n");
    assert_contains(
        &folder.ok("stats g.csv --sum amount --json"),
        &["[2,null]", "\"not_usable\":2"],
    );
    assert_contains(
        &folder.ok("stats g.csv --sum amount --decimal-comma --json"),
        &["[2,1235]", "\"skipped\":[]"],
    );
}

#[test]
fn stats_can_hide_group_values() {
    let folder = shop("hide");
    let json = folder.ok("stats customers.csv --group-by name,city --hide name --json");
    assert_contains(&json, &["name#1", "Berlin"]);
    assert!(!json.contains("Ann") && !json.contains("Eve"));

    // A useless --hide or an unsupported --redact must not look successful.
    assert_eq!(
        folder
            .run("stats customers.csv --group-by city --hide name")
            .0,
        1
    );
    assert_eq!(
        folder.run("stats customers.csv --group-by name --redact").0,
        1
    );
}

#[test]
fn stats_limits_the_answer_but_not_the_file() {
    let folder = Folder::new("limit");
    let rows: String = (0..200).map(|n| format!("g{n}\n")).collect();
    folder.write("l.csv", format!("g\n{rows}"));

    let json = folder.ok("stats l.csv --group-by g --limit 5 -o out.csv --json");
    assert_contains(&json, &["\"groups\":200", "\"truncated\":true"]);
    assert_eq!(
        json.matches("[\"g").count(),
        6,
        "5 groups and the field list"
    );
    assert_eq!(folder.read("out.csv").lines().count(), 201);
}

#[test]
fn profile_describes_a_file_without_showing_text() {
    let folder = Folder::new("profile");
    folder.write("p.csv", "sep=;\nid;name;zip;score;when\n1;Ann;01067;1.5;2026-01-02\n2;Bob;94469;;2026-01-01\n;;;;\n3;Bob;94469;2;2026-01-03\n");
    let json = folder.ok("profile p.csv --json");

    assert_contains(&json, &[
        "\"records\":3,\"empty_rows\":1,\"misaligned_rows\":0,\"delimiter\":\"semicolon\",\"key_candidates\":[\"id\",\"when\"]",
        "[\"id\",\"integer\",0,3,0,\"1\",\"3\"]",
        "[\"name\",\"text\",0,2,0,null,null]",
        "[\"zip\",\"text\",0,2,0,null,null]",
        "[\"score\",\"number\",1,2,0,\"1.5\",\"2\"]",
        "[\"when\",\"date\",0,3,0,\"2026-01-01\",\"2026-01-03\"]",
    ]);
    assert!(!json.contains("Ann"));
    assert!(!folder
        .ok("profile p.csv --json --redact")
        .contains("2026-01"));
}

#[test]
fn shifted_rows_are_refused_or_reported() {
    let folder = Folder::new("shifted");
    folder.write("s.csv", "patient_id,name,age,blood_group,date\nP1,Weber, Anna,30,A+,2020-01-01\n,,,,\nP2,Bob,30,A+,2020-01-01\n");

    assert_contains(
        &folder.ok("profile s.csv --json"),
        &["\"misaligned_rows\":1"],
    );
    assert_contains(
        &folder.run("stats s.csv --avg age --json").1,
        &["\"status\":\"error\"", "row 2"],
    );
    assert_eq!(folder.run("join s.csv s.csv --on patient_id").0, 1);

    // One clear issue per bad row instead of several confusing ones.
    let json = folder.run("validate s.csv --json").1;
    assert_contains(&json, &["\"total_issues\":2,", "6 values", "Empty row"]);

    // fix used to stop here and leave half a file behind.
    folder.ok("fix s.csv out.csv");
    assert_eq!(folder.read("out.csv").lines().count(), 4);
}

#[test]
fn excel_sep_line_is_not_a_row() {
    let folder = Folder::new("sep");
    folder.write(
        "e.csv",
        "sep=;\r\npatient_id;name;age;blood_group;date\r\nP1;Ann;999;A+;2020-01-01\r\n",
    );
    assert_contains(
        &folder.run("validate e.csv --json").1,
        &["\"total_issues\":1,", "\"row\":2,"],
    );
}

#[test]
fn errors_are_json_when_json_was_requested() {
    let folder = shop("errors");

    for command in [
        "validate nofile.csv --json",
        "stats orders.csv --sum price --json",
        "join orders.csv customers.csv --json",
        "stats orders.csv --sum --json",
    ] {
        let (code, stdout, stderr) = folder.run(command);
        assert_eq!(code, 1, "{command}");
        assert_contains(&stdout, &["\"status\":\"error\"", "\"error\":\""]);
        assert!(stderr.is_empty(), "{command}: {stderr}");
    }

    assert_contains(
        &folder.run("stats orders.csv --sum price --json").1,
        &["Available columns: order, customer, amount"],
    );
}
