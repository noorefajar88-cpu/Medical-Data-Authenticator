# Changelog

## 0.5.0 (2026-12-22)

### Fixed
- A quote that is never closed is now an error with its row number. Before, the rows after it were hidden in one cell and `validate` could report a file with bad rows as valid.

### Added
- `fix` cleans any CSV file, not only patient files.
- `fix --json` for agents. It contains counts only, never cell values.
- 6 tests.

### Changed
- `fix` also trims column names, and stops if the header line is missing (`--has-header` overrides this).

## 0.4.1 (2026-12-22)

### Fixed
- `profile`, `join` and `stats` stop if the first line looks like data. Before, a file without a header line showed the first patient as column names.
- `--force` can no longer change the original through a second name (hard link). Output files are now written completely before they replace anything.
- A required column that appears twice is an error. Before, only the first one was checked.
- Very small numbers in `stats` are no longer shown as 0.

### Added
- Column names such as `Patient ID` are accepted.
- The advice says when `fix` can convert a date.
- `fix` counts cells that Excel may run as formulas.
- `report`, `import` and `fix` can read from a pipe (`-`).
- `--has-header` for unusual header lines.
- 9 tests, one for every problem found in the audit.

### Website
- Can be printed, loads nothing from other websites, and has better contrast.

## 0.4.0 (2026-12-22)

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

## 0.3.1 (2026-12-22)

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

## 0.3.0 (2026-12-17)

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
