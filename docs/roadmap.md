# Roadmap

Updated 2026-12-30. A phase starts only with the owner's written approval. Approving one does not approve the next.

| Phase | Work | Writes to the clock | State |
|---|---|---|---|
| 1 | Research and architecture | None | Done |
| 2 | Clock, alarms, simulator, simulated updates | None | Done |
| 2B | Home Assistant, Wi-Fi setup, audio | None | Provisionally accepted |
| 2C | Wake word, discovery, full voice test, recovery research, diagnostics | None | Done, for review |
| **3** | **Look at the unit without changing it** | **None** | **Prepared, [plan](phase-3-plan.md). Waits for approval** |
| 3B | Backup, unlock, survey of chips and volumes | **Boot, U-Boot and system volumes** | Not approved |
| 4 | First start from slot B, with Fire OS kept | `boot_b`, `userdata` | Not approved |
| 5 | Audio, wake word and Home Assistant on the clock | As phase 4 | Not approved |
| 6 | Updates with two systems and automatic return | System and boot volumes | Not approved |
| 7 | 64-bit Linux, Bluetooth, music | To be decided | Idea |

## Open questions that block something

| Question | Blocks | How to answer it |
|---|---|---|
| Which unit, which firmware, still stock? | Phase 3 | The owner |
| Does the clock return to the old version by itself? **Unresolved** | Phase 6 | [recovery.md](recovery.md) |
| Can a full backup be restored? | Phase 3B | Another owner's result, or a test on the unit |
| Is Rust fast enough on the clock? It stays the main language until then | Final choice of language | Benchmarks in phase 4 |
| Which echo canceller? | Phase 5 | Recordings from the clock |
| How loud may the speaker be? | Any sound at all | Measurements in phase 5 |
| How does a person switch the wake word on? | Phase 5 | A decision by the owner |

## Work that needs no clock

- A gesture and a display for switching the wake word on and off.
- Hand-written NEON code for 32-bit ARM, if phase 4 shows that it is needed.
- Real network time, with a check against false servers.
- Splitting the services into separate processes.
- Asking owners for the eight bytes described in [recovery.md](recovery.md). Needs the owner's approval, because it is
  a public message.
