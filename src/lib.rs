use csv::{ByteRecord, ReaderBuilder, Trim, WriterBuilder};
use std::collections::hash_map::DefaultHasher;
use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::rc::Rc;

pub type Result<T> = std::result::Result<T, String>;

/// Version string, taken from Cargo.toml so it is defined in exactly one place.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");

// ---------------------------------------------------------------------------
// Options
// ---------------------------------------------------------------------------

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
}

impl Default for Options {
    fn default() -> Self {
        Options {
            delimiter: None,
            unique_key: UniqueKey::Id,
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

/// Human name of a delimiter byte, for reports.
pub fn delimiter_name(delimiter: u8) -> &'static str {
    match delimiter {
        b';' => "semicolon",
        b'\t' => "tab",
        b'|' => "pipe",
        _ => "comma",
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

// ---------------------------------------------------------------------------
// Reading input: streaming, any encoding Excel writes, any header spelling
// ---------------------------------------------------------------------------

/// Bytes read ahead to detect the delimiter. Only the header line is used.
const SNIFF_BYTES: u64 = 64 * 1024;

/// A CSV byte stream: a file or stdin, read in chunks, never loaded whole.
pub type Source = Box<dyn Read>;

fn sniff<R: Read + 'static>(
    mut reader: R,
    delimiter: Option<u8>,
    what: &str,
) -> Result<(Source, u8)> {
    let mut prefix = Vec::with_capacity(8 * 1024);

    (&mut reader)
        .take(SNIFF_BYTES)
        .read_to_end(&mut prefix)
        .map_err(|error| format!("Could not read {what}: {error}"))?;

    let without_bom = prefix.strip_prefix(b"\xef\xbb\xbf").unwrap_or(&prefix);

    if without_bom.iter().all(|byte| byte.is_ascii_whitespace()) {
        return Err(format!("{what} is empty: no header line was found."));
    }

    let delimiter = delimiter.unwrap_or_else(|| detect_delimiter(without_bom));
    let source: Source = Box::new(Cursor::new(prefix).chain(reader));

    Ok((source, delimiter))
}

/// Open a file, or stdin for `-`, and detect its delimiter.
pub fn open_source(path: &str, delimiter: Option<u8>) -> Result<(Source, u8)> {
    if path == "-" {
        return sniff(io::stdin(), delimiter, "CSV input from stdin");
    }

    let file = File::open(path)
        .map_err(|error| format!("Could not open CSV '{path}': {error}"))?;

    sniff(file, delimiter, &format!("CSV '{path}'"))
}

/// Like `open_source`, for any reader (used by tests and library callers).
pub fn source_from_reader<R: Read + 'static>(
    reader: R,
    delimiter: Option<u8>,
) -> Result<(Source, u8)> {
    sniff(reader, delimiter, "CSV input")
}

fn csv_reader<R: Read>(source: R, delimiter: u8) -> csv::Reader<R> {
    ReaderBuilder::new()
        .trim(Trim::None)
        .flexible(true)
        .delimiter(delimiter)
        .from_reader(source)
}

/// Wraps the input and remembers where newlines are, so every record gets
/// its true line number in the file. (The csv crate does not count blank
/// lines, which would shift every number after a blank line.) Only
/// newlines that have been read but not yet looked up are kept, so memory
/// stays at one read buffer.
struct LineTracker<R> {
    inner: R,
    offset: u64,
    /// True once the current line has a byte other than `\r`.
    line_has_content: bool,
    /// (offset of each newline, whether the line it ends was blank)
    newlines: Rc<RefCell<VecDeque<(u64, bool)>>>,
}

impl<R: Read> Read for LineTracker<R> {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let count = self.inner.read(buffer)?;
        let mut newlines = self.newlines.borrow_mut();

        for (index, byte) in buffer[..count].iter().enumerate() {
            match *byte {
                b'\n' => {
                    newlines.push_back((self.offset + index as u64, !self.line_has_content));
                    self.line_has_content = false;
                }
                b'\r' => {}
                _ => self.line_has_content = true,
            }
        }

        self.offset += count as u64;
        Ok(count)
    }
}

/// Turns a record's byte offset into a 1-based line number. Offsets must be
/// asked for in increasing order, which is how records are read.
struct LineCounter {
    newlines: Rc<RefCell<VecDeque<(u64, bool)>>>,
    line: usize,
}

impl LineCounter {
    fn line_of(&mut self, record: &ByteRecord) -> usize {
        let byte = record.position().map(|position| position.byte()).unwrap_or(0);
        let mut newlines = self.newlines.borrow_mut();

        // A record never starts on a newline byte; if the reported offset is
        // one (after `\r` or a blank line), that newline ends an earlier line.
        while matches!(newlines.front(), Some((offset, _)) if *offset <= byte) {
            newlines.pop_front();
            self.line += 1;
        }

        // The csv crate reports a record that follows blank lines at the
        // start of the first blank line. Skip the remaining blank lines.
        let mut expected = byte + 1;

        while let Some((offset, blank)) = newlines.front().copied() {
            if !blank || offset > expected + 1 {
                break;
            }

            newlines.pop_front();
            self.line += 1;
            expected = offset + 1;
        }

        self.line
    }
}

fn tracked_reader(source: Source, delimiter: u8) -> (csv::Reader<LineTracker<Source>>, LineCounter) {
    let newlines = Rc::new(RefCell::new(VecDeque::new()));
    let tracker = LineTracker {
        inner: source,
        offset: 0,
        line_has_content: false,
        newlines: Rc::clone(&newlines),
    };

    (csv_reader(tracker, delimiter), LineCounter { newlines, line: 1 })
}

/// Windows-1252 characters for bytes 0x80..=0x9F. Every other byte maps to
/// the Unicode code point of the same number (ISO-8859-1).
const CP1252_HIGH: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ',
    '\u{8d}', 'Ž', '\u{8f}', '\u{90}', '‘', '’', '“', '”', '•', '–', '—', '˜',
    '™', 'š', '›', 'œ', '\u{9d}', 'ž', 'Ÿ',
];

/// Decode one field. UTF-8 is tried first; anything else is read as
/// Windows-1252, the encoding Excel on Windows uses for "CSV" files in
/// Germany and most of Europe. Returns the text and whether the fallback
/// was needed. Input is never rejected for its encoding.
pub fn decode_text(bytes: &[u8]) -> (String, bool) {
    match std::str::from_utf8(bytes) {
        Ok(text) => (text.to_string(), false),
        Err(_) => (
            bytes
                .iter()
                .map(|&byte| match byte {
                    0x80..=0x9f => CP1252_HIGH[(byte - 0x80) as usize],
                    _ => byte as char,
                })
                .collect(),
            true,
        ),
    }
}

fn decode_record(record: &ByteRecord) -> (Vec<String>, bool) {
    let mut converted = false;

    let fields = record
        .iter()
        .map(|bytes| {
            let (text, fallback) = decode_text(bytes);
            converted |= fallback;
            text
        })
        .collect();

    (fields, converted)
}

/// Canonical form of a column name: lower case, words joined by `_`.
/// `Patient ID`, `patient-id` and `PATIENT_ID` all become `patient_id`.
pub fn normalize_header(name: &str) -> String {
    let name = name.trim_start_matches('\u{feff}').trim();
    let mut normalized = String::new();
    let mut last_was_separator = false;

    for character in name.chars() {
        if character.is_alphanumeric() {
            normalized.extend(character.to_lowercase());
            last_was_separator = false;
        } else if !normalized.is_empty() && !last_was_separator {
            normalized.push('_');
            last_was_separator = true;
        }
    }

    while normalized.ends_with('_') {
        normalized.pop();
    }

    normalized
}

/// Find a column by name. Exact canonical match first, then a match that
/// also ignores underscores (`PatientID` finds `patient_id`).
pub fn find_column(keys: &[String], wanted: &str) -> Option<usize> {
    let wanted = normalize_header(wanted);

    if let Some(index) = keys.iter().position(|key| *key == wanted) {
        return Some(index);
    }

    let squashed = wanted.replace('_', "");

    keys.iter()
        .position(|key| !key.is_empty() && key.replace('_', "") == squashed)
}

fn read_header<R: Read>(reader: &mut csv::Reader<R>) -> Result<(Vec<String>, Vec<String>)> {
    let record = reader
        .byte_headers()
        .map_err(|error| format!("Could not read CSV headers: {error}"))?
        .clone();

    let (names, _) = decode_record(&record);
    let names: Vec<String> = names
        .iter()
        .map(|name| name.trim_start_matches('\u{feff}').trim().to_string())
        .collect();
    let keys = names.iter().map(|name| normalize_header(name)).collect();

    Ok((names, keys))
}

fn duplicate_headers(keys: &[String]) -> Vec<String> {
    let mut seen = HashSet::new();
    let mut duplicates = Vec::new();

    for key in keys {
        if !key.is_empty() && !seen.insert(key) && !duplicates.contains(key) {
            duplicates.push(key.clone());
        }
    }

    duplicates
}

/// True for a cell that Excel or LibreOffice may run as a formula when the
/// file is opened (CSV/formula injection): `=...`, `@...`, `+cmd`, `-cmd`.
/// Plain numbers such as `-5` or `+49 151...` are not flagged.
pub fn looks_like_formula(value: &str) -> bool {
    let text = value.trim_start();
    let mut characters = text.chars();

    match characters.next() {
        Some('=') | Some('@') => true,
        Some('+') | Some('-') => matches!(
            characters.next(),
            Some(next) if next.is_ascii_alphabetic() || next == '(' || next == '='
        ),
        _ => false,
    }
}

/// Facts about the raw input that are not data-quality issues but that a
/// person or agent should know before trusting the file.
#[derive(Debug, Clone, Default)]
pub struct InputStats {
    pub converted_rows: usize,
    pub first_converted: usize,
    pub ragged_rows: usize,
    pub first_ragged: usize,
    pub formula_cells: usize,
    pub first_formula: usize,
    pub duplicate_headers: Vec<String>,
}

impl InputStats {
    fn observe(&mut self, line: usize, fields: &[String], converted: bool, width: usize) {
        if converted {
            if self.converted_rows == 0 {
                self.first_converted = line;
            }
            self.converted_rows += 1;
        }

        if fields.len() != width {
            if self.ragged_rows == 0 {
                self.first_ragged = line;
            }
            self.ragged_rows += 1;
        }

        for field in fields {
            if looks_like_formula(field) {
                if self.formula_cells == 0 {
                    self.first_formula = line;
                }
                self.formula_cells += 1;
            }
        }
    }

    pub fn warnings(&self, width: usize) -> Vec<String> {
        let mut warnings = Vec::new();

        if !self.duplicate_headers.is_empty() {
            warnings.push(format!(
                "duplicate column name(s): {}; the first one is used",
                self.duplicate_headers.join(", ")
            ));
        }

        if self.converted_rows > 0 {
            warnings.push(format!(
                "{} row(s) are not UTF-8 and were read as Windows-1252 (Excel), first on line {}; `fix` writes a UTF-8 copy",
                self.converted_rows, self.first_converted
            ));
        }

        if self.ragged_rows > 0 {
            warnings.push(format!(
                "{} row(s) do not have {width} fields like the header, first on line {}; missing fields count as empty",
                self.ragged_rows, self.first_ragged
            ));
        }

        if self.formula_cells > 0 {
            warnings.push(format!(
                "{} cell(s) start like a spreadsheet formula (=, @, +, -), first on line {}; do not open the file in Excel untrusted",
                self.formula_cells, self.first_formula
            ));
        }

        warnings
    }
}

// ---------------------------------------------------------------------------
// Patient-record validation
// ---------------------------------------------------------------------------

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
            "Use a real YYYY-MM-DD date; `fix` converts 2024/2/9 and 09.02.2024 safely."
        }
        _ => "Review the original record.",
    }
}

pub const REQUIRED_COLUMNS: [&str; 5] =
    ["patient_id", "name", "age", "blood_group", "date"];

const VALID_BLOOD_GROUPS: [&str; 8] =
    ["A+", "A-", "B+", "B-", "AB+", "AB-", "O+", "O-"];

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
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
    /// Line number in the file: the header is line 1. For ordinary files this
    /// equals the spreadsheet row; it stays correct with blank lines.
    pub row: usize,
    pub patient_id: String,
    pub field: String,
    pub message: String,
    pub kind: IssueKind,
    /// For duplicates: the line where the key was first seen.
    pub first_seen: Option<usize>,
}

#[derive(Debug, Clone)]
pub struct ValidationReport {
    pub total_records: usize,
    pub missing_values: usize,
    pub duplicate_ids: usize,
    pub invalid_values: usize,
    pub issues: Vec<Issue>,
    /// Problems with the file itself (encoding, ragged rows, formulas...).
    pub warnings: Vec<String>,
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

    pub fn summary(&self) -> String {
        let mut text = format!(
            "DATA AUTHENTICATOR - DATA QUALITY REPORT\n\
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
        );

        for warning in &self.warnings {
            text.push_str(&format!("Warning: {warning}\n"));
        }

        text
    }
}

#[derive(Debug, Clone, Default)]
pub struct FixReport {
    pub trimmed_fields: usize,
    pub normalized_blood_groups: usize,
    pub normalized_dates: usize,
    pub total_changes: usize,
    pub records_processed: usize,
    /// Rows that were Windows-1252 and are written as UTF-8.
    pub converted_rows: usize,
    pub output_path: String,
    pub dry_run: bool,
}

fn required_column_indexes(keys: &[String]) -> Result<[usize; 5]> {
    let mut indexes = [0usize; 5];
    let mut missing = Vec::new();

    for (slot, column) in REQUIRED_COLUMNS.iter().enumerate() {
        match find_column(keys, column) {
            Some(index) => indexes[slot] = index,
            None => missing.push(*column),
        }
    }

    if !missing.is_empty() {
        let found: Vec<&str> = keys.iter().map(String::as_str).collect();

        return Err(format!(
            "CSV is missing required column(s): {}. Found: {}",
            missing.join(", "),
            found.join(", ")
        ));
    }

    Ok(indexes)
}

fn field_at(fields: &[String], index: usize) -> &str {
    fields.get(index).map(|value| value.trim()).unwrap_or("")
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
    match age.trim().parse::<u8>() {
        Ok(value) => value <= 130,
        Err(_) => false,
    }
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

/// Convert a date to YYYY-MM-DD only when the order is unambiguous:
/// year first (`2024/2/9`, `2024-2-9`) or the German day-first form with dots
/// (`09.02.2024`). Slash dates with the year last (`02/09/2024`) are US or EU
/// and are never guessed.
pub fn normalize_date(date: &str) -> Option<String> {
    let text = date.trim();
    let separator = text.chars().find(|character| !character.is_ascii_digit())?;

    if !matches!(separator, '-' | '/' | '.')
        || text
            .chars()
            .any(|character| !character.is_ascii_digit() && character != separator)
    {
        return None;
    }

    let parts: Vec<&str> = text.split(separator).collect();

    if parts.len() != 3 || parts.iter().any(|part| part.is_empty()) {
        return None;
    }

    let short = |part: &str| part.len() <= 2;

    let (year, month, day) = if parts[0].len() == 4 && short(parts[1]) && short(parts[2]) {
        (parts[0], parts[1], parts[2])
    } else if separator == '.' && parts[2].len() == 4 && short(parts[0]) && short(parts[1]) {
        (parts[2], parts[1], parts[0])
    } else {
        return None;
    };

    let candidate = format!("{year}-{month:0>2}-{day:0>2}");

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
        warnings: Vec::new(),
    }
}

pub fn count_records(path: &str) -> Result<usize> {
    let (source, delimiter) = open_source(path, None)?;
    let mut reader = csv_reader(source, delimiter);
    let mut record = ByteRecord::new();
    let mut count = 0;

    while reader
        .read_byte_record(&mut record)
        .map_err(|error| format!("Could not read CSV record: {error}"))?
    {
        count += 1;
    }

    Ok(count)
}

pub fn analyze_csv(path: &str) -> Result<ValidationReport> {
    analyze_csv_with(path, &Options::default())
}

/// Validate a file, or stdin when `path` is `-`. The file is streamed, so
/// memory use does not grow with the file size (apart from the duplicate
/// check, which keeps one key per record).
pub fn analyze_csv_with(path: &str, options: &Options) -> Result<ValidationReport> {
    let (source, delimiter) = open_source(path, options.delimiter)?;

    analyze_source(source, delimiter, options)
}

pub fn analyze_reader<R: Read + 'static>(reader: R) -> Result<ValidationReport> {
    analyze_reader_with(reader, &Options::default())
}

pub fn analyze_reader_with<R: Read + 'static>(
    reader: R,
    options: &Options,
) -> Result<ValidationReport> {
    let (source, delimiter) = source_from_reader(reader, options.delimiter)?;

    analyze_source(source, delimiter, options)
}

fn analyze_source(
    source: Source,
    delimiter: u8,
    options: &Options,
) -> Result<ValidationReport> {
    let (mut reader, mut lines) = tracked_reader(source, delimiter);
    let (_, keys) = read_header(&mut reader)?;
    let columns = required_column_indexes(&keys)?;
    let [id_col, _, age_col, blood_col, date_col] = columns;

    let mut report = empty_report();
    let mut stats = InputStats {
        duplicate_headers: duplicate_headers(&keys),
        ..InputStats::default()
    };
    let mut seen_keys: HashMap<String, usize> = HashMap::new();
    let mut record = ByteRecord::new();

    while reader
        .read_byte_record(&mut record)
        .map_err(|error| format!("Could not read CSV record: {error}"))?
    {
        report.total_records += 1;

        let line = lines.line_of(&record);
        let (fields, converted) = decode_record(&record);
        stats.observe(line, &fields, converted, keys.len());

        let patient_id = field_at(&fields, id_col);
        let date = field_at(&fields, date_col);
        let shown_id = if patient_id.is_empty() { "(Missing)" } else { patient_id };

        let issue = |field: &str, kind: IssueKind, message: String, first_seen: Option<usize>| Issue {
            row: line,
            patient_id: shown_id.to_string(),
            field: field.to_string(),
            message,
            kind,
            first_seen,
        };

        for (field, column) in REQUIRED_COLUMNS.iter().zip(columns.iter()) {
            if field_at(&fields, *column).is_empty() {
                report.missing_values += 1;
                report.issues.push(issue(field, IssueKind::Missing, format!("Missing {field}"), None));
            }
        }

        if !patient_id.is_empty() {
            if !is_valid_patient_id(patient_id) {
                report.invalid_values += 1;
                report.issues.push(issue(
                    "patient_id",
                    IssueKind::Invalid,
                    "Patient ID must use letters, numbers, hyphens or underscores".to_string(),
                    None,
                ));
            }

            let normalized_id = patient_id.to_ascii_uppercase();

            let key = match options.unique_key {
                UniqueKey::Id => normalized_id,
                UniqueKey::IdAndDate => format!("{normalized_id}|{date}"),
            };

            if let Some(first_row) = seen_keys.get(&key).copied() {
                report.duplicate_ids += 1;

                let what = match options.unique_key {
                    UniqueKey::Id => "Duplicate patient ID",
                    UniqueKey::IdAndDate => "Duplicate patient ID and date",
                };

                report.issues.push(issue(
                    "patient_id",
                    IssueKind::Duplicate,
                    format!("{what} (first seen on row {first_row})"),
                    Some(first_row),
                ));
            } else {
                seen_keys.insert(key, line);
            }
        }

        let age = field_at(&fields, age_col);

        if !age.is_empty() && !is_valid_age(age) {
            report.invalid_values += 1;
            report.issues.push(issue(
                "age",
                IssueKind::Invalid,
                "Age must be a whole number between 0 and 130".to_string(),
                None,
            ));
        }

        let blood_group = field_at(&fields, blood_col);

        if !blood_group.is_empty() && !is_valid_blood_group(blood_group) {
            report.invalid_values += 1;
            report.issues.push(issue(
                "blood_group",
                IssueKind::Invalid,
                "Unrecognized blood group format".to_string(),
                None,
            ));
        }

        if !date.is_empty() && !is_valid_date(date) {
            report.invalid_values += 1;
            report.issues.push(issue(
                "date",
                IssueKind::Invalid,
                "Date must be a real calendar date in YYYY-MM-DD format".to_string(),
                None,
            ));
        }
    }

    report.warnings = stats.warnings(keys.len());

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

fn json_string_list(items: &[String]) -> String {
    let quoted: Vec<String> = items
        .iter()
        .map(|item| format!("\"{}\"", escape_json(item)))
        .collect();

    format!("[{}]", quoted.join(","))
}

pub fn report_to_json(report: &ValidationReport, elapsed_us: u128, redact: bool) -> String {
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
        }},\"warnings\":{},\"issues\":[",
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
        shown < display_report.issues.len(),
        json_string_list(&display_report.warnings)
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

// ---------------------------------------------------------------------------
// Grouped output: one line per problem type instead of one per cell
// ---------------------------------------------------------------------------

/// All issues of one kind in one column, e.g. "age invalid".
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IssueGroup {
    pub field: String,
    pub kind: IssueKind,
    pub lines: Vec<usize>,
    /// Duplicates only: first-seen line for each entry of `lines`.
    pub first_seen: Vec<usize>,
}

/// Group issues by (column, kind), largest group first. A file with 100,000
/// bad ages becomes one group, not 100,000 JSON objects.
pub fn group_issues(issues: &[Issue]) -> Vec<IssueGroup> {
    let mut groups: BTreeMap<(String, IssueKind), IssueGroup> = BTreeMap::new();

    for issue in issues {
        let group = groups
            .entry((issue.field.clone(), issue.kind))
            .or_insert_with(|| IssueGroup {
                field: issue.field.clone(),
                kind: issue.kind,
                lines: Vec::new(),
                first_seen: Vec::new(),
            });

        group.lines.push(issue.row);

        if let Some(first) = issue.first_seen {
            group.first_seen.push(first);
        }
    }

    let mut groups: Vec<IssueGroup> = groups.into_values().collect();
    groups.sort_by_key(|group| std::cmp::Reverse(group.lines.len()));
    groups
}

/// Write line numbers as ranges: `[4,5,6,9]` -> `"4-6,9"`. At most
/// `max_items` ranges are written; the second value is how many line numbers
/// were left out.
pub fn compress_lines(lines: &[usize], max_items: usize) -> (String, usize) {
    let mut sorted = lines.to_vec();
    sorted.sort_unstable();
    sorted.dedup();

    let mut ranges: Vec<(usize, usize)> = Vec::new();

    for line in sorted.iter().copied() {
        match ranges.last_mut() {
            Some((_, end)) if *end + 1 == line => *end = line,
            _ => ranges.push((line, line)),
        }
    }

    let mut shown = 0;
    let parts: Vec<String> = ranges
        .iter()
        .take(max_items)
        .map(|(start, end)| {
            shown += end - start + 1;
            if start == end {
                start.to_string()
            } else {
                format!("{start}-{end}")
            }
        })
        .collect();

    (parts.join(","), sorted.len() - shown)
}

fn duplicate_pairs(group: &IssueGroup, max_items: usize) -> (String, usize) {
    let pairs: Vec<String> = group
        .lines
        .iter()
        .zip(group.first_seen.iter())
        .take(max_items)
        .map(|(line, first)| format!("{line}<{first}"))
        .collect();

    let shown = pairs.len();
    (pairs.join(","), group.lines.len() - shown)
}

fn status_word(report: &ValidationReport) -> &'static str {
    if report.issues.is_empty() {
        "PASS"
    } else {
        "FAIL"
    }
}

/// The most compact answer for an AI agent: one summary line, one line per
/// problem type, then warnings. Contains no patient IDs or names at all.
pub fn report_to_agent_text(report: &ValidationReport, source: &str, per_group: usize) -> String {
    let mut text = format!(
        "{} {source}: {} rows, {} clean, {} issues (missing {}, duplicate {}, invalid {})\n",
        status_word(report),
        report.total_records,
        report.clean_records(),
        report.issues.len(),
        report.missing_values,
        report.duplicate_ids,
        report.invalid_values
    );

    for group in group_issues(&report.issues) {
        let (lines, more) = if group.kind == IssueKind::Duplicate {
            duplicate_pairs(&group, per_group)
        } else {
            compress_lines(&group.lines, per_group)
        };

        let more = if more > 0 {
            format!(" +{more} more")
        } else {
            String::new()
        };

        let note = if group.kind == IssueKind::Duplicate {
            " (line<first seen)"
        } else {
            ""
        };

        text.push_str(&format!(
            "{} {} x{}: lines {lines}{more}{note} | {}\n",
            group.field,
            group.kind.as_str(),
            group.lines.len(),
            fix_hint(&group.field, group.kind)
        ));
    }

    for warning in &report.warnings {
        text.push_str(&format!("warning: {warning}\n"));
    }

    text
}

/// Grouped JSON: same summary as `report_to_json`, but issues are grouped
/// by column and kind with compressed line ranges. Contains no patient IDs.
pub fn report_to_grouped_json(report: &ValidationReport, elapsed_us: u128, per_group: usize) -> String {
    let groups: Vec<String> = group_issues(&report.issues)
        .iter()
        .map(|group| {
            let (lines, more) = if group.kind == IssueKind::Duplicate {
                duplicate_pairs(group, per_group)
            } else {
                compress_lines(&group.lines, per_group)
            };

            format!(
                "{{\"field\":\"{}\",\"kind\":\"{}\",\"count\":{},\"lines\":\"{}\",\"more\":{},\"hint\":\"{}\"}}",
                escape_json(&group.field),
                group.kind.as_str(),
                group.lines.len(),
                lines,
                more,
                escape_json(fix_hint(&group.field, group.kind))
            )
        })
        .collect();

    format!(
        "{{\"tool\":\"data-authenticator\",\"version\":\"{VERSION}\",\"status\":\"{}\",\"elapsed_us\":{elapsed_us},\
        \"summary\":{{\"total_records\":{},\"clean_records\":{},\"flagged_records\":{},\"missing_values\":{},\
        \"duplicate_ids\":{},\"invalid_values\":{},\"total_issues\":{}}},\"warnings\":{},\"groups\":[{}]}}",
        status_word(report).to_ascii_lowercase(),
        report.total_records,
        report.clean_records(),
        report.flagged_records(),
        report.missing_values,
        report.duplicate_ids,
        report.invalid_values,
        report.issues.len(),
        json_string_list(&report.warnings),
        groups.join(",")
    )
}

// ---------------------------------------------------------------------------
// fix
// ---------------------------------------------------------------------------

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

fn ensure_different_files(input: &str, output: &str) -> Result<()> {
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

pub fn fix_csv(input: &str, output: &str, dry_run: bool) -> Result<FixReport> {
    fix_csv_with(input, output, dry_run, &Options::default())
}

/// Write a cleaned copy. Only changes that cannot alter meaning are made:
/// trimming, blood-group case, unambiguous date formats, and re-encoding
/// Windows-1252 text as UTF-8. The original file is never touched.
pub fn fix_csv_with(
    input: &str,
    output: &str,
    dry_run: bool,
    options: &Options,
) -> Result<FixReport> {
    ensure_different_files(input, output)?;

    let (source, delimiter) = open_source(input, options.delimiter)?;
    let mut reader = csv_reader(source, delimiter);
    let (names, keys) = read_header(&mut reader)?;
    let [_, _, _, blood_col, date_col] = required_column_indexes(&keys)?;

    let mut fix_report = FixReport {
        output_path: output.to_string(),
        dry_run,
        ..FixReport::default()
    };

    let mut writer = if dry_run {
        None
    } else {
        let output_file = File::create(output).map_err(|error| {
            format!("Could not create output CSV '{output}': {error}")
        })?;

        let mut csv_writer = WriterBuilder::new()
            .delimiter(delimiter)
            .from_writer(io::BufWriter::new(output_file));

        csv_writer
            .write_record(&names)
            .map_err(|error| format!("Could not write CSV headers: {error}"))?;

        Some(csv_writer)
    };

    let mut record = ByteRecord::new();

    while reader
        .read_byte_record(&mut record)
        .map_err(|error| format!("Could not read CSV record: {error}"))?
    {
        fix_report.records_processed += 1;

        let (mut cleaned, converted) = decode_record(&record);

        if converted {
            fix_report.converted_rows += 1;
        }

        for field in cleaned.iter_mut() {
            let trimmed = field.trim();

            if trimmed.len() != field.len() {
                fix_report.trimmed_fields += 1;
                *field = trimmed.to_string();
            }
        }

        if let Some(current) = cleaned.get(blood_col) {
            if is_valid_blood_group(current) {
                let normalized = current.to_ascii_uppercase();

                if normalized != *current {
                    fix_report.normalized_blood_groups += 1;
                    cleaned[blood_col] = normalized;
                }
            }
        }

        if let Some(current) = cleaned.get(date_col) {
            if let Some(normalized) = normalize_date(current) {
                if normalized != *current {
                    fix_report.normalized_dates += 1;
                    cleaned[date_col] = normalized;
                }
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

    if let Some(mut csv_writer) = writer {
        csv_writer
            .flush()
            .map_err(|error| format!("Could not finish writing output CSV: {error}"))?;
    }

    Ok(fix_report)
}

pub fn write_report(report: &ValidationReport, output: &str) -> Result<()> {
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
                issue.row, issue.patient_id, issue.field, issue.message
            )
            .map_err(|error| format!("Could not write report: {error}"))?;
        }
    }

    Ok(())
}

// ---------------------------------------------------------------------------
// Generic tables: profile, join and aggregate work on ANY CSV file
// ---------------------------------------------------------------------------

/// A whole CSV file in memory, with every row padded to the header width.
#[derive(Debug, Clone)]
pub struct Table {
    pub headers: Vec<String>,
    pub keys: Vec<String>,
    pub rows: Vec<Vec<String>>,
    /// File line where each row starts (empty for computed tables).
    pub lines: Vec<usize>,
    pub delimiter: u8,
    pub stats: InputStats,
}

impl Table {
    pub fn new(headers: Vec<String>, delimiter: u8) -> Table {
        let keys = headers.iter().map(|name| normalize_header(name)).collect();

        Table {
            headers,
            keys,
            rows: Vec::new(),
            lines: Vec::new(),
            delimiter,
            stats: InputStats::default(),
        }
    }

    /// Index of a column, or an error that lists the columns that exist, so
    /// an agent can correct itself without opening the file.
    pub fn column(&self, name: &str, label: &str) -> Result<usize> {
        find_column(&self.keys, name).ok_or_else(|| {
            format!(
                "Column '{name}' not found in {label}. Available: {}",
                self.headers.join(", ")
            )
        })
    }

    pub fn warnings(&self) -> Vec<String> {
        self.stats.warnings(self.headers.len())
    }
}

pub fn read_table(path: &str, delimiter: Option<u8>) -> Result<Table> {
    let (source, delimiter) = open_source(path, delimiter)?;
    read_table_from(source, delimiter)
}

pub fn read_table_from(source: Source, delimiter: u8) -> Result<Table> {
    let (mut reader, mut lines) = tracked_reader(source, delimiter);
    let (names, keys) = read_header(&mut reader)?;
    let width = names.len();

    let mut table = Table::new(names, delimiter);
    table.stats.duplicate_headers = duplicate_headers(&keys);

    let mut record = ByteRecord::new();

    while reader
        .read_byte_record(&mut record)
        .map_err(|error| format!("Could not read CSV record: {error}"))?
    {
        let line = lines.line_of(&record);
        let (mut fields, converted) = decode_record(&record);
        table.stats.observe(line, &fields, converted, width);
        fields.resize(width, String::new());
        table.rows.push(fields);
        table.lines.push(line);
    }

    Ok(table)
}

pub fn write_table<W: Write>(table: &Table, writer: W) -> Result<()> {
    let mut csv_writer = WriterBuilder::new()
        .delimiter(table.delimiter)
        .from_writer(writer);

    csv_writer
        .write_record(&table.headers)
        .map_err(|error| format!("Could not write CSV: {error}"))?;

    for row in &table.rows {
        csv_writer
            .write_record(row)
            .map_err(|error| format!("Could not write CSV: {error}"))?;
    }

    csv_writer
        .flush()
        .map_err(|error| format!("Could not write CSV: {error}"))
}

/// Parse a number as people type it in spreadsheets: `12`, `-3.5`, `1e3`,
/// and the European decimal comma `3,5`. Anything else is not a number.
pub fn parse_number(value: &str) -> Option<f64> {
    let text = value.trim();

    if text.is_empty() {
        return None;
    }

    let parsed = if !text.contains('.') && text.matches(',').count() == 1 {
        text.replace(',', ".").parse::<f64>()
    } else {
        text.parse::<f64>()
    };

    parsed.ok().filter(|number| number.is_finite())
}

/// Format a number without float noise: `3` not `3.0`, at most 4 decimals.
pub fn format_number(value: f64) -> String {
    if value.fract() == 0.0 && value.abs() < 1e15 {
        return format!("{}", value as i64);
    }

    let text = format!("{value:.4}");
    let text = text.trim_end_matches('0').trim_end_matches('.');

    if text == "-0" {
        "0".to_string()
    } else {
        text.to_string()
    }
}

// ----- profile --------------------------------------------------------------

const DISTINCT_CAP: usize = 10_000;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum ValueType {
    Int,
    Float,
    Date,
    Bool,
    Text,
}

impl ValueType {
    pub fn as_str(&self) -> &'static str {
        match self {
            ValueType::Int => "int",
            ValueType::Float => "float",
            ValueType::Date => "date",
            ValueType::Bool => "bool",
            ValueType::Text => "text",
        }
    }
}

pub fn classify(value: &str) -> ValueType {
    let text = value.trim();

    if text.parse::<i64>().is_ok() {
        ValueType::Int
    } else if parse_number(text).is_some() {
        ValueType::Float
    } else if is_valid_date(text) {
        ValueType::Date
    } else if matches!(
        text.to_ascii_lowercase().as_str(),
        "true" | "false" | "yes" | "no"
    ) {
        ValueType::Bool
    } else {
        ValueType::Text
    }
}

#[derive(Debug, Clone)]
pub struct ColumnProfile {
    pub name: String,
    pub filled: usize,
    pub missing: usize,
    pub distinct: usize,
    pub distinct_capped: bool,
    /// Most common type of the filled values (int+float count as float).
    pub kind: ValueType,
    /// Share of filled values that match `kind`, 0.0..=1.0.
    pub share: f64,
    /// Values that do not match `kind`, and the first line with one.
    pub odd_values: usize,
    pub first_odd_line: usize,
    pub min: Option<String>,
    pub max: Option<String>,
    /// Up to 20 most common values, only filled in when asked for.
    pub top_values: Vec<(String, usize)>,
}

#[derive(Debug, Clone)]
pub struct Profile {
    pub rows: usize,
    pub delimiter: u8,
    pub duplicate_rows: usize,
    pub columns: Vec<ColumnProfile>,
    pub warnings: Vec<String>,
}

/// Describe every column of any CSV file: type, fill rate, distinct values,
/// ranges. An agent learns the shape of a million-row file in ~20 lines.
/// Text values are never printed unless `with_values` is set.
pub fn profile_table(table: &Table, with_values: bool) -> Profile {
    let mut row_hashes = HashSet::new();
    let mut duplicate_rows = 0;

    for row in &table.rows {
        let mut hasher = DefaultHasher::new();
        row.hash(&mut hasher);

        if !row_hashes.insert(hasher.finish()) {
            duplicate_rows += 1;
        }
    }

    let columns = (0..table.headers.len())
        .map(|index| profile_column(table, index, with_values))
        .collect();

    Profile {
        rows: table.rows.len(),
        delimiter: table.delimiter,
        duplicate_rows,
        columns,
        warnings: table.warnings(),
    }
}

fn profile_column(table: &Table, index: usize, with_values: bool) -> ColumnProfile {
    let mut counts: HashMap<ValueType, usize> = HashMap::new();
    let mut first_line: HashMap<ValueType, usize> = HashMap::new();
    let mut distinct: HashMap<&str, usize> = HashMap::new();
    let mut capped = false;
    let mut filled = 0;
    let mut number_range: Option<(f64, f64)> = None;
    let mut date_range: Option<(&str, &str)> = None;
    let mut length_range: Option<(usize, usize)> = None;

    for (row_index, row) in table.rows.iter().enumerate() {
        let value = row[index].trim();

        if value.is_empty() {
            continue;
        }

        filled += 1;

        let kind = classify(value);
        *counts.entry(kind).or_default() += 1;
        first_line
            .entry(kind)
            .or_insert_with(|| table.lines.get(row_index).copied().unwrap_or(row_index + 2));

        match kind {
            ValueType::Int | ValueType::Float => {
                if let Some(number) = parse_number(value) {
                    number_range = Some(match number_range {
                        Some((low, high)) => (low.min(number), high.max(number)),
                        None => (number, number),
                    });
                }
            }
            ValueType::Date => {
                date_range = Some(match date_range {
                    Some((low, high)) => (low.min(value), high.max(value)),
                    None => (value, value),
                });
            }
            _ => {
                let length = value.chars().count();
                length_range = Some(match length_range {
                    Some((low, high)) => (low.min(length), high.max(length)),
                    None => (length, length),
                });
            }
        }

        if let Some(count) = distinct.get_mut(value) {
            *count += 1;
        } else if distinct.len() < DISTINCT_CAP {
            distinct.insert(value, 1);
        } else {
            capped = true;
        }
    }

    // Ints and floats together are one numeric column.
    let numeric = counts.get(&ValueType::Int).copied().unwrap_or(0)
        + counts.get(&ValueType::Float).copied().unwrap_or(0);

    let (kind, matching) = {
        let mut best = (ValueType::Text, counts.get(&ValueType::Text).copied().unwrap_or(0));

        for candidate in [ValueType::Date, ValueType::Bool] {
            let count = counts.get(&candidate).copied().unwrap_or(0);
            if count > 0 && count >= best.1 {
                best = (candidate, count);
            }
        }

        if numeric > 0 && numeric >= best.1 {
            if counts.get(&ValueType::Float).copied().unwrap_or(0) > 0 {
                (ValueType::Float, numeric)
            } else {
                (ValueType::Int, numeric)
            }
        } else {
            best
        }
    };

    let is_kind = |candidate: &ValueType| match kind {
        ValueType::Int | ValueType::Float => {
            matches!(candidate, ValueType::Int | ValueType::Float)
        }
        other => *candidate == other,
    };

    let first_odd_line = first_line
        .iter()
        .filter(|(candidate, _)| !is_kind(candidate))
        .map(|(_, line)| *line)
        .min()
        .unwrap_or(0);

    let (min, max) = match kind {
        ValueType::Int | ValueType::Float => match number_range {
            Some((low, high)) => (Some(format_number(low)), Some(format_number(high))),
            None => (None, None),
        },
        ValueType::Date => match date_range {
            Some((low, high)) => (Some(low.to_string()), Some(high.to_string())),
            None => (None, None),
        },
        _ => (None, None),
    };

    let (min, max) = if kind == ValueType::Text || kind == ValueType::Bool {
        match length_range {
            Some((low, high)) => (Some(format!("len {low}")), Some(format!("len {high}"))),
            None => (None, None),
        }
    } else {
        (min, max)
    };

    let top_values = if with_values && !capped && distinct.len() <= 20 {
        let mut values: Vec<(String, usize)> = distinct
            .iter()
            .map(|(value, count)| (value.to_string(), *count))
            .collect();
        values.sort_by(|a, b| b.1.cmp(&a.1).then(a.0.cmp(&b.0)));
        values
    } else {
        Vec::new()
    };

    ColumnProfile {
        name: table.headers[index].clone(),
        filled,
        missing: table.rows.len() - filled,
        distinct: distinct.len(),
        distinct_capped: capped,
        kind,
        share: if filled == 0 { 1.0 } else { matching as f64 / filled as f64 },
        odd_values: filled - matching,
        first_odd_line,
        min,
        max,
        top_values,
    }
}

impl ColumnProfile {
    fn type_label(&self) -> String {
        if self.filled == 0 {
            "empty".to_string()
        } else if self.odd_values == 0 {
            self.kind.as_str().to_string()
        } else {
            let percent = (self.share * 100.0).floor().min(99.0);
            format!(
                "{} {percent}% ({} other, first line {})",
                self.kind.as_str(),
                self.odd_values,
                self.first_odd_line
            )
        }
    }

    fn distinct_label(&self) -> String {
        if self.distinct_capped {
            format!("{DISTINCT_CAP}+")
        } else {
            self.distinct.to_string()
        }
    }
}

pub fn profile_to_text(profile: &Profile, source: &str) -> String {
    let duplicates = if profile.duplicate_rows > 0 {
        format!(", {} exact duplicate rows", profile.duplicate_rows)
    } else {
        String::new()
    };

    let mut text = format!(
        "{source}: {} rows, {} columns, {}{duplicates}\n",
        profile.rows,
        profile.columns.len(),
        delimiter_name(profile.delimiter)
    );

    for column in &profile.columns {
        let mut line = format!(
            "{}: {}, filled {}/{}, distinct {}",
            column.name,
            column.type_label(),
            column.filled,
            profile.rows,
            column.distinct_label()
        );

        if let (Some(min), Some(max)) = (&column.min, &column.max) {
            if min == max {
                line.push_str(&format!(", {min}"));
            } else if let Some(stripped) = max.strip_prefix("len ") {
                line.push_str(&format!(", {min}-{stripped}"));
            } else {
                line.push_str(&format!(", {min}..{max}"));
            }
        }

        if !column.top_values.is_empty() {
            let values: Vec<String> = column
                .top_values
                .iter()
                .map(|(value, count)| format!("{value}={count}"))
                .collect();
            line.push_str(&format!(", values {}", values.join(" ")));
        }

        text.push_str(&line);
        text.push('\n');
    }

    for warning in &profile.warnings {
        text.push_str(&format!("warning: {warning}\n"));
    }

    text
}

pub fn profile_to_json(profile: &Profile) -> String {
    let columns: Vec<String> = profile
        .columns
        .iter()
        .map(|column| {
            let optional = |value: &Option<String>| match value {
                Some(text) => format!("\"{}\"", escape_json(text)),
                None => "null".to_string(),
            };

            let values: Vec<String> = column
                .top_values
                .iter()
                .map(|(value, count)| format!("[\"{}\",{count}]", escape_json(value)))
                .collect();

            format!(
                "{{\"name\":\"{}\",\"type\":\"{}\",\"share\":{},\"other\":{},\"first_other_line\":{},\
                \"filled\":{},\"missing\":{},\"distinct\":{},\"distinct_capped\":{},\"min\":{},\"max\":{},\"values\":[{}]}}",
                escape_json(&column.name),
                if column.filled == 0 { "empty" } else { column.kind.as_str() },
                format_number(column.share),
                column.odd_values,
                column.first_odd_line,
                column.filled,
                column.missing,
                column.distinct,
                column.distinct_capped,
                optional(&column.min),
                optional(&column.max),
                values.join(",")
            )
        })
        .collect();

    format!(
        "{{\"tool\":\"data-authenticator\",\"version\":\"{VERSION}\",\"rows\":{},\"delimiter\":\"{}\",\
        \"duplicate_rows\":{},\"warnings\":{},\"columns\":[{}]}}",
        profile.rows,
        delimiter_name(profile.delimiter),
        profile.duplicate_rows,
        json_string_list(&profile.warnings),
        columns.join(",")
    )
}

// ----- join -------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum JoinKind {
    Inner,
    Left,
    Right,
    Full,
    /// Left rows that have NO match on the right ("who has no lab result?").
    Anti,
}

impl JoinKind {
    pub fn parse(text: &str) -> Result<JoinKind> {
        match text {
            "inner" => Ok(JoinKind::Inner),
            "left" => Ok(JoinKind::Left),
            "right" => Ok(JoinKind::Right),
            "full" | "outer" => Ok(JoinKind::Full),
            "anti" => Ok(JoinKind::Anti),
            other => Err(format!(
                "Unsupported join type '{other}'. Use: inner, left, right, full, anti"
            )),
        }
    }

    pub fn as_str(&self) -> &'static str {
        match self {
            JoinKind::Inner => "inner",
            JoinKind::Left => "left",
            JoinKind::Right => "right",
            JoinKind::Full => "full",
            JoinKind::Anti => "anti",
        }
    }
}

#[derive(Debug, Clone)]
pub struct JoinSpec {
    pub left_key: String,
    pub right_key: String,
    pub kind: JoinKind,
    /// Match keys that differ only in case, spaces, dashes, dots,
    /// underscores or leading zeros (`p-001` = `P1`).
    pub loose: bool,
}

#[derive(Debug, Clone, Default)]
pub struct JoinReport {
    pub left_rows: usize,
    pub right_rows: usize,
    pub output_rows: usize,
    pub matched_left_rows: usize,
    pub unmatched_left_rows: usize,
    pub unmatched_right_rows: usize,
    pub empty_left_keys: usize,
    pub empty_right_keys: usize,
    pub repeated_left_keys: usize,
    pub repeated_right_keys: usize,
    /// Keys that repeat on BOTH sides, and how many output rows they make.
    pub many_to_many_keys: usize,
    pub many_to_many_rows: usize,
    /// Unmatched rows (either side) that WOULD match with `loose`.
    pub loose_would_match: usize,
    pub warnings: Vec<String>,
}

/// Key form used by `--loose`: upper case, no spaces, dashes, dots or
/// underscores, and no leading zeros in numbers. `p-001` -> `P1`.
pub fn loose_key(value: &str) -> String {
    let mut key = String::new();
    let mut in_number = false;
    let mut pending_zero = false;

    for character in value.trim().chars() {
        if matches!(character, ' ' | '-' | '_' | '.') {
            continue;
        }

        if character.is_ascii_digit() {
            if !in_number && character == '0' {
                pending_zero = true;
                continue;
            }
            in_number = true;
            pending_zero = false;
            key.push(character);
        } else {
            if pending_zero {
                key.push('0');
                pending_zero = false;
            }
            in_number = false;
            key.extend(character.to_uppercase());
        }
    }

    if pending_zero {
        key.push('0');
    }

    key
}

fn join_key(value: &str, loose: bool) -> String {
    if loose {
        loose_key(value)
    } else {
        value.trim().to_string()
    }
}

/// Join two tables on a key column. Besides the rows, the report says what
/// usually goes wrong silently: unmatched keys, keys that only differ in
/// format, empty keys, and keys repeated on both sides (row explosion).
pub fn join_tables(left: &Table, right: &Table, spec: &JoinSpec) -> Result<(Table, JoinReport)> {
    let left_col = left.column(&spec.left_key, "the left file")?;
    let right_col = right.column(&spec.right_key, "the right file")?;

    let mut report = JoinReport {
        left_rows: left.rows.len(),
        right_rows: right.rows.len(),
        ..JoinReport::default()
    };

    for (side, warnings) in [("left", left.warnings()), ("right", right.warnings())] {
        for warning in warnings {
            report.warnings.push(format!("{side} file: {warning}"));
        }
    }

    // Index the right side.
    let mut index: HashMap<String, Vec<usize>> = HashMap::new();

    for (row_index, row) in right.rows.iter().enumerate() {
        let key = join_key(&row[right_col], spec.loose);

        if key.is_empty() {
            report.empty_right_keys += 1;
            continue;
        }

        index.entry(key).or_default().push(row_index);
    }

    let mut left_counts: HashMap<String, usize> = HashMap::new();

    for row in &left.rows {
        let key = join_key(&row[left_col], spec.loose);
        if key.is_empty() {
            report.empty_left_keys += 1;
        } else {
            *left_counts.entry(key).or_default() += 1;
        }
    }

    report.repeated_left_keys = left_counts.values().filter(|count| **count > 1).count();
    report.repeated_right_keys = index.values().filter(|rows| rows.len() > 1).count();

    for (key, left_count) in &left_counts {
        if let Some(rows) = index.get(key) {
            if *left_count > 1 && rows.len() > 1 {
                report.many_to_many_keys += 1;
                report.many_to_many_rows += left_count * rows.len();
            }
        }
    }

    // Output columns: all left columns, then right columns without the key.
    let right_columns: Vec<usize> = (0..right.headers.len()).filter(|i| *i != right_col).collect();

    let mut headers = left.headers.clone();

    if spec.kind != JoinKind::Anti {
        for &column in &right_columns {
            let name = &right.headers[column];
            let clash = find_column(&left.keys, name).is_some()
                && normalize_header(name) == right.keys[column];

            headers.push(if clash {
                format!("{name}_right")
            } else {
                name.clone()
            });
        }
    }

    let mut output = Table::new(headers, left.delimiter);
    let mut right_used = vec![false; right.rows.len()];
    let empty_right: Vec<String> = vec![String::new(); right_columns.len()];

    for row in &left.rows {
        let key = join_key(&row[left_col], spec.loose);
        let matches = if key.is_empty() { None } else { index.get(&key) };

        match matches {
            Some(rows) => {
                report.matched_left_rows += 1;

                for &right_index in rows {
                    right_used[right_index] = true;

                    if matches!(spec.kind, JoinKind::Inner | JoinKind::Left | JoinKind::Right | JoinKind::Full) {
                        let mut combined = row.clone();
                        combined.extend(right_columns.iter().map(|&c| right.rows[right_index][c].clone()));
                        output.rows.push(combined);
                    }
                }
            }
            None => {
                report.unmatched_left_rows += 1;

                match spec.kind {
                    JoinKind::Left | JoinKind::Full => {
                        let mut combined = row.clone();
                        combined.extend(empty_right.iter().cloned());
                        output.rows.push(combined);
                    }
                    JoinKind::Anti => output.rows.push(row.clone()),
                    _ => {}
                }
            }
        }
    }

    report.unmatched_right_rows = right_used.iter().filter(|used| !**used).count();

    if matches!(spec.kind, JoinKind::Right | JoinKind::Full) {
        for (right_index, used) in right_used.iter().enumerate() {
            if *used {
                continue;
            }

            let source = &right.rows[right_index];
            let mut combined = vec![String::new(); left.headers.len()];
            combined[left_col] = source[right_col].clone();
            combined.extend(right_columns.iter().map(|&c| source[c].clone()));
            output.rows.push(combined);
        }
    }

    report.output_rows = output.rows.len();

    // Would a looser key have matched? This is the most common reason two
    // exports "don't join": P001 vs p1, "P 001", or Excel dropping zeros.
    if !spec.loose && report.unmatched_left_rows + report.unmatched_right_rows > 0 {
        let loose_set = |table: &Table, column: usize| -> HashSet<String> {
            table
                .rows
                .iter()
                .map(|row| loose_key(&row[column]))
                .filter(|key| !key.is_empty())
                .collect()
        };

        let loose_left = loose_set(left, left_col);
        let loose_right = loose_set(right, right_col);

        let left_misses = left
            .rows
            .iter()
            .filter(|row| {
                let exact = join_key(&row[left_col], false);
                !exact.is_empty() && !index.contains_key(&exact) && loose_right.contains(&loose_key(&exact))
            })
            .count();

        let right_misses = right
            .rows
            .iter()
            .zip(right_used.iter())
            .filter(|(row, used)| {
                let exact = join_key(&row[right_col], false);
                !**used && !exact.is_empty() && loose_left.contains(&loose_key(&exact))
            })
            .count();

        report.loose_would_match = left_misses + right_misses;
    }

    if report.loose_would_match > 0 {
        report.warnings.push(format!(
            "{} unmatched row(s) would match with --loose (keys differ only in case, spaces, dashes or leading zeros)",
            report.loose_would_match
        ));
    }

    if report.many_to_many_keys > 0 {
        report.warnings.push(format!(
            "{} key(s) repeat in BOTH files and produce {} rows; check that the key is really unique on one side",
            report.many_to_many_keys, report.many_to_many_rows
        ));
    }

    if report.empty_left_keys + report.empty_right_keys > 0 {
        report.warnings.push(format!(
            "empty keys never match: {} left row(s), {} right row(s)",
            report.empty_left_keys, report.empty_right_keys
        ));
    }

    Ok((output, report))
}

pub fn join_report_to_text(report: &JoinReport, spec: &JoinSpec) -> String {
    let key = if spec.left_key == spec.right_key {
        spec.left_key.clone()
    } else {
        format!("{}={}", spec.left_key, spec.right_key)
    };

    let mut text = format!(
        "join {} on {key}{}: left {} rows, right {} rows -> {} rows | matched left {}, unmatched left {}, unmatched right {}\n",
        spec.kind.as_str(),
        if spec.loose { " (loose)" } else { "" },
        report.left_rows,
        report.right_rows,
        report.output_rows,
        report.matched_left_rows,
        report.unmatched_left_rows,
        report.unmatched_right_rows
    );

    for warning in &report.warnings {
        text.push_str(&format!("warning: {warning}\n"));
    }

    text
}

pub fn join_report_to_json(report: &JoinReport, spec: &JoinSpec) -> String {
    format!(
        "{{\"tool\":\"data-authenticator\",\"version\":\"{VERSION}\",\"join\":\"{}\",\"left_key\":\"{}\",\"right_key\":\"{}\",\
        \"loose\":{},\"left_rows\":{},\"right_rows\":{},\"output_rows\":{},\"matched_left_rows\":{},\
        \"unmatched_left_rows\":{},\"unmatched_right_rows\":{},\"empty_left_keys\":{},\"empty_right_keys\":{},\
        \"repeated_left_keys\":{},\"repeated_right_keys\":{},\"many_to_many_keys\":{},\"many_to_many_rows\":{},\
        \"loose_would_match\":{},\"warnings\":{}}}",
        spec.kind.as_str(),
        escape_json(&spec.left_key),
        escape_json(&spec.right_key),
        spec.loose,
        report.left_rows,
        report.right_rows,
        report.output_rows,
        report.matched_left_rows,
        report.unmatched_left_rows,
        report.unmatched_right_rows,
        report.empty_left_keys,
        report.empty_right_keys,
        report.repeated_left_keys,
        report.repeated_right_keys,
        report.many_to_many_keys,
        report.many_to_many_rows,
        report.loose_would_match,
        json_string_list(&report.warnings)
    )
}

// ----- aggregate ------------------------------------------------------------

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Agg {
    Count,
    /// Number of non-empty values in a column.
    Filled(String),
    Sum(String),
    Avg(String),
    Min(String),
    Max(String),
    Distinct(String),
}

impl Agg {
    pub fn label(&self) -> String {
        match self {
            Agg::Count => "count".to_string(),
            Agg::Filled(column) => format!("filled_{}", normalize_header(column)),
            Agg::Sum(column) => format!("sum_{}", normalize_header(column)),
            Agg::Avg(column) => format!("avg_{}", normalize_header(column)),
            Agg::Min(column) => format!("min_{}", normalize_header(column)),
            Agg::Max(column) => format!("max_{}", normalize_header(column)),
            Agg::Distinct(column) => format!("distinct_{}", normalize_header(column)),
        }
    }

    fn column(&self) -> Option<&str> {
        match self {
            Agg::Count => None,
            Agg::Filled(c) | Agg::Sum(c) | Agg::Avg(c) | Agg::Min(c) | Agg::Max(c) | Agg::Distinct(c) => {
                Some(c)
            }
        }
    }
}

/// Parse `count,sum:cost,avg:age,min:date,max:date,distinct:ward,filled:x`.
pub fn parse_aggs(text: &str) -> Result<Vec<Agg>> {
    let mut aggs = Vec::new();

    for part in text.split(',').map(str::trim).filter(|part| !part.is_empty()) {
        let (function, column) = match part.split_once(':') {
            Some((function, column)) => (function.trim(), Some(column.trim().to_string())),
            None => (part, None),
        };

        let agg = match (function, column) {
            ("count", None) => Agg::Count,
            ("count" | "filled", Some(c)) => Agg::Filled(c),
            ("sum", Some(c)) => Agg::Sum(c),
            ("avg" | "mean", Some(c)) => Agg::Avg(c),
            ("min", Some(c)) => Agg::Min(c),
            ("max", Some(c)) => Agg::Max(c),
            ("distinct" | "nunique", Some(c)) => Agg::Distinct(c),
            (function, None) => {
                return Err(format!("Aggregation '{function}' needs a column, e.g. {function}:age"))
            }
            (function, _) => {
                return Err(format!(
                    "Unknown aggregation '{function}'. Use: count, filled, sum, avg, min, max, distinct"
                ))
            }
        };

        aggs.push(agg);
    }

    if aggs.is_empty() {
        aggs.push(Agg::Count);
    }

    Ok(aggs)
}

#[derive(Debug, Clone)]
enum Acc {
    Count(usize),
    Sum { total: f64, count: usize },
    Extreme { number: Option<f64>, text: Option<String>, any_text: bool },
    Distinct(HashSet<String>),
}

#[derive(Debug, Clone, Default)]
pub struct AggReport {
    pub input_rows: usize,
    pub groups: usize,
    /// Per aggregation: non-numeric values that sum/avg had to ignore, and
    /// the first line where one appeared.
    pub ignored: Vec<(String, usize, usize)>,
    pub warnings: Vec<String>,
}

/// Group rows by one or more columns and compute aggregates. Values that
/// cannot be used (text in a sum) are counted and reported, never silently
/// dropped or treated as zero.
pub fn aggregate(table: &Table, group_by: &[String], aggs: &[Agg]) -> Result<(Table, AggReport)> {
    let group_columns: Vec<usize> = group_by
        .iter()
        .map(|name| table.column(name, "the input"))
        .collect::<Result<_>>()?;

    let agg_columns: Vec<Option<usize>> = aggs
        .iter()
        .map(|agg| agg.column().map(|name| table.column(name, "the input")).transpose())
        .collect::<Result<_>>()?;

    let fresh = |agg: &Agg| match agg {
        Agg::Count | Agg::Filled(_) => Acc::Count(0),
        Agg::Sum(_) | Agg::Avg(_) => Acc::Sum { total: 0.0, count: 0 },
        Agg::Min(_) | Agg::Max(_) => Acc::Extreme { number: None, text: None, any_text: false },
        Agg::Distinct(_) => Acc::Distinct(HashSet::new()),
    };

    let mut groups: BTreeMap<Vec<String>, Vec<Acc>> = BTreeMap::new();
    let mut ignored: Vec<(usize, usize)> = vec![(0, 0); aggs.len()];

    for (row_index, row) in table.rows.iter().enumerate() {
        let key: Vec<String> = group_columns
            .iter()
            .map(|&column| {
                let value = row[column].trim();
                if value.is_empty() {
                    "(empty)".to_string()
                } else {
                    value.to_string()
                }
            })
            .collect();

        let accumulators = groups
            .entry(key)
            .or_insert_with(|| aggs.iter().map(fresh).collect());

        for (slot, agg) in aggs.iter().enumerate() {
            let value = agg_columns[slot].map(|column| row[column].trim()).unwrap_or("");

            match (&mut accumulators[slot], agg) {
                (Acc::Count(count), Agg::Count) => *count += 1,
                (Acc::Count(count), _) => {
                    if !value.is_empty() {
                        *count += 1;
                    }
                }
                (Acc::Sum { total, count }, _) => {
                    if value.is_empty() {
                        continue;
                    }

                    match parse_number(value) {
                        Some(number) => {
                            *total += number;
                            *count += 1;
                        }
                        None => {
                            if ignored[slot].0 == 0 {
                                ignored[slot].1 = table.lines.get(row_index).copied().unwrap_or(0);
                            }
                            ignored[slot].0 += 1;
                        }
                    }
                }
                (Acc::Extreme { number, text, any_text }, _) => {
                    if value.is_empty() {
                        continue;
                    }

                    let want_max = matches!(agg, Agg::Max(_));

                    if let Some(parsed) = parse_number(value) {
                        *number = Some(match number {
                            Some(current) if want_max => current.max(parsed),
                            Some(current) => current.min(parsed),
                            None => parsed,
                        });
                    } else {
                        *any_text = true;
                    }

                    let better = match text.as_deref() {
                        None => true,
                        Some(current) if want_max => value > current,
                        Some(current) => value < current,
                    };

                    if better {
                        *text = Some(value.to_string());
                    }
                }
                (Acc::Distinct(set), _) => {
                    if !value.is_empty() {
                        set.insert(value.to_string());
                    }
                }
            }
        }
    }

    let mut headers: Vec<String> = group_columns.iter().map(|&c| table.headers[c].clone()).collect();
    headers.extend(aggs.iter().map(Agg::label));

    let mut output = Table::new(headers, table.delimiter);

    // No group-by and no rows: still one row of totals (count 0).
    if group_by.is_empty() && groups.is_empty() {
        groups.insert(Vec::new(), aggs.iter().map(fresh).collect());
    }

    for (key, accumulators) in &groups {
        let mut row = key.clone();

        for accumulator in accumulators {
            row.push(match accumulator {
                Acc::Count(count) => count.to_string(),
                Acc::Sum { total, count } => match aggs[row.len() - key.len()] {
                    Agg::Avg(_) if *count == 0 => String::new(),
                    Agg::Avg(_) => format_number(total / *count as f64),
                    _ => format_number(*total),
                },
                Acc::Extreme { number, text, any_text } => {
                    if *any_text {
                        text.clone().unwrap_or_default()
                    } else {
                        number.map(format_number).unwrap_or_default()
                    }
                }
                Acc::Distinct(set) => set.len().to_string(),
            });
        }

        output.rows.push(row);
    }

    let mut report = AggReport {
        input_rows: table.rows.len(),
        groups: output.rows.len(),
        ..AggReport::default()
    };

    for (slot, (count, line)) in ignored.iter().enumerate() {
        if *count > 0 {
            let label = aggs[slot].label();
            report.ignored.push((label.clone(), *count, *line));

            let place = if *line > 0 {
                format!(", first on line {line}")
            } else {
                String::new()
            };

            report.warnings.push(format!(
                "{label}: ignored {count} non-numeric value(s){place}"
            ));
        }
    }

    Ok((output, report))
}

/// Sort rows by a column; numbers compare as numbers, everything else as text.
pub fn sort_table(table: &mut Table, column: &str, descending: bool) -> Result<()> {
    let index = table.column(column, "the result")?;

    table.rows.sort_by(|a, b| {
        let ordering = match (parse_number(&a[index]), parse_number(&b[index])) {
            (Some(x), Some(y)) => x.partial_cmp(&y).unwrap_or(std::cmp::Ordering::Equal),
            _ => a[index].cmp(&b[index]),
        };

        if descending {
            ordering.reverse()
        } else {
            ordering
        }
    });

    table.lines.clear();
    Ok(())
}

pub fn table_to_json(table: &Table, notes: &[String]) -> String {
    let rows: Vec<String> = table
        .rows
        .iter()
        .map(|row| {
            let cells: Vec<String> = row
                .iter()
                .map(|cell| match parse_number(cell) {
                    Some(_) if !cell.contains(',') && cell.trim() == cell => cell.clone(),
                    _ => format!("\"{}\"", escape_json(cell)),
                })
                .collect();
            format!("[{}]", cells.join(","))
        })
        .collect();

    format!(
        "{{\"columns\":{},\"rows\":[{}],\"warnings\":{}}}",
        json_string_list(&table.headers),
        rows.join(","),
        json_string_list(notes)
    )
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

    fn table(text: &'static str) -> Table {
        let (source, delimiter) = source_from_reader(text.as_bytes(), None).expect("source");
        read_table_from(source, delimiter).expect("table")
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
        assert!(json.contains("\"warnings\":[]"));
        assert!(json.contains("\"issues\":["));
    }

    #[test]
    fn fix_csv_normalizes_safe_formatting() {
        let base = std::env::temp_dir().join(format!("data_authenticator_fix_{}", std::process::id()));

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
        let path = std::env::temp_dir().join(format!("data_authenticator_same_{}.csv", std::process::id()));

        fs::write(&path, "patient_id,name,age,blood_group,date\n").expect("write test CSV");

        let path_string = path.to_string_lossy().to_string();

        let result = fix_csv(&path_string, &path_string, false);

        assert!(result.is_err());

        let _ = fs::remove_file(path);
    }

    #[test]
    fn dry_run_does_not_create_output() {
        let base = std::env::temp_dir().join(format!("data_authenticator_dry_{}", std::process::id()));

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
        assert!(!report_to_agent_text(&report, "x.csv", 10).contains("SECRET"));
        assert!(!report_to_grouped_json(&report, 1, 10).contains("SECRET"));
    }

    #[test]
    fn fix_keeps_the_semicolon_delimiter() {
        let base = std::env::temp_dir().join(format!("data_authenticator_semi_{}", std::process::id()));

        let input = base.with_extension("input.csv");
        let output = base.with_extension("output.csv");

        fs::write(&input, "patient_id;name;age;blood_group;date\n P1 ;Ann;30; o+ ;2024/02/29\n")
            .expect("write input");

        fix_csv(input.to_str().expect("path"), output.to_str().expect("path"), false).expect("fix");

        let fixed = fs::read_to_string(&output).expect("read output");
        assert!(fixed.contains("P1;Ann;30;O+;2024-02-29"));

        let _ = fs::remove_file(input);
        let _ = fs::remove_file(output);
    }

    // ----- extreme real-world input -----

    #[test]
    fn reads_windows_1252_excel_exports() {
        let bytes: &'static [u8] =
            b"patient_id;name;age;blood_group;date\nP1;J\xfcrgen M\xfcller;30;A+;2020-01-01\n";
        let report = analyze_reader(bytes).expect("analysis");

        assert_eq!(report.total_records, 1);
        assert!(report.issues.is_empty());
        assert!(report.warnings[0].contains("Windows-1252"));
        assert_eq!(decode_text(b"J\xfcrgen \x80").0, "Jürgen €");
    }

    #[test]
    fn accepts_human_header_spellings() {
        let csv = "Patient ID,Name,Age,Blood Group,Date\nP1,Ann,30,A+,2020-01-01\n";
        assert!(analyze_reader(csv.as_bytes()).expect("analysis").issues.is_empty());

        let csv = "\u{feff}PatientID;NAME;age;blood-group;DATE\nP1;Ann;30;A+;2020-01-01\n";
        assert!(analyze_reader(csv.as_bytes()).expect("analysis").issues.is_empty());

        assert_eq!(normalize_header("  Blood Group (ABO) "), "blood_group_abo");
    }

    #[test]
    fn rejects_an_empty_file_clearly() {
        let error = analyze_reader("".as_bytes()).expect_err("empty file");
        assert!(error.contains("empty"));
    }

    #[test]
    fn warns_about_ragged_rows_formulas_and_duplicate_headers() {
        let csv = concat!(
            "patient_id,name,age,blood_group,date,age\n",
            "P1,=HYPERLINK(\"x\"),30,A+,2020-01-01,1\n",
            "P2,Bo,31\n"
        );
        let report = analyze_reader(csv.as_bytes()).expect("analysis");
        let warnings = report.warnings.join("\n");

        assert!(warnings.contains("duplicate column name(s): age"));
        assert!(warnings.contains("formula"));
        assert!(warnings.contains("first on line 3"));
        assert!(looks_like_formula("@SUM(A1)"));
        assert!(looks_like_formula("-cmd|' /C calc'!A0"));
        assert!(!looks_like_formula("-5"));
        assert!(!looks_like_formula("+49 151 0000"));
    }

    #[test]
    fn line_numbers_survive_blank_lines_and_multiline_cells() {
        let csv = concat!(
            "patient_id,name,age,blood_group,date\n",
            "P1,\"Ann\nSmith\",30,A+,2020-01-01\n",
            "\n",
            "P2,Bo,999,A+,2020-01-01\n"
        );
        let report = analyze_reader(csv.as_bytes()).expect("analysis");

        assert_eq!(report.total_records, 2);
        assert_eq!(report.issues[0].row, 5);

        let csv = "patient_id,name,age,blood_group,date\r\n\r\n\r\nP1,Bo,999,A+,2020-01-01\r\nP2,Cy,999,A+,2020-01-01\r\n";
        let report = analyze_reader(csv.as_bytes()).expect("analysis");
        let lines: Vec<usize> = report.issues.iter().map(|issue| issue.row).collect();
        assert_eq!(lines, vec![4, 5]);
    }

    #[test]
    fn normalizes_only_unambiguous_dates() {
        assert_eq!(normalize_date("2024/2/9").as_deref(), Some("2024-02-09"));
        assert_eq!(normalize_date("2024-2-9").as_deref(), Some("2024-02-09"));
        assert_eq!(normalize_date("09.02.2024").as_deref(), Some("2024-02-09"));
        assert_eq!(normalize_date("02/09/2024"), None);
        assert_eq!(normalize_date("2023/02/29"), None);
        assert_eq!(normalize_date("2024-02/09"), None);
    }

    // ----- token-efficient output -----

    #[test]
    fn compresses_line_numbers_into_ranges() {
        assert_eq!(compress_lines(&[9, 4, 5, 6, 12], 10), ("4-6,9,12".to_string(), 0));
        assert_eq!(compress_lines(&[2, 4, 6, 8], 2), ("2,4".to_string(), 2));
        assert_eq!(compress_lines(&[], 3), (String::new(), 0));
    }

    #[test]
    fn groups_issues_by_column_and_kind() {
        let report = analyze_reader(sample_csv().as_bytes()).expect("analysis");
        let text = report_to_agent_text(&report, "s.csv", 10);

        assert!(text.starts_with("FAIL s.csv: 3 rows, 2 clean, 4 issues"));
        assert!(text.contains("patient_id duplicate x1: lines 3<2"));
        assert!(text.contains("age missing x1: lines 3"));

        let json = report_to_grouped_json(&report, 0, 10);
        assert!(json.contains("\"groups\":[{"));
        assert!(!json.contains("P001"));
    }

    // ----- profile / join / aggregate -----

    #[test]
    fn parses_numbers_like_spreadsheets() {
        assert_eq!(parse_number("3,5"), Some(3.5));
        assert_eq!(parse_number(" -2 "), Some(-2.0));
        assert_eq!(parse_number("1e3"), Some(1000.0));
        assert_eq!(parse_number("NaN"), None);
        assert_eq!(parse_number("1,234,5"), None);
        assert_eq!(format_number(2.0), "2");
        assert_eq!(format_number(1.0 / 3.0), "0.3333");
    }

    #[test]
    fn profiles_any_csv() {
        let t = table("id,score,when,comment\n1,2.5,2020-01-01,ok\n2,,2020-02-01,\n3,x,bad,fine\n3,x,bad,fine\n");
        let profile = profile_table(&t, false);

        assert_eq!(profile.rows, 4);
        assert_eq!(profile.duplicate_rows, 1);
        assert_eq!(profile.columns[0].kind, ValueType::Int);
        assert_eq!(profile.columns[1].missing, 1);
        assert_eq!(profile.columns[2].kind, ValueType::Date);
        assert_eq!(profile.columns[2].odd_values, 2);
        assert_eq!(profile.columns[2].first_odd_line, 4);

        let text = profile_to_text(&profile, "t.csv");
        assert!(text.contains("when: date 50% (2 other, first line 4)"));
        assert!(!text.contains("fine"), "text values stay private by default");
    }

    #[test]
    fn loose_keys_ignore_format_noise() {
        assert_eq!(loose_key(" p-001 "), "P1");
        assert_eq!(loose_key("P1"), "P1");
        assert_eq!(loose_key("0"), "0");
        assert_eq!(loose_key("A0B"), "A0B");
    }

    fn join_fixture() -> (Table, Table) {
        (
            table("patient_id,name\nP001,Ann\nP002,Bo\np-003,Cy\n,NoKey\n"),
            table("Patient ID;test;value\nP001;HbA1c;5,9\nP001;LDL;130\nP003;HbA1c;7.1\nP009;LDL;90\n"),
        )
    }

    fn spec(kind: JoinKind, loose: bool) -> JoinSpec {
        JoinSpec {
            left_key: "patient_id".into(),
            right_key: "patient_id".into(),
            kind,
            loose,
        }
    }

    #[test]
    fn joins_two_csvs_with_different_delimiters_and_headers() {
        let (left, right) = join_fixture();
        let (out, report) = join_tables(&left, &right, &spec(JoinKind::Inner, false)).expect("join");

        assert_eq!(out.headers, vec!["patient_id", "name", "test", "value"]);
        assert_eq!(out.rows.len(), 2);
        assert_eq!(report.matched_left_rows, 1);
        assert_eq!(report.unmatched_left_rows, 3);
        assert_eq!(report.unmatched_right_rows, 2);
        assert_eq!(report.loose_would_match, 2, "p-003 and P003 match loosely");
        assert_eq!(report.empty_left_keys, 1);
    }

    #[test]
    fn join_kinds_produce_the_expected_rows() {
        let (left, right) = join_fixture();
        let rows = |kind, loose| join_tables(&left, &right, &spec(kind, loose)).expect("join").0.rows.len();

        assert_eq!(rows(JoinKind::Left, false), 5);
        assert_eq!(rows(JoinKind::Right, false), 4);
        assert_eq!(rows(JoinKind::Full, false), 7);
        assert_eq!(rows(JoinKind::Anti, false), 3);
        assert_eq!(rows(JoinKind::Inner, true), 3);
    }

    #[test]
    fn join_warns_about_row_explosion() {
        let left = table("k,a\n1,x\n1,y\n");
        let right = table("k,b\n1,p\n1,q\n1,r\n");
        let (out, report) = join_tables(&left, &right, &JoinSpec {
            left_key: "k".into(),
            right_key: "k".into(),
            kind: JoinKind::Inner,
            loose: false,
        })
        .expect("join");

        assert_eq!(out.rows.len(), 6);
        assert_eq!(report.many_to_many_keys, 1);
        assert!(report.warnings.iter().any(|w| w.contains("BOTH")));
    }

    #[test]
    fn join_reports_unknown_columns_with_alternatives() {
        let (left, right) = join_fixture();
        let mut bad = spec(JoinKind::Inner, false);
        bad.right_key = "pid".into();

        let error = join_tables(&left, &right, &bad).expect_err("unknown column");
        assert!(error.contains("Available: Patient ID, test, value"));
    }

    #[test]
    fn aggregates_groups_and_reports_ignored_values() {
        let t = table("ward,age,cost\nA,30,10\nA,40,n/a\nB,50,5,5\nB,,7\n");
        let aggs = parse_aggs("count,avg:age,sum:cost,max:age,distinct:age,filled:age").expect("aggs");
        let (out, report) = aggregate(&t, &["ward".to_string()], &aggs).expect("aggregate");

        assert_eq!(
            out.headers,
            vec!["ward", "count", "avg_age", "sum_cost", "max_age", "distinct_age", "filled_age"]
        );
        assert_eq!(out.rows[0], vec!["A", "2", "35", "10", "40", "2", "2"]);
        assert_eq!(out.rows[1], vec!["B", "2", "50", "12", "50", "1", "1"]);
        assert_eq!(report.ignored, vec![("sum_cost".to_string(), 1, 3)]);
    }

    #[test]
    fn aggregate_without_group_by_gives_totals() {
        let t = table("x\n1\n2\n");
        let (out, _) = aggregate(&t, &[], &parse_aggs("count,sum:x").expect("aggs")).expect("aggregate");

        assert_eq!(out.rows, vec![vec!["2".to_string(), "3".to_string()]]);
        assert!(parse_aggs("sum").is_err());
        assert!(parse_aggs("median:x").is_err());
    }

    #[test]
    fn sorts_numbers_numerically() {
        let mut t = table("n\n10\n9\n100\n");
        sort_table(&mut t, "n", true).expect("sort");
        let order: Vec<&str> = t.rows.iter().map(|row| row[0].as_str()).collect();
        assert_eq!(order, vec!["100", "10", "9"]);
    }
}
