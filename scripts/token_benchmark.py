#!/usr/bin/env python3
"""Measure how much smaller the agent-facing output is than the raw CSV.

An AI agent that "just looks at the file" reads every row. With the tool it
reads `validate --json --redact` instead. This script builds a synthetic
patient CSV (fixed random seed, no real data), injects a known share of bad
rows, runs the real binary, and compares the two sizes.

Tokens are COUNTED with a real tokenizer: OpenAI's o200k_base encoding (the
one GPT-4o uses), through the `tiktoken` library. Counting runs offline after
tiktoken has downloaded the encoding once. Other models (Claude, Gemini, Llama)
use different tokenizers, so their exact counts differ a little, but the
percentage saved stays close because both sides are counted the same way.

Setup:  pip install tiktoken
Usage:  python3 scripts/token_benchmark.py [path/to/data-authenticator] [rows]
        python3 scripts/token_benchmark.py --bytes   (offline, sizes in bytes)
"""
import json
import math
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


COUNT_BYTES = "--bytes" in sys.argv
if COUNT_BYTES:
    sys.argv.remove("--bytes")
    BINARY = sys.argv[1] if len(sys.argv) > 1 else "target/release/data-authenticator"
    ROWS = int(sys.argv[2]) if len(sys.argv) > 2 else 10_000
    ENCODING = "UTF-8 bytes"

    def tokens(text: str) -> int:
        return len(text.encode("utf-8"))
else:
    try:
        import tiktoken
    except ImportError:
        sys.exit("This benchmark needs a real tokenizer. Install it with:  pip install tiktoken\n"
                 "(or run with --bytes to compare output sizes in bytes, offline)")

    ENCODING = "o200k_base"
    _enc = tiktoken.get_encoding(ENCODING)

    def tokens(text: str) -> int:
        return len(_enc.encode(text))


def run(data: str, *flags: str) -> str:
    proc = subprocess.run([BINARY, "validate", "-", *flags], input=data, capture_output=True, text=True)
    assert proc.returncode in (0, 2), proc.stderr
    return proc.stdout


def saved(part: int, whole: int) -> float:
    # Round down so the saving is never overstated (e.g. 99.95% shows as 99.9%).
    return math.floor(1000 * (1 - part / whole)) / 10


unit = "bytes" if COUNT_BYTES else "tokens"
print(f"Rows per file: {ROWS:,}  |  {unit} counted with {ENCODING}\n")
print(f"{'bad rows':>9} | {'issues':>7} | {'raw CSV':>9} | {'--json':>9} | {'--json --limit 50':>17} | {'--json --grouped':>16} | {'--agent':>13} | {'time':>6}")
print("-" * 104)

results = []
for rate in RATES:
    data = make_csv(rate)
    start = time.perf_counter()
    full = run(data, "--json", "--redact")
    seconds = time.perf_counter() - start
    summary = json.loads(full)["summary"]
    limited = run(data, "--json", "--redact", "--limit", "50")
    grouped = run(data, "--json", "--grouped")
    agent = run(data, "--agent")

    raw = tokens(data)
    counts = {name: tokens(text) for name, text in
              [("json", full), ("json_limit50", limited), ("json_grouped", grouped), ("agent", agent)]}
    row = {"bad_row_rate": rate, "issues": summary["total_issues"], f"raw_{unit}": raw}
    for name, count in counts.items():
        row[f"{name}_{unit}"] = count
        row[f"{name}_saved_percent"] = saved(count, raw)
    results.append(row)

    cell = lambda name: f"{counts[name]:,} ({saved(counts[name], raw):.1f}%)"
    print(f"{rate:>9.0%} | {summary['total_issues']:>7,} | {raw:>9,} | {counts['json']:>9,} | {cell('json_limit50'):>17} | {cell('json_grouped'):>16} | {cell('agent'):>13} | {seconds * 1000:>4.0f}ms")

if not COUNT_BYTES:
    with open("scripts/benchmark_results.json", "w") as handle:
        json.dump({"rows": ROWS, "method": f"tokens counted with tiktoken {ENCODING} (GPT-4o tokenizer)",
                   "results": results}, handle, indent=2)
