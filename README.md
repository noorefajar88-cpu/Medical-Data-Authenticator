<div align="center">

# Medical Data Authenticator

### One duplicate row. A €120.50 visit counted twice. No warning.

This tool warns you. It checks patient files, joins and summarizes any CSV,<br>and never sends a single record anywhere.

[![Build](https://github.com/noorefajar88-cpu/Medical-Data-Authenticator/actions/workflows/main.yml/badge.svg?branch=main)](https://github.com/noorefajar88-cpu/Medical-Data-Authenticator/actions/workflows/main.yml)
[![Release](https://img.shields.io/github/v/release/noorefajar88-cpu/Medical-Data-Authenticator?color=0f9d84)](https://github.com/noorefajar88-cpu/Medical-Data-Authenticator/releases/latest)
[![License: MIT](https://img.shields.io/badge/license-MIT-3b82f6)](LICENSE)
[![Written in Rust](https://img.shields.io/badge/written%20in-Rust-12263f)](https://www.rust-lang.org/)

[Website](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/) · [Downloads](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/#downloads) · [Changelog](CHANGELOG.md)

<img src="docs/img/demo.gif" alt="The join command warns that keys are repeated in both files, then stats shows totals per department" width="820">

</div>

## Why use it?

| Without it | With it |
| --- | --- |
| A duplicate row quietly changes your totals | `join` warns you before you add anything up |
| Your AI agent reads every row and burns tokens | It gets one short answer |
| Real names and IDs end up in an AI chat | `profile` never shows names; `--redact` hides patient IDs |
| A cleaning script overwrites your only copy | Your original file is never changed |

**Free, offline and one single file.** Nothing to install, no account.

**[Download it](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/#downloads)** or [try it in one minute](#quick-start).

**Contents:** [Quick start](#quick-start) · [Any CSV](#work-with-any-csv-file-profile-join-and-stats) · [Patient files](#check-patient-files-validate-fix-and-report) · [AI agents](#use-it-with-ai-agents) · [Options](#options) · [Difficult files](#difficult-real-world-files) · [Pricing](#pricing) · [Privacy](#privacy-and-limits)

## Quick start

Get the project with its sample files:

```bash
git clone https://github.com/noorefajar88-cpu/Medical-Data-Authenticator.git
cd Medical-Data-Authenticator
```

Download the program for your computer into this folder. No Rust is needed. On a Mac with an Apple chip:

```bash
curl -fLo data-authenticator https://github.com/noorefajar88-cpu/Medical-Data-Authenticator/releases/latest/download/macos-aarch64
chmod +x data-authenticator
./data-authenticator --version
```

| System | File name in the link |
| --- | --- |
| Linux ARM64 (static) | `linux-aarch64` |
| Linux Intel/AMD (static) | `linux-x86_64` |
| macOS Apple chip | `macos-aarch64` |
| Windows 64-bit | `windows-x86_64.exe` |

On Windows, use the [download button](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/#downloads) and write `.\windows-x86_64.exe` instead of `./data-authenticator`. Checksums are in `SHA256SUMS` on the [release page](https://github.com/noorefajar88-cpu/Medical-Data-Authenticator/releases/latest).

**Build it yourself:** install [Rust](https://rustup.rs/), then write `cargo run -q --` instead of `./data-authenticator`.

## Commands

| Command | What it does | Works with |
| --- | --- | --- |
| `profile` | Shows column types, gaps and ranges | Any CSV |
| `join` | Combines two files on a shared key and warns about duplicates | Any CSV |
| `stats` | Count, sum, average, min and max per group | Any CSV |
| `import` | Counts the records | Any CSV |
| `validate` | Finds missing, invalid and duplicate values | Patient files |
| `fix` (or `clean`) | Writes a clean copy | Patient files |
| `report` | Saves the result as a text file | Patient files |
| `context` | Explains the tool to an AI agent | – |

## Work with any CSV file: `profile`, `join` and `stats`

**What is in this file?** Text values such as names are never shown. `--redact` also hides Min and Max.

```bash
./data-authenticator profile sample-data/visits.csv
```

```
sample-data/visits.csv: 6 records, 5 columns, comma-separated

Column     | Type   | Missing | Distinct | Misfits | Min        | Max
-----------+--------+---------+----------+---------+------------+-----------
visit_id   | text   | 0       | 6        | 0       | -          | -
patient_id | text   | 0       | 5        | 0       | -          | -
visit_date | date   | 0       | 6        | 0       | 2026-10-12 | 2026-11-09
department | text   | 0       | 2        | 0       | -          | -
cost       | number | 1       | 5        | 0       | 60         | 120.5

Unique in every row (good join keys): visit_id, visit_date
```

**Combine two files on a shared key**

```bash
./data-authenticator join sample-data/patients.csv sample-data/visits.csv --on patient_id --ignore-case
```

```
DATA AUTHENTICATOR - JOIN REPORT

                  | Left file | Right file
------------------+-----------+-----------
Records           | 6         | 6
Matched           | 5         | 5
Without a partner | 1         | 1
Missing keys      | 0         | 0
Duplicate keys    | 1         | 1

Left rows without a partner: 4
Right rows without a partner: 6
WARNING: Keys are repeated in both files, so 1 left and 1 right record(s) appear again in the result. Sums may count them twice.
Check only: the join would give 6 records. Add -o FILE to save it.
```

> [!NOTE]
> The warning is real: `P001` is in the patient file twice, so a normal join would count the cost of that visit twice without telling you.

- Without `-o` it only checks. Add `-o joined.csv` to save the result.
- Different key names: `--on customer=id` (left name first).
- `--type left` also keeps rows of the first file without a partner. The default is `inner`.
- Empty keys never match. The report shows row numbers, never key values, but the joined file contains the real data.

**Calculate values per group**

```bash
./data-authenticator stats sample-data/visits.csv --group-by department --sum cost --avg cost
```

```
sample-data/visits.csv: 6 records

department | count | sum_cost | avg_cost
-----------+-------+----------+-----------
Cardiology | 3     | 325.75   | 108.583333
Radiology  | 3     | 140      | 70

Left out in 'cost': 1 missing, 0 not usable
```

- `--min` and `--max` also work for dates. Without `--group-by` you get one total.
- Unusable values are counted and reported, never guessed. For numbers such as `1.234,50`, add `--decimal-comma`.
- `--hide patient_id` replaces a group column with `patient_id#1`, `patient_id#2`. A group with one record can still reveal that person's values.

## Check patient files: `validate`, `fix` and `report`

```bash
./data-authenticator validate sample-data/patients.csv
./data-authenticator fix sample-data/patients.csv patients_cleaned.csv
./data-authenticator report sample-data/patients.csv quality_report.txt --redact
```

`validate` opens a small menu. Use `--all` to print everything at once. The file needs these columns, in any order:

| Column | Rule |
| --- | --- |
| `patient_id` | 1-32 letters, digits, hyphens or underscores; unique |
| `name` | Not empty |
| `age` | Whole number from 0 to 130 |
| `blood_group` | A+, A-, B+, B-, AB+, AB-, O+ or O- |
| `date` | Real calendar date as YYYY-MM-DD |

**What `fix` corrects.** It writes a new file and never changes the original. `--dry-run` shows a preview.

| Problem | Fixed? |
| --- | --- |
| Extra spaces, e.g. `" P101 "` | Yes |
| Blood group `o+` | Yes, becomes `O+` |
| Date `2026/10/16` or `16.10.2026` | Yes, becomes `2026-10-16` |
| Date `16.10.26` | No, the century would be a guess |
| Missing, impossible or duplicate values | No, a person must check the source |

**Hidden patient IDs.** With `--redact`, reports show `ID#1`, `ID#2` instead of real IDs. Use the row number to find the patient in your original file (the header is row 1). To check that no ID or name gets through:

```bash
./data-authenticator validate sample-data/privacy-test.csv --json --redact | grep -E "P10|Anna|Jonas|Lena|Max|Sara" || echo "Nothing private found"
```

## Use it with AI agents

```bash
./data-authenticator context
cat sample-data/patients.csv | ./data-authenticator validate - --json --redact --limit 50
```

The tool never waits for input in a pipe or script. With `--json`, errors are JSON too.

| Exit code | Meaning |
| --- | --- |
| 0 | Success, or all records valid. `join` and `stats` may still list `warnings` or `skipped` values |
| 1 | File error, missing column or wrong option |
| 2 | `validate` found problems |

**Token savings.** `validate --json --redact` on 10,000 synthetic rows, compared with reading the raw CSV:

| Rows with a problem | Raw CSV | All issues | With `--limit 50` |
| --- | --- | --- | --- |
| 1% | 174,605 tokens | 4,545 (97.3% less) | 2,449 (98.5% less) |
| 10% | 174,318 tokens | 46,573 (73.2% less) | 2,411 (98.6% less) |
| 30% | 173,610 tokens | 140,379 (19.1% less) | 2,430 (98.6% less) |

On very dirty files the full list saves little, which is why `--limit` exists. Counted with OpenAI's `o200k_base` tokenizer; other models differ slightly. To repeat it: `cargo build --release`, `pip install tiktoken`, then `python3 scripts/token_benchmark.py`.

## Options

| Option | Commands | What it does |
| --- | --- | --- |
| `--json` | validate, profile, join, stats | Short output for programs and agents |
| `--redact` | validate, report, profile | Hides patient IDs; in `profile`, hides Min and Max |
| `--limit N` | validate, join, stats | Shows only the first N entries; counts still cover the whole file |
| `-o FILE` | join, stats | Saves the complete result as CSV |
| `--force` | fix, join, stats | Replaces an existing output file, but never an input file |
| `--dry-run` | fix | Shows a preview without writing |
| `--all` | validate | Prints every issue without the menu |
| `--unique id+date` | validate, report | Allows repeat visits of the same patient |
| `--delimiter D` | all that read a file | `,` `;` `tab` or `pipe`; normally detected |

`./data-authenticator help` lists everything.

## Difficult real-world files

All of these are covered by automated tests:

| Situation | What the tool does |
| --- | --- |
| German Excel export (semicolons, umlauts, `16.10.2026`) | Reads it; `fix` writes UTF-8 and ISO dates |
| Excel "Unicode text" or a `sep=;` line | Reads it |
| File that mixes text encodings | Stops instead of damaging names |
| Blank lines and line breaks inside cells | Row numbers still match the spreadsheet |
| Row with too many values, e.g. `Weber, Anna` without quotes | One clear issue; `join` and `stats` refuse the file |
| 200,000 rows | Exact counts, and the answer stays short |
| Output name is the original or another CSV | Refuses, the file stays unchanged |

Run the tests with `cargo test`.

## Pricing

- **Open-source tool:** free forever, with every feature listed here
- **Pro Add-Ons** (planned): $29 per month
- **Clinic Onboarding** (planned): €490 per project, one-time

The planned offers are not on sale yet, and their prices are targets. [Details on the website](https://noorefajar88-cpu.github.io/Medical-Data-Authenticator/#pricing).

## Privacy and limits

- Files are processed only on your computer. No account or server is needed.
- Hiding IDs is **not** full anonymization.
- The tool does not check whether medical information is clinically correct.

> [!IMPORTANT]
> This is a student prototype, not certified medical software. Use only fictional or properly authorized data.

Built with Rust for **The Agentic OS** challenge.

## License

[MIT](LICENSE)
