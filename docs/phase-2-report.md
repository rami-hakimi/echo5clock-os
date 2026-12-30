# Phase 2 progress report

Date: 2026-12-30. Status: **finished.** Everything ran on a PC. No Echo was connected, unlocked or written to.

Phase 2B followed; see [phase-2b-report.md](phase-2b-report.md).

## Result

A desktop simulator runs the original clock code: time, alarms, countdowns, scrolling text, brightness, buttons, mute,
power cuts, and simulated updates with rollback. All 96 automated tests pass on Windows and, emulated, on 32-bit and
64-bit ARM Linux.

**This does not show that it works on an Echo.** No part has run on the real hardware.

## What was asked

| Request | State | Where |
|---|---|---|
| Clone and audit echo64 | Done | [echo64-audit.md](echo64-audit.md) |
| Rust workspace | Done: six crates and a benchmark | `Cargo.toml` |
| Clock renderer, original font | Done | `crates/e5-display` |
| Desktop simulator | Done | `crates/e5-sim`, [simulator.md](simulator.md) |
| Alarms, countdowns, scrolling text | Done | `crates/e5-core`, `e5-display` |
| Buttons and brightness | Done, simulated | `crates/e5-core` |
| Mock hardware interfaces | Done | `crates/e5-hal` |
| Update and rollback tests | Done, simulated | `crates/e5-update` |
| ARM32 and ARM64 compilation | Done; tests also run under emulation | `tools/check.py` |
| Rust and Go benchmarks | Done on a PC; device run still needed | `bench/`, `tools/bench.py` |
| Offline time and RTC | Investigated | [phase-1-research.md](phase-1-research.md) section 14 |

## Tests

| Crate | Tests | Main subjects |
|---|---|---|
| e5-display | 22 | Every LED position, exact pictures, scrolling, brightness |
| e5-time | 14 | 400 years of dates, clock changes in several zones, 200,000 random time-zone texts |
| e5-core | 29 | Alarms over clock changes and power cuts, snooze, damaged settings, 100,000 random actions |
| e5-hal | 8 | Two reported chip sets; missing, mixed and unknown chips; wrong board |
| e5-update | 15 | Signatures, power cut at every write step, 20,000 random cuts |
| e5-sim | 8 | Scripted tour of all features, bad commands, clicks |
| **Total** | **96** | Also lint-free, with unsafe Rust forbidden |

**Do the tests notice faults?** Nine faults were put into a copy of the code. Seven were caught. One missed fault showed
a gap in a leap-day test, which was fixed and now catches it. The other has no effect, because a second safeguard covers
the same case.

**Checked by hand:** the real window opened, took clicks and a key press, saved an alarm and closed normally.

**Problems found and fixed on the way:** a wrong time, once saved, would have blocked every later correction, even by
hand; scrolling ended with one blank step, and the first font was too close to another
project's ([provenance.md](provenance.md)).

## Rust and Go

PC with an i5-12450HX, 64-bit Linux under WSL, median of five runs. A second set of runs gave similar figures.

| Measurement | Rust | Go | Better |
|---|---|---|---|
| Reduce 6 channels from 96 to 16 kHz, per 20 ms | 13 µs | 54 µs | Rust, 4x |
| Echo canceller, per 20 ms | 32 µs | 129 µs | Rust, 4x |
| Decode a message into small objects | 8.7 µs | 2.4 µs | **Go, 3.6x** |
| Canceller while another thread allocates, 99th percentile | 64 µs | 451 µs | Rust, 7x |
| Same, worst case | 0.5 ms | 0.9 ms | Rust; both far below the 20 ms limit |
| Peak memory | 13 MiB | 16 MiB | Similar |
| Program size, 32-bit ARM | 418 KiB | 1,600 KiB | Rust |

**How to read this**

- **The 4x audio lead will probably not carry over to the first bring-up.** It comes from vector instructions. Rust's
  32-bit ARM output contained none, against 370 in the 64-bit output, and stable Rust 1.101 has no 32-bit NEON functions.
  Audio loops there should be C.
- The slow decoding comes from the memory allocator in static musl builds. With Windows' allocator, Rust took 2.7 µs and
  Go 3.1 µs.
- Go's pauses were too short to break audio in this test, which agrees with EchoMuse's finding.

**Conclusion:** both would work. Rust stays the provisional choice for size, steadier timing and compile-time checks, not
for raw speed. Speed under emulation means nothing, so **the final decision needs the device.**

## Safety corrections

| Correction | What changed |
|---|---|
| Unlocking modifies the device | Now a written rule. The plan had called the first survey "no writes by us"; it is split into a step without unlocking and one that needs separate approval |
| Unknown hardware fails safely | Chips must be confirmed by driver name. Missing, mixed or unknown parts stay unused. A wrong board is not even probed |
| No speaker safety claims | The speaker policy has only a muted state, so no code can allow sound yet |
| No executable flashing | Storage is simulated only. Update code cannot name boot loader or firmware volumes |

## Timekeeping

No battery-backed clock has been found, and the kernel's settings suggest there is none. After a power cut **the clock
probably cannot know the time until the network returns or someone sets it.** It shows dashes until then and keeps its
alarms. This needs one test on a unit.

## Known limits

- The brightness curve, snooze time and flash rate are first guesses, not tried on a device or by a person in a dark room.
- Countdowns are lost in a power cut.
- An alarm cannot ring while the time is unknown.
- Alarms are silent for now, because the speaker is off.
- The simulated slot selector is our own model. **How the real boot loader could follow it is unsolved**, and automatic
  rollback on a device depends on it.
- The simulated flash models interrupted writes, not wear or bad blocks.
- The simulator plays no sound and has no microphone, Wi-Fi or Home Assistant connection.

## On this PC

Rust 1.101.0, Go 1.27.5 and an ARM emulator were unpacked in a temporary folder, with checksums verified for Rust and Go.
Nothing was installed and your PATH was not changed. The built simulator is `target/release/e5-sim.exe`, which Git
ignores.

## Suggested next step

**Phase 2b, still on the PC:** the Home Assistant protocol, a model of Wi-Fi setup, and echo cancelling tested on
recordings.

Hardware work needs your explicit approval, and first: which unit, which Fire OS version, and whether it is still stock.
