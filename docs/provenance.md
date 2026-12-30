# Source provenance and licences

**No third-party source code, data, fonts, models or binaries are in this repository**, except the Apache-2.0 licence
text in `LICENSE`. Libraries are fetched by Cargo at build time and listed below. This is an engineering record, not
legal advice.

Original userspace code here is Apache-2.0. There is no kernel code yet.

## Sources studied

Reviewed 2026-12-30. Local copies are read-only and outside this repository.

| Key | Repository | Commit | Licence |
|---|---|---|---|
| `T5` | HuskerMinion/techo5 | `5cc27ade26d3` | MIT; mixed notices |
| `T5D` | HuskerMinion/techo5-dot | `8cce326ff1b1` | MIT; GPL-2.0 kernel parts |
| `GFB` | Gamer92000/gamer-firebreak (fork of bboe/firebreak) | `73b402c3cb95` | BSD-2-Clause |
| `CK` | graetzu/techo5-cheesecake | `94e0c25de386` | MIT; GPL-2.0 kernel module |
| `EDA` | Gamer92000/echo-dot-assist | `ccb810744e12` | MIT; mixed third-party |
| `TWRP` | Gamer92000/twrp_device_amazon_cheesecake | `6e69df2fc2d7` | BSD-2-Clause; ships a GPL-3.0 tool |
| `EM` | wilbowes/EchoMuse | `fe2e61beca3f` | MIT |
| `EL` | ygelfand/echolocal | `a0f7403e0e53` | MIT, but requires `libcountertop`, **AGPL-3.0** |
| `E64` | b0bs0n/echo64 (found during research) | `fc71daffcfc9e3fca3210292daf435cbd678e014` | GPL-2.0-only; one BSD-2-Clause file |

Issue threads read: `EDA` 253, `GFB` 12, `T5` 1053, `CK` 1. A teardown search result (briandorey.com, Echo Dot 5th
gen) also names a 0.5 GB SK Hynix memory part.

## Where key facts came from

| Fact | Source |
|---|---|
| Display wiring and orientation | denizkoekden, DieSchatten, graetzu, `EDA` display.c; agreed independently |
| Display power, enable and channel maps | mactron254, from firmware; partly confirmed by graetzu |
| Chip combinations | graetzu, taqee, KoloTim, xSzamanx, NoLiMiTxo, ezfrag2021 |
| UART pad | chrisbraucker |
| Audio routing, microphone layout | `T5`, `T5D` |
| Volume table, RAM | `EDA` PLAN.md |
| Boot chain, eFuse, unlock | `GFB` |
| CPU description | `T5` MT8519 device tree, derived from `E64` |
| RTC options of the kernel | `EDA` devices/cheesecake/kconfig |
| Board name `amzn,cheesecake` | `T5` board_cannoli.go:15 |

## Libraries used

Exact versions are fixed in `Cargo.lock`. Licences are as each package declares them.

| Library | Version | Licence | Used by | Why |
|---|---|---|---|---|
| ed25519-dalek | 3.0.0 | BSD-3-Clause | e5-update | Update signatures. Writing our own cryptography would be unsafe |
| sha2 | 0.11.1 | MIT or Apache-2.0 | e5-update | SHA-256, for the same reason |
| snow | 0.10.3 | MIT or Apache-2.0 | e5-link | The Noise encryption that Home Assistant uses, for the same reason |
| getrandom | 0.4.4 | MIT or Apache-2.0 | e5-link, e5-net | Random keys and codes from the operating system |
| minifb | 0.29.1 | MIT or Apache-2.0 | e5-sim, window only | Opens a window. Not part of device builds |

They bring in: aead, block-buffer, cc, cfg-if, chacha20, chacha20poly1305, cipher, cmov, cpufeatures, crypto-common, ctutils, curve25519-dalek (BSD-3-Clause) and its derive
macro, digest, ed25519, find-msvc-tools, hybrid-array, inout, libc, poly1305, proc-macro2, quote, raw-window-handle, rustc_version, semver,
shlex, signature, subtle (BSD-3-Clause), syn, typenum, unicode-ident (also Unicode-3.0), universal-hash, web-time, winapi. All but the
marked ones are MIT or Apache-2.0. Binary releases must include the BSD-3-Clause notices.

## Protocol facts and test material (Phase 2B)

Used on the development PC only. None of it is in this repository or in our programs.

| Item | Licence | Use |
|---|---|---|
| `api.proto` from aioesphomeapi | MIT | **Facts only:** message numbers, field numbers and flags. No text was copied; `e5-link` has its own reader and writer |
| aioesphomeapi 46.36.0, Home Assistant 2026.12.4 | MIT, Apache-2.0 | Run as separate programs to test the link. Error texts the client looks for ("Handshake MAC failure") are protocol facts |
| ESPHome's C++ runtime | GPL-3.0 | **Not read or used** |
| SpeexDSP 1.2.1, webrtc-audio-processing 0.3.1 | BSD-3-Clause | Comparison only, through `bench/audio/reference.cc`, which is our own code against their public headers |
| Microsoft AEC Challenge recordings | Unclear for redistribution | Comparison only. Only file names and checksums are here |
| Ziglang 0.17.1 | MIT | Compiler for the C benchmark |

The audio methods come from the papers named in [audio.md](audio.md). The C and Go cancellers in `bench/` are our own
Rust code written again.

## Original work that could be mistaken for a copy

| Part | How it was made |
|---|---|
| Pixel fonts (`e5-display/src/font.rs`) | Drawn for this project from one rule: round parts are cut at the top left and bottom right only. See below |
| Clock layout | Four 4-pixel digits, a colon and gaps fill 21 columns in one natural way, so it will resemble other clocks. `EDA`'s notes describing stock's layout had been read before |
| LED order | A hardware fact, reported by several owners |
| Brightness curve | Equal ratios of light to equal ratios of level, with our own end points. `EDA` notes that stock also uses a logarithm; its constants are not used |
| Update and slot logic | Own design. The record format is not Amazon's |
| Test vectors | FIPS 180-2 ("abc"), RFC 8032 section 7.1 test 1, the usual CRC-32 check value |

### The font was drawn twice

The first version was rejected. It matched most of the font in `CK` (`clockmatrix.go`, MIT): seven of ten large digits
and nearly all letters. That file had been read in Phase 1, so independent origin could not be claimed.

The current version was compared with the two reference fonts, glyph by glyph:

| Compared with | Identical glyphs |
|---|---|
| `CK` large digits | None |
| `EDA` large digits, which copy Amazon's | None |
| `EDA` narrow digits | None |
| `CK` small font (58 glyphs) | H, L, T, Z and ( ) / < > ? |

The remaining matches are plain shapes with little room for choice at 3x5 pixels.

## Components proposed, none added yet

| Component | Licence | Checked | Note |
|---|---|---|---|
| microWakeWord | Apache-2.0 | At source | |
| Official micro-wake-word-models | Apache-2.0 | At source | Record each model's hash |
| TensorFlow Lite Micro | Apache-2.0 | At source | |
| WebRTC AEC3 | BSD-type | Not checked | Verify before use |
| BlueZ, BusyBox, kernel | GPL-2.0 family | Not checked | Separate programs; publish source |
| `linux-firmware` MT7663 files | MediaTek terms | Not checked | Keep the licence file |

## Do not use without approval

- openWakeWord's pretrained wake words: CC BY-NC-SA 4.0.
- `libcountertop`: AGPL-3.0 would extend to our services.
- `EDA`'s wide font and brightness curve: its comments say they come from Amazon's files and disassembly.
- Community wake models with no training-data record.
- Any Amazon file: kernel image, Wi-Fi module, tuning, wake engine, glyph table.

## Adding third-party material

Record it here in the same change:

```
Name / version / commit:
Origin URL:
Licence and location of its text:
Files affected here:
Copied, adapted or linked:
What we changed:
Owner approval:
```
