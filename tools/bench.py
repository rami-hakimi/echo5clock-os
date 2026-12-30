#!/usr/bin/env python3
"""Compares the Rust and Go benchmark programs.

  python tools/bench.py RUST_PROGRAM GO_PROGRAM [--rounds N] [--runs N]

Run it on Linux: Go's clock on Windows is too coarse for the latency figures. The two programs take turns,
and the median of the runs is shown. Differing checksums mean the programs did not do the same work.
"""

import argparse
import os
import statistics
import subprocess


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
    parser.add_argument("rust")
    parser.add_argument("go")
    parser.add_argument("--rounds", type=int, default=5000)
    parser.add_argument("--runs", type=int, default=5)
    args = parser.parse_args()
    results = {"rust": [], "go": []}
    for _ in range(args.runs):
        for name in results:
            results[name].append(measure(os.path.abspath(getattr(args, name)), args.rounds))
    print(f"{'':24}{'Rust':>12}{'Go':>12}{'Go/Rust':>10}")
    for key in results["rust"][0]:
        rust, go = (statistics.median(run[key][0] for run in results[n]) for n in ("rust", "go"))
        print(f"{key:24}{rust:12.2f}{go:12.2f}{go / rust:10.2f}")
        a, b = results["rust"][0][key][1], results["go"][0][key][1]
        if abs(a - b) > 1e-3 * max(abs(a), abs(b)):
            print(f"  checksums differ: {a} and {b}")
    size = [os.path.getsize(p) / 1024 for p in (args.rust, args.go)]
    print(f"{'program_size_kib':24}{size[0]:12.2f}{size[1]:12.2f}{size[1] / size[0]:10.2f}")


if __name__ == "__main__":
    main()
