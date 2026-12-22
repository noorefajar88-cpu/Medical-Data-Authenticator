# Medical Data Authenticator

**An offline CSV checker for people and AI agents.**

A simple command-line tool built with Rust to check healthcare CSV files for common data-quality problems. It can also describe, join and summarize any other CSV file.

🌐 **Product Website:** [Visit Medical Data Authenticator](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/)

📦 **Pre-built Downloads:** [Download binaries for Linux, macOS, and Windows](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/#downloads)

## Why I built this

I started with medical data because it is closest to my major. Patient files are private, and AI agents that read a whole spreadsheet waste time and tokens.

Medical Data Authenticator works locally and offline, can hide patient IDs with `--redact`, and gives the agent a short answer with exact row numbers. It never changes the original file.

It is built for **The Agentic OS** challenge.

## 1. Features

- **Data Validation:** Find missing values, duplicate patient IDs, and invalid ages, blood groups and dates.
- **CSV Cleaning:** Remove extra spaces and standardize dates and blood groups in a separate copy.
- **Reports:** Save the results as a text file.
- **Patient ID Redaction:** Replace patient IDs with labels such as ID#1 and ID#2.
- **Profile Any CSV:** See column types, missing values and ranges.
- **Safe Join:** Combine two CSV files and get a warning about duplicates.
- **Aggregation:** Count, sum, average, minimum and maximum per group.
- **Agent-Friendly:** Short JSON output, exit codes, and no waiting for input in scripts.

## 2. Technologies Used

- **Rust and Cargo** – Programming language and build tool.
- **csv** – Rust library that reads and writes CSV files.
- **GitHub Actions** – Tests the code and builds the binaries.

## 3. Installation

First get the project with its sample files. You need [Git](https://git-scm.com/) for this.

```
git clone https://github.com/noorefajar88-cpu/Medical-Data-Authenticator.git
cd Medical-Data-Authenticator
```

Then choose **one** of the two options.

### Option A: Build it with Rust (same steps on Linux, macOS and Windows)

Install Rust from [https://rustup.rs/](https://rustup.rs/), then run:

```
cargo build --release
cargo run -- --version
```

If it worked, you see `data-authenticator 0.5.0`.

### Option B: Use a pre-built binary (no Rust needed)

Download the file for your system from the [Download section of the website](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/#downloads) and put it into the project folder. Then open a terminal in that folder.

**Linux aarch64 (ARM64):**

```bash
chmod +x ./linux-aarch64
./linux-aarch64 validate sample-data/patients.csv
```

**Linux x86_64 (Intel/AMD):**

```bash
chmod +x ./linux-x86_64
./linux-x86_64 validate sample-data/patients.csv
```

**macOS (Apple Silicon; on Intel Macs use Option A):**

```bash
chmod +x ./macos-aarch64
./macos-aarch64 validate sample-data/patients.csv
```

If macOS blocks the file, run `xattr -d com.apple.quarantine macos-aarch64` once.

**Windows (PowerShell):**

```powershell
.\windows-x86_64.exe validate sample-data\patients.csv
```

**Windows (Command Prompt):**

```cmd
windows-x86_64.exe validate sample-data\patients.csv
```

## 4. How to Use the Tool

The examples use `cargo run --`, which works the same on Linux, macOS and Windows. With a pre-built binary, write its name instead:

| System | Instead of `cargo run --` write |
| --- | --- |
| Linux ARM64 | `./linux-aarch64` |
| Linux Intel/AMD | `./linux-x86_64` |
| macOS | `./macos-aarch64` |
| Windows PowerShell | `.\windows-x86_64.exe` |

### Import a CSV file

```
cargo run -- import sample-data/patients.csv
```

Reads the file and shows how many records it has.

### Validate a patient file

```
cargo run -- validate sample-data/patients.csv
```

Checks for missing values, duplicate patient IDs, and invalid IDs, ages, blood groups and dates. A small menu lets you explore the results. Add `--all` to print every issue without the menu.

### Generate a text report

```
cargo run -- report sample-data/patients.csv data_quality_report.txt
```

Saves the results in a text file. To open it:

| System | Command |
| --- | --- |
| Linux | `xdg-open data_quality_report.txt` |
| macOS | `open data_quality_report.txt` |
| Windows | `notepad data_quality_report.txt` |

### Clean a CSV file

```
cargo run -- clean sample-data/patients.csv patients_cleaned.csv
```

Creates a separate, cleaned copy of any CSV file. The original file is not changed. Spaces are trimmed in every column; the rules for blood groups and dates apply if the file has a `blood_group` or `date` column. `fix` does the same as `clean`. Add `--dry-run` to preview the changes without creating a file.

| Problem | Fixed automatically? |
| --- | --- |
| Extra spaces, e.g. `" P101 "` | Yes, trimmed |
| Blood group written `o+` | Yes, becomes `O+` |
| Date written `2026/10/16` or `16.10.2026` | Yes, becomes `2026-10-16` |
| Cells that Excel may run as a formula, e.g. `=1+1` | No, they are counted in the report |
| Missing, impossible or duplicate values | No, a person must check the source record |

The tool never guesses medical information, because an invented value in a patient record could be harmful.

### Hide patient IDs

```
cargo run -- validate sample-data/privacy-test.csv --all --redact
```

Shows `ID#1`, `ID#2` instead of the real patient IDs. This also works with `report`. Patient names never appear in the results.

To fix a problem when the IDs are hidden, use the row number. Open your original file and go to that row (the header is row 1).

### Work with any CSV file: `profile`, `join` and `stats`

These three commands do not need the patient columns. They read files separated by commas, semicolons, tabs or `|`.

**Describe a file:**

```
cargo run -- profile sample-data/visits.csv
```

Shows the type, missing values and range of each column. Text values such as names are never shown.

The first line must contain the column names. If it looks like patient data, for example because it contains a date, the command stops and shows nothing. If the header is correct anyway, add `--has-header`. A first line that contains only words cannot be recognized, so make sure your file has a header.

**Join two files:**

```
cargo run -- join sample-data/patients.csv sample-data/visits.csv --on patient_id --ignore-case
```

Combines two files using a column they share, here `patient_id`. The report shows how many rows match:

```
                  | Left file | Right file
------------------+-----------+-----------
Records           | 6         | 6
Matched           | 5         | 5
Without a partner | 1         | 1
Missing keys      | 0         | 0
Duplicate keys    | 1         | 1
```

It also warns that some values may be counted twice. The warning is correct: patient `P001` is in the sample file twice.

- Add `-o joined.csv` to save the result. Without it, the command only checks.
- If the column has different names, use `--on customer=id` (first file, then second file).
- Add `--type left` to keep all rows of the first file.

**Calculate totals:**

```
cargo run -- stats sample-data/visits.csv --group-by department --sum cost --avg cost
```

Calculates the values for each department:

```
department | count | sum_cost | avg_cost
-----------+-------+----------+-----------
Cardiology | 3     | 325.75   | 108.583333
Radiology  | 3     | 140      | 70
```

- You can also use `--min` and `--max`.
- For German numbers such as `1.234,50`, add `--decimal-comma`.
- `--hide patient_id` hides the values of a private group column.

### Use from scripts and AI agents

```
cargo run -q -- context
cargo run -q -- validate sample-data/patients.csv --json --redact --limit 50
```

`context` explains all commands and rules to the agent. `--json` gives short, machine-readable output, also for errors. The tool never waits for keyboard input in a script.

## 5. Options and Exit Codes

| Option | Commands | What it does |
| --- | --- | --- |
| `--all` | validate | Print every issue without the menu |
| `--json` | validate, fix, clean, profile, join, stats | Short machine-readable output |
| `--redact` | validate, report, profile | Hide patient IDs; in `profile`, hide the ranges |
| `--limit N` | validate, join, stats | List only the first N entries; counts still cover the whole file |
| `--unique id+date` | validate, report | Allow repeat visits of the same patient |
| `--delimiter D` | all that read a file | `,` `;` `tab` or `pipe`; default is auto-detect |
| `--has-header` | fix, clean, profile, join, stats | Accept a header line that looks like data |
| `--dry-run` | fix, clean | Preview changes without writing a file |
| `--force` | fix, clean, join, stats | Replace an existing output file, but never the original |
| `-o FILE` | join, stats | Save the result as CSV |

| Exit code | Meaning |
| --- | --- |
| 0 | All records are valid, or the command succeeded |
| 1 | File error, missing column or wrong option |
| 2 | Validation found data-quality issues |

## 6. Prepare Your CSV File

`clean`, `profile`, `join`, `stats` and `import` accept any columns. `validate` and `report` need these five. Spelling such as `Patient ID` also works:

| Column | Rule |
| --- | --- |
| patient_id | 1-32 letters, numbers, hyphens or underscores |
| name | Must not be empty |
| age | Whole number from 0 to 130 |
| blood_group | A+, A-, B+, B-, AB+, AB-, O+ or O- |
| date | Real date in the format YYYY-MM-DD; future dates are allowed |

Example:

```
patient_id,name,age,blood_group,date
P001,Amira Khan,34,A+,2026-10-12
P002,John Smith,45,O-,2026-10-13
```

## 7. Run the Tests

```
cargo test
```

Runs 72 automated tests. They also cover difficult real-world files:

- German Excel files with umlauts, semicolons and dates such as `16.10.2026`
- Blank lines and line breaks inside cells
- A quote that is never closed
- Rows with too many values, such as `Weber, Anna` without quotes
- A file with 200,000 rows

Files are read into memory. 1 million rows (35 MB) need about 180 to 340 MB.

## 8. Measured Token Savings

Tokens an AI agent needs for 10,000 rows, counted with OpenAI's `o200k_base` tokenizer:

| Rows with a problem | Raw CSV | JSON, all issues (saved) | JSON, `--limit 50` (saved) |
| --- | --- | --- | --- |
| 1% | 174,605 | 4,545 (97.3%) | 2,449 (98.5%) |
| 10% | 174,318 | 46,573 (73.2%) | 2,411 (98.6%) |
| 30% | 173,610 | 140,379 (19.1%) | 2,430 (98.6%) |

On very dirty files the full list saves much less, which is why `--limit` exists. The saving is for large files: for fewer than about 300 rows, reading the file directly can be shorter. You can repeat the test with `scripts/token_benchmark.py`.

## 9. Pricing and Marketing

| Plan | Price | Status |
| --- | --- | --- |
| **Open-Source CLI** | €0, forever | Available now |
| **Pro Add-Ons** | €29 / month | Planned |
| **Clinic Onboarding** | €490 / project, one-time | Planned |

The prices of the planned offers are target prices. See the [website](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/#pricing) for details.

**Target group:** People who use AI agents with CSV files, and data teams that work with private files.

**How users find it:** Developers find the tool through GitHub topics and the website demo. It is free and needs no account, so it is easy to try. Teams that use it every day can later pay for the planned offers.

## 10. Privacy and Limitations

- The application processes CSV files locally on your computer.
- It does not need an online account or a remote server.
- Redaction does not guarantee that all identifying information has been removed.
- It does not verify whether medical information is clinically correct.

**Important:** This project is an educational software prototype. It is not certified medical software. Use fictional or properly authorized data when testing it.

## 11. License

This project is distributed under the MIT License.
