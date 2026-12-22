use std::env;
use std::io::{self, IsTerminal, Write};
use std::process;
use std::time::Instant;

use data_authenticator::{
    analyze_csv_with, analyze_reader_with, calculate_stats, check_join, count_records_with,
    delimiter_name, ensure_different_files, error_to_json, fix_csv_with, fix_hint, fix_to_json,
    join_to_json, key_candidates, parse_delimiter, profile_table, profile_to_json, redact_report,
    report_to_json_with, stats_to_json, write_join, write_report, write_stats, Calculation, Issue,
    IssueKind, JoinOptions, Options, StatsOptions, Table, UniqueKey, ValidationReport, VERSION,
};

fn print_usage() {
    println!(
        r#"DATA AUTHENTICATOR v{version}
Local-first, privacy-conscious CSV quality gatekeeper for AI agents.

USAGE:
  data-authenticator <COMMAND> [ARGS] [OPTIONS]

COMMANDS:
  validate <file.csv | -> [--all] [--json] [--redact] [--limit N]
      Validate a CSV file or read CSV data from stdin ('-').
      --limit N lists only the first N issues; counts still cover the file.
      Prints an interactive menu only when run in a terminal; in pipes,
      scripts and agents it prints every issue and never waits for input.

  fix <input.csv | -> [output.csv] [--dry-run] [--force] [--json]
      Clean the formatting of any CSV and save a separate copy: trims spaces
      and normalizes the columns blood_group and date if they exist.
      An existing output file is only replaced with --force.

  clean <input.csv | -> [output.csv] [--dry-run] [--force] [--json]
      Alias for fix.

  import <file.csv | ->
      Read a CSV file and count records.

  report <file.csv | -> [output.txt] [--redact]
      Save a human-readable quality report.

  profile <file.csv | -> [--json] [--redact] [--decimal-comma]
      Describe any CSV in a few lines: column types, missing values, ranges.
      Text values are never shown; --redact also hides the ranges.

  join <left.csv> <right.csv> --on KEY [-o output.csv] [--type inner|left]
       [--ignore-case] [--force] [--limit N] [--json]
      Combine two CSV files on a shared column (--on LEFT=RIGHT if the names
      differ) and report unmatched and duplicate keys. Without -o it only
      checks.

  stats <file.csv | -> [--group-by COL,COL] [--sum COL] [--avg COL]
        [--min COL] [--max COL] [--hide COL] [--decimal-comma]
        [-o output.csv] [--force] [--limit N] [--json]
      Count rows and calculate values per group.
      --hide replaces the values of a group column with labels.

  context
      Print the tool specification for AI agents.

  help | version

OPTIONS:
  --delimiter <,|;|tab|pipe>   Field delimiter (default: detected from header)
  --has-header                 The first line is a header, although it looks
                               like data (fix, profile, join and stats)
  --json                       Machine-readable output, also for errors
  --unique <id|id+date>        What counts as a duplicate (default: id)
                               (validate and report only)

VALIDATION (validate and report only):
  Required columns:
    patient_id,name,age,blood_group,date

  Rules:
    patient_id: 1-32 letters, numbers, hyphens or underscores
    age:        whole number from 0 to 130
    blood_group: A+, A-, B+, B-, AB+, AB-, O+, O-
    date:       real calendar date in YYYY-MM-DD format; future dates are
                allowed

EXIT CODES:
  0 = valid / success    1 = usage or I/O error    2 = data issues found

EXAMPLES:
  data-authenticator validate patients.csv
  data-authenticator validate patients.csv --all
  data-authenticator validate --json --redact patients.csv
  cat patients.csv | data-authenticator validate - --json --redact
  data-authenticator validate export.csv --unique id+date
  data-authenticator report patients.csv audit.txt --redact
  data-authenticator fix patients.csv patients_fixed.csv --dry-run
  data-authenticator profile any.csv --json
  data-authenticator join patients.csv visits.csv --on patient_id -o joined.csv
  data-authenticator stats joined.csv --group-by blood_group --avg age

PRIVACY:
  Validation runs locally. Redaction pseudonymizes patient IDs in reports.
  Use fictional or properly authorized data only.
  Redaction is not a guarantee of anonymization."#,
        version = VERSION
    );
}

fn print_context() {
    println!(
        r#"TOOL: data-authenticator v{version}
PURPOSE: Check, join and summarize CSV files without reading them into the context.
ANY_CSV: fix, profile, join, stats, import
PATIENT_CSV_ONLY: validate, report
REQUIRED_COLUMNS: patient_id,name,age,blood_group,date
COMMANDS:
  validate <file.csv | -> [--all] [--json] [--redact] [--limit N] [--delimiter D] [--unique id|id+date]
  fix <input.csv | -> [output.csv] [--dry-run] [--force] [--json] [--delimiter D]
  import <file.csv | -> [--delimiter D]
  report <file.csv | -> [output.txt] [--redact] [--delimiter D] [--unique id|id+date]
  profile <file.csv | -> [--json] [--redact] [--decimal-comma]
  join <left.csv> <right.csv> --on KEY|LEFT=RIGHT [-o out.csv] [--type inner|left] [--ignore-case] [--force] [--limit N] [--json]
  stats <file.csv | -> [--group-by A,B] [--sum C] [--avg C] [--min C] [--max C] [--hide COL] [--decimal-comma] [-o out.csv] [--force] [--limit N] [--json]
  context
RULES:
  patient_id: 1-32 chars [A-Za-z0-9_-], unique case-insensitively
  age: integer 0..=130
  blood_group: A+, A-, B+, B-, AB+, AB-, O+, O-
  date: valid calendar date YYYY-MM-DD (leap-year aware)
  delimiter: detected from the header line (comma, semicolon, tab, pipe)
  header: the first line must hold the column names; "Patient ID" = patient_id
  row: spreadsheet row number, header = row 1
EXIT_CODES:
  0 = All records valid / command succeeded
  1 = File I/O, missing column, or invalid CLI argument error
  2 = Validation completed; data quality issues detected
NON_INTERACTIVE:
  The tool never waits for input unless stdin and stdout are terminals.
  Without --json it prints the full issue list when run by an agent.
AGENT_WORKFLOW:
  Unknown file: run profile <file.csv> --json --redact instead of opening it.
  Two files: run join without -o to check the keys, then again with -o.
  Totals: run stats --json; use --hide for group columns that name people.
  join and stats exit 0 with warnings; read "warnings" and "skipped".
  With --json, errors are JSON too: {{"status":"error","error":"..."}}.
  Patient file: run validate <file.csv> --json --redact first.
  If exit code is 2, inspect issue row and field coordinates.
  Use fix only for safe formatting normalization.
  Never assume that a formatting fix resolves a clinical data issue.
PRIVACY:
  Processing is local. ID tokens are pseudonyms, not anonymization.
  Do not send real patient data to an external service."#,
        version = VERSION
    );
}

/// Command-line arguments split into positional values, on/off switches and
/// switches that take a value. Flags may appear before or after the filename.
struct ParsedArgs {
    positional: Vec<String>,
    switches: Vec<String>,
    values: Vec<(String, String)>,
}

impl ParsedArgs {
    fn has(&self, name: &str) -> bool {
        self.switches.iter().any(|switch| switch == name)
    }

    fn value(&self, name: &str) -> Option<&str> {
        self.values
            .iter()
            .find(|(key, _)| key == name)
            .map(|(_, value)| value.as_str())
    }
}

fn parse_args(
    args: &[String],
    switches: &[&str],
    valued: &[&str],
    command: &str,
) -> Result<ParsedArgs, String> {
    let mut parsed = ParsedArgs {
        positional: Vec::new(),
        switches: Vec::new(),
        values: Vec::new(),
    };

    let long_output = "--output".to_string();
    let mut iter = args.iter();

    while let Some(argument) = iter.next() {
        let argument = if argument == "-o" {
            &long_output
        } else {
            argument
        };

        if !argument.starts_with("--") {
            parsed.positional.push(argument.clone());
            continue;
        }

        let (name, inline_value) = match argument.split_once('=') {
            Some((name, value)) => (name, Some(value.to_string())),
            None => (argument.as_str(), None),
        };

        if switches.contains(&name) && inline_value.is_none() {
            parsed.switches.push(name.to_string());
        } else if valued.contains(&name) {
            let value = match inline_value {
                Some(value) => value,
                None => iter
                    .next()
                    .filter(|value| !value.starts_with("--"))
                    .cloned()
                    .ok_or_else(|| format!("Option {name} needs a value."))?,
            };

            parsed.values.push((name.to_string(), value));
        } else {
            return Err(format!("Unknown {command} option: {argument}"));
        }
    }

    Ok(parsed)
}

fn options_from(parsed: &ParsedArgs) -> Result<Options, String> {
    let mut options = Options {
        has_header: parsed.has("--has-header"),
        ..Options::default()
    };

    if let Some(text) = parsed.value("--delimiter") {
        options.delimiter = Some(parse_delimiter(text)?);
    }

    if let Some(text) = parsed.value("--unique") {
        options.unique_key = match text {
            "id" => UniqueKey::Id,
            "id+date" => UniqueKey::IdAndDate,
            other => {
                return Err(format!(
                    "Unsupported --unique value '{other}'. Use: id or id+date"
                ));
            }
        };
    }

    Ok(options)
}

fn print_issues(issues: &[Issue]) {
    if issues.is_empty() {
        println!("No issues found.");
        return;
    }

    let mut sorted = issues.to_vec();
    sorted.sort_by_key(|issue| issue.row);

    let row_width = sorted
        .iter()
        .map(|issue| issue.row.to_string().len())
        .max()
        .unwrap_or(3)
        .max(5);

    let id_width = sorted
        .iter()
        .map(|issue| issue.patient_id.len())
        .max()
        .unwrap_or(10)
        .max(11);

    let problem_width = sorted
        .iter()
        .map(|issue| issue.message.len())
        .max()
        .unwrap_or(20)
        .max(20);

    let action_width = 58;

    println!(
        "\n{:<row_width$} | {:<id_width$} | {:<problem_width$} | HOW TO FIX",
        "Row #",
        "Patient ID",
        "What Needs Attention",
        row_width = row_width,
        id_width = id_width,
        problem_width = problem_width
    );

    println!(
        "{}-+-{}-+-{}-+-{}",
        "-".repeat(row_width),
        "-".repeat(id_width),
        "-".repeat(problem_width),
        "-".repeat(action_width)
    );

    for issue in sorted {
        println!(
            "{:<row_width$} | {:<id_width$} | {:<problem_width$} | {}",
            issue.row,
            issue.patient_id,
            issue.message,
            fix_hint(&issue),
            row_width = row_width,
            id_width = id_width,
            problem_width = problem_width
        );
    }

    println!();
}

fn print_summary(report: &ValidationReport, source: &str, elapsed_us: u128) {
    println!("\n==============================================");
    println!("          DATA AUTHENTICATOR");
    println!("==============================================");
    println!("Source:                       {source}");
    println!("Records scanned:              {}", report.total_records);
    println!("Clean records:                {}", report.clean_records());
    println!("Records needing attention:    {}", report.flagged_records());
    println!("Duplicate patient IDs:        {}", report.duplicate_ids);
    println!("Missing information:          {}", report.missing_values);
    println!("Invalid entries:              {}", report.invalid_values);
    println!("Total issues:                 {}", report.issues.len());
    println!("Execution time:               {elapsed_us} microseconds");
    println!("==============================================");

    if report.issues.is_empty() {
        println!("SUCCESS: All patient records passed validation.");
    } else {
        println!("RESULT: Some records need attention.");
    }

    println!();
}

fn select_issues(report: &ValidationReport, choice: &str) -> Vec<Issue> {
    report
        .issues
        .iter()
        .filter(|issue| match choice {
            "2" => issue.kind == IssueKind::Duplicate,
            "3" => issue.kind == IssueKind::Missing,
            "4" => issue.kind == IssueKind::Invalid,
            _ => true,
        })
        .cloned()
        .collect()
}

fn interactive_menu(report: &ValidationReport) -> Result<(), String> {
    loop {
        println!("Select a view:");
        println!("  [1] Full combined report (all issues)");
        println!("  [2] Duplicate patient IDs only");
        println!("  [3] Missing required values only");
        println!("  [4] Invalid entries only");
        println!("  [5] Save full report to data_quality_report.txt");
        println!("  [0] Exit");
        print!("Choice (0-5): ");

        io::stdout()
            .flush()
            .map_err(|error| format!("Could not display menu: {error}"))?;

        let mut choice = String::new();

        let bytes_read = io::stdin()
            .read_line(&mut choice)
            .map_err(|error| format!("Could not read menu choice: {error}"))?;

        // End of input (Ctrl-D, closed pipe): stop instead of looping forever.
        if bytes_read == 0 {
            println!("\nNo more input; exiting report menu.");
            return Ok(());
        }

        match choice.trim() {
            "0" => {
                println!("Exiting report menu.");
                return Ok(());
            }
            "1" | "2" | "3" | "4" => {
                let issues = select_issues(report, choice.trim());
                print_issues(&issues);
            }
            "5" => match write_report(report, "data_quality_report.txt") {
                Ok(()) => {
                    println!("Report saved to data_quality_report.txt")
                }
                Err(error) => println!("Error: {error}"),
            },
            _ => {
                println!("Invalid choice. Please enter a number from 0 to 5.\n");
            }
        }
    }
}

fn run_validate(args: &[String]) -> Result<u8, String> {
    let parsed = parse_args(
        &args[2..],
        &["--all", "--json", "--redact"],
        &["--delimiter", "--unique", "--limit"],
        "validate",
    )?;

    let path = match parsed.positional.as_slice() {
        [] => {
            return Err("Please provide a CSV filename or '-' for stdin.".to_string());
        }
        [path] => path.as_str(),
        _ => {
            return Err("Usage: data-authenticator validate <file.csv | -> [OPTIONS]".to_string());
        }
    };

    let show_all = parsed.has("--all");
    let json = parsed.has("--json");
    let redact = parsed.has("--redact");
    let options = options_from(&parsed)?;

    let limit = match parsed.value("--limit") {
        Some(text) => Some(
            text.parse::<usize>()
                .map_err(|_| format!("--limit needs a whole number, got '{text}'"))?,
        ),
        None => None,
    };

    let start = Instant::now();

    let report = if path == "-" {
        analyze_reader_with(io::stdin().lock(), &options)?
    } else {
        analyze_csv_with(path, &options)?
    };

    let elapsed_us = start.elapsed().as_micros();

    if json {
        println!(
            "{}",
            report_to_json_with(&report, elapsed_us, redact, limit)
        );
    } else {
        let display_report = if redact {
            redact_report(&report)
        } else {
            report.clone()
        };

        print_summary(&display_report, path, elapsed_us);

        if display_report.issues.is_empty() {
            return Ok(0);
        }

        // Only ask questions when a human is actually there to answer.
        let interactive =
            !show_all && path != "-" && io::stdin().is_terminal() && io::stdout().is_terminal();

        if interactive {
            interactive_menu(&display_report)?;
        } else {
            let shown = limit
                .unwrap_or(display_report.issues.len())
                .min(display_report.issues.len());

            print_issues(&display_report.issues[..shown]);

            if shown < display_report.issues.len() {
                println!(
                    "Showing the first {shown} of {} issues (--limit {shown}).\n",
                    display_report.issues.len()
                );
            }
        }
    }

    if report.issues.is_empty() {
        Ok(0)
    } else {
        Ok(2)
    }
}

fn run_fix(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(
        &args[2..],
        &["--dry-run", "--force", "--json", "--has-header"],
        &["--delimiter"],
        "fix",
    )?;

    let (input, output) = match parsed.positional.as_slice() {
        [] => return Err("Please provide an input CSV filename.".to_string()),
        [input] => (input.as_str(), "patients_fixed.csv"),
        [input, output] => (input.as_str(), output.as_str()),
        _ => return Err("Too many output filenames were provided.".to_string()),
    };

    let dry_run = parsed.has("--dry-run");
    let mut options = options_from(&parsed)?;
    options.force = parsed.has("--force");

    let report = fix_csv_with(input, output, dry_run, &options)?;

    if parsed.has("--json") {
        println!("{}", fix_to_json(&report));
        return Ok(());
    }

    println!("\nDATA AUTHENTICATOR - FIX REPORT");
    println!("--------------------------------");
    println!("Input file:                  {input}");
    println!("Output file:                 {output}");
    println!("Records processed:           {}", report.records_processed);
    println!("Fields trimmed:              {}", report.trimmed_fields);
    println!(
        "Blood groups normalized:     {}",
        report.normalized_blood_groups
    );
    println!("Dates normalized:            {}", report.normalized_dates);
    println!("Total formatting changes:    {}", report.total_changes);

    if report.formula_cells > 0 {
        println!(
            "Cells Excel may run as formulas: {} (kept as they are)",
            report.formula_cells
        );
    }

    if let Some(encoding) = report.converted_from {
        println!("Text encoding:               {encoding} -> UTF-8");
    }

    if dry_run {
        println!("\nDRY RUN: No output file was created.");
    } else {
        println!("\nFormatting cleanup completed.");
        println!("Cleaned copy saved to: {output}");
    }

    println!("The original file was not modified.");
    println!("Invalid or ambiguous clinical values were not guessed.");

    Ok(())
}

fn run_import(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(&args[2..], &[], &["--delimiter"], "import")?;

    let path = match parsed.positional.as_slice() {
        [] => return Err("Please provide a CSV filename.".to_string()),
        [path] => path.as_str(),
        _ => {
            return Err("Usage: data-authenticator import <file.csv>".to_string());
        }
    };

    let total = count_records_with(path, &options_from(&parsed)?)?;

    println!("DATA AUTHENTICATOR");
    println!("Importing: {path}");
    println!("Records found: {total}");
    println!("Import completed. No source file was changed.");

    Ok(())
}

fn run_report(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(
        &args[2..],
        &["--redact"],
        &["--delimiter", "--unique"],
        "report",
    )?;

    let (input, output) = match parsed.positional.as_slice() {
        [] => return Err("Please provide a CSV filename.".to_string()),
        [input] => (input.as_str(), "data_quality_report.txt"),
        [input, output] => (input.as_str(), output.as_str()),
        _ => {
            return Err(
                "Usage: data-authenticator report <file.csv | -> [output.txt] [--redact]"
                    .to_string(),
            );
        }
    };

    if input != "-" {
        ensure_different_files(input, output)?;
    }

    let options = options_from(&parsed)?;
    let report = analyze_csv_with(input, &options)?;

    let report = if parsed.has("--redact") {
        redact_report(&report)
    } else {
        report
    };

    write_report(&report, output)?;

    println!("{}", report.summary());
    println!("Report saved to: {output}");

    Ok(())
}

/// `--limit N`, or the default that keeps answers short.
fn limit_from(parsed: &ParsedArgs, default: usize) -> Result<usize, String> {
    match parsed.value("--limit") {
        Some(text) => text
            .parse()
            .map_err(|_| format!("--limit needs a whole number, got '{text}'")),
        None => Ok(default),
    }
}

/// Split `--group-by a,b` into single column names.
fn column_names(parsed: &ParsedArgs, option: &str) -> Vec<String> {
    parsed
        .values
        .iter()
        .filter(|(name, _)| name == option)
        .flat_map(|(_, value)| value.split(','))
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .collect()
}

/// Print rows with aligned columns.
fn print_table(headers: &[String], rows: &[Vec<String>]) {
    let widths: Vec<usize> = (0..headers.len())
        .map(|column| {
            rows.iter()
                .map(|row| row[column].chars().count())
                .chain([headers[column].chars().count()])
                .max()
                .unwrap_or(0)
        })
        .collect();

    let line = |cells: &[String]| {
        let cells: Vec<String> = cells
            .iter()
            .zip(&widths)
            .map(|(cell, &width)| format!("{cell:<width$}"))
            .collect();

        println!("{}", cells.join(" | ").trim_end());
    };

    line(headers);
    println!(
        "{}",
        widths
            .iter()
            .map(|&w| "-".repeat(w))
            .collect::<Vec<_>>()
            .join("-+-")
    );

    for row in rows {
        line(row);
    }
}

fn run_profile(args: &[String]) -> Result<u8, String> {
    let parsed = parse_args(
        &args[2..],
        &["--json", "--redact", "--decimal-comma", "--has-header"],
        &["--delimiter"],
        "profile",
    )?;

    let [path] = parsed.positional.as_slice() else {
        return Err("Usage: data-authenticator profile <file.csv | -> [OPTIONS]".to_string());
    };

    let redact = parsed.has("--redact");
    let table = Table::open(path, &options_from(&parsed)?)?;
    let columns = profile_table(&table, parsed.has("--decimal-comma"));

    if parsed.has("--json") {
        println!("{}", profile_to_json(&table, &columns, redact));
        return Ok(0);
    }

    println!(
        "{path}: {} records, {} columns, {}-separated\n",
        table.records.len(),
        columns.len(),
        delimiter_name(table.delimiter)
    );

    let headers = [
        "Column", "Type", "Missing", "Distinct", "Misfits", "Min", "Max",
    ]
    .map(String::from);

    let range = |value: &Option<String>| match value {
        Some(value) if !redact => value.clone(),
        _ => "-".to_string(),
    };

    let rows: Vec<Vec<String>> = columns
        .iter()
        .map(|column| {
            vec![
                column.name.clone(),
                column.kind.to_string(),
                column.missing.to_string(),
                column.distinct.to_string(),
                column.misfits.to_string(),
                range(&column.min),
                range(&column.max),
            ]
        })
        .collect();

    print_table(&headers, &rows);

    let keys = key_candidates(&table, &columns);

    if !keys.is_empty() {
        println!(
            "\nUnique in every row (good join keys): {}",
            keys.join(", ")
        );
    }

    if table.empty_rows > 0 {
        println!("Empty rows ignored: {}", table.empty_rows);
    }

    if let Some(first) = table.misaligned_rows.first() {
        println!(
            "WARNING: {} row(s) have more values than the header (first: row {first}).",
            table.misaligned_rows.len()
        );
    }

    Ok(0)
}

fn run_join(args: &[String]) -> Result<u8, String> {
    let parsed = parse_args(
        &args[2..],
        &["--json", "--force", "--ignore-case", "--has-header"],
        &["--on", "--type", "--output", "--limit", "--delimiter"],
        "join",
    )?;

    let [left_path, right_path] = parsed.positional.as_slice() else {
        return Err(
            "Usage: data-authenticator join <left.csv> <right.csv> --on KEY [-o output.csv]"
                .to_string(),
        );
    };

    if left_path == "-" && right_path == "-" {
        return Err("Only one of the two files can come from stdin.".to_string());
    }

    let on = parsed
        .value("--on")
        .ok_or("Option --on is required: the shared column, or LEFT=RIGHT if the names differ.")?;
    let (left_key, right_key) = on.split_once('=').unwrap_or((on, on));

    let options = JoinOptions {
        left_key,
        right_key,
        keep_left: match parsed.value("--type").unwrap_or("inner") {
            "inner" => false,
            "left" => true,
            other => {
                return Err(format!(
                    "Unsupported --type value '{other}'. Use: inner or left"
                ));
            }
        },
        ignore_case: parsed.has("--ignore-case"),
    };

    let limit = limit_from(&parsed, 10)?;
    let output = parsed.value("--output");
    let read_options = options_from(&parsed)?;

    let left = Table::open(left_path, &read_options)?;
    let right = Table::open(right_path, &read_options)?;
    let report = check_join(&left, &right, &options)?;

    if let Some(output) = output {
        write_join(
            &left,
            &right,
            &options,
            output,
            &[left_path, right_path],
            parsed.has("--force"),
        )?;
    }

    if parsed.has("--json") {
        println!("{}", join_to_json(&report, output, limit));
        return Ok(0);
    }

    println!("\nDATA AUTHENTICATOR - JOIN REPORT\n");

    let row = |label: &str, left: usize, right: usize| {
        vec![label.to_string(), left.to_string(), right.to_string()]
    };

    print_table(
        &["", "Left file", "Right file"].map(String::from),
        &[
            row("Records", report.left_records, report.right_records),
            row("Matched", report.left_matched, report.right_matched),
            row(
                "Without a partner",
                report.left_unmatched_rows.len(),
                report.right_unmatched_rows.len(),
            ),
            row(
                "Missing keys",
                report.left_missing_keys,
                report.right_missing_keys,
            ),
            row(
                "Duplicate keys",
                report.left_duplicate_keys,
                report.right_duplicate_keys,
            ),
        ],
    );

    println!();

    for (side, rows) in [
        ("Left", &report.left_unmatched_rows),
        ("Right", &report.right_unmatched_rows),
    ] {
        if !rows.is_empty() && limit > 0 {
            let shown: Vec<String> = rows.iter().take(limit).map(usize::to_string).collect();
            let more = if rows.len() > limit { ", ..." } else { "" };

            println!("{side} rows without a partner: {}{more}", shown.join(", "));
        }
    }

    for warning in &report.warnings {
        println!("WARNING: {warning}");
    }

    match output {
        Some(output) => {
            println!("Joined file: {output} ({} records)", report.output_records);
        }
        None => println!(
            "Check only: the join would give {} records. Add -o FILE to save it.",
            report.output_records
        ),
    }

    Ok(0)
}

fn run_stats(args: &[String]) -> Result<u8, String> {
    if args.iter().any(|argument| argument == "--redact") {
        return Err(
            "stats has no --redact. Use --hide COLUMN for group columns with private values."
                .to_string(),
        );
    }

    let parsed = parse_args(
        &args[2..],
        &["--json", "--force", "--decimal-comma", "--has-header"],
        &[
            "--group-by",
            "--sum",
            "--avg",
            "--min",
            "--max",
            "--hide",
            "--output",
            "--limit",
            "--delimiter",
        ],
        "stats",
    )?;

    let [path] = parsed.positional.as_slice() else {
        return Err(
            "Usage: data-authenticator stats <file.csv | -> [--group-by COL] [--sum|--avg|--min|--max COL]"
                .to_string(),
        );
    };

    let mut options = StatsOptions {
        group_by: column_names(&parsed, "--group-by"),
        hide: column_names(&parsed, "--hide"),
        decimal_comma: parsed.has("--decimal-comma"),
        ..StatsOptions::default()
    };

    for calculation in [
        Calculation::Sum,
        Calculation::Avg,
        Calculation::Min,
        Calculation::Max,
    ] {
        let option = format!("--{}", calculation.as_str());

        for name in column_names(&parsed, &option) {
            options.calculations.push((calculation, name));
        }
    }

    let limit = limit_from(&parsed, 50)?;
    let output = parsed.value("--output");
    let table = Table::open(path, &options_from(&parsed)?)?;
    let report = calculate_stats(&table, &options)?;

    if let Some(output) = output {
        write_stats(
            &report,
            &table,
            &options,
            output,
            path,
            parsed.has("--force"),
        )?;
    }

    if parsed.has("--json") {
        println!("{}", stats_to_json(&report, output, limit));
        return Ok(0);
    }

    let rows: Vec<Vec<String>> = report
        .groups
        .iter()
        .take(limit)
        .map(|(key, values)| {
            key.iter()
                .cloned()
                .chain(values.iter().map(|value| value.to_text()))
                .collect()
        })
        .collect();

    println!("{path}: {} records\n", report.records);
    print_table(&report.headers, &rows);
    println!();

    if rows.len() < report.groups.len() {
        println!(
            "Showing {} of {} groups. Use --limit N or -o FILE for more.",
            rows.len(),
            report.groups.len()
        );
    }

    for entry in &report.skipped {
        println!(
            "Left out in '{}': {} missing, {} not usable",
            entry.column, entry.missing, entry.not_usable
        );

        if entry.not_usable > 0 && !options.decimal_comma {
            println!("  (For numbers such as 3,50 add --decimal-comma.)");
        }
    }

    if let Some(output) = output {
        println!("Saved to: {output}");
    }

    Ok(0)
}

fn run() -> Result<u8, String> {
    let args: Vec<String> = env::args().collect();

    if args.len() < 2 {
        print_usage();
        return Ok(0);
    }

    let command = args[1].as_str();

    // `data-authenticator <command> --help` shows the usage text.
    if args.len() > 2 && args[2..].iter().any(|arg| arg == "--help" || arg == "-h") {
        print_usage();
        return Ok(0);
    }

    match command {
        "help" | "--help" | "-h" => {
            print_usage();
            Ok(0)
        }
        "version" | "--version" | "-V" => {
            println!("data-authenticator {VERSION}");
            Ok(0)
        }
        "context" => {
            if args.len() != 2 {
                return Err("Usage: data-authenticator context".to_string());
            }

            print_context();
            Ok(0)
        }
        "validate" => run_validate(&args),
        "fix" | "clean" => {
            run_fix(&args)?;
            Ok(0)
        }
        "import" => {
            run_import(&args)?;
            Ok(0)
        }
        "profile" => run_profile(&args),
        "join" => run_join(&args),
        "stats" => run_stats(&args),
        "report" => {
            run_report(&args)?;
            Ok(0)
        }
        _ => Err(format!(
            "Unknown command: {command}. Run 'data-authenticator help' for usage."
        )),
    }
}

/// Writing to a pipe that the reader already closed (`... | head`) makes
/// `println!` panic. That is normal for command-line tools, so exit quietly.
fn install_broken_pipe_handler() {
    let default_hook = std::panic::take_hook();

    std::panic::set_hook(Box::new(move |info| {
        let message = info
            .payload()
            .downcast_ref::<String>()
            .map(String::as_str)
            .or_else(|| info.payload().downcast_ref::<&str>().copied())
            .unwrap_or("");

        if message.contains("Broken pipe") {
            process::exit(0);
        }

        default_hook(info);
    }));
}

fn main() {
    install_broken_pipe_handler();

    match run() {
        Ok(code) => process::exit(code as i32),
        Err(error) => {
            // An agent that asked for JSON gets JSON, also when it fails.
            if env::args().any(|argument| argument == "--json") {
                println!("{}", error_to_json(&error));
            } else {
                eprintln!("Error: {error}");
            }

            process::exit(1);
        }
    }
}
