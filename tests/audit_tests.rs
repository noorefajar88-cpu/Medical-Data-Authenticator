//! One test for every problem that the audit of version 0.4.0 found.

use std::fs;
use std::io::Write;
use std::path::PathBuf;
use std::process::{Command, Stdio};

const HEADER: &str = "patient_id,name,age,blood_group,date\n";

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("da_audit_{}_{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create test folder");
        Folder(path)
    }

    fn write(&self, name: &str, text: &str) {
        fs::write(self.0.join(name), text).expect("write test file");
    }

    fn read(&self, name: &str) -> String {
        fs::read_to_string(self.0.join(name)).expect("read test file")
    }

    /// Exit code and everything the tool printed.
    fn run(&self, command: &str, stdin: &str) -> (i32, String) {
        let mut child = Command::new(env!("CARGO_BIN_EXE_data-authenticator"))
            .current_dir(&self.0)
            .args(command.split(' '))
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped())
            .spawn()
            .expect("start tool");

        // The tool may stop before it reads everything.
        let _ = child
            .stdin
            .take()
            .expect("stdin")
            .write_all(stdin.as_bytes());
        let output = child.wait_with_output().expect("tool output");

        let text = format!(
            "{}{}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );

        (output.status.code().unwrap_or(-1), text)
    }
}

#[test]
fn a_missing_header_line_never_reveals_a_patient() {
    let folder = Folder::new("header");
    let rows = [
        "P1,Anna Weber,34,A+,2020-01-01\nP2,Max Muster,40,B+,2020-01-02\n",
        "P001,Anna Weber\nP002,Max Muster\n",
        "Anna Weber;16.10.2026\nMax Muster;17.10.2026\n",
    ];

    for text in rows {
        folder.write("x.csv", text);

        for command in [
            "profile x.csv --json --redact",
            "profile x.csv",
            "stats x.csv --sum age --json",
            "join x.csv x.csv --on id --json",
            "validate x.csv --json",
        ] {
            let (code, output) = folder.run(command, "");
            assert_eq!(code, 1, "{command}: {output}");
            assert!(!output.contains("Anna"), "{command}: {output}");
            assert!(!output.contains("Weber"), "{command}: {output}");
        }
    }
}

#[test]
fn normal_headers_are_accepted() {
    let folder = Folder::new("normal");

    for text in [
        "region,2023,2024\nNorth,1,2\n",
        "q1,q2\n5,4\n",
        "city\nBerlin\n",
        "id2,name\n",
    ] {
        folder.write("x.csv", text);
        let (code, output) = folder.run("profile x.csv", "");
        assert_eq!(code, 0, "{text}: {output}");
    }

    // Unusual but correct headers work when the user confirms them.
    folder.write("x.csv", "name,1,2\nA,5,6\n");
    assert_eq!(folder.run("profile x.csv", "").0, 1);
    assert_eq!(folder.run("profile x.csv --has-header", "").0, 0);
}

#[test]
fn force_never_changes_the_original_through_a_second_name() {
    let folder = Folder::new("link");
    let text = format!("{HEADER}P1,Ann,30,a+,2020-01-01\n");
    folder.write("original.csv", &text);

    for (link, command) in [
        ("a.csv", "fix original.csv a.csv --force"),
        ("b.csv", "stats original.csv -o b.csv --force"),
        (
            "c.csv",
            "join original.csv original.csv --on patient_id -o c.csv --force",
        ),
    ] {
        fs::hard_link(folder.0.join("original.csv"), folder.0.join(link)).expect("create link");
        let (code, output) = folder.run(command, "");
        assert_eq!(code, 0, "{command}: {output}");
        assert_eq!(folder.read("original.csv"), text, "{command}");
        assert_ne!(folder.read(link), text, "{command}");
    }

    // No temporary files are left behind.
    let names = fs::read_dir(&folder.0).expect("list folder").count();
    assert_eq!(names, 4);
}

#[test]
fn a_required_column_must_not_appear_twice() {
    let folder = Folder::new("twice");

    for header in [
        "patient_id,patient_id,name,age,blood_group,date",
        "patient_id,Patient ID,name,age,blood_group,date",
    ] {
        folder.write("x.csv", &format!("{header}\nP1,P2,Ann,30,A+,2020-01-01\n"));
        let (code, output) = folder.run("validate x.csv", "");
        assert_eq!(code, 1, "{output}");
        assert!(output.contains("more than once"), "{output}");
    }
}

#[test]
fn column_names_may_be_written_with_spaces() {
    let folder = Folder::new("names");
    folder.write(
        "x.csv",
        "Patient ID;Name;Age;Blood Group;DATE\nP1;Ann;30;a+;2020-01-01\n",
    );

    assert_eq!(folder.run("validate x.csv", "").0, 0);
    assert_eq!(folder.run("fix x.csv y.csv", "").0, 0);
    assert!(folder.read("y.csv").contains("P1;Ann;30;A+"));

    let (_, output) = folder.run("stats x.csv --group-by blood_group --json", "");
    assert!(output.contains("[\"a+\",1]"), "{output}");
}

#[test]
fn very_small_sums_are_not_shown_as_zero() {
    let folder = Folder::new("small");
    folder.write("x.csv", "v\n0.0000001\n0.0000002\n");
    assert!(folder
        .run("stats x.csv --sum v --json", "")
        .1
        .contains("[2,0.0000003]"));

    // ... but rounding errors are.
    folder.write("x.csv", "v\n0.1\n0.2\n-0.3\n");
    assert!(folder
        .run("stats x.csv --sum v --json", "")
        .1
        .contains("[3,0]"));
}

#[test]
fn convertible_dates_point_to_fix() {
    let folder = Folder::new("hint");
    folder.write(
        "x.csv",
        &format!("{HEADER}P1,Ann,30,A+,16.10.2026\nP2,Bob,30,A+,31.02.2026\n"),
    );
    let output = folder.run("validate x.csv --json", "").1;
    assert_eq!(
        output.matches("Run fix to convert it").count(),
        1,
        "{output}"
    );
}

#[test]
fn fix_reports_cells_that_look_like_formulas() {
    let folder = Folder::new("formula");
    folder.write(
        "x.csv",
        &format!("{HEADER}P1,=HYPERLINK(1),-5,A+,2020-01-01\n"),
    );
    let output = folder.run("fix x.csv y.csv", "").1;
    assert!(output.contains("formulas: 1 "), "{output}");
    assert!(folder.read("y.csv").contains("=HYPERLINK(1)"));
}

#[test]
fn every_file_command_reads_from_a_pipe() {
    let folder = Folder::new("pipe");
    let text = format!("{HEADER}P1,Ann,30,a+,2020-01-01\n");

    assert!(folder.run("import -", &text).1.contains("Records found: 1"));
    assert_eq!(folder.run("report - r.txt", &text).0, 0);
    assert_eq!(folder.run("fix - y.csv", &text).0, 0);
    assert!(folder.read("y.csv").contains("A+"));
}
