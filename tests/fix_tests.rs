//! `fix` cleans any CSV file and can answer in JSON.
use std::fs;
use std::path::PathBuf;
use std::process::Command;

struct Folder(PathBuf);

impl Folder {
    fn new(name: &str, csv: &str) -> Self {
        let path = std::env::temp_dir().join(format!("da_fix_{}_{name}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).expect("create test folder");
        fs::write(path.join("in.csv"), csv).expect("write test file");
        Folder(path)
    }

    /// Exit code and standard output.
    fn run(&self, command: &str) -> (Option<i32>, String) {
        let output = Command::new(env!("CARGO_BIN_EXE_data-authenticator"))
            .current_dir(&self.0)
            .args(command.split(' '))
            .output()
            .expect("start tool");

        (
            output.status.code(),
            String::from_utf8_lossy(&output.stdout).to_string(),
        )
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

#[test]
fn fix_cleans_a_file_without_patient_columns() {
    let folder = Folder::new(
        "orders",
        " order_id ,customer,Date,total\n1, Ann ,16.10.2026,5\n2,Bob,2026/10/17, 7\n",
    );

    assert_eq!(folder.run("fix in.csv out.csv").0, Some(0));
    assert_eq!(
        fs::read_to_string(folder.0.join("out.csv")).expect("read output"),
        "order_id,customer,Date,total\n1,Ann,2026-10-16,5\n2,Bob,2026-10-17,7\n"
    );
}

#[test]
fn fix_answers_in_json_without_cell_values() {
    let folder = Folder::new("json", "customer,blood_group\n Ann ,a+\n");
    let (code, output) = folder.run("fix in.csv out.csv --json");

    assert_eq!(code, Some(0));
    assert!(output.contains("\"status\":\"ok\""), "{output}");
    assert!(output.contains("\"output\":\"out.csv\""), "{output}");
    assert!(output.contains("\"total_changes\":2"), "{output}");
    assert!(!output.contains("Ann"));

    let (_, output) = folder.run("fix in.csv other.csv --dry-run --json");
    assert!(output.contains("\"output\":null"), "{output}");
    assert!(!folder.0.join("other.csv").exists());
}

#[test]
fn fix_stops_if_the_header_line_is_missing() {
    let folder = Folder::new("header", "P1, Ann ,2026-10-16\nP2,Bob,2026-10-17\n");

    assert_eq!(folder.run("fix in.csv out.csv").0, Some(1));
    assert!(!folder.0.join("out.csv").exists());
    assert_eq!(folder.run("fix in.csv out.csv --has-header").0, Some(0));
}
