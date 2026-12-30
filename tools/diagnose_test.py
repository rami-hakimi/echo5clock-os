#!/usr/bin/env python3
"""Tests for tools/diagnose.py. All serial numbers, addresses and keys here are made up."""

import ast
import pathlib
import subprocess
import sys
import tempfile
import unittest

import diagnose

LOG = """\
[    0.000000] Linux version 5.4.86 (builder@host)
[    0.000000] Machine model: Cheesecake DVT MT8519
[    0.000000] Kernel command line: androidboot.lk_version=1 tee_version=2 uboot_version=2 serialno=G0AAAAAAAAAAAA00 quiet
[    1.000000] calling  tas2764_i2c_driver_init
[    1.000100] initcall tas2764_i2c_driver_init 3-003e returned 0
[    1.100000] max98396 3-0038: found
[    1.200000] ak5704 4-0010: ready
[    1.300000] lp50xx 0-0031: ready
[    1.400000] aw210xx 0-0034: ready
[    1.500000] gpt-rtc 10008000.rtc: registered as rtc0
[    1.600000] mtk-wdt 10007000.toprgu: Watchdog enabled (timeout=31 sec, nowayout=0)
[    1.700000] ubi0: attached mtd7 (name "ubi0", size 506 MiB)
[    2.000000] idme: bt_mac_addr: 0200000000AA
[    2.100000] wlan0: associated with 02:00:00:00:00:bb
[    2.200000] UBIFS: UUID 01234567-89AB-CDEF-0123-456789ABCDEF
[    2.300000] SSID="My Home Network" channel 6
[    2.400000] dhcp: address 192.0.2.77
[    2.500000] board_id=1234567890123456
"""
FASTBOOT = """\
(bootloader) product: CHEESECAKE
(bootloader) unlock_status: false
(bootloader) antirback_tee_version: 2
(bootloader) serialno: G0AAAAAAAAAAAA00
(bootloader) unlock_code: 0x0011223344556677
(bootloader) something-new: maybe private
current-slot: a
"""
PRIVATE = ["G0AAAA", "0200000000AA", "02:00:00", "01234567-89AB", "My Home", "192.0.2.77", "1234567890123456",
           "00112233", "maybe private"]


class Tests(unittest.TestCase):
    def test_private_data_is_removed(self):
        text = diagnose.redact(LOG + FASTBOOT)
        for private in PRIVATE:
            self.assertNotIn(private, text)
        self.assertEqual(diagnose.redact(text), text)
        self.assertEqual(len(text.splitlines()), len((LOG + FASTBOOT).splitlines()))

    def test_facts(self):
        found = dict(diagnose.report(diagnose.redact(LOG + FASTBOOT)))
        self.assertEqual(found["Model"], "Cheesecake DVT MT8519")
        self.assertEqual(found["Low-level versions"], "lk_version=1, tee_version=2, uboot_version=2")
        self.assertEqual(found["Amplifier"], "MAX98396", "a driver without its chip does not count")
        self.assertEqual((found["Ring"], found["Display"]), ("LP5036", "AW21036"))
        self.assertEqual((found["Light sensor"], found["Clock chip"]), ("not seen", "gpt-rtc"))
        self.assertEqual((found["fastboot unlock_status"], found["fastboot current-slot"]), ("false", "a"))
        self.assertNotIn("fastboot serialno", found)

    def test_two_chips_for_one_part_are_unclear(self):
        found = dict(diagnose.report(LOG + "[ 3.0] tas2764 3-003e: ready\n"))
        self.assertTrue(found["Amplifier"].startswith("UNCLEAR"))

    def test_a_boot_loader_log_says_nothing_about_chips(self):
        self.assertEqual(diagnose.report("U-Boot 2019.04-gabc\n"), [("Boot loader version", "U-Boot 2019.04")])

    def test_app_number(self):
        self.assertIn("NS6573", diagnose.app_number(12853027460))
        self.assertIn("NOT one", diagnose.app_number(12853027460 + (1 << 8)))
        for bad in (0, -124, 12853027461, 1 << 50):
            self.assertIn("not a number", diagnose.app_number(bad))

    def test_only_ordinary_files(self):
        with tempfile.TemporaryDirectory() as folder:
            log = pathlib.Path(folder, "log.txt")
            log.write_text(LOG, encoding="utf-16")
            self.assertIn("Cheesecake", diagnose.read(log))
            for other in (folder, "COM3", "com3.txt", r"\\.\COM12", "/dev/null"):
                with self.assertRaises((SystemExit, FileNotFoundError)):
                    diagnose.read(other)
            command = [sys.executable, diagnose.__file__, str(log), "--redacted", str(log)]
            self.assertNotEqual(subprocess.run(command, capture_output=True).returncode, 0, "never overwrites")
            self.assertIn("Cheesecake", diagnose.read(log))

    def test_it_cannot_reach_a_device(self):
        tree = ast.parse(pathlib.Path(diagnose.__file__).read_text(encoding="utf-8"))
        names = {a.name for n in ast.walk(tree) if isinstance(n, (ast.Import, ast.ImportFrom)) for a in n.names}
        self.assertLessEqual(names, {"argparse", "pathlib", "re", "stat", "sys"})


if __name__ == "__main__":
    unittest.main()
