# Echo5Clock OS

Independent open-source firmware, in development, for one device: the **Amazon Echo Dot (5th Gen) with Clock**
(`cheesecake`). The aim is a dependable local clock and Home Assistant voice device with no cloud service.

> **Not ready for a device.** Everything so far runs on a PC with simulated hardware. Nothing has been tested on an
> Echo, there is nothing to install, and this repository contains no code that can write to one.
> Automatic rollback on real hardware is **unresolved**.

## Try it on Windows

See [docs/simulator.md](docs/simulator.md). In short, with Rust installed:

```powershell
$env:RUSTUP_TOOLCHAIN = "1.101.0-x86_64-pc-windows-gnu"
cargo build --release -p e5-sim
powershell -ExecutionPolicy Bypass -File tools\run-simulator.ps1
```

## Read more

| Document | Content |
|---|---|
| [Roadmap](docs/roadmap.md) | Phases, state and open questions |
| [Phase 2C report](docs/phase-2c-report.md) | Wake word, discovery, full voice test: results and limits |
| [Phase 3 plan](docs/phase-3-plan.md) | Looking at the clock without changing it. Step 1 is ready, the rest is not approved |
| [Recovery](docs/recovery.md) | What is known about rollback and repair |
| [Wake word](docs/wake-word.md) | Local detection, privacy, measurements |
| [Phase 2B report](docs/phase-2b-report.md) | Home Assistant, Wi-Fi, audio: results, limits, how to review |
| [Phase 2 report](docs/phase-2-report.md) | Clock, alarms, simulator, updates |
| [Audio](docs/audio.md) | Echo cancellers compared |
| [Architecture](docs/architecture-proposal.md) | Design and decisions |
| [Hardware research](docs/phase-1-research.md) | What is known about the device, with sources |
| [echo64 audit](docs/echo64-audit.md) | Review of a related project |
| [Provenance](docs/provenance.md) | Sources, libraries and licences |
| [AGENTS.md](AGENTS.md) | Rules for contributors |

## Licence

Apache-2.0, see [LICENSE](LICENSE). Future kernel components will be GPL-2.0-only where required.

This project is not affiliated with or endorsed by Amazon. Amazon and Echo are trademarks of Amazon.com, Inc. or its
affiliates, named here only to identify the device.
