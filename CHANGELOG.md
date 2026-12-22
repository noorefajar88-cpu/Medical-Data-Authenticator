# Changelog

## 0.4.0

### Added
- `profile`: describes any CSV file in a few lines, without showing text values.
- `join`: combines two CSV files on a shared key and reports unmatched, missing and duplicate keys. Warns when values could be counted twice.
- `stats`: count, sum, average, minimum and maximum per group, with `--hide` for private group values.
- Errors are JSON when `--json` is used.
- Excel's `sep=;` line is understood.
- `sample-data/visits.csv` and 16 tests for the new commands.

### Changed
- `validate` reports one issue for an empty row (`,,,,`) or a row with too many values, instead of one for every cell.

### Fixed
- `fix` stopped at a row with too many values and left an incomplete output file.

## 0.3.1

### Fixed
- `report` could overwrite the original CSV when both names were the same. It now refuses to replace the input or any other file that is not an older report.
- Row numbers were wrong after blank lines. They now always match the spreadsheet row.
- Files saved as Windows-1252 or UTF-16 (common in Excel) stopped with an error. They are now read, and `fix` writes UTF-8.
- `import` ignored `--delimiter`.
- Values such as `+5` were accepted as an age or part of a date.

### Added
- `fix` converts German dates (`16.10.2026`) to `2026-10-16`.
- `--force` for `fix`/`clean`. **Changed behavior:** without it, an existing output file is no longer replaced.
- 10 tests with difficult real-world files.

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
