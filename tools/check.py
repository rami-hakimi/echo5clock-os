#!/usr/bin/env python3
"""Runs every check of this repository. Nothing here can reach a device.

  python tools/check.py              format, lints and tests on this PC
  python tools/check.py --arm        also build the tests and programs for 32- and 64-bit ARM Linux
  python tools/check.py --qemu DIR   also run the ARM tests with qemu-arm-static and qemu-aarch64-static
                                     from DIR (a path inside WSL when used on Windows)
"""

import argparse
import concurrent.futures
import json
import pathlib
import subprocess
import sys
import time

ROOT = pathlib.Path(__file__).resolve().parent.parent
ARM = {"armv7-unknown-linux-musleabihf": "qemu-arm-static", "aarch64-unknown-linux-musl": "qemu-aarch64-static"}
FORBIDDEN = ["Co-Authored-" + "By", "Generated " + "with", "claude.ai/" + "code"]


def run(name, *command):
    started = time.monotonic()
    done = subprocess.run(command, cwd=ROOT, capture_output=True, text=True, encoding="utf-8", errors="replace")
    print(f"{'ok  ' if done.returncode == 0 else 'FAIL'} {name} ({time.monotonic() - started:.0f} s)", flush=True)
    if done.returncode != 0:
        sys.exit(done.stdout[-6000:] + done.stderr[-6000:])
    return done.stdout


def count(output):
    return sum(int(line.split(" passed")[0].split()[-1]) for line in output.splitlines() if " passed;" in line)


def check_text():
    """Line endings and the project rule against promotional trailers."""
    listed = run("list files", "git", "ls-files", "--cached", "--others", "--exclude-standard", "-z")
    for name in filter(None, listed.split("\0")):
        data = (ROOT / name).read_bytes()
        if b"\0" in data:
            continue
        if b"\r" in data:
            sys.exit(f"{name}: has CRLF line endings")
        for phrase in FORBIDDEN:
            if phrase.encode() in data and name != "AGENTS.md":
                sys.exit(f"{name}: contains '{phrase}'")
    print("ok   line endings and trailers")


def in_linux(path):
    """The path as WSL sees it, on Windows."""
    if sys.platform != "win32":
        return str(path)
    path = pathlib.PureWindowsPath(path)
    return f"/mnt/{path.drive[0].lower()}/" + "/".join(path.parts[1:])


def arm(target, qemu):
    options = ["--workspace", "--no-default-features", "--target", target]
    built = run(f"build tests for {target}", "cargo", "test", "--no-run", "--message-format=json", *options)
    run(f"build programs for {target}", "cargo", "build", "--release", *options)
    if not qemu:
        return
    messages = [json.loads(line) for line in built.splitlines() if line.startswith("{")]
    programs = [m["executable"] for m in messages if m.get("executable") and m["profile"]["test"]]
    prefix = ["wsl.exe", "-e"] if sys.platform == "win32" else []

    def test(program):
        name = pathlib.Path(program).name.split("-")[0]
        return count(run(f"  {name} on {target}", *prefix, f"{qemu}/{ARM[target]}", in_linux(program)))

    with concurrent.futures.ThreadPoolExecutor(4) as pool:
        total = sum(pool.map(test, programs))
    print(f"ok   {total} tests passed on {target}, emulated")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--arm", action="store_true")
    parser.add_argument("--qemu", metavar="DIR")
    parser.add_argument("--only-arm", choices=list(ARM), help="just one ARM target, nothing else")
    args = parser.parse_args()
    if args.only_arm:
        arm(args.only_arm, args.qemu)
        return
    check_text()
    run("format", "cargo", "fmt", "--check")
    run("lints", "cargo", "clippy", "--workspace", "--all-targets", "--locked", "--", "-D", "warnings")
    run("lints without window", "cargo", "clippy", "-p", "e5-sim", "--no-default-features", "--", "-D", "warnings")
    print(f"ok   {count(run('tests', 'cargo', 'test', '--workspace', '--locked'))} tests passed on this PC")
    run("tests of the diagnostic tool", sys.executable, "tools/diagnose_test.py")
    if args.arm or args.qemu:
        for target in ARM:
            arm(target, args.qemu)


if __name__ == "__main__":
    main()
