# Audit of echo64

Repository: https://github.com/b0bs0n/echo64, commit `fc71daffcfc9e3fca3210292daf435cbd678e014` (2026-12-22).
Licence: GPL-2.0-only; `scripts/uboot-buttons.S` is BSD-2-Clause. Read on 2026-12-30. **Nothing was built,
installed or run.**

**[F]** read in the source, **[C]** claimed by the project, **[I]** our inference. Points marked **✓** were checked a
second time directly in the source.

## Summary

echo64 runs 64-bit Linux 6.12 and Alpine on the Dot 5 *without* a clock and on the Echo Pop. It shows that a modern
kernel is possible on this processor. It is **not usable on our device as it is**, and its handling of unknown
hardware, rollback and backup is what we should avoid.

## Kernel

- Linux 6.12.120, pinned by hash, with 21 patches and added drivers for clocks, power, NAND, Wi-Fi and audio [F].
- The secure firmware expects a 32-bit kernel. A patch tells it otherwise at start, so that the other processor cores
  come up in 64-bit mode [F]. Reported working on the sibling [C].
- Several drivers derive from Amazon's and MediaTek's GPL code, so it is not purely mainline [F] NOTICE:18-24.

**Missing for the clock model:** a device tree, display power and enable lines, an AW21036 driver, and our board in its
tools' tables. The name "cheesecake" does not appear in the repository [F]. The clock display is listed as unwired [C]
README:57.

## Architecture

- A small C program is process 1. It restarts failed services at a fixed delay with no limit, and feeds the watchdog
  itself, so a dead service never causes a reset [F] echo64-init.c.
- No dropping of privileges was found in its service start code, and a root shell without a password is on the USB
  serial port [F].

## Audio

- Playback in C with NEON: volume, equaliser, four-band and full-band limiter [F]. The project reports 1.5 MB of memory
  and 3% of a core [C].
- **No speaker measurement was found**: no driver movement, impedance, loudness or coil temperature. Tests check
  numbers on a PC only [F].
- The first thermal reduction is at 92 °C processor temperature. A missing sensor means no reduction, and a bypass
  switch skips the limiters [F].
- The filters are described as "clean-room", only in the README. An earlier commit on the same day refers to Amazon's
  tuning files. **We will not use its constants** [I].

## Storage, updates and recovery

| Topic | Finding |
|---|---|
| Slot choice | Patches two instructions and a hash in `uboot_a`, in one atomic block write [F] ✓ echo64-ota.c:807-860 |
| `misc` slot record | Not used by its own code [F] ✓ |
| Automatic rollback | **None.** A health stamp exists, but only blocks the *next* update [F] ✓ echo64-ota.c:1827-1849. A crashing version restarts into itself; a person must hold Volume Up |
| Network needed for health | Yes, a default route, if Wi-Fi is set up [F]. One cheesecake needed 135 s for that |
| Backup before installing | Six volumes, **not `system_a`**, which it overwrites [F] ✓ flasher/echo64.c:3518 |
| Restoring | Skips missing files and still reports success [F] |
| Firmware | May write both TEE volumes; no warning about the one-way fuse was found [F] |

## Chip detection

If no amplifier answers, it assumes the first one and logs it as "detected"; the same for the microphone converter
[F] ✓ cannoli-board-probe.c. If two answer, the first wins. **Ours does the reverse**: doubt means the part stays unused.

## Timekeeping

No RTC device, driver or saved time. One time request is made after the network starts, and it is not repeated [F].

## Tested by the project

One Dot 5 combination (MAX98396, AK5704, IS31FL3246) and one Echo Pop [C]. TAS2764, TLV320ADC5140 and LP5036, all found
in clock units, are listed as untested.

## What we took from this

| Lesson | Where it is now |
|---|---|
| Trial starts with a counter and automatic return | `e5-update`, simulated |
| Health must not depend on the network | `Health::good` |
| Doubtful hardware stays unused | `e5-hal::detect` |
| No sound without measured limits | `SpeakerPolicy` has only a muted state |
| Unknown time is shown as unknown | `e5-time::WallClock` |
| Back up everything that is overwritten; fail if a restore is incomplete | Requirement for the hardware phase |
| Tie the watchdog to service health | Requirement for the hardware phase |

These are ideas; no echo64 code or constants were copied.

## Not read in full

Audio, clock and pin drivers, most patch bodies, the wake-word engine, the microphone daemon, much of the USB code.
