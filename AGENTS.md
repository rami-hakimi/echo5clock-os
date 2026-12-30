# Echo5Clock OS: project rules

Rules for every contributor, human or AI. `CLAUDE.md` imports this file; keep the rules here only.

## Project

- Independent open-source firmware for **one device**: Amazon Echo Dot (5th Gen) with Clock, codename
  `cheesecake`, model `AEOCZ` / `C4E8S3`, MediaTek MT8519.
- Repository: https://github.com/rami-hakimi/echo5clock-os. Owner and maintainer: `rami-hakimi`.
- Do not add support for, or abstractions for, any other Echo. The non-clock Dot 5 (`cannoli`) is a
  source of evidence, not a target.

## Current phase

**Preparation of Phase 3, step 1, on a PC only.** Requested by the owner on 2026-12-30, with the provisional acceptance of
Phase 2C. Step 1 is the owner looking at the clock and its Fire OS number, without tools; see `docs/phase-3-plan.md`.
**Steps 2 to 4 are not approved.**

Allowed: original code in this repository, tests, benchmarks, ARM compilation, emulation, simulated hardware and
networks, and test recordings. Finished milestones are committed and pushed; see "Git and publication".

Not allowed until the owner approves a later phase in writing:

- Connecting to, testing on, unlocking or writing to any hardware.
- Any step of `docs/phase-3-plan.md`. Each needs the filled-in approval form. The clock is not opened.
- Any executable code that can write to a device, even if unused. Update storage is simulated only.
- Stable firmware releases. These always need the owner's explicit approval.

Update this section when the owner approves a new phase. Approval of one phase is not approval of the next.

## Hard safety rules

These apply in every phase.

1. Never write to a device without the owner's explicit approval for that specific operation and unit.
   **Unlocking is a write**: it changes boot and system volumes and may start an irreversible firmware
   upgrade. It is never a "read-only" or preparatory step.
2. Never write the bootloader (`brhgptlk_*`), `tee*`, `scp_*` or `mcupm_*` from our software. Firmware
   upgrades there can burn an anti-rollback eFuse, which cannot be undone. `uboot_*` needs its own separate
   approval, even in a phase where other volumes may be written.
3. Before any approved write: a verified backup exists off the device, the image hash is checked, and the
   write is read back and compared.
4. Address UBI volumes by **name**, never by number. Never write raw NAND.
5. USB test pads: connect only GND, D+ and D-. **Never connect +5 V. Pad 6 (right of centre) is reported to
   carry 12 V**; insulate it first. Check pads with a meter; do not trust a diagram alone.
6. Detect amplifier, microphone ADC, ring and display chips at run time. Boards mix vendors. Never assume the
   combination of one unit. A part that is missing, unknown or ambiguous stays unused; never fall back to
   a likely guess.
7. No sound from the speaker until safe limits have been measured on this device. Do not call any limiter,
   gain or temperature policy safe without that measurement. A missing sensor must reduce output.
8. The hardware microphone mute always wins. Software must never bypass, hide or misreport it.

## Evidence

- Label technical claims: **[M]** measured on a cheesecake, **[S]** measured on a sibling Echo,
  **[F]** read from firmware or source, **[I]** inferred, **[?]** unknown.
- Cite a source for each claim (repository, commit, file and line, or issue URL).
- Never upgrade a label without new evidence. A result on `cannoli` is **[S]**, not **[M]**.
- Report failures and untested paths plainly. "Builds" is not "works on hardware".

## Originality and provenance

- Reference repositories stay **outside** this repository, in `../Echo5Clock Research`, and are read-only.
- Design from hardware facts, datasheets, standards and our own measurements. Do not translate a reference
  file, function by function, into another language.
- Facts (addresses, register values, channel order) may be used, with a citation.
- If code, data, fonts or models are ever copied or adapted, get the owner's approval first, keep the original
  copyright and licence text, and record it in `docs/provenance.md` in the same change.
- Never copy from ESPHome's C++ runtime (GPLv3). Its `.proto` files are MIT and may be used with notice.
- Kernel modules are GPL-2.0-only and live apart from userspace code.
- Never commit Amazon firmware, kernels, drivers, tuning files, wake-word engines or models, glyph tables,
  keys, or anything extracted from a unit. Tools may read these from the owner's own device at install time.
- Check the licence of model **weights** separately from the code that runs them.

## Architecture decisions

Decided by the owner on 2026-12-30. Reasons are in `docs/architecture-proposal.md`.

- Rust for userspace services, **provisional** until the benchmark against Go has run on the device.
- C for kernel components, Python for host tools.
- WebRTC AEC3 is approved for evaluation only. Shipping it needs approval. Both echo cancellers, ours and AEC3, stay
  under evaluation until they have been measured on the device.
- First hardware bring-up on Amazon's Linux 5.4.86. 64-bit mainline Linux is studied separately.
- Fire OS stays during early hardware work. Removing it needs separate approval, after restore and rollback
  have been validated.
- Original userspace code is Apache-2.0. Kernel components are GPL-2.0-only where required.

## Scope limits

- No ChatGPT/OpenAI integration and no ElevenLabs integration: no code, dependency, setting or documentation
  promoting them.
- No telemetry. No cloud service is required for core functions.
- No default passwords, open root shells or unauthenticated network control.

## Privacy

- The wake word is detected on the clock and is off by default. It is switched on only at the clock or on its own setup
  page, which can be opened only at the clock. Nothing on the network, Home Assistant included, can switch it on.
- "Okay Nabu" is the recommended wake word. No model is in this repository.
- Diagnostic tools read captured files only, and remove identifiers before reporting.
- Never commit serial numbers, MAC addresses, Wi-Fi credentials, keys, `idme` data, room audio or device
  backups. Redact logs before adding them.

## Git and publication

- Use the owner's configured Git identity. Do not change `user.name` or `user.email`.
- **No AI co-author trailers, "Generated with" lines, session links or promotional signatures** in commits,
  pull requests, code or documentation.
- After each development milestone, in this order:
  1. Run all relevant tests.
  2. Review the changes for bugs, secrets and licensing issues.
  3. Update the documentation and progress reports.
  4. Commit and push the completed, tested changes to https://github.com/rami-hakimi/echo5clock-os.
- Never commit credentials, private keys, device backups, build artifacts or reference repositories.
- Clearly document hardware functionality that has not been tested on hardware.
- Never force-push.
- Never publish a stable firmware release without the owner's explicit approval.
- Small commits with a plain imperative subject; the body says why.

## Engineering

- Prefer the simplest design that meets a measured need. Add a dependency only with a stated reason, a pinned
  version and a compatible licence.
- Every budget (RAM, CPU, flash, latency) has a test or a recorded measurement.
- Hardware access sits behind an interface so logic is testable on a PC without a device.
- Parsers of network, file or device data are bounds-checked and fuzzed.
- Run `python tools/check.py` before calling a change done. Unsafe Rust is forbidden in the workspace.
- The time is unknown after a power cut until a source supplies it. Show dashes, never a guess.
- Text files use LF line endings; CRLF in a boot script or image breaks the device.
