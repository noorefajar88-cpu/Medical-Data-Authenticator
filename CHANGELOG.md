# Changelog

## 0.4.0

Based on feedback: test extreme real-world files, join and aggregate CSVs, use fewer tokens.

### Added
- `join`: combine two CSV files on a shared column (inner, left, right, full, anti). Reports unmatched rows, keys that only differ in format (`--loose` matches them), empty keys and keys repeated in both files.
- `aggregate`: group and summarize with count, sum, avg, min, max, distinct and filled. Decimal commas are understood; text in a number column is reported, never counted as 0.
- `profile`: describe any CSV (column types, empty cells, ranges) without printing private values.
- `validate --agent` and `validate --json --grouped`: one line per problem type with line ranges.
- `sample-data/lab-results.csv` (fictional) for the join examples.
- 18 unit tests and 10 command-line tests for the new features and extreme files.

### Fixed
- German Excel exports (Windows-1252) no longer crash the check.
- Headers such as `Patient ID` or `Blood Group` are recognized.
- Line numbers are correct after blank lines.
- An empty file gets a clear error message.

### Changed
- Files are read in a stream, so large files use less memory (2 million rows: about 3 seconds).
- Warnings for rows with the wrong number of fields, duplicate column names and cells Excel could run as formulas.
- `fix` also converts `2024-2-9` and `09.02.2024` dates and writes UTF-8.

## 0.3.0

### Fixed
- `validate` without `--all` no longer loops forever when stdin is closed (agents, CI, `< /dev/null`). The menu now appears only in a real terminal and stops at end of input.
- `fix in.csv out.csv` failed with "Could not resolve output directory ''" when the output was a bare filename. It now works.
- Options may be placed before the filename (`validate --json file.csv`).
- Piping into `head` no longer panics with a broken-pipe error.
- The version is defined once, in `Cargo.toml`.

### Added
- Automatic delimiter detection (comma, semicolon, tab, pipe) and `--delimiter`.
- `--unique id|id+date` to allow repeat visits for the same patient.
- `--limit N` to cap listed issues while keeping exact counts.
- `report --redact`.
- `scripts/token_benchmark.py` and a measured token-savings table.
- SHA-256 checksums for release binaries.
- 12 CLI integration tests and 19 unit tests.

### Removed
- Unused `clean_csv` function and dead code in `report`.
