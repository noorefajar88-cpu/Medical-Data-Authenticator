use csv::{ReaderBuilder, StringRecord, Trim, WriterBuilder};
use std::collections::{HashMap, HashSet};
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
    /// The user confirmed that the first line is a header, although it
    /// looks like data.
    pub has_header: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            delimiter: None,
            unique_key: UniqueKey::Id,
            force: false,
            has_header: false,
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

        if let Some(position) = candidates.iter().position(|candidate| *candidate == byte) {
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
pub fn fix_hint(issue: &Issue) -> &'static str {
    if issue.fixable {
        return "Run fix to convert it, or correct it in the source.";
    }

    match (issue.field.as_str(), issue.kind) {
        ("row", IssueKind::Missing) => "Delete the empty row.",
        ("row", _) => "Put quotes around values that contain the delimiter.",
        (_, IssueKind::Missing) => "Check the original record; do not guess missing information.",
        ("patient_id", IssueKind::Duplicate) => {
            "Compare with the first occurrence and verify the identifier."
        }
        ("patient_id", IssueKind::Invalid) => "Use 1-32 letters, numbers, hyphens or underscores.",
        ("age", IssueKind::Invalid) => "Check the source and enter a whole number from 0 to 130.",
        ("blood_group", IssueKind::Invalid) => {
            "Verify the source value against the accepted blood groups."
        }
        ("date", IssueKind::Invalid) => "Verify the source and use a real YYYY-MM-DD date.",
        _ => "Review the original record.",
    }
}

pub const REQUIRED_COLUMNS: [&str; 5] = ["patient_id", "name", "age", "blood_group", "date"];

const VALID_BLOOD_GROUPS: [&str; 8] = ["A+", "A-", "B+", "B-", "AB+", "AB-", "O+", "O-"];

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
    /// The `fix` command can correct this value without guessing.
    pub fixable: bool,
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
        let mut flagged_rows = HashSet::new();

        for issue in &self.issues {
            flagged_rows.insert(issue.row);
        }

        self.total_records.saturating_sub(flagged_rows.len())
    }

    pub fn flagged_records(&self) -> usize {
        self.total_records.saturating_sub(self.clean_records())
    }

    /// Add an issue and count it.
    fn add(&mut self, row: usize, patient_id: &str, field: &str, kind: IssueKind, message: String) {
        match kind {
            IssueKind::Missing => self.missing_values += 1,
            IssueKind::Invalid => self.invalid_values += 1,
            IssueKind::Duplicate => self.duplicate_ids += 1,
        }

        self.issues.push(Issue {
            row,
            patient_id: if patient_id.is_empty() && kind == IssueKind::Missing {
                "(Missing)".to_string()
            } else {
                patient_id.to_string()
            },
            field: field.to_string(),
            message,
            kind,
            fixable: false,
        });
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
    /// Cells that a spreadsheet would run as a formula. They are kept.
    pub formula_cells: usize,
}

/// Column name without case, spaces, hyphens and underscores, so that
/// `Patient ID` and `patient_id` are the same.
fn simple_name(name: &str) -> String {
    name.chars()
        .filter(|character| character.is_alphanumeric())
        .flat_map(char::to_lowercase)
        .collect()
}

/// Positions of all columns with this name.
fn matching_columns<'a>(headers: impl Iterator<Item = &'a str>, name: &str) -> Vec<usize> {
    let wanted = simple_name(name);

    headers
        .enumerate()
        .filter(|(_, header)| {
            header.trim().eq_ignore_ascii_case(name.trim())
                || (!wanted.is_empty() && simple_name(header) == wanted)
        })
        .map(|(index, _)| index)
        .collect()
}

fn required_column_indexes(headers: &StringRecord) -> Result<HashMap<String, usize>> {
    let mut indexes = HashMap::new();
    let mut missing = Vec::new();

    for column in REQUIRED_COLUMNS {
        match matching_columns(headers.iter(), column).as_slice() {
            [] => missing.push(column),
            [index] => {
                indexes.insert(column.to_string(), *index);
            }
            _ => {
                // Checking only one of them could hide wrong data.
                return Err(format!(
                    "Column '{column}' appears more than once. Rename or remove one of them."
                ));
            }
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

fn value<'a>(record: &'a StringRecord, indexes: &HashMap<String, usize>, field: &str) -> &'a str {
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
            character.is_ascii_alphanumeric() || character == '-' || character == '_'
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
            let leap_year = year % 4 == 0 && (year % 100 != 0 || year % 400 == 0);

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

    if parts.len() != 3 || parts[0].len() != 4 || parts[1].len() != 2 || parts[2].len() != 2 {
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
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8d}', 'Ž', '\u{8f}',
    '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜', '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// File content as UTF-8, plus what must be known to write it back.
struct DecodedText {
    data: Vec<u8>,
    /// Name of the original encoding if the text had to be converted.
    converted_from: Option<&'static str>,
    /// The file started with a byte order mark (Excel uses it to detect UTF-8).
    had_bom: bool,
    /// Delimiter from an Excel `sep=;` line. The line itself is removed,
    /// because Excel does not show it as a row.
    declared_delimiter: Option<u8>,
}

const UTF8_BOM: &[u8] = &[0xEF, 0xBB, 0xBF];

impl DecodedText {
    fn new(mut data: Vec<u8>, converted_from: Option<&'static str>, had_bom: bool) -> Self {
        let mut declared_delimiter = None;

        if data.len() >= 5 && data[..4].eq_ignore_ascii_case(b"sep=") {
            let line_end = match &data[5..] {
                [b'\r', b'\n', ..] => Some(7),
                [b'\n', ..] | [b'\r', ..] => Some(6),
                _ => None,
            };

            if let (Some(end), true) = (line_end, b",;|\t".contains(&data[4])) {
                declared_delimiter = Some(data[4]);
                data.drain(..end);
            }
        }

        DecodedText {
            data,
            converted_from,
            had_bom,
            declared_delimiter,
        }
    }

    /// The user's choice, else the `sep=` line, else a guess.
    fn delimiter(&self, options: &Options) -> u8 {
        options
            .delimiter
            .or(self.declared_delimiter)
            .unwrap_or_else(|| detect_delimiter(&self.data))
    }

    /// Without this mark Excel would show umlauts in UTF-8 files wrongly.
    fn needs_bom(&self) -> bool {
        self.had_bom || self.converted_from.is_some()
    }
}

/// Turn the bytes of a CSV file into UTF-8. Excel often saves CSV files as
/// Windows-1252 (umlauts!) or UTF-16 instead.
fn decode_text(mut data: Vec<u8>) -> Result<DecodedText> {
    let little_endian = data.starts_with(&[0xFF, 0xFE]);
    let big_endian = data.starts_with(&[0xFE, 0xFF]);

    if little_endian || big_endian {
        let name = if little_endian {
            "UTF-16 LE"
        } else {
            "UTF-16 BE"
        };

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

        return Ok(DecodedText::new(text.into_bytes(), Some(name), true));
    }

    let had_bom = data.starts_with(UTF8_BOM);

    if had_bom {
        data.drain(..3);
    }

    if std::str::from_utf8(&data).is_ok() {
        return Ok(DecodedText::new(data, None, had_bom));
    }

    // If some special characters are valid UTF-8 and others are not, the file
    // mixes encodings. Converting it would damage the valid names.
    let mixed = data.utf8_chunks().any(|chunk| !chunk.valid().is_ascii());

    if had_bom || mixed {
        return Err(
            "The file mixes text encodings. Save it again as 'CSV UTF-8' and retry.".to_string(),
        );
    }

    let text: String = data
        .iter()
        .map(|&byte| match byte {
            0x80..=0x9F => WINDOWS_1252[(byte - 0x80) as usize],
            _ => byte as char,
        })
        .collect();

    Ok(DecodedText::new(
        text.into_bytes(),
        Some("Windows-1252"),
        false,
    ))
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

/// Row of a quote that was opened but not closed correctly.
///
/// Such a quote hides all rows up to the next quote inside one cell, so bad
/// rows would be skipped without a warning. Normal line breaks in quoted
/// cells are allowed.
fn broken_quote_row(data: &[u8], delimiter: u8) -> Option<usize> {
    let mut row = 1;
    let mut at_field_start = true;
    let mut in_quotes = false;
    let mut has_line_break = false;
    let mut index = 0;

    while index < data.len() {
        let byte = data[index];
        let next = data.get(index + 1).copied();

        if in_quotes {
            if byte == b'"' && next == Some(b'"') {
                index += 1; // A doubled quote is a literal quote.
            } else if byte == b'"' {
                in_quotes = false;

                // Text directly after the closing quote: this was really the
                // opening quote of a later cell.
                let ends_cell =
                    next.is_none_or(|next| next == delimiter || b"\r\n ".contains(&next));

                if has_line_break && !ends_cell {
                    return Some(row);
                }
            } else if byte == b'\n' || byte == b'\r' {
                has_line_break = true;
            }
        } else if byte == b'\n' || byte == b'\r' {
            if byte == b'\r' && next == Some(b'\n') {
                index += 1;
            }

            row += 1;
            at_field_start = true;
        } else {
            in_quotes = byte == b'"' && at_field_start;
            at_field_start = byte == delimiter;
            has_line_break = false;
        }

        index += 1;
    }

    in_quotes.then_some(row)
}

/// The one place that decides how CSV data is read.
fn csv_reader(data: &[u8], delimiter: u8) -> Result<csv::Reader<&[u8]>> {
    if let Some(row) = broken_quote_row(data, delimiter) {
        return Err(format!(
            "Row {row} has a quote (\") that is not closed, so the rows after it cannot be checked. Correct it first."
        ));
    }

    Ok(ReaderBuilder::new()
        .trim(Trim::None)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(data))
}

/// Read a file, or stdin if the path is `-`.
fn read_input(path: &str, what: &str) -> Result<Vec<u8>> {
    if path == "-" {
        read_all(std::io::stdin().lock(), what)
    } else {
        open_bytes(path, what)
    }
}

fn open_bytes(path: &str, what: &str) -> Result<Vec<u8>> {
    let file =
        File::open(path).map_err(|error| format!("Could not open {what} '{path}': {error}"))?;

    read_all(file, what)
}

pub fn count_records_with(path: &str, options: &Options) -> Result<usize> {
    let decoded = decode_text(read_input(path, "CSV")?)?;

    let mut reader = csv_reader(&decoded.data, decoded.delimiter(options))?;

    let mut count = 0;

    for record in reader.records() {
        record.map_err(|error| format!("Could not read CSV record: {error}"))?;

        count += 1;
    }

    Ok(count)
}

pub fn analyze_csv_with(path: &str, options: &Options) -> Result<ValidationReport> {
    let data = read_input(path, "CSV")?;

    analyze_bytes(data, options)
}

pub fn analyze_reader_with<R: Read>(reader: R, options: &Options) -> Result<ValidationReport> {
    let data = read_all(reader, "CSV input")?;

    analyze_bytes(data, options)
}

/// A column, the rule for its values, and the message if the rule fails.
type Check = (&'static str, fn(&str) -> bool, &'static str);

fn analyze_bytes(data: Vec<u8>, options: &Options) -> Result<ValidationReport> {
    let decoded = decode_text(data)?;
    let delimiter = decoded.delimiter(options);
    let data = decoded.data.as_slice();

    let mut reader = csv_reader(data, delimiter)?;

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
        let record = result.map_err(|error| format!("Could not read CSV record: {error}"))?;

        report.total_records += 1;

        let row_number = rows
            .get(record_index + 1)
            .copied()
            .unwrap_or(record_index + 2);
        let patient_id = value(&record, &indexes, "patient_id");

        // Checking the single cells of these rows would only create several
        // confusing issues with one cause.
        let row_problem = if is_empty_record(&record) {
            Some((IssueKind::Missing, "Empty row".to_string()))
        } else if has_extra_values(&record, headers.len()) {
            Some((
                IssueKind::Invalid,
                format!(
                    "Row has {} values but the header has {} columns",
                    record.len(),
                    headers.len()
                ),
            ))
        } else {
            None
        };

        if let Some((kind, message)) = row_problem {
            report.add(row_number, patient_id, "row", kind, message);
            continue;
        }

        for field in REQUIRED_COLUMNS {
            if value(&record, &indexes, field).is_empty() {
                report.add(
                    row_number,
                    patient_id,
                    field,
                    IssueKind::Missing,
                    format!("Missing {field}"),
                );
            }
        }

        let date = value(&record, &indexes, "date");

        if !patient_id.is_empty() {
            if !is_valid_patient_id(patient_id) {
                report.add(
                    row_number,
                    patient_id,
                    "patient_id",
                    IssueKind::Invalid,
                    "Patient ID must use letters, numbers, hyphens or underscores".to_string(),
                );
            }

            let normalized_id = patient_id.to_ascii_uppercase();

            let (key, what) = match options.unique_key {
                UniqueKey::Id => (normalized_id, "Duplicate patient ID"),
                UniqueKey::IdAndDate => (
                    format!("{normalized_id}|{date}"),
                    "Duplicate patient ID and date",
                ),
            };

            if let Some(first_row) = seen_keys.get(&key) {
                report.add(
                    row_number,
                    patient_id,
                    "patient_id",
                    IssueKind::Duplicate,
                    format!("{what} (first seen on row {first_row})"),
                );
            } else {
                seen_keys.insert(key, row_number);
            }
        }

        // Empty values were already reported as missing.
        let checks: [Check; 3] = [
            (
                "age",
                is_valid_age,
                "Age must be a whole number between 0 and 130",
            ),
            (
                "blood_group",
                is_valid_blood_group,
                "Unrecognized blood group format",
            ),
            (
                "date",
                is_valid_date,
                "Date must be a real calendar date in YYYY-MM-DD format",
            ),
        ];

        for (field, is_valid, message) in checks {
            let text = value(&record, &indexes, field);

            if text.is_empty() || is_valid(text) {
                continue;
            }

            report.add(
                row_number,
                patient_id,
                field,
                IssueKind::Invalid,
                message.to_string(),
            );

            if field == "date" && to_iso_date(text).is_some() {
                if let Some(issue) = report.issues.last_mut() {
                    issue.fixable = true;
                }
            }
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

/// The result as JSON. It lists at most `limit` issues. The summary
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

        let fix_hint = fix_hint(issue);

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
        return fs::canonicalize(path)
            .map_err(|error| format!("Could not resolve path '{}': {error}", path.display()));
    }

    // A bare filename such as "out.csv" has an empty parent: use the
    // current directory instead of failing.
    let parent = match path.parent() {
        Some(parent) if !parent.as_os_str().is_empty() => parent,
        _ => Path::new("."),
    };
    let filename = path
        .file_name()
        .ok_or_else(|| format!("Invalid output path '{}'.", path.display()))?;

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
            "Input and output paths must be different; the original file is protected.".to_string(),
        );
    }

    Ok(())
}

pub fn fix_csv_with(
    input: &str,
    output: &str,
    dry_run: bool,
    options: &Options,
) -> Result<FixReport> {
    if input != "-" {
        ensure_different_files(input, output)?;
    }

    if !dry_run {
        check_output(output, options.force)?;
    }

    let decoded = decode_text(read_input(input, "input CSV")?)?;
    let delimiter = decoded.delimiter(options);

    let mut reader = csv_reader(&decoded.data, delimiter)?;

    let headers = reader
        .headers()
        .map_err(|error| format!("Could not read CSV headers: {error}"))?
        .iter()
        .map(|header| header.trim().to_string())
        .collect::<Vec<String>>();

    let records = reader
        .records()
        .collect::<std::result::Result<Vec<StringRecord>, csv::Error>>()
        .map_err(|error| format!("Could not read CSV record: {error}"))?;

    // Without a header line, the first record would not be cleaned.
    if !options.has_header && looks_like_data(&headers, &records) {
        return Err(NO_HEADER.to_string());
    }

    // Any CSV can be cleaned. These two rules apply only if the file has
    // such a column.
    let names = || headers.iter().map(String::as_str);
    let blood_group_columns = matching_columns(names(), "blood_group");
    let date_columns = matching_columns(names(), "date");

    let mut fix_report = FixReport {
        output_path: output.to_string(),
        dry_run,
        converted_from: decoded.converted_from,
        ..FixReport::default()
    };

    let mut writer = if dry_run {
        None
    } else {
        let output_file = create_output(output, &[input], options.force, decoded.needs_bom())?;

        // Rows with too many values are copied as they are; `validate`
        // reports them.
        let mut csv_writer = WriterBuilder::new()
            .flexible(true)
            .delimiter(delimiter)
            .from_writer(output_file);

        csv_writer
            .write_record(&headers)
            .map_err(|error| format!("Could not write CSV headers: {error}"))?;

        Some(csv_writer)
    };

    for record in &records {
        fix_report.records_processed += 1;

        let mut cleaned: Vec<String> = record.iter().map(str::to_string).collect();

        for field in cleaned.iter_mut() {
            let trimmed = field.trim().to_string();

            if is_formula(&trimmed) {
                fix_report.formula_cells += 1;
            }

            if trimmed != *field {
                fix_report.trimmed_fields += 1;
                *field = trimmed;
            }
        }

        for &index in &blood_group_columns {
            let Some(value) = cleaned.get_mut(index) else {
                continue;
            };

            let normalized = value.to_ascii_uppercase();

            if is_valid_blood_group(value) && normalized != *value {
                fix_report.normalized_blood_groups += 1;
                *value = normalized;
            }
        }

        for &index in &date_columns {
            let Some(value) = cleaned.get_mut(index) else {
                continue;
            };

            if let Some(normalized) = to_iso_date(value).filter(|date| date != value) {
                fix_report.normalized_dates += 1;
                *value = normalized;
            }
        }

        if let Some(csv_writer) = writer.as_mut() {
            csv_writer
                .write_record(&cleaned)
                .map_err(|error| format!("Could not write cleaned record: {error}"))?;
        }
    }

    fix_report.total_changes = fix_report.trimmed_fields
        + fix_report.normalized_blood_groups
        + fix_report.normalized_dates;

    if let Some(csv_writer) = writer {
        finish_csv(csv_writer)?;
    }

    Ok(fix_report)
}

/// The result of `fix` as JSON. It contains counts only, never cell values.
pub fn fix_to_json(report: &FixReport) -> String {
    let output = if report.dry_run {
        "null".to_string()
    } else {
        json_text(&report.output_path)
    };

    format!(
        "{},\"dry_run\":{},\"output\":{output},\"records\":{},\"total_changes\":{},\
         \"trimmed_fields\":{},\"normalized_blood_groups\":{},\"normalized_dates\":{},\
         \"formula_cells\":{},\"converted_from\":{}}}",
        json_start("ok"),
        report.dry_run,
        report.records_processed,
        report.total_changes,
        report.trimmed_fields,
        report.normalized_blood_groups,
        report.normalized_dates,
        report.formula_cells,
        report.converted_from.map_or("null".to_string(), json_text),
    )
}

/// Marks the start of cells that a spreadsheet would run as a formula.
fn is_formula(text: &str) -> bool {
    let mut characters = text.trim().chars();

    match characters.next() {
        Some('=' | '@') => true,
        Some('+' | '-') => characters.next().is_some_and(|next| next.is_alphabetic()),
        _ => false,
    }
}

/// An output file that appears only when it is complete.
///
/// The data goes to a temporary file, which `finish` renames. Existing data
/// is never written over in place, so a second name (hard link) of the
/// original stays intact, and an error leaves no incomplete file.
struct SafeFile {
    writer: std::io::BufWriter<File>,
    /// `None` for special targets such as /dev/stdout, or when finished.
    temporary: Option<PathBuf>,
    target: PathBuf,
}

impl SafeFile {
    fn create(target: &str) -> Result<Self> {
        let failed = |error| format!("Could not create '{target}': {error}");
        let path = Path::new(target);

        if path.exists() && !path.is_file() {
            return Ok(SafeFile {
                writer: std::io::BufWriter::new(File::create(path).map_err(failed)?),
                temporary: None,
                target: path.to_path_buf(),
            });
        }

        let name = path
            .file_name()
            .ok_or_else(|| format!("Invalid output path '{target}'."))?;
        let temporary = path.with_file_name(format!(
            ".{}.{}.tmp",
            name.to_string_lossy(),
            std::process::id()
        ));

        let file = fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&temporary)
            .map_err(failed)?;

        Ok(SafeFile {
            writer: std::io::BufWriter::new(file),
            temporary: Some(temporary),
            target: path.to_path_buf(),
        })
    }

    fn finish(mut self) -> Result<()> {
        let failed = |error| format!("Could not write '{}': {error}", self.target.display());

        self.writer.flush().map_err(failed)?;

        if let Some(temporary) = &self.temporary {
            fs::rename(temporary, &self.target).map_err(failed)?;
        }

        self.temporary = None;
        Ok(())
    }
}

impl Write for SafeFile {
    fn write(&mut self, data: &[u8]) -> std::io::Result<usize> {
        self.writer.write(data)
    }

    fn flush(&mut self) -> std::io::Result<()> {
        self.writer.flush()
    }
}

impl Drop for SafeFile {
    fn drop(&mut self) {
        if let Some(temporary) = &self.temporary {
            let _ = fs::remove_file(temporary);
        }
    }
}

/// Finish a CSV file: write what is still buffered, then rename it.
fn finish_csv(writer: csv::Writer<SafeFile>) -> Result<()> {
    writer
        .into_inner()
        .map_err(|error| format!("Could not write the output: {error}"))?
        .finish()
}

/// First words of every text report; used to recognize our own files.
const REPORT_TITLE: &str = "DATA AUTHENTICATOR - DATA QUALITY REPORT";

/// Write the text report. An older report may be replaced, but any other
/// existing file (for example a patient CSV) is protected.
pub fn write_report(report: &ValidationReport, output: &str) -> Result<()> {
    if Path::new(output).is_file()
        && !open_bytes(output, "existing file")?.starts_with(REPORT_TITLE.as_bytes())
    {
        return Err(format!(
            "'{output}' already exists and is not a report; it was not changed. Choose another name."
        ));
    }

    let mut file = SafeFile::create(output)?;

    writeln!(file, "{}", report.summary())
        .map_err(|error| format!("Could not write report: {error}"))?;

    if report.issues.is_empty() {
        writeln!(file, "No issues found.")
            .map_err(|error| format!("Could not write report: {error}"))?;
    } else {
        writeln!(file, "ISSUES").map_err(|error| format!("Could not write report: {error}"))?;

        for issue in &report.issues {
            writeln!(
                file,
                "Row {} | {} | {} | {}",
                issue.row, issue.patient_id, issue.field, issue.message
            )
            .map_err(|error| format!("Could not write report: {error}"))?;
        }
    }

    file.finish()
}

// ---------------------------------------------------------------------------
// Commands for any CSV file: profile, join and stats
// ---------------------------------------------------------------------------

/// A CSV file in memory. Works for any columns, not only patient files.
#[derive(Debug, Clone)]
pub struct Table {
    pub headers: Vec<String>,
    pub records: Vec<StringRecord>,
    /// Spreadsheet row number of each record.
    pub rows: Vec<usize>,
    pub delimiter: u8,
    pub empty_rows: usize,
    /// Rows with more values than the header has columns.
    pub misaligned_rows: Vec<usize>,
    needs_bom: bool,
}

impl Table {
    /// Read a CSV file, or stdin if the path is `-`.
    pub fn open(path: &str, options: &Options) -> Result<Table> {
        Table::from_bytes(read_input(path, "CSV")?, options)
    }

    pub fn from_bytes(bytes: Vec<u8>, options: &Options) -> Result<Table> {
        let decoded = decode_text(bytes)?;
        let delimiter = decoded.delimiter(options);
        let line_rows = spreadsheet_rows(&decoded.data, delimiter);

        let mut reader = csv_reader(&decoded.data, delimiter)?;

        let headers: Vec<String> = reader
            .headers()
            .map_err(|error| format!("Could not read CSV headers: {error}"))?
            .iter()
            .map(|header| header.trim().to_string())
            .collect();

        if headers.iter().all(String::is_empty) {
            return Err("The CSV file has no header line.".to_string());
        }

        let mut table = Table {
            headers,
            records: Vec::new(),
            rows: Vec::new(),
            delimiter,
            empty_rows: 0,
            misaligned_rows: Vec::new(),
            needs_bom: decoded.needs_bom(),
        };

        for (index, result) in reader.records().enumerate() {
            let record = result.map_err(|error| format!("Could not read CSV record: {error}"))?;
            let row = line_rows.get(index + 1).copied().unwrap_or(index + 2);

            if is_empty_record(&record) {
                table.empty_rows += 1;
                continue;
            }

            if has_extra_values(&record, table.headers.len()) {
                table.misaligned_rows.push(row);
            }

            table.records.push(record);
            table.rows.push(row);
        }

        if !options.has_header && looks_like_data(&table.headers, &table.records) {
            return Err(NO_HEADER.to_string());
        }

        Ok(table)
    }

    /// Position of a column, ignoring upper and lower case.
    pub fn column(&self, name: &str) -> Result<usize> {
        let name = name.trim();

        // An exact name wins over a similar one.
        let exact: Vec<usize> = (0..self.headers.len())
            .filter(|&at| self.headers[at].eq_ignore_ascii_case(name))
            .collect();

        let found = if exact.is_empty() {
            matching_columns(self.headers.iter().map(String::as_str), name)
        } else {
            exact
        };

        match found.as_slice() {
            [index] => Ok(*index),
            [] => Err(format!(
                "Column '{name}' not found. Available columns: {}",
                self.headers.join(", ")
            )),
            _ => Err(format!("Column '{name}' appears more than once.")),
        }
    }

    /// Values in shifted columns would give wrong results without any
    /// warning, so `join` and `stats` refuse such files.
    fn require_aligned(&self) -> Result<()> {
        match self.misaligned_rows.first() {
            None => Ok(()),
            Some(row) => Err(format!(
                "{} row(s) have more values than the header has columns (first: row {row}). \
                 A value probably contains an unquoted delimiter. Correct it first.",
                self.misaligned_rows.len()
            )),
        }
    }
}

/// The message does not repeat the values: they may be a patient's data.
const NO_HEADER: &str = "The first line looks like data, not like column names. Add a header line, or use --has-header if it is correct.";

/// Without a header line, the first patient would be shown as column names.
/// Names alone cannot be recognized, but dates, blood groups, numbers and
/// codes such as P001 can.
fn looks_like_data(headers: &[String], records: &[StringRecord]) -> bool {
    headers.iter().enumerate().any(|(index, header)| {
        // Years are common column names: 2024, 2025, ...
        let is_year = header.len() == 4
            && header
                .parse::<u16>()
                .is_ok_and(|year| (1900..=2100).contains(&year));

        if header.is_empty() || is_year {
            return false;
        }

        if to_iso_date(header).is_some()
            || is_valid_blood_group(header)
            || parse_number(header, false).is_some()
            || parse_number(header, true).is_some()
        {
            return true;
        }

        // A code with the same shape as every value below it.
        header.contains(|character: char| character.is_ascii_digit())
            && !records.is_empty()
            && records
                .iter()
                .all(|record| value_shape(cell(record, index)) == value_shape(header))
    })
}

/// Letters become `a` and digits `9`: P001 and P002 have the same shape.
fn value_shape(text: &str) -> String {
    text.chars()
        .map(|character| match character {
            _ if character.is_ascii_digit() => '9',
            _ if character.is_alphabetic() => 'a',
            _ => character,
        })
        .collect()
}

fn cell(record: &StringRecord, index: usize) -> &str {
    record.get(index).unwrap_or("").trim()
}

fn is_empty_record(record: &StringRecord) -> bool {
    record.iter().all(|value| value.trim().is_empty())
}

fn has_extra_values(record: &StringRecord, columns: usize) -> bool {
    record
        .iter()
        .skip(columns)
        .any(|value| !value.trim().is_empty())
}

/// Read a number such as `12`, `-3.5` or, with `decimal_comma`, `1.234,50`.
/// Anything unclear returns `None` instead of a guess. More than 15 digits
/// are refused because they cannot be stored exactly.
pub fn parse_number(text: &str, decimal_comma: bool) -> Option<f64> {
    let text = text.trim();
    let unsigned = text.strip_prefix('-').unwrap_or(text);
    let decimal_mark = if decimal_comma { ',' } else { '.' };

    let (whole, fraction) = match unsigned.split_once(decimal_mark) {
        Some((whole, fraction)) => (whole, Some(fraction)),
        None => (unsigned, None),
    };

    let digits = |part: &str| !part.is_empty() && part.bytes().all(|byte| byte.is_ascii_digit());

    // German thousands separators: 1.234.567
    let whole = if decimal_comma && whole.contains('.') {
        let groups: Vec<&str> = whole.split('.').collect();

        if !(1..=3).contains(&groups[0].len()) || groups[1..].iter().any(|group| group.len() != 3) {
            return None;
        }

        groups.concat()
    } else {
        whole.to_string()
    };

    if !digits(&whole) || fraction.is_some_and(|part| !digits(part)) {
        return None;
    }

    let fraction = fraction.unwrap_or("0");

    if whole.len() + fraction.len() > 16 {
        return None;
    }

    let number: f64 = format!("{whole}.{fraction}").parse().ok()?;

    Some(if text.starts_with('-') {
        -number
    } else {
        number
    })
}

/// Print a number with at most 6 decimals and without trailing zeros. Very
/// small numbers get more decimals, so that they are not shown as 0.
pub fn format_number(number: f64) -> String {
    let decimals = if number != 0.0 && number.abs() < 0.001 {
        (5 - number.abs().log10().floor() as i32).clamp(6, 30) as usize
    } else {
        6
    };

    let text = format!("{number:.decimals$}");
    let text = text.trim_end_matches('0').trim_end_matches('.');

    if text == "-0" { "0" } else { text }.to_string()
}

/// The date as YYYY-MM-DD, if it is a date that `fix` could also convert.
fn to_iso_date(text: &str) -> Option<String> {
    if is_valid_date(text) {
        return Some(text.trim().to_string());
    }

    normalize_slash_date(text).or_else(|| normalize_dot_date(text))
}

fn check_output(path: &str, force: bool) -> Result<()> {
    if !force && Path::new(path).exists() {
        return Err(format!(
            "Output file '{path}' already exists. Choose another name or add --force to replace it."
        ));
    }

    Ok(())
}

/// Create an output file. The inputs are always protected, other existing
/// files unless `force` is set.
fn create_output(path: &str, inputs: &[&str], force: bool, needs_bom: bool) -> Result<SafeFile> {
    for input in inputs.iter().filter(|input| **input != "-") {
        ensure_different_files(input, path)?;
    }

    check_output(path, force)?;

    let mut writer = SafeFile::create(path)?;

    if needs_bom {
        writer
            .write_all(UTF8_BOM)
            .map_err(|error| format!("Could not write '{path}': {error}"))?;
    }

    Ok(writer)
}

fn json_text(text: &str) -> String {
    format!("\"{}\"", escape_json(text))
}

fn json_list<T>(items: &[T], to_json: impl Fn(&T) -> String) -> String {
    let parts: Vec<String> = items.iter().map(to_json).collect();
    format!("[{}]", parts.join(","))
}

fn json_start(status: &str) -> String {
    format!("{{\"tool\":\"data-authenticator\",\"version\":\"{VERSION}\",\"status\":\"{status}\"")
}

/// An error an agent can read with the same JSON parser as every result.
pub fn error_to_json(error: &str) -> String {
    format!("{},\"error\":{}}}", json_start("error"), json_text(error))
}

// ----- profile -------------------------------------------------------------

/// Facts about one column. Text values are never included, because they may
/// be private.
#[derive(Debug, Clone, PartialEq)]
pub struct ColumnProfile {
    pub name: String,
    /// `integer`, `number`, `date`, `text` or `empty`.
    pub kind: &'static str,
    pub missing: usize,
    pub distinct: usize,
    /// Values that do not fit `kind`, e.g. "abc" in a number column.
    pub misfits: usize,
    pub min: Option<String>,
    pub max: Option<String>,
}

pub fn profile_table(table: &Table, decimal_comma: bool) -> Vec<ColumnProfile> {
    (0..table.headers.len())
        .map(|index| profile_column(table, index, decimal_comma))
        .collect()
}

fn profile_column(table: &Table, index: usize, decimal_comma: bool) -> ColumnProfile {
    let values: Vec<&str> = table
        .records
        .iter()
        .map(|record| cell(record, index))
        .filter(|value| !value.is_empty())
        .collect();

    let distinct: HashSet<&str> = values.iter().copied().collect();

    let mut profile = ColumnProfile {
        name: table.headers[index].clone(),
        kind: if values.is_empty() { "empty" } else { "text" },
        missing: table.records.len() - values.len(),
        distinct: distinct.len(),
        misfits: 0,
        min: None,
        max: None,
    };

    // A few wrong values should not hide what the column is meant to be, so
    // 90 percent matching values are enough.
    let enough = |count: usize| count > 0 && count * 10 >= values.len() * 9;

    let numbers: Vec<f64> = values
        .iter()
        .filter_map(|value| parse_number(value, decimal_comma))
        .collect();

    // Codes such as 007 or the postcode 01067 are text, not numbers.
    let has_codes = values.iter().any(|value| {
        value.len() > 1 && value.starts_with('0') && value.bytes().all(|byte| byte.is_ascii_digit())
    });

    if enough(numbers.len()) && !has_codes {
        let whole = numbers.iter().all(|number| number.fract() == 0.0);
        let min = numbers.iter().copied().fold(f64::INFINITY, f64::min);
        let max = numbers.iter().copied().fold(f64::NEG_INFINITY, f64::max);

        profile.kind = if whole { "integer" } else { "number" };
        profile.misfits = values.len() - numbers.len();
        profile.min = Some(format_number(min));
        profile.max = Some(format_number(max));
        return profile;
    }

    let dates: Vec<String> = values
        .iter()
        .filter_map(|value| to_iso_date(value))
        .collect();

    if enough(dates.len()) {
        profile.kind = "date";
        profile.misfits = values.len() - dates.len();
        profile.min = dates.iter().min().cloned();
        profile.max = dates.iter().max().cloned();
    }

    profile
}

/// Columns that identify every row, so they are safe keys for `join`.
pub fn key_candidates(table: &Table, columns: &[ColumnProfile]) -> Vec<String> {
    columns
        .iter()
        .filter(|column| column.distinct > 0 && column.distinct == table.records.len())
        .map(|column| column.name.clone())
        .collect()
}

pub fn delimiter_name(delimiter: u8) -> &'static str {
    match delimiter {
        b';' => "semicolon",
        b'\t' => "tab",
        b'|' => "pipe",
        _ => "comma",
    }
}

pub fn profile_to_json(table: &Table, columns: &[ColumnProfile], redact: bool) -> String {
    // Naming the fields once and listing plain arrays costs fewer tokens
    // than repeating every field name for every column.
    let rows = json_list(columns, |column| {
        let range = |value: &Option<String>| match value {
            Some(value) if !redact => json_text(value),
            _ => "null".to_string(),
        };

        format!(
            "[{},\"{}\",{},{},{},{},{}]",
            json_text(&column.name),
            column.kind,
            column.missing,
            column.distinct,
            column.misfits,
            range(&column.min),
            range(&column.max)
        )
    });

    format!(
        "{},\"records\":{},\"empty_rows\":{},\"misaligned_rows\":{},\
         \"delimiter\":\"{}\",\"key_candidates\":{},\
         \"fields\":[\"name\",\"type\",\"missing\",\"distinct\",\"misfits\",\"min\",\"max\"],\
         \"columns\":{rows}}}",
        json_start("ok"),
        table.records.len(),
        table.empty_rows,
        table.misaligned_rows.len(),
        delimiter_name(table.delimiter),
        json_list(&key_candidates(table, columns), |name| json_text(name)),
    )
}

// ----- join ----------------------------------------------------------------

#[derive(Debug, Clone, Copy)]
pub struct JoinOptions<'a> {
    pub left_key: &'a str,
    pub right_key: &'a str,
    /// Also keep left rows without a partner (left join).
    pub keep_left: bool,
    pub ignore_case: bool,
}

/// What a join did. It names row numbers, never the key values themselves.
#[derive(Debug, Clone, Default)]
pub struct JoinReport {
    pub left_records: usize,
    pub right_records: usize,
    pub left_matched: usize,
    pub right_matched: usize,
    pub left_unmatched_rows: Vec<usize>,
    pub right_unmatched_rows: Vec<usize>,
    pub left_missing_keys: usize,
    pub right_missing_keys: usize,
    /// Rows whose key already appeared in an earlier row of the same file.
    pub left_duplicate_keys: usize,
    pub right_duplicate_keys: usize,
    pub output_records: usize,
    pub warnings: Vec<String>,
}

/// A many-to-many join multiplies rows. Above this size it is almost
/// certainly the wrong key and would only fill the disk.
const MAX_MANY_TO_MANY_ROWS: usize = 10_000_000;

fn join_key(record: &StringRecord, index: usize, ignore_case: bool) -> String {
    let key = cell(record, index);

    if ignore_case {
        key.to_lowercase()
    } else {
        key.to_string()
    }
}

/// Positions of the records for each key. Rows without a key are left out:
/// two missing keys are not the same person.
fn index_by_key(table: &Table, column: usize, ignore_case: bool) -> HashMap<String, Vec<usize>> {
    let mut index: HashMap<String, Vec<usize>> = HashMap::new();

    for (position, record) in table.records.iter().enumerate() {
        let key = join_key(record, column, ignore_case);

        if !key.is_empty() {
            index.entry(key).or_default().push(position);
        }
    }

    index
}

/// Rows without a partner, and the number of rows with an empty key.
fn unmatched(
    table: &Table,
    column: usize,
    other: &HashMap<String, Vec<usize>>,
    ignore_case: bool,
) -> (Vec<usize>, usize) {
    let mut rows = Vec::new();
    let mut missing = 0;

    for (record, row) in table.records.iter().zip(&table.rows) {
        let key = join_key(record, column, ignore_case);

        if key.is_empty() {
            missing += 1;
        }

        if !other.contains_key(&key) {
            rows.push(*row);
        }
    }

    (rows, missing)
}

/// Compare the keys of two tables without writing anything.
pub fn check_join(left: &Table, right: &Table, options: &JoinOptions) -> Result<JoinReport> {
    left.require_aligned()
        .map_err(|error| format!("Left file: {error}"))?;
    right
        .require_aligned()
        .map_err(|error| format!("Right file: {error}"))?;

    let left_column = left
        .column(options.left_key)
        .map_err(|error| format!("Left file: {error}"))?;
    let right_column = right
        .column(options.right_key)
        .map_err(|error| format!("Right file: {error}"))?;

    let ignore_case = options.ignore_case;
    let left_index = index_by_key(left, left_column, ignore_case);
    let right_index = index_by_key(right, right_column, ignore_case);

    let (left_unmatched_rows, left_missing_keys) =
        unmatched(left, left_column, &right_index, ignore_case);
    let (right_unmatched_rows, right_missing_keys) =
        unmatched(right, right_column, &left_index, ignore_case);

    let mut report = JoinReport {
        left_records: left.records.len(),
        right_records: right.records.len(),
        left_matched: left.records.len() - left_unmatched_rows.len(),
        right_matched: right.records.len() - right_unmatched_rows.len(),
        left_missing_keys,
        right_missing_keys,
        left_duplicate_keys: left.records.len() - left_missing_keys - left_index.len(),
        right_duplicate_keys: right.records.len() - right_missing_keys - right_index.len(),
        ..JoinReport::default()
    };

    let mut repeated_in_both = 0;
    // Output rows that repeat a record already used in another output row.
    let mut left_copies = 0;
    let mut right_copies = 0;

    for (key, positions) in &left_index {
        if let Some(partners) = right_index.get(key) {
            report.output_records += positions.len() * partners.len();
            left_copies += positions.len() * (partners.len() - 1);
            right_copies += partners.len() * (positions.len() - 1);

            if positions.len() > 1 && partners.len() > 1 {
                repeated_in_both += 1;
            }
        }
    }

    if options.keep_left {
        report.output_records += left_unmatched_rows.len();
    }

    // Copies on one side are normal: one patient, many visits. Copies on
    // both sides usually mean that one file has unwanted duplicates.
    if left_copies > 0 && right_copies > 0 {
        report.warnings.push(format!(
            "Keys are repeated in both files, so {left_copies} left and {right_copies} right record(s) appear again in the result. Sums may count them twice."
        ));
    }

    if !ignore_case {
        // Would P001 and p001 have matched?
        let relaxed = index_by_key(right, right_column, true);
        let (still_unmatched, _) = unmatched(left, left_column, &relaxed, true);
        let more = left_unmatched_rows.len() - still_unmatched.len();

        if more > 0 {
            report.warnings.push(format!(
                "{more} more left row(s) would match with --ignore-case."
            ));
        }
    }

    if report.left_matched == 0 {
        report
            .warnings
            .push("No keys match. Check that --on names the right columns.".to_string());
    }

    if repeated_in_both > 0 && report.output_records > MAX_MANY_TO_MANY_ROWS {
        return Err(format!(
            "The join would create {} rows because keys are repeated in both files. Remove duplicates or use a more specific key.",
            report.output_records
        ));
    }

    report.left_unmatched_rows = left_unmatched_rows;
    report.right_unmatched_rows = right_unmatched_rows;

    Ok(report)
}

/// Header of the joined file: all left columns, then the right columns
/// without the key. A repeated name gets `_right` at the end.
fn joined_headers(left: &Table, right: &Table, right_key: usize) -> Vec<String> {
    let mut headers = left.headers.clone();

    for (index, name) in right.headers.iter().enumerate() {
        if index == right_key {
            continue;
        }

        let mut name = name.clone();

        while headers.iter().any(|used| used.eq_ignore_ascii_case(&name)) {
            name.push_str("_right");
        }

        headers.push(name);
    }

    headers
}

/// Write the joined rows in the order of the left file.
pub fn write_join(
    left: &Table,
    right: &Table,
    options: &JoinOptions,
    output: &str,
    inputs: &[&str],
    force: bool,
) -> Result<()> {
    let left_key = left.column(options.left_key)?;
    let right_key = right.column(options.right_key)?;
    let right_index = index_by_key(right, right_key, options.ignore_case);

    let needs_bom = left.needs_bom || right.needs_bom;
    let file = create_output(output, inputs, force, needs_bom)?;
    let mut writer = WriterBuilder::new()
        .delimiter(left.delimiter)
        .from_writer(file);

    let failed = |error: csv::Error| format!("Could not write '{output}': {error}");

    writer
        .write_record(joined_headers(left, right, right_key))
        .map_err(failed)?;

    let nothing = StringRecord::new();

    for record in &left.records {
        let key = join_key(record, left_key, options.ignore_case);

        let partners: Vec<&StringRecord> = match right_index.get(&key) {
            Some(found) => found.iter().map(|&at| &right.records[at]).collect(),
            None if options.keep_left => vec![&nothing],
            None => continue,
        };

        for partner in partners {
            // Short rows are filled up so that columns never shift.
            let left_cells = (0..left.headers.len()).map(|at| record.get(at).unwrap_or(""));
            let right_cells = (0..right.headers.len())
                .filter(|&at| at != right_key)
                .map(|at| partner.get(at).unwrap_or(""));

            writer
                .write_record(left_cells.chain(right_cells))
                .map_err(failed)?;
        }
    }

    finish_csv(writer)
}

pub fn join_to_json(report: &JoinReport, output: Option<&str>, limit: usize) -> String {
    let side =
        |records: usize, matched: usize, unmatched: &[usize], missing: usize, duplicates: usize| {
            let shown = &unmatched[..limit.min(unmatched.len())];

            format!(
                "{{\"records\":{records},\"matched\":{matched},\"unmatched\":{},\
             \"missing_keys\":{missing},\"duplicate_keys\":{duplicates},\
             \"unmatched_rows\":{}}}",
                unmatched.len(),
                json_list(shown, usize::to_string)
            )
        };

    let status = if report.warnings.is_empty() {
        "ok"
    } else {
        "warning"
    };

    format!(
        "{},\"output\":{},\"output_records\":{},\"left\":{},\"right\":{},\"warnings\":{}}}",
        json_start(status),
        output.map_or("null".to_string(), json_text),
        report.output_records,
        side(
            report.left_records,
            report.left_matched,
            &report.left_unmatched_rows,
            report.left_missing_keys,
            report.left_duplicate_keys
        ),
        side(
            report.right_records,
            report.right_matched,
            &report.right_unmatched_rows,
            report.right_missing_keys,
            report.right_duplicate_keys
        ),
        json_list(&report.warnings, |warning| json_text(warning)),
    )
}

// ----- stats ---------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Calculation {
    Sum,
    Avg,
    Min,
    Max,
}

impl Calculation {
    pub fn as_str(&self) -> &'static str {
        match self {
            Calculation::Sum => "sum",
            Calculation::Avg => "avg",
            Calculation::Min => "min",
            Calculation::Max => "max",
        }
    }
}

#[derive(Debug, Clone, Default)]
pub struct StatsOptions {
    pub group_by: Vec<String>,
    pub calculations: Vec<(Calculation, String)>,
    /// Group columns whose values are replaced by labels such as `name#1`.
    pub hide: Vec<String>,
    pub decimal_comma: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub enum StatValue {
    Count(usize),
    Number(f64),
    Date(String),
    /// The group had no usable value.
    None,
}

impl StatValue {
    pub fn to_text(&self) -> String {
        match self {
            StatValue::Count(count) => count.to_string(),
            StatValue::Number(number) => format_number(*number),
            StatValue::Date(date) => date.clone(),
            StatValue::None => String::new(),
        }
    }

    fn to_json(&self) -> String {
        match self {
            StatValue::Date(date) => json_text(date),
            StatValue::None => "null".to_string(),
            _ => self.to_text(),
        }
    }
}

/// Values of a calculated column that could not be used.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkippedValues {
    pub column: String,
    pub missing: usize,
    pub not_usable: usize,
}

#[derive(Debug, Clone)]
pub struct StatsReport {
    pub records: usize,
    /// Group columns first, then `count`, then the calculations.
    pub headers: Vec<String>,
    /// Largest group first.
    pub groups: Vec<(Vec<String>, Vec<StatValue>)>,
    pub skipped: Vec<SkippedValues>,
}

/// Running totals for one calculation in one group.
#[derive(Debug, Clone, Default)]
struct Totals {
    count: usize,
    sum: f64,
    min: Option<f64>,
    max: Option<f64>,
    first_date: Option<String>,
    last_date: Option<String>,
}

impl Totals {
    fn add_number(&mut self, number: f64) {
        self.count += 1;
        self.sum += number;
        self.min = Some(self.min.map_or(number, |min| min.min(number)));
        self.max = Some(self.max.map_or(number, |max| max.max(number)));
    }

    fn add_date(&mut self, date: String) {
        // ISO dates sort correctly as text.
        if self.first_date.as_ref().is_none_or(|first| date < *first) {
            self.first_date = Some(date.clone());
        }

        if self.last_date.as_ref().is_none_or(|last| date > *last) {
            self.last_date = Some(date);
        }
    }

    fn result(&self, calculation: Calculation, is_date: bool) -> StatValue {
        if is_date {
            let date = match calculation {
                Calculation::Min => &self.first_date,
                _ => &self.last_date,
            };

            return date.clone().map_or(StatValue::None, StatValue::Date);
        }

        // 0.1 + 0.2 - 0.3 leaves a tiny rounding error in every computer.
        let largest = self
            .min
            .unwrap_or(0.0)
            .abs()
            .max(self.max.unwrap_or(0.0).abs());
        let sum = if self.sum.abs() < largest * 1e-12 {
            0.0
        } else {
            self.sum
        };

        let number = match calculation {
            Calculation::Sum if self.count > 0 => Some(sum),
            Calculation::Avg if self.count > 0 => Some(sum / self.count as f64),
            Calculation::Min => self.min,
            Calculation::Max => self.max,
            _ => None,
        };

        number.map_or(StatValue::None, StatValue::Number)
    }
}

pub fn calculate_stats(table: &Table, options: &StatsOptions) -> Result<StatsReport> {
    table.require_aligned()?;

    let group_columns = options
        .group_by
        .iter()
        .map(|name| table.column(name))
        .collect::<Result<Vec<usize>>>()?;

    let mut hidden = Vec::new();

    for name in &options.hide {
        let column = table.column(name)?;

        if !group_columns.contains(&column) {
            return Err(format!(
                "--hide {name} has no effect, because it is not a --group-by column."
            ));
        }

        hidden.push(column);
    }

    let mut calculations = Vec::new();

    for (calculation, name) in &options.calculations {
        let column = table.column(name)?;
        let kind = profile_column(table, column, options.decimal_comma).kind;

        // First and last date are useful; a sum of dates is not.
        let is_date = kind == "date" && matches!(calculation, Calculation::Min | Calculation::Max);

        calculations.push((*calculation, column, is_date));
    }

    let mut skipped: Vec<SkippedValues> = Vec::new();
    let mut groups: HashMap<Vec<String>, (usize, Vec<Totals>)> = HashMap::new();

    for record in &table.records {
        let key: Vec<String> = group_columns
            .iter()
            .map(|&column| match cell(record, column) {
                "" => "(missing)".to_string(),
                value => value.to_string(),
            })
            .collect();

        let (count, totals) = groups
            .entry(key)
            .or_insert_with(|| (0, vec![Totals::default(); calculations.len()]));

        *count += 1;

        for (totals, (_, column, is_date)) in totals.iter_mut().zip(&calculations) {
            let value = cell(record, *column);

            if *is_date {
                if let Some(date) = to_iso_date(value) {
                    totals.add_date(date);
                }
            } else if let Some(number) = parse_number(value, options.decimal_comma) {
                totals.add_number(number);
            }
        }
    }

    // Report every value that was left out, once per column.
    for (_, column, is_date) in &calculations {
        let name = &table.headers[*column];

        if skipped.iter().any(|entry| entry.column == *name) {
            continue;
        }

        let mut entry = SkippedValues {
            column: name.clone(),
            missing: 0,
            not_usable: 0,
        };

        for record in &table.records {
            let value = cell(record, *column);

            if value.is_empty() {
                entry.missing += 1;
            } else if (*is_date && to_iso_date(value).is_none())
                || (!*is_date && parse_number(value, options.decimal_comma).is_none())
            {
                entry.not_usable += 1;
            }
        }

        if entry.missing + entry.not_usable > 0 {
            skipped.push(entry);
        }
    }

    let mut sorted: Vec<_> = groups.into_iter().collect();
    sorted.sort_by(|(key_a, (count_a, _)), (key_b, (count_b, _))| {
        count_b.cmp(count_a).then_with(|| key_a.cmp(key_b))
    });

    let mut headers: Vec<String> = group_columns
        .iter()
        .map(|&column| table.headers[column].clone())
        .collect();

    headers.push("count".to_string());

    for (calculation, column, _) in &calculations {
        headers.push(format!(
            "{}_{}",
            calculation.as_str(),
            table.headers[*column]
        ));
    }

    let mut labels: HashMap<(usize, String), String> = HashMap::new();
    let mut label_counts: HashMap<usize, usize> = HashMap::new();

    let groups = sorted
        .into_iter()
        .map(|(mut key, (count, totals))| {
            for (value, column) in key.iter_mut().zip(&group_columns) {
                if hidden.contains(column) && value != "(missing)" {
                    let label = labels.entry((*column, value.clone())).or_insert_with(|| {
                        let number = label_counts.entry(*column).or_insert(0);
                        *number += 1;
                        format!("{}#{number}", table.headers[*column])
                    });

                    *value = label.clone();
                }
            }

            let mut values = vec![StatValue::Count(count)];

            for (totals, (calculation, _, is_date)) in totals.iter().zip(&calculations) {
                values.push(totals.result(*calculation, *is_date));
            }

            (key, values)
        })
        .collect();

    Ok(StatsReport {
        records: table.records.len(),
        headers,
        groups,
        skipped,
    })
}

pub fn write_stats(
    report: &StatsReport,
    table: &Table,
    options: &StatsOptions,
    output: &str,
    input: &str,
    force: bool,
) -> Result<()> {
    let file = create_output(output, &[input], force, table.needs_bom)?;
    let mut writer = WriterBuilder::new()
        .delimiter(table.delimiter)
        .from_writer(file);

    let failed = |error: csv::Error| format!("Could not write '{output}': {error}");

    writer.write_record(&report.headers).map_err(failed)?;

    for (key, values) in &report.groups {
        let values = values.iter().map(|value| match value {
            StatValue::Number(_) if options.decimal_comma => value.to_text().replace('.', ","),
            _ => value.to_text(),
        });

        writer
            .write_record(key.iter().cloned().chain(values))
            .map_err(failed)?;
    }

    finish_csv(writer)
}

pub fn stats_to_json(report: &StatsReport, output: Option<&str>, limit: usize) -> String {
    let shown = &report.groups[..limit.min(report.groups.len())];

    let rows = json_list(shown, |(key, values)| {
        let cells: Vec<String> = key
            .iter()
            .map(|value| json_text(value))
            .chain(values.iter().map(StatValue::to_json))
            .collect();

        format!("[{}]", cells.join(","))
    });

    let skipped = json_list(&report.skipped, |entry| {
        format!(
            "{{\"column\":{},\"missing\":{},\"not_usable\":{}}}",
            json_text(&entry.column),
            entry.missing,
            entry.not_usable
        )
    });

    format!(
        "{},\"output\":{},\"records\":{},\"groups\":{},\"truncated\":{},\
         \"skipped\":{skipped},\"fields\":{},\"rows\":{rows}}}",
        json_start("ok"),
        output.map_or("null".to_string(), json_text),
        report.records,
        report.groups.len(),
        shown.len() < report.groups.len(),
        json_list(&report.headers, |header| json_text(header)),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn analyze_reader(data: &[u8]) -> Result<ValidationReport> {
        analyze_reader_with(data, &Options::default())
    }

    fn fix_csv(input: &str, output: &str, dry_run: bool) -> Result<FixReport> {
        fix_csv_with(input, output, dry_run, &Options::default())
    }

    fn report_to_json(report: &ValidationReport, elapsed_us: u128, redact: bool) -> String {
        report_to_json_with(report, elapsed_us, redact, None)
    }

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
        let report = analyze_reader(sample_csv().as_bytes()).expect("CSV analysis should work");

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
        assert!(result.err().unwrap_or_default().contains("blood_group"));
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

        let report = analyze_reader(csv_data.as_bytes()).expect("CSV analysis should work");

        let redacted = redact_report(&report);

        assert_eq!(redacted.issues.len(), 2);
        assert_eq!(redacted.issues[0].patient_id, "ID#1");
        assert_eq!(redacted.issues[1].patient_id, "ID#2");
    }

    #[test]
    fn json_escaping_handles_special_characters() {
        let escaped = escape_json("hello \"world\"\nnext\\line\tend");

        assert_eq!(escaped, "hello \\\"world\\\"\\nnext\\\\line\\tend");
    }

    #[test]
    fn json_output_contains_expected_fields() {
        let report = analyze_reader(sample_csv().as_bytes()).expect("CSV analysis should work");

        let json = report_to_json(&report, 100, true);

        assert!(json.contains("\"tool\":\"data-authenticator\""));
        assert!(json.contains("\"redacted\":true"));
        assert!(json.contains("\"elapsed_us\":100"));
        assert!(json.contains("\"issues\":["));
    }

    #[test]
    fn fix_csv_normalizes_safe_formatting() {
        let base =
            std::env::temp_dir().join(format!("data_authenticator_fix_{}", std::process::id()));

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

        let fixed = fs::read_to_string(&output).expect("read fixed CSV");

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

        fs::write(&path, "patient_id,name,age,blood_group,date\n").expect("write test CSV");

        let path_string = path.to_string_lossy().to_string();

        let result = fix_csv(&path_string, &path_string, false);

        assert!(result.is_err());

        let _ = fs::remove_file(path);
    }

    #[test]
    fn dry_run_does_not_create_output() {
        let base =
            std::env::temp_dir().join(format!("data_authenticator_dry_{}", std::process::id()));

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

        let by_date = analyze_reader_with(csv.as_bytes(), &options).expect("analysis");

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
        let base =
            std::env::temp_dir().join(format!("data_authenticator_semi_{}", std::process::id()));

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
