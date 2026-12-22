# Medical Data Authenticator

**An offline CSV checker for people and AI agents, built with Rust.**

It finds problems in patient files, and it can clean, describe, join and summarize any CSV file.

🌐 [Website with live demo](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/) · 📦 [Downloads for Linux, macOS and Windows](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/#downloads)

## Why I built this

I started with medical data because it is closest to my major. Patient files are private, and AI agents that read a whole spreadsheet waste time and tokens. This tool works offline and gives the agent a short answer instead.

It is built for **The Agentic OS** challenge.

## Quick start

You need [Git](https://git-scm.com/) and [Rust](https://rustup.rs/):

```
git clone https://github.com/noorefajar88-cpu/Medical-Data-Authenticator.git
cd Medical-Data-Authenticator
cargo run -- validate sample-data/patients.csv
```

**Without Rust:** [download the file for your system](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/#downloads), put it into the project folder, and write its name instead of `cargo run --`:

| System | Example |
| --- | --- |
| Linux ARM64 | `./linux-aarch64 validate sample-data/patients.csv` |
| Linux Intel/AMD | `./linux-x86_64 validate sample-data/patients.csv` |
| macOS (Apple Silicon) | `./macos-aarch64 validate sample-data/patients.csv` |
| Windows | `.\windows-x86_64.exe validate sample-data\patients.csv` |

On Linux and macOS, run `chmod +x` on the file first. If macOS blocks it, run `xattr -d com.apple.quarantine macos-aarch64` once.

## Commands

| Command | What it does | Files |
| --- | --- | --- |
| `validate` | Finds missing, invalid and duplicate values, with row numbers | Patient files |
| `report` | Saves the result of the check as a text file | Patient files |
| `clean` or `fix` | Saves a cleaned copy | Any CSV |
| `profile` | Shows column types, missing values and ranges | Any CSV |
| `join` | Combines two files and reports unmatched and duplicate keys | Any CSV |
| `stats` | Count, sum, average, minimum and maximum per group | Any CSV |
| `import` | Counts the records | Any CSV |
| `context` | Explains the tool to an AI agent | – |

### Examples

```
cargo run -- report sample-data/patients.csv data_quality_report.txt
cargo run -- clean sample-data/patients.csv patients_cleaned.csv
cargo run -- profile sample-data/visits.csv
cargo run -- join sample-data/patients.csv sample-data/visits.csv --on patient_id --ignore-case
cargo run -- stats sample-data/visits.csv --group-by department --sum cost --avg cost
```

The last command prints:

```
department | count | sum_cost | avg_cost
-----------+-------+----------+-----------
Cardiology | 3     | 325.75   | 108.583333
Radiology  | 3     | 140      | 70
```

### For AI agents

```
cargo run -q -- validate sample-data/patients.csv --json --redact --limit 50
```

The agent gets short JSON with hidden patient IDs. In scripts, the tool never waits for keyboard input.

### What `clean` changes

- **Changed:** extra spaces in every column, blood groups (`o+` → `O+`) in a `blood_group` column, and dates (`16.10.2026` → `2026-10-16`) in a `date` column.
- **Never changed:** your original file, and missing, impossible or duplicate values. The tool never guesses medical information.

## Options

| Option | What it does |
| --- | --- |
| `--all` | Print every issue without the menu (`validate`) |
| `--json` | Short machine-readable output (not for `report` and `import`) |
| `--redact` | Hide patient IDs (`validate`, `report`); hide the ranges (`profile`) |
| `--limit N` | List only the first N entries; counts still cover the whole file |
| `--unique id+date` | Allow repeat visits of the same patient |
| `-o FILE` | Save the result of `join` or `stats` as CSV |
| `--type left` | Keep all rows of the first file (`join`) |
| `--hide COLUMN` | Hide private group names (`stats`) |
| `--decimal-comma` | Read German numbers such as `1.234,50` (`profile`, `stats`) |
| `--delimiter D` | `,` `;` `tab` or `pipe`; normally detected automatically |
| `--has-header` | Accept a header line that looks like data |
| `--dry-run` | Preview `clean` without writing a file |
| `--force` | Replace an existing output file, but never the original |

**Exit codes:** `0` = success, `1` = file or option error, `2` = data problems found.

## Patient file format

The first line must contain the column names. `validate` and `report` need these five:

| Column | Rule |
| --- | --- |
| patient_id | 1-32 letters, numbers, hyphens or underscores |
| name | Must not be empty |
| age | Whole number from 0 to 130 |
| blood_group | A+, A-, B+, B-, AB+, AB-, O+ or O- |
| date | Real date as YYYY-MM-DD; future dates are allowed |

## Token savings

Tokens an AI agent needs for 10,000 rows, counted with OpenAI's `o200k_base` tokenizer:

| Rows with a problem | Raw CSV | JSON, all issues | JSON, `--limit 50` |
| --- | --- | --- | --- |
| 1% | 174,605 | 4,545 (97.3% saved) | 2,449 (98.5% saved) |
| 10% | 174,318 | 46,573 (73.2% saved) | 2,411 (98.6% saved) |
| 30% | 173,610 | 140,379 (19.1% saved) | 2,430 (98.6% saved) |

For files with only a few rows, reading the file directly is shorter. Repeat the test with `scripts/token_benchmark.py`.

## Tests

`cargo test` runs 72 automated tests, including German Excel files, broken quotes and a file with 200,000 rows. Files are read into memory: 1 million rows (35 MB) need about 170 to 340 MB, and joining two such files about 1 GB.

## Pricing and marketing

| Plan | Price | Status |
| --- | --- | --- |
| **Open-Source CLI** | €0, forever | Available now |
| **Pro Add-Ons** | €29 / month | Planned (target price) |
| **Clinic Onboarding** | €490 / project, one-time | Planned (target price) |

**Target group:** People who use AI agents with CSV files, and data teams that work with private files.

**How users find it:** Developers can find the tool through GitHub topics and the website demo. It is free and needs no account, so it is easy to try. Teams that use it every day can later pay for the planned offers.

## Privacy and limitations

- Everything runs on your computer, without an account or a server.
- Hiding IDs does not guarantee that all identifying information is removed. Without a header line, the first row may be shown as column names.
- The tool does not check whether medical information is clinically correct.

**Important:** This is an educational prototype, not certified medical software. Use fictional or properly authorized data.

## License

MIT License
