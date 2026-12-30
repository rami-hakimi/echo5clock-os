# Proposed architecture

Status: **approved by the owner on 2026-12-30 with the decisions in section 12.** The PC parts are implemented;
see [phase-2-report.md](phase-2-report.md). Nothing has run on a device.
Evidence is in [phase-1-research.md](phase-1-research.md) and [echo64-audit.md](echo64-audit.md). Numbers marked
*target* are goals, not measurements.

## 1. What makes this design ours

1. **Clock first.** Once it knows the time, the device is a dependable clock with alarms and timers, with no network
   or Home Assistant. After a power cut it must learn the time again, because no battery-backed clock is known.
2. **Small isolated services** instead of one large daemon. A network fault must not stop audio or an alarm.
3. **Never without a way back.** Every update keeps the previous version.
4. **No sound before measurement.** The speaker stays off until safe limits are measured on this device. After that
   our own limiter always runs, and Amazon's tuning is never required.
5. **One device, many chip variants**, described by a detected hardware profile.

## 2. Overview

```
        Home Assistant (ESPHome native API, encrypted)
                          |
   +----------------------+-----------------------+
   |  e5-core      state, HA link, timers, alarms |  unprivileged
   +------+----------------+----------------+-----+
          | local sockets  |                |
   +------+-----+   +------+------+   +-----+------+
   | e5-audio   |   | e5-panel    |   | e5-update  |
   | mic, echo, |   | clock, ring,|   | verify and |
   | wake, play |   | buttons,    |   | install    |
   | real-time  |   | light       |   | privileged |
   +------+-----+   +------+------+   +-----+------+
          |                |                |
   =======+== ALSA ========+= LED, input ===+= UBI ======
     Linux kernel + hardware detection
     Rescue ramdisk -> U-Boot (unlocked with gamer-firebreak)
```

`e5-panel` keeps a local copy of the time zone and the next alarm. It can show the time and signal an alarm while
`e5-core` restarts. `e5-audio` holds a built-in alarm sound for the same reason.

## 3. Technology per component

| Component | Recommendation | Why | Alternative |
|---|---|---|---|
| Services | **Rust**, provisional until gate G1 | No collector, memory-safe parsing, small binaries | Go: proven on this device |
| DSP kernels | **C with NEON on 32-bit**; Rust on 64-bit | Neither Rust nor plain C produced NEON code for 32-bit ARM (Phase 2B), so it has to be written by hand | Assembly |
| Wake word | **microWakeWord models** in our own Rust runtime | Same results as TensorFlow Lite, without its C++ library; see [wake-word.md](wake-word.md) | TensorFlow Lite Micro; openWakeWord: heavier, and its own models are non-commercial |
| Echo cancellation | Our **Kalman canceller** for now; **WebRTC AEC3** evaluated, to be compared again on recordings from the clock | The wake word is heard better with ours, WebRTC removes more echo; see [audio.md](audio.md) | SpeexDSP |
| Kernel module | **C**, GPL-2.0-only | Required by the kernel | None |
| Rescue init | Static Rust or C binary | `EM` had a shell init fail with no output | BusyBox script |
| Root filesystem | **Buildroot**, read-only SquashFS | Small, reproducible, licence report built in | Alpine: quicker start, less control |
| Supervision | **s6** | Small and dependable restarts | BusyBox init |
| Wi-Fi | `wpa_supplicant` | Works on this chip | iwd: untested here |
| Bluetooth, later | BlueZ as a separate process | Works on this chip | None |
| Home Assistant link | ESPHome native API, written from the MIT `.proto` files | Best fit; no extra server | Wyoming: no encryption |
| Host tools | **Python 3** | Matches the ecosystem; not on the device | Rust |

**Why not one language?** The kernel needs C, the wake-word runtime is C++, and host tools gain nothing from Rust.
Everything we design ourselves on the device would be Rust.

**If G1 fails, we use Go for services and C for audio.** The process boundaries stay the same.

Phase 2 added evidence but did not settle G1; see the benchmark in the Phase 2 report. The memory allocator also
matters: with musl's own one, Rust was slower than Go at making many small objects. Phase 2B added C and our real echo
canceller: Rust and C are level on a PC. G1 stays open.

## 4. Kernel

| | A: Amazon 5.4.86, 32-bit | B: mainline LTS, 64-bit |
|---|---|---|
| Works on cheesecake | **Yes, several units** | No report |
| Works on the non-clock Dot 5 | Yes | Yes |
| Security updates | None from upstream for this version | Yes |
| Prebuilt images we can share | No; built from each owner's unit | Yes, with GPL source |
| Wi-Fi | Amazon's module | Open driver |
| Extra work | Detection module | Display driver, cheesecake device tree, boot chain |

**Recommendation: start on A, aim for B.**

1. Bring up our userspace on A, where results can be compared with known-good units.
2. Keep kernel differences inside one hardware layer. Build for 32-bit and 64-bit ARM from the first day.
3. Try B by RAM boot, writing nothing. Move only when it passes the same tests (gate G4).

Any kernel work derived from `echo64` is GPL-2.0 and must keep its attribution. It supports neither the clock model
nor the AW21036 display chip.

## 5. Storage and updates

**Development layout.** Fire OS stays in slot A. Our system runs from slot B and `userdata`. Getting there needs the
unlock, which writes to the device. Restoring stock has been reported only once, so this is not yet called reversible.

**Possible release layout.** Fire OS may be removed only with separate approval, after restoring stock and rolling back
have both been validated on hardware. The backup must include `system_a`; `echo64`'s omits it.

| Volume | Use |
|---|---|
| `boot_a`, `boot_b` | Kernel and rescue ramdisk, one per slot |
| `system_a`, `system_b` | Read-only SquashFS. *Target:* 60 MiB or less. *Hard limit:* 110 MiB |
| `userdata` | Settings, keys, bounded logs. Never needed in order to boot |
| All bootloader and firmware volumes | **Never written** |

**Update sequence**

1. Download to `userdata`; verify an Ed25519-signed manifest, hashes, product, version and expiry.
2. Mark the **inactive** slot unusable, write it by volume name, read it back and compare.
3. Boot it on trial.
4. Confirm only when the clock is drawing, audio opens, wake word runs and the watchdog is fed.
5. Otherwise return to the previous slot automatically.

Network loss alone does **not** fail a trial, because a router outage must not undo a good update.

This sequence is implemented against a simulated flash and tested with power cuts at every write step. The type that
names volumes has no value for boot loader or firmware volumes, so update code cannot ask to write one.

**Open problem:** automatic return needs slot selection we control. Stock U-Boot's tries counter may do this. If it
does not, the alternatives are a selector in our ramdisk or a change to `uboot_a`. The last needs separate approval.
**Still unresolved.** [recovery.md](recovery.md) compares the designs and recommends the selector.

## 6. Audio

```
UL9 96 kHz 6 ch -> decimate to 16 kHz -> echo canceller -> wake word
                                                       \-> speech to Home Assistant
HA speech, music, alarm -> mix and duck -> volume -> EQ -> limiter -> DL2 96 kHz
```

- One microphone at first. The rear-left one hears the speaker least on the sibling [S]; confirm on our unit.
- The playback copy in channels 4-5 is the echo reference.
- **The speaker is off until limits are measured.** In the code, the speaker policy has only a muted state.
- Afterwards the limiter cannot be switched off, and a missing temperature sensor lowers the limit. `echo64` does the
  opposite: a missing sensor means no reduction.
- Amazon's tuning may be read from the owner's own unit as an optional improvement. It is never distributed.
- Audio leaves the device only after a wake word or a button press, and never while muted.

## 7. Clock and controls

- Our own font, animations and dimming curve. No Amazon glyphs or tables.
- Priority: alarm, timer, volume change, message, clock.
- Dashes until the time is trustworthy.
- Dimming in logarithmic steps with smoothing, using global current for fine steps where the chip supports it.
- Write only when the picture changes. Lower the display limit when hot.
- NTP is the main time source and Home Assistant the second. The zone is stored as a POSIX rule, so clock changes work
  offline with no zone database.
- Hold the action button for 1.5 s to stop an alarm; a short press snoozes for 9 minutes.
- Mute state comes from the hardware latch. If it cannot be read, show it as unknown, never as "live".

## 8. Security and privacy

- Services run as separate users with only the device files they need. Only the updater can write system volumes.
- Encrypted Home Assistant connection with a unique key per device. There is no unencrypted fallback.
- Only a person at the device, or later the wake word, can open the microphone. The mute is read for every block.
- Wi-Fi setup is protected by a random code on the display and closes after 10 minutes.
- SSH off by default and key-only. No default password.
- No cloud service, telemetry, ChatGPT or ElevenLabs.

## 9. Budgets

| Item | Target | Basis |
|---|---|---|
| RAM, all our services | 80 MiB or less | 467 MiB usable [S] |
| CPU idle, listening | 35% of one core or less | About 10% wake word plus 8.5% echo cancelling [S], plus margin |
| Time to clock display | 10 s or less | Must not wait for Wi-Fi |
| Time to Home Assistant | 45 s or less | 43 s reached by one owner [M] |
| Wake word to streaming | 300 ms or less | Design goal |
| Audio dropouts in 24 h | 0 | Design goal |

## 10. Decision gates

| Gate | Question | Pass condition |
|---|---|---|
| G0 | Is our unit safe to work on? | Firmware version known **before** any unlock; restore plan and backup verified; owner approves the unlock as a write |
| G1 | Is Rust right here? | Echo canceller and wake word meet the CPU and RAM budgets on the device, with no dropouts in 1 h; compared with a small Go version |
| G2 | Does the clock stand alone? | Correct for 7 days, including network loss and restarts |
| G3 | Are updates safe? | Power cut at every stage; always boots a working version |
| G4 | Move to mainline? | Same test results as kernel A on our unit |

## 11. Proposed phases

| Phase | Work | Writes to device |
|---|---|---|
| 2 | Simulator, display renderer, alarms, update model, benchmarks (**done**) | None |
| 2b | Home Assistant protocol, Wi-Fi setup model, audio tests on recordings (**provisionally accepted**) | None |
| 2c | Wake word, discovery, full voice test, recovery research, diagnostics (**provisionally accepted**) | None |
| 3 | Look at the unit without unlocking: Fire OS version, case, test pads, serial log | None |
| 3b | Unlock, then survey chips, volumes, RTC and memory | **Yes: boot, U-Boot and system volumes.** Separate approval |
| 4 | Bring-up in slot B with Fire OS kept | `boot_b`, `userdata` |
| 5 | Audio, wake word, Home Assistant | As phase 4 |
| 6 | A/B release layout | System and boot volumes |
| 7 | Mainline kernel, Bluetooth, music | To be decided |

Phase 3 and later need the owner's written approval. The current state is in [roadmap.md](roadmap.md), the Phase 3 steps in
[phase-3-plan.md](phase-3-plan.md).

Repository layout:

```
crates/e5-display   renderer, font, brightness, LED order
crates/e5-time      calendar, time zones, trust in the time
crates/e5-core      alarms, countdowns, panel behaviour, settings
crates/e5-hal       hardware interfaces, chip detection, mocks
crates/e5-update    signed manifests, A/B slots, simulated flash
crates/e5-link      Home Assistant link, microphone gate, voice
crates/e5-net       Wi-Fi logic, setup page, secrets, discovery, simulated radio
crates/e5-audio     echo cancellation, noise reduction, level
crates/e5-wake      wake-word features, model runtime, detector
crates/e5-sim       desktop simulator
bench/              Rust, Go and C comparison; audio reference programs
tools/              Python and PowerShell helpers for the PC
docs/               research, decisions, provenance, reports
kernel/, image/     later; kernel/ is GPL-2.0-only
```

The four services of section 2 will be thin programs around these libraries.

## 12. Decisions by the owner, 2026-12-30

| Topic | Decision | Condition |
|---|---|---|
| Language | Rust for userspace, provisionally | Final after comparison with Go on the device (G1) |
| Kernel and tools | C for kernel components, Python for first host tools | |
| Kernel | Amazon 5.4.86 for bring-up | 64-bit Linux studied separately |
| Fire OS | Kept during early hardware work | Removal needs separate approval and validated restore and rollback |
| Licence | Apache-2.0 for original userspace; GPL-2.0-only for kernel where required | Kept in separate programs |
| Device | Echo Dot 5 with Clock (`cheesecake`) only | |

**Still open:** which unit will be used, its Fire OS version, and whether it is still stock. A stock unit should stay
off Wi-Fi so that it takes no update.
