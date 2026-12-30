#!/usr/bin/env python3
"""Reads what was already captured from a clock, removes private data and says what it shows.

  python tools/diagnose.py serial.txt fastboot.txt        report
  python tools/diagnose.py serial.txt --redacted out.txt  also write a copy without private data
  python tools/diagnose.py --app-number 12853027460       Fire OS build from the number in the Alexa app

It reads ordinary files only. It cannot open a serial port or USB device, and it sends nothing anywhere.
Capturing is a separate step that needs the owner's approval: see docs/phase-3-plan.md.
"""

import argparse
import pathlib
import re
import stat
import sys

MOST_BYTES = 64 * 1024 * 1024
GONE = "<removed>"

# Everything after one of these names is dropped, to the end of the line: the values may contain spaces.
SECRET_NAMES = (
    r"serial(?:no|_?number)?|(?:bt_|wifi_)?mac(?:_addr|_address|_sec)?|board_?id|manufacturing|ffs_pin|dss_\w+|kee_\w*|"
    r"unlock_(?:code|cert\w*|key)|miccal[\w.]*|alscal\w*|ledparams|led_dt_prop|b?ssid|psk|pass(?:word|phrase)?|token|"
    r"cookie|e-?mail|\w*secret\w*|\w*priv\w*key\w*"
)
SECRETS = [
    re.compile(rf"(?i)((?:\b|[_.])(?:{SECRET_NAMES})[\"']?\s*[=:]\s*)(\S.*)"),
    re.compile(r"\b()(G[0-9A-Z]{15})\b"),
    re.compile(r"(?i)\b()((?:[0-9a-f]{2}[:-]){5}[0-9a-f]{2})\b"),
    re.compile(r"(?i)\b()([0-9a-f]{8}-(?:[0-9a-f]{4}-){3}[0-9a-f]{12})\b"),
    re.compile(r"(?i)(?<![0-9a-z])()((?=[0-9a-f]*\d)[0-9a-f]{12})(?![0-9a-z])"),
    re.compile(r"\b()(\d{16})\b"),
    re.compile(r"\b()((?:\d{1,3}\.){3}\d{1,3})\b"),
    re.compile(r"(?i)\b()((?:[0-9a-f]{1,4}:){4,7}[0-9a-f]{1,4})\b"),
    re.compile(r"()([0-9A-Za-z+/]{40,}=*)"),
]

# Answers of `fastboot getvar` that are the same for many units. All others are removed.
PLAIN_ANSWERS = re.compile(
    r"product|secure|unlock_status|unlocked|current-slot|slot-count|antirback_\w+|version(?:-\w+)?|max-download-size|"
    r"(?:partition-(?:size|type)|has-slot|slot-(?:successful|unbootable|retry-count)):[\w-]+"
)
ANSWER = re.compile(r"^\s*(?:\(bootloader\)\s*)?([A-Za-z][\w-]*(?::[\w-]+)?):\s+(\S.*?)\s*$")

# A driver prints its name even when its chip is missing, so only a line with the chip's place on the bus counts.
CHIPS = {
    "Amplifier": {"MAX98396": r"max98396 3-0038", "TAS2764": r"tas2764 3-003e"},
    "Microphone converter": {"AK5704": r"ak5704 4-0010", "TLV320ADC5140": r"tlv320adc5140 4-004c"},
    "Ring": {"LP5036": r"lp50xx 0-0031", "IS31FL3246": r"is31\w* 0-0031", "AW21036": r"aw210xx 0-0036"},
    "Display": {"AW21036": r"aw210xx 0-003[457]", "LP5036": r"lp50xx 0-003[023]", "IS31FL3246": r"is31\w* 0-003[023]"},
    "Light sensor": {"TSL2540": r"tsl2540 4-0039"},
    "Buttons": {"CPLD": r"amzn_cpld 4-0008"},
}
FACTS = {
    "Model": r"Machine model: (.+)",
    "Kernel": r"Linux version (\d+\.\d+\.\d+)",
    "Memory seen by Linux": r"Memory: \d+K/(\d+K) available|MemTotal:\s+(\d+ kB)",
    "Clock chip": r"(\S+) \S+: registered as rtc0",
    "Watchdog": r"Watchdog enabled \((timeout=\d+ ?s\w*)",
    "Why it started (watchdog status)": r"wdt_sta is: (0x[0-9a-fA-F]+)",
    "Flash": r"ubi0: attached (mtd\d+ \(name \"\w+\", size \d+ MiB\))",
    "Boot loader version": r"\b(U-Boot 20\d\d\.\d\d)",
    "Low-level versions": r"androidboot\.(lk_version=\d+)|androidboot\.(tee_version=\d+)|(?<!\w)(uboot_version=\d+)|"
                          r"(?<!\w)(scp_version=\d+)|(?<!\w)(mcupm_version=\d+)|(?<!\w)(tee_version=\d+)",
    "Slot in use": r"androidboot\.slot_suffix=_?([ab])\b",
}
# Builds whose number in the app has been matched with a name by several owners' reports.
BUILDS = {6562: "NS6573", 8149: "NS6574.1", 8349: "NS6575", 8888: "NS6575.1"}


def redact(text):
    lines = []
    for line in text.splitlines():
        answer = ANSWER.match(line)
        if line.lstrip().startswith("(bootloader)") and not (answer and PLAIN_ANSWERS.fullmatch(answer[1])):
            line = f"(bootloader) {answer[1] if answer else ''}: {GONE}"
        for secret in SECRETS:
            line = secret.sub(lambda m: m[1] + GONE, line)
        lines.append(line)
    return "\n".join(lines) + "\n"


def report(text):
    """Facts found in redacted text, as (name, value) pairs."""
    found = []
    for name, pattern in FACTS.items():
        values = [next(filter(None, m.groups())).strip() for m in re.finditer(pattern, text)]
        if values:
            found.append((name, ", ".join(dict.fromkeys(values))))
    lines = [line for line in text.splitlines() if "initcall" not in line]
    if any(re.search(r"Linux version", line) for line in lines):
        for part, options in CHIPS.items():
            seen = [chip for chip, place in options.items() if any(re.search(place + r"\b", line) for line in lines)]
            value = {0: "not seen", 1: "".join(seen)}.get(len(seen), "UNCLEAR: " + " and ".join(seen))
            found.append((part, value))
    for line in lines:
        answer = ANSWER.match(line)
        if answer and PLAIN_ANSWERS.fullmatch(answer[1]) and answer[2] != GONE:
            found.append((f"fastboot {answer[1]}", answer[2]))
    return found


def app_number(number):
    """The build inside the long number shown by the Alexa app. How it is packed was worked out from examples."""
    build = number >> 8 & 0xFFFF
    if not 0 < number < 1 << 40 or number & 0xFF != 0x84:
        return "not a number of the known kind"
    name = BUILDS.get(build)
    return f"build {build}, {f'known as {name}' if name else 'NOT one of the known builds: its low-level firmware is unknown'}"


def read(path):
    path = pathlib.Path(path)
    # A serial port or a device also has a path. On Windows even asking about one opens it, so names go first.
    device = re.match(r"(?i)(con|prn|aux|nul|com\d|lpt\d)\b", path.name) or str(path).startswith(("\\\\.\\", "\\\\?\\"))
    if device or not stat.S_ISREG(path.stat().st_mode):
        sys.exit(f"{path}: not an ordinary file")
    if path.stat().st_size > MOST_BYTES:
        sys.exit(f"{path}: too large")
    data = path.read_bytes()
    return data.decode("utf-16" if data[:2] in (b"\xff\xfe", b"\xfe\xff") else "utf-8", errors="replace").replace("\0", "")


def main():
    parser = argparse.ArgumentParser(description=__doc__, formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("files", nargs="*")
    parser.add_argument("--redacted", metavar="FILE", help="write the text without private data; must not exist yet")
    parser.add_argument("--app-number", type=int, metavar="NUMBER")
    args = parser.parse_args()
    if args.app_number is not None:
        print("Fire OS:", app_number(args.app_number))
    elif not args.files:
        parser.error("give a file or --app-number")
    if not args.files:
        return
    text = "".join(redact(read(name)) for name in args.files)
    found = report(text)
    print("\n".join(f"{name}: {value}" for name, value in found) or "Nothing known was found.")
    if args.redacted:
        with open(args.redacted, "x", encoding="utf-8", newline="\n") as out:
            out.write(text)
        print(f"\nWritten: {args.redacted}. Read it before you share it: no filter knows every kind of private data.")


if __name__ == "__main__":
    main()
