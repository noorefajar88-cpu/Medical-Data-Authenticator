//! A quote that is never closed must not hide the rows after it.
use data_authenticator::{analyze_reader_with, Options, Table};

const HEADER: &str = "patient_id,name,age,blood_group,date,notes\n";

fn check(rows: &str) -> Result<usize, String> {
    let csv = format!("{HEADER}{rows}");
    let table = Table::from_bytes(csv.clone().into_bytes(), &Options::default());
    let report = analyze_reader_with(csv.as_bytes(), &Options::default());

    // validate and profile/join/stats must agree.
    assert_eq!(table.is_err(), report.is_err());
    report.map(|report| report.total_records)
}

#[test]
fn an_unclosed_quote_is_an_error() {
    let error =
        check("P1,Ann,30,A+,2020-01-01,ok\nP2,Bob,40,A+,2020-01-01,\"note\nP3,Eve,999,C+,bad,x\n")
            .unwrap_err();

    assert!(error.contains("Row 3"), "{error}");
    assert!(!error.contains("Bob"));
}

#[test]
fn a_later_quote_does_not_hide_the_problem() {
    let error = check(
        "P1,Ann,30,A+,2020-01-01,\"note\nP2,Bob,999,C+,bad,x\nP3,Eve,30,A+,2020-01-01,\"fine\"\n",
    )
    .unwrap_err();

    assert!(error.contains("Row 2"), "{error}");
}

#[test]
fn correct_quotes_still_work() {
    let rows = "P1,\"Khan, Ann\",30,A+,2020-01-01,\"line one\nline two\"\n\
                P2,Bob,40,A+,2020-01-01,\"said \"\"hi\"\"\"\n\
                P3,Eve,50,A+,2020-01-01,5\" tall\n";

    assert_eq!(check(rows), Ok(3));
}
