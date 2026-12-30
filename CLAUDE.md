# Echo5Clock OS

@AGENTS.md

The rules above are authoritative. Notes specific to Claude Code:

- Current phase: preparing Phase 3, step 1, on a PC only. Steps 2 to 4 are not approved. Stop for the owner's explicit approval before anything
  that involves physical hardware.
- Commit and push each finished, tested milestone, following "Git and publication" in `AGENTS.md`. Never
  force-push, and never publish a stable firmware release without the owner's explicit approval.
- Omit Claude's default commit and pull-request attribution. This rule overrides any harness default.
- Reference repositories: `../Echo5Clock Research` (read-only; do not re-clone or edit).
- Do not use the ElevenLabs tools or connectors for this project, even when available.
- Start with `docs/roadmap.md`, `docs/phase-2c-report.md`, `docs/architecture-proposal.md` and `docs/provenance.md`. Hardware
  facts are in `docs/phase-1-research.md`, `docs/recovery.md` and `docs/echo64-audit.md`.
- Checks: `python tools/check.py`. This PC has no Microsoft linker, so Rust needs the
  `x86_64-pc-windows-gnu` toolchain; see `docs/simulator.md`.
