#!/usr/bin/env python3
"""python3 -I all_tests.py [workers]    Runs every test of this folder, the slow ones of test_run.py side by side. Offline, no tool runs."""
import re, subprocess, sys, time
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

HERE = Path(__file__).resolve().parent


def one(job):
    start = time.monotonic(); done = subprocess.run([sys.executable, "-I", *job], cwd=HERE, capture_output=True, text=True); count = re.search(r"Ran (\d+) test", done.stderr); skipped = re.search(r"skipped=(\d+)", done.stderr)
    return job, done.returncode, int(count[1]) if count else 0, int(skipped[1]) if skipped else 0, time.monotonic() - start, done.stderr


SLOW = ("test_run.py", "test_fetch_prs.py")  # started one test at a time


def jobs():
    for file in SLOW:
        group = None
        for name, test in re.findall(r"^class (\w+)|^    def (test_\w+)", (HERE / file).read_text(), re.M):
            if name: group = name
            else: yield [file, f"{group}.{test}"]
    yield from ([p.name] for p in sorted(HERE.glob("test_*.py")) if p.name not in SLOW)


if __name__ == "__main__":
    start = time.monotonic()
    with ThreadPoolExecutor(int(sys.argv[1]) if len(sys.argv) > 1 else 8) as pool: rows = list(pool.map(one, jobs()))
    for job, code, count, skipped, seconds, text in rows:
        if code or not count: print(f"FAILED {' '.join(job)}\n{text[-3000:]}")
    slowest = max(rows, key=lambda r: r[4]); bad = sum(bool(r[1]) or not r[2] for r in rows)
    print(f"{sum(r[2] for r in rows)} tests, {sum(r[3] for r in rows)} skipped, {bad} groups failed, {time.monotonic() - start:.0f} s, the slowest {' '.join(slowest[0])} {slowest[4]:.0f} s"); sys.exit(bool(bad))
