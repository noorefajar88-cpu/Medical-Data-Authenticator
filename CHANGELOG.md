# Changelog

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
