# Medical Data Authenticator

A simple command-line tool built with Rust to check healthcare CSV files for common data-quality problems.

Medical Data Authenticator helps users find missing information, duplicate patient IDs, and invalid values. It can also generate reports and create cleaned copies of CSV files.                                                  
## Why I built this

AI agents that read a whole spreadsheet waste time and tokens, and patient
files are private. Medical Data Authenticator checks a CSV file locally and
offline, hides the patient IDs, and gives the agent a short answer with exact
row numbers and an exit code. It never changes the original file.

The patient check is the built-in specialty, but `join`, `aggregate` and
`profile` work on **any** CSV file.

It is built for **The Agentic OS** challenge: one binary that is friendly to AI agents (compact `--json` output, stdin piping, exit codes, a `context` command, never waits for input in a pipe) and to the people who own the data (plain-English tables, local-only processing).

 🌐 **Product Website:** [Visit Medical Data Authenticator](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/)

📦 **Pre-built Downloads:** [Download binaries for Linux, macOS, and Windows](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/#downloads)

## 1. Features

- **CSV Import:** Read CSV files and count records.
- **Data Validation:** Check whether required information is present and valid.
- **Duplicate Detection:** Find patient IDs that appear more than once.
- **Missing Values:** Identify empty fields.
- **Invalid Values:** Check patient IDs, ages, blood groups, and dates.
- **Interactive Reports:** View validation results through a simple terminal menu.
- **CSV Cleaning:** Remove unnecessary spaces and standardize supported date and blood group formats.
- **JSON Export:** Save validation results in a structured format, optionally capped with `--limit N` to save tokens.
- **Any Delimiter:** Comma, semicolon (common in German/EU Excel exports), tab and pipe files are detected automatically.
- **Configurable Duplicates:** Treat repeated `patient_id` values as duplicates, or allow repeat visits with `--unique id+date`.
- **Agent-Safe:** The interactive menu only appears in a real terminal. In pipes, scripts and agents the tool prints the full issue list and exits.
- **Patient ID Redaction:** Replace patient IDs in reports with labels such as ID#1 and ID#2.
- **Text Reports:** Save detailed validation results in a text file, with `--redact` to hide patient IDs.
- **Join & Aggregate (any CSV):** Combine two files on a shared column and summarize them (count, sum, average, min, max). The tool warns when keys don't match only because of format (`P001` vs `p-1`).
- **Short Answers for AI Agents:** `--agent` prints one line per problem type instead of one line per problem, so even a very messy file needs only a few lines.
- **Messy Real-World Files:** German Excel exports, other header spellings, blank lines and very large files all work (see [section 10](#10-prepare-your-csv-file)).

## 2. Technologies Used

- Rust – Main programming language.
- Cargo – Builds and manages the project.
- CSV – Reads and processes CSV files.
- Git and GitHub – Manages the source code.
- GitHub Actions – Automates builds and testing.

## 3. Requirements

Before installing the project, you need:

- macOS, Windows, or Linux.
- Git installed.
- Rust and Cargo installed.

### Install Rust

Visit the official Rust website:

[https://rustup.rs/](https://rustup.rs/)

Follow the installation instructions for your operating system.

To check whether Rust and Cargo are installed, open your terminal and run:

```
rustc --version
cargo --version
```

To check Git:

```
git --version
```

## 4. Install Tool and Run Locally

Follow these steps to download and run the project on your computer.

### Step 1: Clone the repository

```
git clone https://github.com/noorefajar88-cpu/Medical-Data-Authenticator.git
```

### Step 2: Open the project folder

```
cd Medical-Data-Authenticator
```

### Step 3: Build the project

```
cargo build --release
```

This downloads the required dependencies and builds the application.

### Step 4: Check the installation

```
cargo run -- --version
```

If the installation is successful, the program will display its version (`data-authenticator 0.4.0`).

## 5. How to Use the Tool

Run the following commands from the project folder.

### Import a CSV file

```
cargo run -- import sample-data/patients.csv
```

Reads the file and displays information about its records.

### Validate the CSV file

```
cargo run -- validate sample-data/patients.csv
```

Checks the file for:

- Missing values.
- Duplicate patient IDs.
- Invalid patient IDs.
- Invalid ages.
- Invalid blood groups.
- Invalid dates.

The tool also provides an interactive menu to explore the results.

### Display all validation issues

```
cargo run -- validate sample-data/patients.csv --all
```

Displays all identified issues without using the interactive menu.

### Generate a text report

```
cargo run -- report sample-data/patients.csv data_quality_report.txt
```

Creates a text report containing a summary and details of the identified problems. The file is saved in the project folder. You can also save it from the interactive `validate` menu with option **5**, which always writes `data_quality_report.txt`.

To view the report:

**macOS:**

```bash
cat data_quality_report.txt     # print it in the terminal
open data_quality_report.txt    # open it in TextEdit
```

**Linux:**

```bash
cat data_quality_report.txt     # print it in the terminal
xdg-open data_quality_report.txt   # open it in the default text editor
```

**Windows Command Prompt:**

```cmd
type data_quality_report.txt
notepad data_quality_report.txt
```

**Windows PowerShell:**

```powershell
Get-Content .\data_quality_report.txt
notepad .\data_quality_report.txt
```

### Fix or clean the CSV file

The `fix` and `clean` commands are aliases. Both safely normalize supported formatting and write a separate output file:

```
cargo run -- clean sample-data/patients.csv patients_cleaned.csv
```

Creates a separate cleaned CSV file.

Supported cleaning operations include:

- Removing unnecessary spaces.
- Standardizing blood group formatting.
- Converting supported date formats.

The original CSV file is not overwritten.

### Preview cleaning changes

Use `--dry-run` to preview the formatting changes without creating the output file:

```
cargo run -- clean sample-data/patients.csv patients_cleaned.csv --dry-run
```

Previews the changes without creating the cleaned file.

### Export validation results as JSON

```
cargo run -- validate sample-data/patients.csv --json
```

Produces validation results in JSON format.

To hide patient IDs in the report:

```
cargo run -- validate sample-data/patients.csv --json --redact
```

Redaction replaces patient IDs with temporary labels. It does not guarantee complete anonymization.

### Short answer for AI agents

```
cargo run -- validate sample-data/patients.csv --agent
```

```
FAIL sample-data/patients.csv: 6 rows, 2 clean, 7 issues (missing 2, duplicate 1, invalid 4)
date invalid x2: lines 4,7 | Use a real YYYY-MM-DD date; `fix` converts 2024/2/9 and 09.02.2024 safely.
age missing x1: lines 4 | Check the original record; do not guess missing information.
...
patient_id duplicate x1: lines 5<2 (line<first seen) | Compare with the first occurrence and verify the identifier.
```

One line per problem type, never one line per row, and no patient IDs or names.

### Join two CSV files

```
cargo run -- join sample-data/patients.csv sample-data/lab-results.csv --on patient_id --how left --out merged.csv
```

The two files may use different delimiters and header spellings (`patient_id` and `Patient ID`). Use `--how inner`, `left`, `right`, `full`, or `anti` (rows with no match). The tool also tells you what usually goes wrong without anyone noticing:

```
join left on patient_id: left 6 rows, right 7 rows -> 8 rows | matched left 4, unmatched left 2, unmatched right 3
warning: 2 unmatched row(s) would match with --loose (keys differ only in case, spaces, dashes or leading zeros)
warning: 1 key(s) repeat in BOTH files and produce 4 rows; check that the key is really unique on one side
```

Add `--loose` to match `P001`, `p001`, `P-001` and `P1`. Add `--dry-run` to see only this report.

### Summarize a CSV file

```
cargo run -- aggregate sample-data/lab-results.csv --group-by test --agg count,avg:value,max:value
```

Available: `count`, `sum:col`, `avg:col`, `min:col`, `max:col`, `distinct:col`, `filled:col`. Decimal commas (`5,9`) are understood. Text in a number column is counted and reported, never treated as 0. You can also summarize a join directly by adding `--group-by` and `--agg` to `join`.

To see what is in any CSV file (column types, empty cells, ranges) without printing private values:

```
cargo run -- profile sample-data/lab-results.csv
```

### Check that patient IDs are hidden

The file `sample-data/privacy-test.csv` contains five patients with realistic names and IDs (`P101` appears twice) and four rows with problems. Use it to see redaction work.

**1. Without redaction**, the real IDs (`P101`, `P102`, `P104`, `P105`) appear in the table:

```
cargo run -q -- validate sample-data/privacy-test.csv --all
```

**2. With redaction**, the same table shows `ID#1` to `ID#4` instead:

```
cargo run -q -- validate sample-data/privacy-test.csv --all --redact
```

```
3     | ID#1        | Missing age
4     | ID#2        | Duplicate patient ID (first seen on row 2)
5     | ID#3        | Age must be a whole number between 0 and 130
6     | ID#4        | Unrecognized blood group format
6     | ID#4        | Date must be a real calendar date in YYYY-MM-DD format
```

The same patient always gets the same label (row 6 has two problems, both `ID#4`). Labels are numbered in the order problems are listed.

**3. Search the output for anything private.** This looks for every real ID and name in the file:

macOS and Linux:

```bash
cargo run -q -- validate sample-data/privacy-test.csv --json --redact | grep -E "P10|Anna|Jonas|Lena|Max|Sara" || echo "Nothing private found"
```

Windows PowerShell:

```powershell
if (cargo run -q -- validate sample-data\privacy-test.csv --json --redact | Select-String "P10|Anna|Jonas|Lena|Max|Sara") { "Private data found" } else { "Nothing private found" }
```

Expected result: `Nothing private found`.

**4. Check a saved report** the same way:

```
cargo run -q -- report sample-data/privacy-test.csv privacy_report.txt --redact
```

Then open `privacy_report.txt` (see "Generate a text report" above). It lists `ID#1` to `ID#4` only.

Patient names never appear in validation output or reports, with or without `--redact`. The `fix`/`clean` command is different: it writes a corrected copy of your data, so that file still contains real names and IDs.

### How do I fix a problem if the IDs are hidden?

Use the row number. Every problem shows its line number in the file (the header is line 1, the first patient is line 2), and hiding only changes the report, never your file.

1. Open the original CSV in a spreadsheet app.
2. Go to the row number from the report, for example row 3 for `ID#1 | Missing age`. You'll see the real patient there.
3. Check the source record and correct the value.
4. Run the check again to confirm the problem is gone.

On your own computer you can also leave out `--redact` to see the real IDs. A typical workflow: the AI agent gets the `--redact` output, and a staff member fixes the rows.

What is fixed automatically, and what isn't:

| Problem | Fixed by `fix` / `clean`? |
| --- | --- |
| Extra spaces, e.g. `" P101 "` | Yes, trimmed |
| Blood group written `o+` | Yes, becomes `O+` |
| Date written `2026/10/16` | Yes, becomes `2026-10-16` |
| Missing age, name or date | No, check the source record |
| Duplicate patient ID | No, decide which record is correct |
| Impossible value, e.g. age `200` | No, check the source record |

The tool never guesses medical information, because an invented value in a patient record could be harmful.

### Options

Options may be placed before or after the filename.

| Option | Commands | What it does |
| --- | --- | --- |
| `--all` | validate | Print every issue without the menu |
| `--agent` | validate | Shortest output: one line per problem type |
| `--json` | validate | Compact machine-readable output; add `--grouped` to group issues by problem type |
| `--redact` | validate, report | Replace patient IDs with `ID#1`, `ID#2` |
| `--limit N` | validate | List only the first N issues; counts still cover the whole file |
| `--delimiter D` | all commands | `,` `;` `tab` or `pipe`; default is auto-detect |
| `--unique id\|id+date` | validate, report | What counts as a duplicate; default `id` |
| `--dry-run` | fix, clean | Preview changes without writing a file |

Row numbers are line numbers in the file: the header is line 1, the first record is line 2. Blank lines are counted too, so the number always points to the right place.

### Exit codes

| Code | Meaning |
| --- | --- |
| 0 | All records valid, or the command succeeded |
| 1 | File error, missing column or invalid command-line argument |
| 2 | Validation finished and found data-quality issues |

### Use from scripts and AI agents

```bash
data-authenticator context                      # rules and exit codes in about 25 lines
data-authenticator validate patients.csv --agent   # shortest answer
echo $?                                         # 2 means issues were found
```

The tool never waits for keyboard input unless both stdin and stdout are terminals, so it cannot hang an automated job.

## 6. Run the Compiled Application

After building the project, you can run the compiled program directly.

**macOS and Linux:**

```
./target/release/data-authenticator validate sample-data/patients.csv
```

**Windows PowerShell:**

```
.\target\release\data-authenticator.exe validate sample-data\patients.csv
```

You can also install it locally using:

```
cargo install --path .
```

After installation, you can run:

```
data-authenticator --version
```

## 7. Run the Tests

The project includes automated tests.

To run them:

```
cargo test
```

This checks whether the implemented features behave as expected.

## 8. View the Product Website

The product website is included in the `docs` folder.

After downloading or cloning the repository, open the project folder in your terminal and use the command for your operating system.

**Windows Command Prompt:**

```cmd
start docs\index.html
```

**Windows PowerShell:**

```powershell
Start-Process .\docs\index.html
```

**macOS:**

```bash
open docs/index.html
```

**Linux desktop:**

```bash
xdg-open docs/index.html
```

The website will open in your default browser. No additional installation is required.

## 9. Install a Pre-Built Binary

Download a ready-to-run binary from the [Download section of the product website](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/#downloads). No Rust installation or compiling is needed. Choose the binary that matches your operating system and processor, place it in the project folder next to `sample-data`, and open a terminal there to run the commands below. If your CSV file is stored somewhere else, provide its full or relative path.

### Linux aarch64 (ARM64)

```bash
chmod +x ./linux-aarch64
./linux-aarch64 --version
./linux-aarch64 validate sample-data/patients.csv
```

To download and verify it from the terminal instead (for example on a server without a browser):

```bash
BASE=https://github.com/noorefajar88-cpu/Medical-Data-Authenticator/releases/latest/download
curl -fLO $BASE/linux-aarch64 && curl -fLO $BASE/SHA256SUMS
sha256sum -c --ignore-missing SHA256SUMS   # prints "linux-aarch64: OK"
chmod +x linux-aarch64 && ./linux-aarch64 --version
```

### Linux x86_64 (Intel/AMD 64-bit)

```bash
chmod +x ./linux-x86_64
./linux-x86_64 --version
./linux-x86_64 validate sample-data/patients.csv
```

### macOS aarch64 (Apple Silicon M1/M2/M3/M4)

```bash
chmod +x ./macos-aarch64
./macos-aarch64 --version
./macos-aarch64 validate sample-data/patients.csv
```

### Windows x86_64 (64-bit)

**Windows Command Prompt:**

```cmd
windows-x86_64.exe --version
windows-x86_64.exe validate sample-data\patients.csv
```

**Windows PowerShell:**

```powershell
.\windows-x86_64.exe --version
.\windows-x86_64.exe validate sample-data\patients.csv
```

## 10. Prepare Your CSV File

You can use the included example file:

`sample-data/patients.csv`

OR You can also provide the path to your own CSV file.

### Required CSV Columns

The tool expects the following five columns:

| Column      | Description         |
| ----------- | ------------------- |
| patient_id  | Patient identifier  |
| name        | Patient name        |
| age         | Patient age         |
| blood_group | Patient blood group |
| date        | Record date         |

Your file does not have to be perfect. These all work:

- German/European Excel exports (semicolons, `Jürgen`-style characters, decimal commas)
- Other header spellings: `Patient ID`, `PatientID`, `Blood Group`
- Columns in any order, extra columns, blank lines, line breaks inside quoted cells
- Very large files: 2 million rows (70 MB) are checked in about 3 seconds

The tool also warns about rows with too many or too few fields, duplicate column names and cells that Excel could run as formulas (`=...`).

Example CSV:

```
patient_id,name,age,blood_group,date
P001,Amira Khan,34,A+,2026-10-12
P002,John Smith,45,O-,2026-10-13
P003,Sara Ahmed,28,B+,2026-10-14
```

## 11. Project Structure

```
Medical-Data-Authenticator/
│
├── .github/workflows/
│   └── main.yml
│
├── docs/
│   ├── index.html
│   └── demo.cast
│
├── sample-data/
│   ├── patients.csv
│   ├── privacy-test.csv
│   └── lab-results.csv
│
├── scripts/
│   ├── token_benchmark.py
│   └── benchmark_results.json
│
├── src/
│   ├── main.rs
│   └── lib.rs
│
├── tests/
│   └── cli_tests.rs
│
├── .gitignore
├── Cargo.toml
├── Cargo.lock
├── LICENSE
└── README.md
```

## 12. Measured Token Savings and Pricing

### Token savings (measured)

An agent that reads a raw CSV pays for every row. The table compares that with `validate --json --redact` on 10,000 synthetic rows (fixed random seed). Tokens are counted with a real tokenizer: OpenAI's `o200k_base` encoding (used by GPT-4o), via the `tiktoken` library, for both sides. Other models use different tokenizers, so their exact counts differ a little, but the percentage saved stays close. Percentages are rounded down.

| Rows with a problem | Issues found | Raw CSV (est. tokens) | JSON, all issues (saved) | JSON, `--limit 50` (saved) |
| --- | --- | --- | --- | --- |
| 0% | 0 | 174,622 | 85 (99.9%) | 85 (99.9%) |
| 1% | 94 | 174,605 | 4,545 (97.3%) | 2,449 (98.5%) |
| 2% | 176 | 174,574 | 8,444 (95.1%) | 2,410 (98.6%) |
| 10% | 978 | 174,318 | 46,573 (73.2%) | 2,411 (98.6%) |
| 30% | 2,910 | 173,610 | 140,379 (19.1%) | 2,430 (98.6%) |

On a very dirty file the full JSON saves much less (19% at 30% bad rows). **`--agent` fixes this:** its answer stays under 1 KB, about 99.7% smaller than the CSV, even at 30% bad rows (measured in bytes; the script below gives exact token counts). Reproduce with:

```bash
cargo build --release
pip install tiktoken
python3 scripts/token_benchmark.py
```

### Pricing

| | **Open-Source CLI** | **Pro Add-Ons** | **Clinic Onboarding** |
| --- | --- | --- | --- |
| **Price** | $0, forever | $29 / month | €490 / project, one-time |
| **Status** | Available now | Planned, join the waitlist | Planned, ask us |
| **For** | Students, solo builders, agent developers and clinics | Teams that run audits every day | Clinics and labs that want hands-on setup |
| **What you get** | Everything in v0.4.0: `validate`, `fix`, `report`, `import`, `context`, `join`, `aggregate` and `profile`; JSON output, stdin piping, ID pseudonymization and `--limit`; delimiter auto-detection; binaries for Linux, macOS and Windows; no account, licence key or row limit | Custom schema files for your own columns and rules; batch audits of a whole folder of CSV files; signed audit receipts for compliance records; email support | Installation and testing on your own workstations; rules adapted to your CSV exports; a staff walkthrough. The source stays MIT, so you keep full control |
| **Get started** | [Download](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/#downloads) | [Join the waitlist](https://github.com/noorefajar88-cpu/Medical-Data-Authenticator/issues/new?title=Pro+waitlist&body=Which+Pro+feature+do+you+need+first%3F) | [Ask about onboarding](https://github.com/noorefajar88-cpu/Medical-Data-Authenticator/issues/new?title=Onboarding+request&body=Tell+us+about+your+CSV+exports.) |

Pro Add-Ons and Clinic Onboarding are not available yet; their prices are target prices.

## 13. Privacy and Limitations

- The application processes CSV files locally on your computer.
- It does not require an online account or a remote server to validate files.
- Patient ID redaction is available for reports.
- Redaction does not guarantee that all identifying information has been removed.
- The tool does not automatically fill in missing patient information.
- It does not verify whether medical information is clinically correct.

**Important:** This project is an educational software prototype. It is not certified medical software and should not be used as a replacement for approved healthcare data-quality systems.

Use fictional or properly authorized data when testing the application.

## 14. License

This project is distributed under the MIT License.
