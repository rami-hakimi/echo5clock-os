# Phase 2C report: wake word, discovery, voice and Phase 3 preparation

Date: 2026-12-30. Status: **provisionally accepted**, with additions at the end. Everything ran on a PC. No Echo was connected, unlocked or written to.

## Result

In the simulator, a person can now say a wake word and a command, and a real Home Assistant switches a light on and answers. It
also finds the clock by itself. Phase 3 is prepared and waits for approval.

**Nothing here shows that it works on an Echo. Automatic rollback on real hardware is still unresolved.**

| Request | State | Where |
|---|---|---|
| Local wake word | Done, in the simulator | [wake-word.md](wake-word.md) |
| Home Assistant finds the clock | Done; the network part is for Linux only | `crates/e5-net/src/mdns.rs` |
| Full voice assistant test | Done with a real Home Assistant and speech recogniser | `tools/ha_voice_test.py` |
| WebRTC AEC3 evaluation | Done on recordings; not chosen | [audio.md](audio.md) |
| Licences of AEC3 | Recorded | [provenance.md](provenance.md) |
| Hardware recovery research | Done; rollback **unresolved** | [recovery.md](recovery.md) |
| Read-only diagnostics | Plan and offline tool ready | [phase-3-plan.md](phase-3-plan.md), `tools/diagnose.py` |
| Roadmap | Updated | [roadmap.md](roadmap.md) |
| Rust | Still the main language, until measured on the device | |

## Main findings

- **Wake word:** 97.8 % of 315 recordings heard, with 2 false alarms in 5.4 hours of other people reading aloud.
- **AEC3 removes more echo than our canceller, but ours lets the wake word through better:** 76 % against 56 % heard when the
  word is 10 dB quieter than the echo. Both must be tested on recordings from the clock.
- **Home Assistant needs speech output to be set up**, even for a clock that only shows the answer. Without it, it refuses, and the
  clock shows why.
- **Research corrected:** Volume Up at power-on does nothing on a stock clock. It works only after an unlock.
- **Rollback:** the Dot 4 returns to the old version by itself, the Dot 3 does not. For the Dot 5 nobody has shown either.

## Tests

| Test | Result |
|---|---|
| Automated tests on Windows | 186 pass |
| Same, emulated 32-bit and 64-bit ARM Linux | 187 pass on each |
| Tests of the diagnostic tool | 7 pass |
| Home Assistant's client library, setup page and wake-word switch | 46 checks pass |
| Real Home Assistant, connection | 13 checks pass |
| Real Home Assistant, voice | 31 checks pass |
| Discovery between separate computers (virtual) | 37 checks pass |
| Discovery between Windows and a Linux virtual machine | 12 checks pass |
| 16 faults put into copies of the new code | All noticed, after two tests were improved and one needless line was removed |

**The voice test covers:** found without typing an address, key still required, wake word off, no wake word, muted, mute
unreadable, light switched on, question answered, announcement shown, speech recogniser stopped and started again, Home
Assistant killed while listening. In each case the microphone closes.

**Found by these tests and fixed**

- The clock never showed an answer if Home Assistant only sent it as text.
- Home Assistant found the clock only if it was already listening when the clock started. Its question can come from the
  address 0.0.0.0, and the clock ignored questions from unknown addresses. The standard (RFC 6762, section 11) says to
  accept them. The test now starts Home Assistant late, so luck no longer helps.
- Home Assistant waited forever for the clock to finish "speaking". The clock now says at once that it is done.

## Privacy and security

- The wake word is off until switched on at the clock or its setup page. Home Assistant can only switch it off.
- The hardware mute is read for every 16 ms of sound, also while waiting for the wake word.
- Sound heard while waiting has a data type that cannot be sent.
- When announced, the clock's name, network address and version are visible to everyone on the local network. The key is not.
- Discovery never sends anything to another network, answers everyone at most once a second, and survives damaged messages.

## Limits

- No hardware: no real microphone, mute circuit, speaker or Wi-Fi.
- The wake word was measured with one word and clean recordings. Children, accents, television and distance were not tested.
- In the voice test, the wake word is a real person, the commands a computer voice, and the speech output a silent stand-in.
- Discovery was tested between virtual computers and between Windows and Linux on one PC, **not between two physical computers
  on a real network**. IPv6 is not supported.
- Two different clocks cannot be told apart by ear: both would answer. Home Assistant is meant to sort that out; not tested.
- The diagnostic tool knows the messages of two published logs. Your clock's may differ.

## How to review

```powershell
python tools\check.py
python tools\diagnose.py --app-number 12853027460
target\release\e5-sim.exe --home-assistant --wake-word path\to\model.json
```

[wake-word.md](wake-word.md) says where to get a model and what to type. Then read [phase-3-plan.md](phase-3-plan.md).

Good places to read the code: `crates/e5-link/src/mic.rs` (privacy), `crates/e5-wake/src/model.rs` (checks of the model
file).

## Added after the review, 2026-12-30

**Decided by the owner:** "Okay Nabu" is recommended, the wake word stays off by default and is switched on the local setup page,
and both echo cancellers are kept until they have been measured on the clock.

**Discovery between separate computers.** `tools/discovery_test.py` has a part for each of two computers. No second computer
was available, so it ran between five virtual ones, each with its own network, and between Windows and a Linux virtual machine.
The version before failed 8 of these checks:

| Found | Now |
|---|---|
| Another network, with a careless router, could take the clock's name | The clock receives only what is sent to the local group, which routers do not forward |
| Questions on the clock's other interface were answered | Ignored |
| One forged message gave the clock another name | It asks again, and keeps the name if nobody answers |
| A forged goodbye removed the clock from lists | It tells everyone again that it is there |

A device on the **same** network that answers every question can still force a new name, at most about once a second. Multicast DNS
has no proof of identity. The name does not go back by itself until the clock reconnects. The key protects the connection itself.

**Networks that separate their guests hide the clock.** That is what they are for. Home Assistant then needs its address.

**Question about rollback:** drafted, waiting for the owner's review, not posted.
