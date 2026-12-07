#!/usr/bin/env python3
"""Measure how much smaller the agent-facing output is than the raw CSV.

An AI agent that "just looks at the file" reads every row. With the tool it
reads `validate --json --redact` instead. This script builds a synthetic
patient CSV (fixed random seed, no real data), injects a known share of bad
rows, runs the real binary, and compares the two sizes.

Tokens are ESTIMATED as characters / 4, a common rule of thumb for English
text. Real tokenizers differ, but both sides are estimated the same way, so
the percentage is a fair comparison, not an exact token bill.

Usage:  python3 scripts/token_benchmark.py [path/to/data-authenticator] [rows]
"""
import json
import random
import subprocess
import sys
import time

BINARY = sys.argv[1] if len(sys.argv) > 1 else "target/release/data-authenticator"
ROWS = int(sys.argv[2]) if len(sys.argv) > 2 else 10_000
RATES = [0.0, 0.01, 0.02, 0.10, 0.30]

FIRST = ["Alex", "Sara", "Ali", "Maria", "Jamie", "Noor", "Lena", "Omar", "Ivy", "Tom"]
LAST = ["Morgan", "Khan", "Ahmed", "Rossi", "Lee", "Weber", "Haddad", "Novak", "Park", "Cole"]
BLOOD = ["A+", "A-", "B+", "B-", "AB+", "AB-", "O+", "O-"]


def make_csv(rate: float, seed: int = 42) -> str:
    rng = random.Random(seed)
    lines = ["patient_id,name,age,blood_group,date"]
    for i in range(ROWS):
        row = [
            f"P{i + 1:06d}",
            f"{rng.choice(FIRST)} {rng.choice(LAST)}",
            str(rng.randint(0, 100)),
            rng.choice(BLOOD),
            f"{rng.randint(1990, 2025)}-{rng.randint(1, 12):02d}-{rng.randint(1, 28):02d}",
        ]
        if rng.random() < rate:
            kind = rng.choice(["age", "blood", "date", "missing", "dup"])
            if kind == "age":
                row[2] = "999"
            elif kind == "blood":
                row[3] = "C+"
            elif kind == "date":
                row[4] = "2020-15-40"
            elif kind == "missing":
                row[2] = ""
            elif kind == "dup" and i > 0:
                row[0] = f"P{rng.randint(1, i):06d}"
        lines.append(",".join(row))
    return "\n".join(lines) + "\n"


def tokens(text: str) -> int:
    return round(len(text) / 4)


print(f"Rows per file: {ROWS:,}  |  tokens estimated as characters / 4\n")
print(f"{'bad rows':>9} | {'issues':>7} | {'raw CSV tokens':>15} | {'JSON, all issues':>17} | {'saved':>7} | {'JSON --limit 50':>16} | {'saved':>7} | {'time':>6}")
print("-" * 104)

results = []
for rate in RATES:
    data = make_csv(rate)
    start = time.perf_counter()
    proc = subprocess.run(
        [BINARY, "validate", "-", "--json", "--redact"],
        input=data, capture_output=True, text=True,
    )
    seconds = time.perf_counter() - start
    assert proc.returncode in (0, 2), proc.stderr
    summary = json.loads(proc.stdout)["summary"]
    limited = subprocess.run(
        [BINARY, "validate", "-", "--json", "--redact", "--limit", "50"],
        input=data, capture_output=True, text=True,
    )
    raw, out, out50 = tokens(data), tokens(proc.stdout), tokens(limited.stdout)
    saved, saved50 = 100 * (1 - out / raw), 100 * (1 - out50 / raw)
    results.append({"bad_row_rate": rate, "issues": summary["total_issues"],
                    "raw_tokens": raw, "json_tokens": out, "saved_percent": round(saved, 1),
                    "json_limit50_tokens": out50, "saved_limit50_percent": round(saved50, 1)})
    print(f"{rate:>9.0%} | {summary['total_issues']:>7,} | {raw:>15,} | {out:>17,} | {saved:>6.1f}% | {out50:>16,} | {saved50:>6.1f}% | {seconds * 1000:>4.0f}ms")

with open("scripts/benchmark_results.json", "w") as handle:
    json.dump({"rows": ROWS, "method": "tokens = characters / 4", "results": results}, handle, indent=2)
