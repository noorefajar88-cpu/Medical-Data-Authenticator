use csv::{ReaderBuilder, StringRecord, Trim, WriterBuilder};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};

pub type Result<T> = std::result::Result<T, String>;

/// Version string, taken from Cargo.toml so it is defined in exactly one place.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

/// What makes a record "the same" when looking for duplicates.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UniqueKey {
    /// Every `patient_id` may appear only once (default).
    Id,
    /// The pair `patient_id` + `date` must be unique, so one patient may
    /// have several records on different dates.
    IdAndDate,
}

/// Options shared by all commands that read a CSV file.
#[derive(Debug, Clone, Copy)]
pub struct Options {
    /// Field delimiter. `None` means "detect it from the header line".
    pub delimiter: Option<u8>,
    pub unique_key: UniqueKey,
    /// Allow `fix` to replace an output file that already exists.
    pub force: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            delimiter: None,
            unique_key: UniqueKey::Id,
            force: false,
        }
    }
}

/// Parse a user supplied delimiter: `,` `;` `|` `tab` (or `\t`).
pub fn parse_delimiter(text: &str) -> Result<u8> {
    match text {
        "," | "comma" => Ok(b','),
        ";" | "semicolon" => Ok(b';'),
        "|" | "pipe" => Ok(b'|'),
        "tab" | "\\t" | "\t" => Ok(b'\t'),
        other => Err(format!(
            "Unsupported delimiter '{other}'. Use one of: , ; | tab"
        )),
    }
}

/// Guess the delimiter from the header line (the first line). Characters
/// inside double quotes are ignored. Ties and empty input fall back to a
/// comma. German/EU Excel exports typically use a semicolon.
pub fn detect_delimiter(data: &[u8]) -> u8 {
    let candidates = *b",;\t|";
    let mut counts = [0usize; 4];
    let mut in_quotes = false;

    for &byte in data {
        if byte == b'\n' {
            break;
        }

        if byte == b'"' {
            in_quotes = !in_quotes;
            continue;
        }

        if in_quotes {
            continue;
        }

        if let Some(position) =
            candidates.iter().position(|candidate| *candidate == byte)
        {
            counts[position] += 1;
        }
    }

    let mut best = 0;

    for index in 1..candidates.len() {
        if counts[index] > counts[best] {
            best = index;
        }
    }

    candidates[best]
}

/// Short, deterministic advice for one issue. Shared by the terminal table
/// and the JSON output so both always say the same thing.
pub fn fix_hint(field: &str, kind: IssueKind) -> &'static str {
    match (field, kind) {
        (_, IssueKind::Missing) => {
            "Check the original record; do not guess missing information."
        }
        ("patient_id", IssueKind::Duplicate) => {
            "Compare with the first occurrence and verify the identifier."
        }
        ("patient_id", IssueKind::Invalid) => {
            "Use 1-32 letters, numbers, hyphens or underscores."
        }
        ("age", IssueKind::Invalid) => {
            "Check the source and enter a whole number from 0 to 130."
        }
        ("blood_group", IssueKind::Invalid) => {
            "Verify the source value against the accepted blood groups."
        }
        ("date", IssueKind::Invalid) => {
            "Verify the source and use a real YYYY-MM-DD date."
        }
        _ => "Review the original record.",
    }
}

pub const REQUIRED_COLUMNS: [&str; 5] =
    ["patient_id", "name", "age", "blood_group", "date"];

const VALID_BLOOD_GROUPS: [&str; 8] =
    ["A+", "A-", "B+", "B-", "AB+", "AB-", "O+", "O-"];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IssueKind {
    Missing,
    Invalid,
    Duplicate,
}

impl IssueKind {
    pub fn as_str(&self) -> &'static str {
        match self {
            IssueKind::Missing => "missing",
            IssueKind::Invalid => "invalid",
            IssueKind::Duplicate => "duplicate",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Issue {
    /// Spreadsheet row number: the header is row 1, the first record row 2.
    pub row: usize,
    pub patient_id: String,
    pub field: String,
    pub message: String,
    pub kind: IssueKind,
}

#[derive(Debug, Clone)]
pub struct ValidationReport {
    pub total_records: usize,
    pub missing_values: usize,
    pub duplicate_ids: usize,
    pub invalid_values: usize,
    pub issues: Vec<Issue>,
}

impl ValidationReport {
    pub fn clean_records(&self) -> usize {
        let mut flagged_rows = std::collections::HashSet::new();

        for issue in &self.issues {
            flagged_rows.insert(issue.row);
        }

        self.total_records.saturating_sub(flagged_rows.len())
    }

    pub fn flagged_records(&self) -> usize {
        self.total_records.saturating_sub(self.clean_records())
    }

    pub fn summary(&self) -> String {
        format!(
            "{REPORT_TITLE}\n\
             ----------------------------------------\n\
             Total records:                 {}\n\
             Clean records:                 {}\n\
             Records needing attention:     {}\n\
             Missing required values:       {}\n\
             Duplicate patient IDs:         {}\n\
             Invalid values:                {}\n\
             Total issues:                  {}\n",
            self.total_records,
            self.clean_records(),
            self.flagged_records(),
            self.missing_values,
            self.duplicate_ids,
            self.invalid_values,
            self.issues.len()
        )
    }
}

#[derive(Debug, Clone, Default)]
pub struct FixReport {
    pub trimmed_fields: usize,
    pub normalized_blood_groups: usize,
    pub normalized_dates: usize,
    pub total_changes: usize,
    pub records_processed: usize,
    pub output_path: String,
    pub dry_run: bool,
    /// Original encoding if the text was converted to UTF-8.
    pub converted_from: Option<&'static str>,
}

fn column_index(headers: &StringRecord, name: &str) -> Option<usize> {
    headers
        .iter()
        .position(|header| header.trim().eq_ignore_ascii_case(name))
}

fn required_column_indexes(
    headers: &StringRecord,
) -> Result<HashMap<String, usize>> {
    let mut indexes = HashMap::new();
    let mut missing = Vec::new();

    for column in REQUIRED_COLUMNS {
        match column_index(headers, column) {
            Some(index) => {
                indexes.insert(column.to_string(), index);
            }
            None => missing.push(column),
        }
    }

    if !missing.is_empty() {
        return Err(format!(
            "CSV is missing required column(s): {}",
            missing.join(", ")
        ));
    }

    Ok(indexes)
}

fn value<'a>(
    record: &'a StringRecord,
    indexes: &HashMap<String, usize>,
    field: &str,
) -> &'a str {
    indexes
        .get(field)
        .and_then(|index| record.get(*index))
        .unwrap_or("")
        .trim()
}

pub fn is_valid_patient_id(id: &str) -> bool {
    let id = id.trim();

    !id.is_empty()
        && id.len() <= 32
        && id.chars().all(|character| {
            character.is_ascii_alphanumeric()
                || character == '-'
                || character == '_'
        })
}

pub fn is_valid_age(age: &str) -> bool {
    let age = age.trim();

    // Rust also parses "+5" as a number, so require plain digits.
    age.bytes().all(|byte| byte.is_ascii_digit())
        && matches!(age.parse::<u8>(), Ok(value) if value <= 130)
}

pub fn is_valid_blood_group(group: &str) -> bool {
    let normalized = group.trim().to_ascii_uppercase();

    VALID_BLOOD_GROUPS.contains(&normalized.as_str())
}

pub fn days_in_month(year: i32, month: u32) -> Option<u32> {
    match month {
        1 | 3 | 5 | 7 | 8 | 10 | 12 => Some(31),
        4 | 6 | 9 | 11 => Some(30),
        2 => {
            let leap_year =
                year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);

            if leap_year {
                Some(29)
            } else {
                Some(28)
            }
        }
        _ => None,
    }
}

pub fn is_valid_date(date: &str) -> bool {
    let parts: Vec<&str> = date.trim().split('-').collect();

    if parts.len() != 3
        || parts[0].len() != 4
        || parts[1].len() != 2
        || parts[2].len() != 2
        || !parts
            .iter()
            .all(|part| part.bytes().all(|byte| byte.is_ascii_digit()))
    {
        return false;
    }

    let year = match parts[0].parse::<i32>() {
        Ok(value) if value >= 1 => value,
        _ => return false,
    };

    let month = match parts[1].parse::<u32>() {
        Ok(value) => value,
        Err(_) => return false,
    };

    let day = match parts[2].parse::<u32>() {
        Ok(value) => value,
        Err(_) => return false,
    };

    match days_in_month(year, month) {
        Some(maximum_day) => (1..=maximum_day).contains(&day),
        None => false,
    }
}

fn normalize_slash_date(date: &str) -> Option<String> {
    let parts: Vec<&str> = date.trim().split('/').collect();

    if parts.len() != 3
        || parts[0].len() != 4
        || parts[1].len() != 2
        || parts[2].len() != 2
    {
        return None;
    }

    let candidate = format!("{}-{}-{}", parts[0], parts[1], parts[2]);

    if is_valid_date(&candidate) {
        Some(candidate)
    } else {
        None
    }
}

/// Convert a German style date (`16.10.2026` or `1.3.2026`) to YYYY-MM-DD.
/// Dates written with dots are always day first. Two-digit years are not
/// converted, because the century would be a guess.
fn normalize_dot_date(date: &str) -> Option<String> {
    let parts: Vec<&str> = date.trim().split('.').collect();

    if parts.len() != 3
        || !(1..=2).contains(&parts[0].len())
        || !(1..=2).contains(&parts[1].len())
        || parts[2].len() != 4
    {
        return None;
    }

    let candidate = format!("{}-{:0>2}-{:0>2}", parts[2], parts[1], parts[0]);

    if is_valid_date(&candidate) {
        Some(candidate)
    } else {
        None
    }
}

fn empty_report() -> ValidationReport {
    ValidationReport {
        total_records: 0,
        missing_values: 0,
        duplicate_ids: 0,
        invalid_values: 0,
        issues: Vec::new(),
    }
}

fn read_all<R: Read>(mut reader: R, what: &str) -> Result<Vec<u8>> {
    let mut data = Vec::new();

    reader
        .read_to_end(&mut data)
        .map_err(|error| format!("Could not read {what}: {error}"))?;

    Ok(data)
}

/// Windows-1252 characters for the bytes 0x80 to 0x9F. All other bytes have
/// the same number as their Unicode character.
const WINDOWS_1252: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ',
    '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—',
    '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// File content as UTF-8, plus what must be known to write it back.
struct DecodedText {
    data: Vec<u8>,
    /// Name of the original encoding if the text had to be converted.
    converted_from: Option<&'static str>,
    /// The file started with a byte order mark (Excel uses it to detect UTF-8).
    had_bom: bool,
}

/// Turn the bytes of a CSV file into UTF-8. Excel often saves CSV files as
/// Windows-1252 (umlauts!) or UTF-16 instead.
fn decode_text(mut data: Vec<u8>) -> Result<DecodedText> {
    let little_endian = data.starts_with(&[0xFF, 0xFE]);
    let big_endian = data.starts_with(&[0xFE, 0xFF]);

    if little_endian || big_endian {
        let name = if little_endian { "UTF-16 LE" } else { "UTF-16 BE" };

        let units: Vec<u16> = data[2..]
            .chunks_exact(2)
            .map(|pair| {
                if little_endian {
                    u16::from_le_bytes([pair[0], pair[1]])
                } else {
                    u16::from_be_bytes([pair[0], pair[1]])
                }
            })
            .collect();

        let text = String::from_utf16(&units)
            .map_err(|_| format!("Could not read the file as {name} text."))?;

        return Ok(DecodedText {
            data: text.into_bytes(),
            converted_from: Some(name),
            had_bom: true,
        });
    }

    let had_bom = data.starts_with(&[0xEF, 0xBB, 0xBF]);

    if had_bom {
        data.drain(..3);
    }

    if std::str::from_utf8(&data).is_ok() {
        return Ok(DecodedText {
            data,
            converted_from: None,
            had_bom,
        });
    }

    // If some special characters are valid UTF-8 and others are not, the file
    // mixes encodings. Converting it would damage the valid names.
    let mixed = data
        .utf8_chunks()
        .any(|chunk| !chunk.valid().is_ascii());

    if had_bom || mixed {
        return Err(
            "The file mixes text encodings. Save it again as 'CSV UTF-8' and retry."
                .to_string(),
        );
    }

    let text: String = data
        .iter()
        .map(|&byte| match byte {
            0x80..=0x9F => WINDOWS_1252[(byte - 0x80) as usize],
            _ => byte as char,
        })
        .collect();

    Ok(DecodedText {
        data: text.into_bytes(),
        converted_from: Some("Windows-1252"),
        had_bom,
    })
}

/// Spreadsheet row number of every non-empty line, header included.
///
/// The csv crate skips blank lines without counting them, but a spreadsheet
/// shows them as empty rows. A line break inside quotes stays in the same row.
fn spreadsheet_rows(data: &[u8], delimiter: u8) -> Vec<usize> {
    let mut rows = Vec::new();
    let mut row = 1;
    let mut row_is_empty = true;
    let mut at_field_start = true;
    let mut in_quotes = false;
    let mut index = 0;

    while index < data.len() {
        let byte = data[index];

        if in_quotes {
            // A doubled quote is a literal quote; a single one ends the field.
            if byte == b'"' {
                if data.get(index + 1) == Some(&b'"') {
                    index += 1;
                } else {
                    in_quotes = false;
                }
            }
        } else if byte == b'\n' || byte == b'\r' {
            if !row_is_empty {
                rows.push(row);
            }

            if byte == b'\r' && data.get(index + 1) == Some(&b'\n') {
                index += 1;
            }

            row += 1;
            row_is_empty = true;
            at_field_start = true;
        } else {
            in_quotes = byte == b'"' && at_field_start;
            at_field_start = byte == delimiter;
            row_is_empty = false;
        }

        index += 1;
    }

    if !row_is_empty {
        rows.push(row);
    }

    rows
}

fn open_bytes(path: &str, what: &str) -> Result<Vec<u8>> {
    let file = File::open(path)
        .map_err(|error| format!("Could not open {what} '{path}': {error}"))?;

    read_all(file, what)
}

pub fn count_records(path: &str) -> Result<usize> {
    count_records_with(path, &Options::default())
}

pub fn count_records_with(path: &str, options: &Options) -> Result<usize> {
    let data = decode_text(open_bytes(path, "CSV")?)?.data;

    let delimiter = options
        .delimiter
        .unwrap_or_else(|| detect_delimiter(&data));

    let mut reader = ReaderBuilder::new()
        .trim(Trim::None)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(data.as_slice());

    let mut count = 0;

    for record in reader.records() {
        record.map_err(|error| {
            format!("Could not read CSV record: {error}")
        })?;

        count += 1;
    }

    Ok(count)
}

pub fn analyze_csv(path: &str) -> Result<ValidationReport> {
    analyze_csv_with(path, &Options::default())
}

pub fn analyze_csv_with(
    path: &str,
    options: &Options,
) -> Result<ValidationReport> {
    let data = open_bytes(path, "CSV")?;

    analyze_bytes(&decode_text(data)?.data, options)
}

pub fn analyze_reader<R: Read>(
    reader: R,
) -> Result<ValidationReport> {
    analyze_reader_with(reader, &Options::default())
}

pub fn analyze_reader_with<R: Read>(
    reader: R,
    options: &Options,
) -> Result<ValidationReport> {
    let data = read_all(reader, "CSV input")?;

    analyze_bytes(&decode_text(data)?.data, options)
}

fn analyze_bytes(
    data: &[u8],
    options: &Options,
) -> Result<ValidationReport> {
    let delimiter = options
        .delimiter
        .unwrap_or_else(|| detect_delimiter(data));

    let mut reader = ReaderBuilder::new()
        .trim(Trim::None)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(data);

    let headers = reader
        .headers()
        .map_err(|error| format!("Could not read CSV headers: {error}"))?
        .clone();

    let indexes = required_column_indexes(&headers)?;
    let mut report = empty_report();

    // rows[0] is the header, rows[1] the first record.
    let rows = spreadsheet_rows(data, delimiter);
    let mut seen_keys: HashMap<String, usize> = HashMap::new();

    for (record_index, result) in reader.records().enumerate() {
        let record = result
            .map_err(|error| format!("Could not read CSV record: {error}"))?;

        report.total_records += 1;

        let row_number =
            rows.get(record_index + 1).copied().unwrap_or(record_index + 2);
        let patient_id = value(&record, &indexes, "patient_id");
        let date = value(&record, &indexes, "date");

        for field in REQUIRED_COLUMNS {
            if value(&record, &indexes, field).is_empty() {
                report.missing_values += 1;

                report.issues.push(Issue {
                    row: row_number,
                    patient_id: if patient_id.is_empty() {
                        "(Missing)".to_string()
                    } else {
                        patient_id.to_string()
                    },
                    field: field.to_string(),
                    message: format!("Missing {field}"),
                    kind: IssueKind::Missing,
                });
            }
        }

        if !patient_id.is_empty() {
            if !is_valid_patient_id(patient_id) {
                report.invalid_values += 1;

                report.issues.push(Issue {
                    row: row_number,
                    patient_id: patient_id.to_string(),
                    field: "patient_id".to_string(),
                    message:
                        "Patient ID must use letters, numbers, hyphens or underscores"
                            .to_string(),
                    kind: IssueKind::Invalid,
                });
            }

            let normalized_id = patient_id.to_ascii_uppercase();

            let key = match options.unique_key {
                UniqueKey::Id => normalized_id,
                UniqueKey::IdAndDate => format!("{normalized_id}|{date}"),
            };

            if let Some(first_row) = seen_keys.get(&key) {
                report.duplicate_ids += 1;

                let what = match options.unique_key {
                    UniqueKey::Id => "Duplicate patient ID",
                    UniqueKey::IdAndDate => "Duplicate patient ID and date",
                };

                report.issues.push(Issue {
                    row: row_number,
                    patient_id: patient_id.to_string(),
                    field: "patient_id".to_string(),
                    message: format!(
                        "{what} (first seen on row {first_row})"
                    ),
                    kind: IssueKind::Duplicate,
                });
            } else {
                seen_keys.insert(key, row_number);
            }
        }

        let age = value(&record, &indexes, "age");

        if !age.is_empty() && !is_valid_age(age) {
            report.invalid_values += 1;

            report.issues.push(Issue {
                row: row_number,
                patient_id: patient_id.to_string(),
                field: "age".to_string(),
                message:
                    "Age must be a whole number between 0 and 130"
                        .to_string(),
                kind: IssueKind::Invalid,
            });
        }

        let blood_group = value(&record, &indexes, "blood_group");

        if !blood_group.is_empty()
            && !is_valid_blood_group(blood_group)
        {
            report.invalid_values += 1;

            report.issues.push(Issue {
                row: row_number,
                patient_id: patient_id.to_string(),
                field: "blood_group".to_string(),
                message: "Unrecognized blood group format".to_string(),
                kind: IssueKind::Invalid,
            });
        }

        if !date.is_empty() && !is_valid_date(date) {
            report.invalid_values += 1;

            report.issues.push(Issue {
                row: row_number,
                patient_id: patient_id.to_string(),
                field: "date".to_string(),
                message:
                    "Date must be a real calendar date in YYYY-MM-DD format"
                        .to_string(),
                kind: IssueKind::Invalid,
            });
        }
    }

    Ok(report)
}

pub fn redact_report(report: &ValidationReport) -> ValidationReport {
    let mut redacted = report.clone();
    let mut pseudonyms: HashMap<String, String> = HashMap::new();
    let mut next_number = 1;

    for issue in &mut redacted.issues {
        if issue.patient_id == "(Missing)" || issue.patient_id.is_empty() {
            issue.patient_id = "(Missing)".to_string();
            continue;
        }

        let normalized = issue.patient_id.to_ascii_uppercase();

        let pseudonym = match pseudonyms.get(&normalized) {
            Some(existing) => existing.clone(),
            None => {
                let new_value = format!("ID#{next_number}");
                next_number += 1;

                pseudonyms.insert(normalized, new_value.clone());

                new_value
            }
        };

        issue.patient_id = pseudonym;
    }

    redacted
}

pub fn escape_json(input: &str) -> String {
    let mut escaped = String::new();

    for character in input.chars() {
        match character {
            '"' => escaped.push_str("\\\""),
            '\\' => escaped.push_str("\\\\"),
            '\n' => escaped.push_str("\\n"),
            '\r' => escaped.push_str("\\r"),
            '\t' => escaped.push_str("\\t"),
            character if character.is_control() => {
                escaped.push_str(&format!("\\u{:04x}", character as u32));
            }
            character => escaped.push(character),
        }
    }

    escaped
}

pub fn report_to_json(
    report: &ValidationReport,
    elapsed_us: u128,
    redact: bool,
) -> String {
    report_to_json_with(report, elapsed_us, redact, None)
}

/// Like `report_to_json`, but lists at most `limit` issues. The summary
/// counts always cover the whole file, so an agent keeps the full picture
/// while spending far fewer tokens on a very dirty file.
pub fn report_to_json_with(
    report: &ValidationReport,
    elapsed_us: u128,
    redact: bool,
    limit: Option<usize>,
) -> String {
    let display_report = if redact {
        redact_report(report)
    } else {
        report.clone()
    };

    let status = if display_report.issues.is_empty() {
        "pass"
    } else {
        "fail"
    };

    let shown = limit
        .unwrap_or(display_report.issues.len())
        .min(display_report.issues.len());

    let mut json = format!(
        "{{\"tool\":\"data-authenticator\",\
        \"version\":\"{}\",\
        \"status\":\"{}\",\
        \"redacted\":{},\
        \"elapsed_us\":{},\
        \"summary\":{{\
        \"total_records\":{},\
        \"clean_records\":{},\
        \"flagged_records\":{},\
        \"missing_values\":{},\
        \"duplicate_ids\":{},\
        \"invalid_values\":{},\
        \"total_issues\":{},\
        \"issues_shown\":{},\
        \"truncated\":{}\
        }},\"issues\":[",
        VERSION,
        status,
        redact,
        elapsed_us,
        display_report.total_records,
        display_report.clean_records(),
        display_report.flagged_records(),
        display_report.missing_values,
        display_report.duplicate_ids,
        display_report.invalid_values,
        display_report.issues.len(),
        shown,
        shown < display_report.issues.len()
    );

    for (index, issue) in display_report.issues.iter().take(shown).enumerate() {
        if index > 0 {
            json.push(',');
        }

        let fix_hint = fix_hint(&issue.field, issue.kind);

        json.push_str(&format!(
            "{{\"row\":{},\"patient_id\":\"{}\",\
            \"field\":\"{}\",\"kind\":\"{}\",\
            \"message\":\"{}\",\"fix_hint\":\"{}\"}}",
            issue.row,
            escape_json(&issue.patient_id),
            escape_json(&issue.field),
            issue.kind.as_str(),
            escape_json(&issue.message),
            escape_json(fix_hint)
        ));
    }

    json.push_str("]}");
    json
}

fn comparable_path(path: &str) -> Result<PathBuf> {
    let path = Path::new(path);

    if path.exists() {
        return fs::canonicalize(path).map_err(|error| {
            format!("Could not resolve path '{}': {error}", path.display())
        });
    }

    // A bare filename such as "out.csv" has an empty parent: use the
    // current directory instead of failing.
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let filename = path.file_name().ok_or_else(|| {
        format!("Invalid output path '{}'.", path.display())
    })?;

    let canonical_parent = fs::canonicalize(parent).map_err(|error| {
        format!(
            "Could not resolve output directory '{}': {error}",
            parent.display()
        )
    })?;

    Ok(canonical_parent.join(filename))
}

pub fn ensure_different_files(input: &str, output: &str) -> Result<()> {
    let input_path = comparable_path(input)?;
    let output_path = comparable_path(output)?;

    if input_path == output_path {
        return Err(
            "Input and output paths must be different; the original file is protected."
                .to_string(),
        );
    }

    Ok(())
}

pub fn fix_csv(
    input: &str,
    output: &str,
    dry_run: bool,
) -> Result<FixReport> {
    fix_csv_with(input, output, dry_run, &Options::default())
}

pub fn fix_csv_with(
    input: &str,
    output: &str,
    dry_run: bool,
    options: &Options,
) -> Result<FixReport> {
    ensure_different_files(input, output)?;

    if !dry_run && !options.force && Path::new(output).exists() {
        return Err(format!(
            "Output file '{output}' already exists. Choose another name or add --force to replace it."
        ));
    }

    let decoded = decode_text(open_bytes(input, "input CSV")?)?;
    let data = decoded.data;

    let delimiter = options
        .delimiter
        .unwrap_or_else(|| detect_delimiter(&data));

    let mut reader = ReaderBuilder::new()
        .trim(Trim::None)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(data.as_slice());

    let headers = reader
        .headers()
        .map_err(|error| format!("Could not read CSV headers: {error}"))?
        .clone();

    let indexes = required_column_indexes(&headers)?;

    let mut fix_report = FixReport {
        output_path: output.to_string(),
        dry_run,
        converted_from: decoded.converted_from,
        ..FixReport::default()
    };

    let mut writer = if dry_run {
        None
    } else {
        let mut output_file = File::create(output).map_err(|error| {
            format!("Could not create output CSV '{output}': {error}")
        })?;

        // Without this mark Excel would show umlauts in UTF-8 files wrongly.
        if decoded.had_bom || decoded.converted_from.is_some() {
            output_file.write_all(&[0xEF, 0xBB, 0xBF]).map_err(|error| {
                format!("Could not write output CSV '{output}': {error}")
            })?;
        }

        let mut csv_writer = WriterBuilder::new()
            .delimiter(delimiter)
            .from_writer(output_file);

        csv_writer
            .write_record(&headers)
            .map_err(|error| format!("Could not write CSV headers: {error}"))?;

        Some(csv_writer)
    };

    for result in reader.records() {
        let record = result
            .map_err(|error| format!("Could not read CSV record: {error}"))?;

        fix_report.records_processed += 1;

        let mut cleaned: Vec<String> =
            record.iter().map(str::to_string).collect();

        for field in cleaned.iter_mut() {
            let trimmed = field.trim().to_string();

            if trimmed != *field {
                fix_report.trimmed_fields += 1;
                *field = trimmed;
            }
        }

        if let Some(index) = indexes.get("blood_group").copied() {
            if let Some(current) = cleaned.get(index).cloned() {
                if !current.is_empty() && is_valid_blood_group(&current) {
                    let normalized = current.to_ascii_uppercase();

                    if normalized != current {
                        fix_report.normalized_blood_groups += 1;
                        cleaned[index] = normalized;
                    }
                }
            }
        }

        if let Some(index) = indexes.get("date").copied() {
            if let Some(current) = cleaned.get(index).cloned() {
                let normalized = normalize_slash_date(&current)
                    .or_else(|| normalize_dot_date(&current));

                if let Some(normalized) = normalized {
                    if normalized != current {
                        fix_report.normalized_dates += 1;
                        cleaned[index] = normalized;
                    }
                }
            }
        }

        if let Some(csv_writer) = writer.as_mut() {
            csv_writer
                .write_record(&cleaned)
                .map_err(|error| {
                    format!("Could not write cleaned record: {error}")
                })?;
        }
    }

    fix_report.total_changes =
        fix_report.trimmed_fields
            + fix_report.normalized_blood_groups
            + fix_report.normalized_dates;

    if let Some(mut csv_writer) = writer {
        csv_writer.flush().map_err(|error| {
            format!("Could not finish writing output CSV: {error}")
        })?;
    }

    Ok(fix_report)
}

/// First words of every text report; used to recognize our own files.
const REPORT_TITLE: &str = "DATA AUTHENTICATOR - DATA QUALITY REPORT";

/// Write the text report. An older report may be replaced, but any other
/// existing file (for example a patient CSV) is protected.
pub fn write_report(
    report: &ValidationReport,
    output: &str,
) -> Result<()> {
    if Path::new(output).is_file()
        && !open_bytes(output, "existing file")?
            .starts_with(REPORT_TITLE.as_bytes())
    {
        return Err(format!(
            "'{output}' already exists and is not a report; it was not changed. Choose another name."
        ));
    }

    let mut file = File::create(output)
        .map_err(|error| format!("Could not create report '{output}': {error}"))?;

    writeln!(file, "{}", report.summary())
        .map_err(|error| format!("Could not write report: {error}"))?;

    if report.issues.is_empty() {
        writeln!(file, "No issues found.")
            .map_err(|error| format!("Could not write report: {error}"))?;
    } else {
        writeln!(file, "ISSUES")
            .map_err(|error| format!("Could not write report: {error}"))?;

        for issue in &report.issues {
            writeln!(
                file,
                "Row {} | {} | {} | {}",
                issue.row,
                issue.patient_id,
                issue.field,
                issue.message
            )
            .map_err(|error| format!("Could not write report: {error}"))?;
        }
    }

    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_csv() -> &'static str {
        concat!(
            "patient_id,name,age,blood_group,date\n",
            "P001,Alex,25,A+,2000-01-10\n",
            "P001,Sam,,C+,not-a-date\n",
            "P002,Jamie,30,O-,2024-02-29\n"
        )
    }

    #[test]
    fn accepts_valid_patient_ids() {
        assert!(is_valid_patient_id("P001"));
        assert!(is_valid_patient_id("patient_02"));
        assert!(is_valid_patient_id("PATIENT-03"));
        assert!(!is_valid_patient_id(""));
        assert!(!is_valid_patient_id("P 001"));
        assert!(!is_valid_patient_id("P".repeat(33).as_str()));
    }

    #[test]
    fn validates_age_range() {
        assert!(is_valid_age("0"));
        assert!(is_valid_age("130"));
        assert!(!is_valid_age("131"));
        assert!(!is_valid_age("-1"));
        assert!(!is_valid_age("twenty"));
    }

    #[test]
    fn validates_blood_groups() {
        assert!(is_valid_blood_group("A+"));
        assert!(is_valid_blood_group("o-"));
        assert!(is_valid_blood_group(" ab+ "));
        assert!(!is_valid_blood_group("C+"));
    }

    #[test]
    fn validates_calendar_dates() {
        assert!(is_valid_date("2024-02-29"));
        assert!(!is_valid_date("2023-02-29"));
        assert!(is_valid_date("2026-11-20"));
        assert!(!is_valid_date("2026-13-01"));
        assert!(!is_valid_date("not-a-date"));
    }

    #[test]
    fn checks_days_in_month() {
        assert_eq!(days_in_month(2024, 2), Some(29));
        assert_eq!(days_in_month(2023, 2), Some(28));
        assert_eq!(days_in_month(2024, 4), Some(30));
        assert_eq!(days_in_month(2024, 13), None);
    }

    #[test]
    fn analyzes_in_memory_csv() {
        let report = analyze_reader(sample_csv().as_bytes())
            .expect("CSV analysis should work");

        assert_eq!(report.total_records, 3);
        assert_eq!(report.duplicate_ids, 1);
        assert_eq!(report.missing_values, 1);
        assert_eq!(report.invalid_values, 2);
        assert_eq!(report.issues.len(), 4);
    }

    #[test]
    fn detects_missing_headers() {
        let csv_data = "patient_id,name,age\nP001,Alex,25\n";

        let result = analyze_reader(csv_data.as_bytes());

        assert!(result.is_err());
        assert!(
            result
                .err()
                .unwrap_or_default()
                .contains("blood_group")
        );
    }

    
    #[test]
    fn redacts_identifiers_deterministically() {
        let csv_data = concat!(
            "patient_id,name,age,blood_group,date\n",
            "P001,Alex,25,A+,2020-01-01\n",
            "P001,Sam,25,A+,2020-01-01\n",
            "P002,Jamie,25,A+,2020-01-01\n",
            "P002,Chris,25,A+,2020-01-01\n"
        );

        let report = analyze_reader(csv_data.as_bytes())
            .expect("CSV analysis should work");

        let redacted = redact_report(&report);

        assert_eq!(redacted.issues.len(), 2);
        assert_eq!(redacted.issues[0].patient_id, "ID#1");
        assert_eq!(redacted.issues[1].patient_id, "ID#2");
    }


    #[test]
    fn json_escaping_handles_special_characters() {
        let escaped = escape_json("hello \"world\"\nnext\\line\tend");

        assert_eq!(
            escaped,
            "hello \\\"world\\\"\\nnext\\\\line\\tend"
        );
    }

    #[test]
    fn json_output_contains_expected_fields() {
        let report = analyze_reader(sample_csv().as_bytes())
            .expect("CSV analysis should work");

        let json = report_to_json(&report, 100, true);

        assert!(json.contains("\"tool\":\"data-authenticator\""));
        assert!(json.contains("\"redacted\":true"));
        assert!(json.contains("\"elapsed_us\":100"));
        assert!(json.contains("\"issues\":["));
    }

    
    #[test]
    fn fix_csv_normalizes_safe_formatting() {
        let base = std::env::temp_dir().join(format!(
            "data_authenticator_fix_{}",
            std::process::id()
        ));

        let input = base.with_extension("input.csv");
        let output = base.with_extension("output.csv");

        let csv_data = concat!(
            "patient_id,name,age,blood_group,date\n",
            " P001 , Alex ,25, a+ ,2024/02/29\n"
        );

        fs::write(&input, csv_data).expect("write input CSV");

        let report = fix_csv(
            input.to_str().expect("input path"),
            output.to_str().expect("output path"),
            false,
        )
        .expect("fix should succeed");

        assert_eq!(report.trimmed_fields, 3);
        assert_eq!(report.normalized_blood_groups, 1);
        assert_eq!(report.normalized_dates, 1);
        assert_eq!(report.total_changes, 5);

        let fixed = fs::read_to_string(&output)
            .expect("read fixed CSV");

        assert!(fixed.contains("P001,Alex,25,A+,2024-02-29"));

        let _ = fs::remove_file(input);
        let _ = fs::remove_file(output);
    }


    #[test]
    fn fix_csv_rejects_same_file() {
        let path = std::env::temp_dir().join(format!(
            "data_authenticator_same_{}.csv",
            std::process::id()
        ));

        fs::write(
            &path,
            "patient_id,name,age,blood_group,date\n",
        )
        .expect("write test CSV");

        let path_string = path.to_string_lossy().to_string();

        let result = fix_csv(&path_string, &path_string, false);

        assert!(result.is_err());

        let _ = fs::remove_file(path);
    }

    #[test]
    fn dry_run_does_not_create_output() {
        let base = std::env::temp_dir().join(format!(
            "data_authenticator_dry_{}",
            std::process::id()
        ));

        let input = base.with_extension("input.csv");
        let output = base.with_extension("output.csv");

        fs::write(&input, sample_csv()).expect("write input CSV");

        let report = fix_csv(
            input.to_str().expect("input path"),
            output.to_str().expect("output path"),
            true,
        )
        .expect("dry run should succeed");

        assert!(report.dry_run);
        assert!(!output.exists());

        let _ = fs::remove_file(input);
    }

    #[test]
    fn detects_delimiters() {
        assert_eq!(detect_delimiter(b"a,b,c\n1,2,3"), b',');
        assert_eq!(detect_delimiter(b"a;b;c\n1;2;3"), b';');
        assert_eq!(detect_delimiter(b"a\tb\tc\n"), b'\t');
        assert_eq!(detect_delimiter(b"a|b|c\n"), b'|');
        assert_eq!(detect_delimiter(b"single\n"), b',');
        // Separators inside quotes are ignored.
        assert_eq!(detect_delimiter(b"\"a,b,c,d\";x;y\n"), b';');
    }

    #[test]
    fn parses_delimiter_names() {
        assert_eq!(parse_delimiter(";"), Ok(b';'));
        assert_eq!(parse_delimiter("tab"), Ok(b'\t'));
        assert!(parse_delimiter("x").is_err());
    }

    #[test]
    fn analyzes_semicolon_csv() {
        let csv = "patient_id;name;age;blood_group;date\nP1;Ann;31;O+;2021-05-04\n";
        let report = analyze_reader(csv.as_bytes()).expect("analysis");

        assert_eq!(report.total_records, 1);
        assert!(report.issues.is_empty());
    }

    #[test]
    fn unique_key_can_include_the_date() {
        let csv = concat!(
            "patient_id,name,age,blood_group,date\n",
            "P1,Ann,30,A+,2020-01-01\n",
            "P1,Ann,30,A+,2020-02-01\n",
            "P1,Ann,30,A+,2020-02-01\n"
        );

        let by_id = analyze_reader(csv.as_bytes()).expect("analysis");
        assert_eq!(by_id.duplicate_ids, 2);

        let options = Options {
            unique_key: UniqueKey::IdAndDate,
            ..Options::default()
        };

        let by_date =
            analyze_reader_with(csv.as_bytes(), &options).expect("analysis");

        assert_eq!(by_date.duplicate_ids, 1);
        assert_eq!(by_date.issues[0].row, 4);
    }

    #[test]
    fn issue_messages_never_contain_patient_ids() {
        let csv = concat!(
            "patient_id,name,age,blood_group,date\n",
            "SECRET-1,Ann,999,C+,not-a-date\n",
            "SECRET-1,Ann,,A+,2020-01-01\n"
        );

        let report = analyze_reader(csv.as_bytes()).expect("analysis");
        assert!(!report.issues.is_empty());

        for issue in &report.issues {
            assert!(!issue.message.contains("SECRET"));
        }

        let json = report_to_json(&report, 1, true);
        assert!(!json.contains("SECRET"));
    }

    #[test]
    fn fix_keeps_the_semicolon_delimiter() {
        let base = std::env::temp_dir().join(format!(
            "data_authenticator_semi_{}",
            std::process::id()
        ));

        let input = base.with_extension("input.csv");
        let output = base.with_extension("output.csv");

        fs::write(
            &input,
            "patient_id;name;age;blood_group;date\n P1 ;Ann;30; o+ ;2024/02/29\n",
        )
        .expect("write input");

        fix_csv(
            input.to_str().expect("path"),
            output.to_str().expect("path"),
            false,
        )
        .expect("fix");

        let fixed = fs::read_to_string(&output).expect("read output");
        assert!(fixed.contains("P1;Ann;30;O+;2024-02-29"));

        let _ = fs::remove_file(input);
        let _ = fs::remove_file(output);
    }
}
