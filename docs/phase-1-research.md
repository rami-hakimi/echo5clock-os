# Phase 1 research report

Device: Amazon Echo Dot (5th Gen) with Clock, `cheesecake`, `AEOCZ` / `C4E8S3`. Date: 2026-12-30.
Status: reviewed by the owner. Corrected on 2026-12-30 during Phase 2: sections 3, 6, 7, 8 and 12, and the new
section 14 on timekeeping. The later audit of `echo64` is in [echo64-audit.md](echo64-audit.md).

**Evidence labels.** [M] measured on a cheesecake. [S] measured on a sibling Echo, usually `cannoli`, the same
board without a clock. [F] read from firmware or source. [I] our inference. [?] unknown.
All measurements are **other people's**; we have not touched hardware. Source keys such as `EDA` are listed in
[provenance.md](provenance.md) with pinned commits.

## 1. Summary

1. **The device is feasible.** At least seven owners report working units, across several chip combinations [M].
2. **It is not one hardware design.** Amplifier, microphone ADC, ring and display chips vary between units, so
   run-time detection is a core requirement (section 2.2).
3. **Resources are moderate:** four Cortex-A55 cores [F/S], 467 MiB usable RAM [S], and two 125 MiB system
   volumes [M size]. RAM does not force a language choice. Flash and real-time audio matter more.
4. **There are two kernel paths:** Amazon's 32-bit 5.4.86, proven on cheesecakes, or mainline 64-bit Linux,
   proven only on siblings. This is the largest architectural decision.
5. **The best openings for original work** are the clock experience, safe A/B updates, speaker safety and clean
   privilege separation. Existing projects are weakest there.
6. **Main risks:** a one-way eFuse, a reported 12 V pad beside the USB pads, speaker damage without a limiter, and
   an unlock that depends on a bug Amazon can fix.

## 2. Hardware

### 2.1 Common to all units

| Part | Finding | Evidence |
|---|---|---|
| SoC | MediaTek MT8519, 4x Cortex-A55, 0.6-1.8 GHz | [F] `T5` MT8519 device tree; [S] `E64` |
| RAM | 512 MiB fitted; 477,968 kB (467 MiB) visible to Linux | [M] two owners' logs, `T5D` issue 124 |
| Storage | SPI-NAND, 512 MiB class, 256 KiB erase blocks, UBI. No eMMC, no GPT | [S] `EDA` PLAN.md:5910; [F] `T5` |
| Wi-Fi / Bluetooth | MediaTek MT7663 family on SDIO | [M] owner report, `CK` issue 1 |
| Microphones | Three, in an L with 22.5 mm legs. The fourth ADC input is unwired | [S] `T5` device_cannoli.go, geometry_cannoli.go |
| Buttons | Volume +/-, Action, Mute, through a CPLD at I2C 4-0008 | [S]; working on cheesecake [M] `CK` |
| Light sensor | TSL2540 at 4-0039, calibrated per unit | [S]; working on cheesecake [M] `CK` |
| Temperature | TMP108 at 0x4b | [F] `EDA` issue 253 |
| Accelerometer | Mentioned by `E64` as "not wired" for tap-to-snooze. Part and address unknown | [?] |
| USB | None on the case; 3x3 test pads under the rubber foot | [M] |
| UART | TX on test pad 2, 921600 baud. Voltage unknown. The stock kernel does not print there | [M] `EDA` issue 253, `T5D` issue 124 |
| Watchdog | Restarts after 31 s | [M] `T5D` issue 124 |

### 2.2 Parts that vary

| Function | Options | I2C address |
|---|---|---|
| Amplifier | MAX98396 or TAS2764 | 3-0038 or 3-003e |
| Microphone ADC | AK5704 or TLV320ADC5140 | 4-0010 or 4-004c |
| Ring, 12 RGB | LP5036, IS31FL3246 or AW21036 | 0x31, 0x31 or 0x36 |
| Display, 3 chips | AW21036, LP5036 or IS31FL3246 | 34/37/35, or 30/32/33 for the other two |

Combinations reported by owners [M]:

| Amp | ADC | Ring | Display | Reports |
|---|---|---|---|---|
| MAX98396 | AK5704 | LP5036 | AW21036 | graetzu, taqee, KoloTim, NoLiMiTxo unit 1 |
| MAX98396 | TLV320ADC5140 | LP5036 | AW21036 | `T5D` issue 124, unit 2 |
| TAS2764 | AK5704 | LP5036 | AW21036 | xSzamanx |
| TAS2764 | AK5704 | IS31FL3246 | AW21036 | NoLiMiTxo unit 2 |
| TAS2764 | TLV320ADC5140 | IS31FL3246 | 3x LP5036 | ezfrag2021 |

We found no report of an IS31FL3246 **display** or an AW21036 **ring**.

### 2.3 Clock display

The best-documented part of the device. Three independent readings agree on the layout.

- 107 single-colour LEDs: a matrix of 21 columns x 5 rows, plus a timer dot and an alarm dot at the far right [M].
- Three 36-channel chips appear as `/sys/class/leds/<chip>:frame_{0,1,2}` [M].
- Each `frame` file takes 72 hex characters, one byte per LED [M].
- **Mapping:** `LED = column x 5 + row`, `slot = LED + 1`, chip `slot / 36`, byte `slot % 36`. Slot 0 is unwired.
  LED 105 is the timer dot and 106 the alarm dot [M].
- The kernel applies each chip's channel map, and the maps are identical across the three chip types [F]. One
  layout therefore serves all variants.
- `frame_0` owns the display's power (`disp_power`, GPIO 17) and enable line (GPIO 63), so it comes up first [M/F].
- AW21036 `whitebalance` and `global_current` both scale brightness independently [M]. LP5036 has neither.
- One owner found per-LED steps of 15-20% at very low levels, and used the global current for finer dimming [M]
  `T5` issue 1053.
- Traps: test orientation with 3 or 7, since 0, 1, 2, 5 and 8 look the same upside down (`EDA`). The device tree
  spells one status value `disbled` [M].
- 21 columns fit `HH:MM` in four-column digits. Longer text must scroll.

### 2.4 Audio

| Item | Value | Evidence |
|---|---|---|
| Playback | ALSA `hw:0,1` (DL2), fixed 96 kHz, mono speaker | [S] `T5D` hardware-cannoli.md |
| Capture | ALSA `hw:0,9` (UL9), 96 kHz, 32-bit, 6 channels (about 2.3 MB/s) | [S] device_cannoli.go |
| Channels | 0-2 microphones, 3 unwired, 4-5 digital copy of playback | [S] |
| Echo alignment | Microphones hear the speaker about 0.5 ms after the reference | [S] |
| Output latency | 46 ms through Amazon's mixer on Fire OS; not our path | [S] `EDA` board.c |

The sample-aligned playback copy is valuable: echo cancellation needs no drift correction. `EM` measured 26-28 dB
of cancellation with a hardware reference against 8.5-17 dB with a software one, on a Dot 3 [S].

**Speaker safety.** Amazon's chain boosts bass by about 17 dB, then relies on limiters and thermal steps [S]. The
tuning files are Amazon's. Without them `T5` plays flat with "nothing holding the driver"
(paths_cannoli.go:219-222). We need our own safe default.

**Amplifier traps** [S]: MAX98396 starts in a safe mode that limits output. TAS2764 fails to probe unless an
`amp_temp` thermal zone exists.

## 3. Boot process

```
BL2 (brhgptlk_0..3)      USB 0e8d:2000 answers for under a second after power-on
  -> TEE, SCP, MCUPM     versions checked against the eFuse
  -> U-Boot 2019.04      AArch64; uboot_a / uboot_b; picks a slot; Volume Up works only after an unlock
  -> boot_a / boot_b     signed FIT: kernel + device tree + ramdisk
  -> userspace
```

- **Unlock.** `GFB` uses CVE-2026-46728, a flaw in U-Boot FIT signature checking. It has run end to end on several
  cheesecakes [M].
- **Replaceable ramdisk.** Signatures in the stock boot image do not cover the recovery ramdisk [F]. An unmodified
  Amazon kernel can therefore start our userspace.
- **Slot B starts differently.** U-Boot skips enabling the ring, display, amplifier and ADC on a recovery boot.
  Existing projects use a small kernel module to create those devices [M].
- **Slot record.** `misc` holds priority, tries and success per slot [S]. Whether stock U-Boot decrements tries
  usefully for our own images is [?], and decides how rollback can work. On one cannoli a slot already marked
successful kept its record (A 15/7/1, B 14/7/1) over a reboot [S] `T5D` hardware-cannoli.md:67-78. That says
nothing about a slot on trial.
- **Unlocking writes to the device.** It replaces boot, U-Boot and system volumes, and on launch firmware it
includes the one-way upgrade below. It is not a read-only step.
- **Default boot.** Making Linux the default currently means patching `uboot_a`; done on several cheesecakes [M].

### Anti-rollback eFuse

All six listed Fire OS builds (6562, 8149, 8338, 8344, 8349, 8888) carry the same low-level firmware versions [F].
Moving between them is not one-way. A unit still on **2022 launch firmware** needs an upgrade that can
**permanently** burn the eFuse. Two owners completed it [M]. Until then its light ring stays dark.

## 4. Partition layout

Volume numbers are from a cannoli [S]. The boot, U-Boot and system image sizes match cheesecake [M/F]. 1 LEB = 252 KiB.

| UBI volume | Number | LEBs | Size |
|---|---|---|---|
| `uboot_a`, `uboot_b` | 0, 1 | 4 each | 1.0 MiB each |
| `tee1`, `tee2` | 2, 3 | [?] | image 647,168 bytes |
| `idme_nand` | 4 | [?] | unit identity and calibration |
| `persist` | 5 | 20 | 4.9 MiB |
| `misc` | 6 | [?] | slot record |
| `boot_a`, `boot_b` | 7, 8 | 53 each | 13.0 MiB each |
| `system_a`, `system_b` | 9, 10 | 508 each | 125.0 MiB each |
| `cache` | 11 | 20 | 4.9 MiB |
| `userdata` | 12 | 791 | 194.7 MiB raw, 179 MiB as UBIFS |
| `mcupm_a/b`, `scp_a/b` | 13-16 | [?] | co-processor firmware |

Outside UBI, four raw copies of the bootloader (`brhgptlk_0..3`) sit in the first 3.25 MiB.

The known volumes add up to 483 MiB of the 498 MiB that UBI manages, so **there is no spare space for new volumes**.

**Consequence.** Keeping Fire OS leaves about 58 MB free on a clock unit [M] `T5D` install-cannoli.md:261. That
allows one system copy and no version to roll back to. Real A/B updates need both system volumes, which removes
Fire OS. Nobody has reported doing this on a cheesecake.

## 5. Networking

- **Stock kernel:** needs Amazon's Wi-Fi module from the unit and a patched `wpa_supplicant` [M/S].
- **Mainline:** the open `mt7663s` driver with firmware from `linux-firmware` works on siblings [S] `E64`.
- **Power saving** hurts latency: round trips were 4 ms median and 115 ms p99 with it on, 3 and 14 ms with it off
  [S] `EDA` device.conf.
- **DHCP can stall boot.** One cheesecake took 135 s to get an address and 146 s to be fully ready. With DHCP made
  non-blocking it was ready in 43 s. The root cause is unknown [M] `CK` issue 1.
- **Bluetooth** works on one cheesecake: pairing and SBC playback [M]. BLE scanning can disturb Wi-Fi [S] `EM`.

## 6. Recovery

| Level | Method | Evidence |
|---|---|---|
| 0 | First-stage bootloader (BL2) USB loader over the test pads, using `GFB` | [M] unlock works |
| 1 | Volume Up at power-on starts `boot_b`. **Only after `GFB` has changed `uboot_a`; nothing on a stock clock** | [M/F] |
| 2 | Rescue ramdisk with USB console and SSH | [M] |
| 3 | Automatic return to a previous version | Root filesystem only: `CK` and `T5D`. For boot images **unresolved** |
| 4 | Restore stock Fire OS | one owner, reported by `EDA`; `GFB` still lists it as never run |

Corrected after further research; details and sources are in [recovery.md](recovery.md).

Level 0 survives a bad system image only while the first-stage bootloader is intact. This is why the project rules
forbid writing it.

## 7. Existing architectures compared

| | `EDA` | `T5` / `T5D` | `CK` | `EM` | `EL` | `E64` |
|---|---|---|---|---|---|---|
| Clock Dot support | Yes, 3 units | Yes, very few units | Yes, several units | None | None | No; sibling only |
| Base system | Rooted Fire OS | Alpine on Amazon 5.4 | Overlay on `T5` | Own init, Amazon libraries | Fire OS | Alpine, mainline 6.12, 64-bit |
| Main language | C (about 70k lines) | Go (about 1.07M lines) | Go, Python, C | Go, Python, C | Go | C, with Go `echod` |
| Audio processing | Amazon's | Own, in Go | As `T5` | Own, C libraries | Own | Own, NEON C |
| Needs Amazon userspace | Yes | No; tuning files optional | No | Yes | Yes | No |
| Separate server needed | No | No | No | Yes | No | No |
| Signed updates | Yes | Yes, ed25519 | As `T5` | Code present, not enforced | No, hash only | Packages and downloads; not its manual flash command |
| Licence | MIT | MIT | MIT, GPL module | MIT | MIT, **needs an AGPL-3.0 library** | GPL-2.0 |

`GFB` and `TWRP` are host and recovery tools, not firmware. We would use them as external tools.

**Strongest ideas**
- `EDA`: updates are promoted only after a health test; the display is written only when it changes.
- `T5`: separate microphone paths for the wake word and for commands; chip detection; tested audio code.
- `EM`: measured decisions and an honest record of mistakes.
- `E64`: 64-bit Linux 6.12, immutable system images, small audio components.

**Weaknesses to avoid**
- Very large multi-device daemons where one fault affects everything.
- Reliance on exact Amazon binaries.
- Updates with no version to return to.
- Values copied from another model and never measured.

## 8. Programming languages

### Evidence

| Observation | Source |
|---|---|
| Go added about 1.5 points over pure C for wake-word inference (37.7% against 36.2% of a core) | [S] Dot 2, `EM` JOURNAL.md:427 |
| Go garbage collection was blamed for microphone stalls, then ruled out: 2-22 ms of pauses against stalls of 465-2481 ms | [S] `EM` JOURNAL.md:2044 |
| Go's 32-bit ARM assembler has no NEON support, so `T5` uses slower scalar code | [F] `T5` dot_arm.s:7 |
| The stripped `EDA` C daemon is 2.85 MB. `T5`'s Go daemon is 44 MB | [F] PLAN.md:3912; delta_model_linux_test.go:19 |
| A complete NEON C playback chain used 1.5 MB RAM and 3% of a core | [S] `E64` README |

The daemon sizes are not like for like: feature sets differ greatly.

### Comparison

| | C | C++ | Rust | Go | Python |
|---|---|---|---|---|---|
| Predictable real-time audio | Strong | Strong | Strong | Workable with care | Unsuitable |
| Memory safety on network input | Weak | Weak | Strong | Strong | Strong |
| Binary size | Smallest | Small | Small to medium | Large | Needs a runtime |
| SIMD, 32-bit ARM | Yes | Yes | **No** in stable Rust 1.101 (tested in Phase 2) | No | No |
| SIMD, 64-bit ARM | Yes | Yes | Yes | Yes | No |
| Proven on Dot 5 | Yes | Partly | **No** | **Yes** | No |

**Reading of the evidence.** Go is viable and is the lowest-risk choice, since it already runs here. Rust fits the
constraints better: no collector, small binaries and memory safety where untrusted data arrives. We found **no
Rust evidence on this device**, so the recommendation depends on a benchmark. See
[architecture-proposal.md](architecture-proposal.md).

## 9. Audio processing evidence

| Finding | Source |
|---|---|
| microWakeWord about 10% of a core, openWakeWord about 75% | [S] "a Dot", model unnamed, `T5` engine.go:608 |
| Beamforming caught 79 of 114 wake words over music, against 60 for one microphone; no gain without music | [S] Dot 5, mixing_cannoli.go |
| Beamforming made **commands worse**: 28% word errors against 15% | [S] Dot 5, 24 turns, command.go |
| Frequency-domain echo canceller: 1.7 ms per 20 ms frame, about 8.5% of a core | [S] Dot 5, cancel.go |

**Conclusion.** Start with one microphone for speech, hardware-referenced echo cancellation and microWakeWord. Add
beamforming later, for wake detection only, if our own recordings justify it.

## 10. Missing features, bugs and limits

### Missing or weak in existing work

- A/B updates with rollback on a cheesecake: not demonstrated.
- A clock that is useful **without** Home Assistant: time zone, alarms and offline behaviour are thin.
- Phone-friendly Wi-Fi setup: `T5` has no setup hotspot on the Dot 5.
- Fine low-light dimming and display thermal limits.
- Published RAM, boot and response-time figures: we found none for `T5` on either Dot 5.
- Tap-to-snooze through the accelerometer.
- Mainline Linux on the clock model.

### Known bugs

| Bug | Source |
|---|---|
| Intermittent DHCP failure delays start | `CK` issue 1 [M] |
| CPLD can lose an interrupt, leaving Mute "held down" | `T5` level_cannoli.go [S] |
| Launch firmware leaves the ring dark; fixed by the one-way upgrade | `GFB` issue 12 [M] |
| Naming TAS2764 directly gave no sound card | `T5` issue 1053 [M] |
| Auto-brightness too bright in the dark | `CK` issue 1; `EDA` PLAN.md [M] |
| Fire OS clears the time zone at boot | `EDA` PLAN.md:8309 [M] |
| CRLF line endings can corrupt images built on Windows | `GFB` issue 12 [M] |
| RAM-only boot test did not respond | `CK` boot-default tool [M] |

### Hardware limits

- One mono speaker, no headphone jack, no normal USB port, no screen beyond 21x5 dots.
- One display colour. No battery. Whether the clock survives a power cut (RTC) is [?].
- Fixed flash layout and finite NAND wear. No Ethernet.

## 11. Conflicts between sources

| Topic | Conflict | Our position |
|---|---|---|
| Two right-hand dots | `EDA` README says PM/AM; its code and others say timer/alarm | Timer/alarm |
| Restore to stock | `EDA` says one owner did it; `GFB` says never run | Treat as lightly tested |
| Radio chip | "MT7653" and "MT7663" | Same driver family; read our own unit |
| CPU type | `TWRP` builds for A53; device trees say A55 | A55 |
| Display type | `E64` calls it seven-segment | Wrong: dot matrix |
| Pad 6 voltage | 12 V per `EDA`; `GFB` does not mention it | Assume dangerous |

## 12. Must be measured on our unit

1. Fire OS build and low-level firmware version, before anything else.
2. The four chip variants.
3. RAM, free space, and every volume's size and number.
4. Whether `/dev/rtc0` keeps time without power (section 14), and accelerometer presence.
5. How U-Boot treats the slot record and tries counter.
6. Microphone levels and echo path in the clock enclosure.
7. Speaker response and safe limits.
8. Wi-Fi association and DHCP timing.

## 13. Limits of this report

- Desk research only. Large repositories were searched and sampled, not read in full.
- Many cheesecake facts come from GitHub issues, several written with AI help. Repeated reports raise confidence
  but are not independent laboratory measurements.
- `E64` was not on the supplied list. It was audited in Phase 2.
- We did not download Amazon's firmware or kernel source.

## 14. Timekeeping without a network (added in Phase 2)

**Working assumption: the time is lost at every power cut.** No battery-backed clock has been found.

| Finding | Evidence |
|---|---|
| The clock model's kernel has RTC support, but every I2C and SPI clock chip driver is off | [F] `EDA` devices/cheesecake/kconfig:3825 onward |
| The MediaTek PMIC family that usually carries an RTC (`MFD_MT6397`) is off | [F] same file, line 2862 |
| One RTC driver is on: `CONFIG_RTC_DRV_GPT`. Two clocks log it as `rtc0`, on a timer inside the processor | [F] same file, line 1814; [M] `T5D` issue 124 |
| A processor timer would stop when power is removed | [I] |
| The kernel does not set its clock from an RTC at start (`RTC_HCTOSYS` off) | [F] same file, line 3827 |
| The cheesecake port notes that the clock starts in 1970 and waits for a time server | [F] `CK` rootfs-cheesecake boot.sh:424 |
| That port also writes to an RTC after syncing. Whether this has any effect is not recorded | [F] same file, line 435 |
| `echo64` has no RTC device, driver or saved time | [F] see echo64-audit.md |

**What this means for the design**

- After a power cut the clock shows dashes until a source supplies the time.
- The last known time is saved, but only as a lower limit: an earlier time is refused, and the saved time is
  never shown.
- Alarms are kept. One missed by up to 10 minutes rings late; an older one is reported.
- A power cut with no network leaves no working clock. Only an added RTC, a phone, or setting it by hand
  would solve that. **This is a hardware limit, not a software gap.**

**Test on a unit, later:** look for `/sys/class/rtc/rtc0` and its `name`, set it, remove power for ten minutes,
and read it again.
