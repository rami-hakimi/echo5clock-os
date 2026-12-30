#!/usr/bin/env python3
"""Compares the Rust, Go and C benchmark programs.

  python tools/bench.py RUST_PROGRAM GO_PROGRAM C_PROGRAM [--rounds N] [--runs N]

Run it on Linux: Go's clock on Windows is too coarse for the latency figures. The programs take turns, and
the median of the runs is shown. Differing checksums mean the programs did not do the same work.
"""

import argparse
import os
import statistics
import subprocess

NAMES = ("rust", "go", "c")


def measure(program, rounds):
    process = subprocess.Popen([program, str(rounds)], stdout=subprocess.PIPE, text=True)
    output = process.stdout.read()
    _, status, usage = os.wait4(process.pid, 0)
    if status:
        raise SystemExit(f"{program} failed")
    figures = {name: (float(value), float(check)) for name, value, check in map(str.split, output.splitlines())}
    figures["peak_memory_kib"] = (usage.ru_maxrss, 0.0)
    return figures


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    for name in NAMES:
        parser.add_argument(name)
    parser.add_argument("--rounds", type=int, default=5000)
    parser.add_argument("--runs", type=int, default=5)
    args = parser.parse_args()
    programs = {name: os.path.abspath(getattr(args, name)) for name in NAMES}
    results = {name: [] for name in NAMES}
    for _ in range(args.runs):
        for name, program in programs.items():
            results[name].append(measure(program, args.rounds))
    print(f"{'':24}{'Rust':>12}{'Go':>12}{'C':>12}")
    wrong = False
    for key in results["rust"][0]:
        print(f"{key:24}" + "".join(f"{statistics.median(r[key][0] for r in results[n]):12.2f}" for n in NAMES))
        checks = [results[n][0][key][1] for n in NAMES]
        if max(checks) - min(checks) > 1e-3 * max(map(abs, checks)):
            print(f"  checksums differ: {checks}")
            wrong = True
    print(f"{'program_size_kib':24}" + "".join(f"{os.path.getsize(p) / 1024:12.2f}" for p in programs.values()))
    return wrong


if __name__ == "__main__":
    raise SystemExit(main())
