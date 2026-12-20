use std::env;
use std::io::{self, IsTerminal, Write};
use std::process;
use std::time::Instant;

use data_authenticator::{
    aggregate, analyze_csv_with, count_records, fix_csv_with, fix_hint,
    join_report_to_json, join_report_to_text, join_tables, parse_aggs,
    parse_delimiter, profile_table, profile_to_json, profile_to_text,
    read_table, redact_report, report_to_agent_text, report_to_grouped_json,
    report_to_json_with, sort_table, table_to_json, write_report, write_table,
    Issue, IssueKind, JoinKind, JoinSpec, Options, Table, UniqueKey,
    ValidationReport, VERSION,
};

fn print_usage() {
    println!(
        r#"DATA AUTHENTICATOR v{version}
Local-first, privacy-conscious CSV quality gatekeeper for AI agents.

USAGE:
  data-authenticator <COMMAND> [ARGS] [OPTIONS]

COMMANDS:
  validate <file.csv | -> [--agent | --json [--grouped]] [--all] [--redact] [--limit N]
      Validate a patient CSV file or read CSV data from stdin ('-').
      --agent   one line per problem type with line ranges (fewest tokens)
      --grouped with --json: issues grouped by column and kind
      --limit N lists only the first N issues (per group with --agent or
                --grouped); counts still cover the whole file.
      Prints an interactive menu only when run in a terminal; in pipes,
      scripts and agents it never waits for input.

  profile <file.csv | -> [--json] [--values]
      Describe ANY CSV: rows, column types, fill rate, distinct values,
      ranges, duplicate rows, encoding and formula warnings.
      --values also lists the values of columns with at most 20 distinct.

  join <left.csv> <right.csv> --on <col[=right_col]> [--how inner|left|right|full|anti]
       [--loose] [--out FILE] [--dry-run] [--json]
       [--group-by cols --agg list [--sort col] [--top N]]
      Join two CSV files on a shared key. Reports unmatched keys, empty
      keys, keys that only differ in format, and row explosion.
      --loose  match P001 = p-1 (case, spaces, dashes, leading zeros)
      Data goes to stdout (or --out); the report goes to stderr.

  aggregate <file.csv | -> [--group-by col1,col2] --agg <list> [--sort col] [--top N]
       [--out FILE] [--json]
      Group rows and compute count, filled:c, sum:c, avg:c, min:c, max:c,
      distinct:c. Text in a numeric column is counted, never treated as 0.
      Alias: agg. --sort -col sorts descending.

  fix <input.csv> [output.csv] [--dry-run]
      Safely normalize formatting and save a separate CSV copy.

  clean <input.csv> [output.csv] [--dry-run]
      Alias for fix.

  import <file.csv>
      Read a CSV file and count records.

  report <file.csv> [output.txt] [--redact]
      Save a human-readable quality report.

  context
      Print the tool specification for AI agents.

  help | version

OPTIONS (all commands that read CSV):
  --delimiter <,|;|tab|pipe>   Field delimiter (default: detected from header)
                               Encoding: UTF-8, or Windows-1252 from Excel.
                               Headers match in any spelling: "Patient ID".
  --unique <id|id+date>        What counts as a duplicate (default: id)
                               (validate and report only)

VALIDATION:
  Required columns:
    patient_id,name,age,blood_group,date

  Rules:
    patient_id: 1-32 letters, numbers, hyphens or underscores
    age:        whole number from 0 to 130
    blood_group: A+, A-, B+, B-, AB+, AB-, O+, O-
    date:       real calendar date in YYYY-MM-DD format

EXIT CODES:
  0 = valid / success    1 = usage or I/O error    2 = data issues found

EXAMPLES:
  data-authenticator validate patients.csv --agent
  data-authenticator profile any_export.csv
  data-authenticator join patients.csv labs.csv --on patient_id --how left --out merged.csv
  data-authenticator join patients.csv labs.csv --on patient_id --group-by blood_group --agg count,avg:value
  data-authenticator aggregate labs.csv --group-by test --agg count,avg:value,max:value --sort -count
  data-authenticator validate patients.csv
  data-authenticator validate patients.csv --all
  data-authenticator validate --json --redact patients.csv
  cat patients.csv | data-authenticator validate - --json --redact
  data-authenticator validate export.csv --unique id+date
  data-authenticator report patients.csv audit.txt --redact
  data-authenticator fix patients.csv patients_fixed.csv --dry-run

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
PURPOSE: Local, offline CSV checks for AI agents. Read the answer, not the file.
COMMANDS:
  validate <file|-> --agent [--limit N]          patient schema check, 1 line per problem type
  validate <file|-> --json [--grouped] [--redact] [--limit N]
  profile <file|-> [--json] [--values]           any CSV: types, fill, distinct, ranges
  join <left> <right> --on col[=right_col] [--how inner|left|right|full|anti] [--loose]
       [--out F] [--dry-run] [--json] [--group-by c --agg list]
  aggregate <file|-> [--group-by c1,c2] --agg count,sum:c,avg:c,min:c,max:c,distinct:c,filled:c
       [--sort col|-col] [--top N] [--out F] [--json]
  fix <in> [out] [--dry-run]                     safe formatting only, writes a copy
PATIENT_SCHEMA: patient_id,name,age,blood_group,date (any header spelling)
  patient_id 1-32 [A-Za-z0-9_-], unique; age int 0..=130; blood_group A+ A- B+ B- AB+ AB- O+ O-;
  date YYYY-MM-DD real calendar date
INPUT: delimiter , ; tab | detected; UTF-8 or Windows-1252; header = line 1;
  line numbers are real file lines (blank lines and multi-line cells counted).
OUTPUT: --agent lines "field kind xCOUNT: lines 4-9,12 +N more | hint";
  duplicates "lines 7<2" = line 7 repeats the key first seen on line 2.
  warning: lines flag encoding, ragged rows, formula cells, duplicate headers.
EXIT_CODES: 0 ok, 1 usage/IO error, 2 validation found issues
NON_INTERACTIVE: never waits for input unless stdin and stdout are terminals.
AGENT_WORKFLOW:
  1. profile <file> to learn columns before writing any code.
  2. validate <file> --agent for patient files; inspect only the listed lines.
  3. join --dry-run first: check unmatched/loose/explosion warnings, then --out.
  4. aggregate instead of loading rows into context; use --top to cap output.
  Never assume fix resolves clinical issues. Never send real patient data elsewhere.
PRIVACY: processing is local; --agent, --grouped and profile print no IDs or names."#,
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

    let mut iter = args.iter();

    while let Some(argument) = iter.next() {
        let argument = if argument == "-o" { "--out".to_string() } else { argument.clone() };
        let argument = &argument;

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
                None => iter.next().cloned().ok_or_else(|| {
                    format!("Option {name} needs a value.")
                })?,
            };

            parsed.values.push((name.to_string(), value));
        } else {
            return Err(format!("Unknown {command} option: {argument}"));
        }
    }

    Ok(parsed)
}

fn options_from(parsed: &ParsedArgs) -> Result<Options, String> {
    let mut options = Options::default();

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
            fix_hint(&issue.field, issue.kind),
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
            "5" => {
                write_report(report, "data_quality_report.txt")?;
                println!("Report saved to data_quality_report.txt");
            }
            _ => {
                println!("Invalid choice. Please enter a number from 0 to 5.\n");
            }
        }
    }
}

fn run_validate(args: &[String]) -> Result<u8, String> {
    let parsed = parse_args(
        &args[2..],
        &["--all", "--json", "--redact", "--agent", "--grouped"],
        &["--delimiter", "--unique", "--limit"],
        "validate",
    )?;

    let path = match parsed.positional.as_slice() {
        [] => {
            return Err(
                "Please provide a CSV filename or '-' for stdin.".to_string(),
            );
        }
        [path] => path.as_str(),
        _ => {
            return Err(
                "Usage: data-authenticator validate <file.csv | -> [OPTIONS]"
                    .to_string(),
            );
        }
    };

    let show_all = parsed.has("--all");
    let json = parsed.has("--json");
    let redact = parsed.has("--redact");
    let options = options_from(&parsed)?;

    let limit = match parsed.value("--limit") {
        Some(text) => Some(text.parse::<usize>().map_err(|_| {
            format!("--limit needs a whole number, got '{text}'")
        })?),
        None => None,
    };

    let agent = parsed.has("--agent");
    let grouped = parsed.has("--grouped");

    if grouped && !json {
        return Err("--grouped is used with --json (or use --agent).".to_string());
    }

    let start = Instant::now();
    let report = analyze_csv_with(path, &options)?;
    let elapsed_us = start.elapsed().as_micros();
    let per_group = limit.unwrap_or(10);

    if agent {
        print!("{}", report_to_agent_text(&report, path, per_group));
    } else if json && grouped {
        println!("{}", report_to_grouped_json(&report, elapsed_us, per_group));
    } else if json {
        println!("{}", report_to_json_with(&report, elapsed_us, redact, limit));
    } else {
        let display_report = if redact {
            redact_report(&report)
        } else {
            report.clone()
        };

        print_summary(&display_report, path, elapsed_us);

        for warning in &display_report.warnings {
            println!("WARNING: {warning}");
        }

        if display_report.issues.is_empty() {
            return Ok(0);
        }

        // Only ask questions when a human is actually there to answer.
        let interactive = !show_all
            && path != "-"
            && io::stdin().is_terminal()
            && io::stdout().is_terminal();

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
        &["--dry-run"],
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
    let options = options_from(&parsed)?;

    let report = fix_csv_with(input, output, dry_run, &options)?;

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

    if report.converted_rows > 0 {
        println!(
            "Rows converted to UTF-8:     {} (were Windows-1252)",
            report.converted_rows
        );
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

    let total = count_records(path)?;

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
                "Usage: data-authenticator report <file.csv> [output.txt] [--redact]"
                    .to_string(),
            );
        }
    };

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

fn table_label(path: &str) -> &str {
    if path == "-" {
        "stdin"
    } else {
        path
    }
}

fn parse_positive(parsed: &ParsedArgs, name: &str) -> Result<Option<usize>, String> {
    match parsed.value(name) {
        Some(text) => text
            .parse::<usize>()
            .map(Some)
            .map_err(|_| format!("{name} needs a whole number, got '{text}'")),
        None => Ok(None),
    }
}

fn split_columns(text: Option<&str>) -> Vec<String> {
    text.map(|value| {
        value
            .split(',')
            .map(str::trim)
            .filter(|part| !part.is_empty())
            .map(str::to_string)
            .collect()
    })
    .unwrap_or_default()
}

/// Run `--group-by/--agg/--sort/--top` on a table. Returns the result and
/// the notes (ignored values) to show next to it.
fn apply_aggregation(table: &Table, parsed: &ParsedArgs) -> Result<(Table, Vec<String>), String> {
    let group_by = split_columns(parsed.value("--group-by"));
    let aggs = parse_aggs(parsed.value("--agg").unwrap_or("count"))?;
    let (mut result, report) = aggregate(table, &group_by, &aggs)?;

    if let Some(column) = parsed.value("--sort") {
        let (column, descending) = match column.strip_prefix('-') {
            Some(rest) => (rest, true),
            None => (column, false),
        };
        sort_table(&mut result, column, descending)?;
    }

    let mut notes = report.warnings;

    if let Some(top) = parse_positive(parsed, "--top")? {
        if result.rows.len() > top {
            notes.push(format!("showing top {top} of {} groups", result.rows.len()));
            result.rows.truncate(top);
        }
    }

    Ok((result, notes))
}

/// Write a result table: to `--out` (and a one-line receipt to stdout), or
/// to stdout. Notes go to stderr so they never mix with the CSV data.
fn emit_table(table: &Table, notes: &[String], parsed: &ParsedArgs) -> Result<(), String> {
    if parsed.has("--json") {
        println!("{}", table_to_json(table, notes));
        return Ok(());
    }

    match parsed.value("--out") {
        Some(path) => {
            let file = std::fs::File::create(path)
                .map_err(|error| format!("Could not create '{path}': {error}"))?;
            write_table(table, io::BufWriter::new(file))?;
            println!("wrote {} rows x {} columns to {path}", table.rows.len(), table.headers.len());
            for note in notes {
                println!("warning: {note}");
            }
        }
        None => {
            write_table(table, io::stdout().lock())?;
            for note in notes {
                eprintln!("warning: {note}");
            }
        }
    }

    Ok(())
}

fn run_profile(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(&args[2..], &["--json", "--values"], &["--delimiter"], "profile")?;

    let path = match parsed.positional.as_slice() {
        [path] => path.as_str(),
        _ => return Err("Usage: data-authenticator profile <file.csv | -> [--json] [--values]".to_string()),
    };

    let delimiter = parsed.value("--delimiter").map(parse_delimiter).transpose()?;
    let table = read_table(path, delimiter)?;
    let profile = profile_table(&table, parsed.has("--values"));

    if parsed.has("--json") {
        println!("{}", profile_to_json(&profile));
    } else {
        print!("{}", profile_to_text(&profile, table_label(path)));
    }

    Ok(())
}

fn run_join(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(
        &args[2..],
        &["--loose", "--dry-run", "--json"],
        &["--on", "--right-on", "--how", "--out", "--delimiter", "--group-by", "--agg", "--sort", "--top"],
        "join",
    )?;

    let (left_path, right_path) = match parsed.positional.as_slice() {
        [left, right] => (left.as_str(), right.as_str()),
        _ => {
            return Err(
                "Usage: data-authenticator join <left.csv> <right.csv> --on <column> [OPTIONS]".to_string(),
            )
        }
    };

    if left_path == "-" && right_path == "-" {
        return Err("Only one of the two files can be read from stdin.".to_string());
    }

    let on = parsed
        .value("--on")
        .ok_or("join needs --on <column> (or --on left_col=right_col).")?;

    let (left_key, right_key) = match (on.split_once('='), parsed.value("--right-on")) {
        (Some((left, right)), _) => (left.trim().to_string(), right.trim().to_string()),
        (None, Some(right)) => (on.to_string(), right.to_string()),
        (None, None) => (on.to_string(), on.to_string()),
    };

    let spec = JoinSpec {
        left_key,
        right_key,
        kind: JoinKind::parse(parsed.value("--how").unwrap_or("inner"))?,
        loose: parsed.has("--loose"),
    };

    let delimiter = parsed.value("--delimiter").map(parse_delimiter).transpose()?;
    let left = read_table(left_path, delimiter)?;
    let right = read_table(right_path, delimiter)?;
    let (joined, report) = join_tables(&left, &right, &spec)?;

    let summary = if parsed.has("--json") {
        format!("{}\n", join_report_to_json(&report, &spec))
    } else {
        join_report_to_text(&report, &spec)
    };

    let aggregating = parsed.value("--group-by").is_some() || parsed.value("--agg").is_some();

    if parsed.has("--dry-run") {
        print!("{summary}");
        return Ok(());
    }

    if parsed.has("--json") && !aggregating && parsed.value("--out").is_none() {
        return Err("join --json prints the report only; add --out FILE for the data, or --dry-run.".to_string());
    }

    // The report goes wherever the data does not.
    if parsed.value("--out").is_some() {
        print!("{summary}");
    } else {
        eprint!("{summary}");
    }

    if aggregating {
        let (result, notes) = apply_aggregation(&joined, &parsed)?;
        emit_table(&result, &notes, &parsed)
    } else {
        let parsed_plain = ParsedArgs {
            positional: Vec::new(),
            switches: Vec::new(),
            values: parsed.values.clone(),
        };
        emit_table(&joined, &[], &parsed_plain)
    }
}

fn run_aggregate(args: &[String]) -> Result<(), String> {
    let parsed = parse_args(
        &args[2..],
        &["--json"],
        &["--group-by", "--agg", "--sort", "--top", "--out", "--delimiter"],
        "aggregate",
    )?;

    let path = match parsed.positional.as_slice() {
        [path] => path.as_str(),
        _ => {
            return Err(
                "Usage: data-authenticator aggregate <file.csv | -> [--group-by cols] --agg <list>".to_string(),
            )
        }
    };

    let delimiter = parsed.value("--delimiter").map(parse_delimiter).transpose()?;
    let table = read_table(path, delimiter)?;
    let (result, mut notes) = apply_aggregation(&table, &parsed)?;

    for warning in table.warnings() {
        notes.push(format!("input: {warning}"));
    }

    emit_table(&result, &notes, &parsed)
}

fn run() -> Result<u8, String> {
    let args: Vec<String> = env::args().collect();

    if args.len() < 2 {
        print_usage();
        return Ok(0);
    }

    let command = args[1].as_str();

    // `data-authenticator <command> --help` shows the usage text.
    if args.len() > 2
        && args[2..].iter().any(|arg| arg == "--help" || arg == "-h")
    {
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
        "profile" => {
            run_profile(&args)?;
            Ok(0)
        }
        "join" => {
            run_join(&args)?;
            Ok(0)
        }
        "aggregate" | "agg" => {
            run_aggregate(&args)?;
            Ok(0)
        }
        "fix" | "clean" => {
            run_fix(&args)?;
            Ok(0)
        }
        "import" => {
            run_import(&args)?;
            Ok(0)
        }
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
        // The reader of a pipe went away (`... | head`): not an error.
        Err(error) if error.contains("Broken pipe") => process::exit(0),
        Err(error) => {
            eprintln!("Error: {error}");
            process::exit(1);
        }
    }
}
