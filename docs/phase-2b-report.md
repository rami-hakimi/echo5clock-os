# Phase 2B report: connectivity and audio

Date: 2026-12-30. Status: **finished, for review.** Everything ran on a PC. No Echo was connected, unlocked or written to.

## Result

The simulated clock now connects to a real Home Assistant, encrypted. It has a Wi-Fi setup page and a private voice path,
and it survives lost networks, crashes and hostile data without missing an alarm.

**This does not show that it works on an Echo. Automatic rollback on real hardware is still unresolved.**

## What was asked

| Request | State | Where |
|---|---|---|
| Home Assistant through the ESPHome native API | Done, tested with Home Assistant 2026.12.4 | `crates/e5-link` |
| Simple Wi-Fi setup, simulated network | Done | `crates/e5-net` |
| Echo cancellation, noise reduction, audio | Compared; no final choice | `crates/e5-audio`, [audio.md](audio.md) |
| Rust, Go and C benchmarks | Done on a PC; language still provisional | `bench/`, below |
| Disconnections, crashes, bad credentials, malformed data | Done | Tests below |
| Offline clock and alarms | Kept | `crates/e5-sim/scripts/network.txt` |
| Secure communication, microphone privacy | Done | Below |
| Windows, ARM32, ARM64 | All tests pass; ARM is emulated | `tools/check.py` |
| Hardware rollback | **Unresolved**, unchanged | [architecture](architecture-proposal.md) section 5 |

## Tests

| Test | Result |
|---|---|
| Automated tests on Windows | 165 pass |
| Same tests, emulated 32-bit and 64-bit ARM Linux | 165 pass on each |
| `tools/ha_client_test.py`: Home Assistant's own client library, aioesphomeapi 46.36.0 | 44 checks pass |
| `tools/ha_full_test.py`: a real Home Assistant 2026.12.4 | 13 checks pass |
| 24 faults put into copies of the code | 23 noticed; a test was added for the last one |

What the failure tests cover:

- **Network:** no network at all, router off overnight, internet missing, router password changed, connection cut.
- **Crashes:** the Home Assistant service is crashed again and again; the alarm still rings on time. It restarts after 1,
  2, 4 up to 60 seconds. The whole program is also killed and started again with its alarms and key intact.
- **Bad credentials:** wrong Wi-Fi password, wrong Home Assistant key, no encryption, forged setup forms.
- **Malformed data:** cut, changed, repeated, swapped, oversized and random messages; damaged password files.

**Problems found by these tests and fixed**

- Real Home Assistant could not add the clock at first. It tries without encryption and needs a proper "encryption
  required" reply, but the clock only hung up. My own test had accepted that; it is now stricter.
- A damaged password file would have stopped the clock from starting. It now starts, puts the file aside and says so.
- The echo canceller first made echo louder on real recordings, which artificial test sound had not shown.

## Microphone privacy

- Only pressing the button on the clock opens the microphone. Home Assistant cannot; the test tries it.
- The hardware mute is read again for **every 16 ms of sound**. If it is on or cannot be read, nothing is sent.
- Unmuting never resumes listening. Each request listens for 15 seconds at most.
- The ring is blue while listening. Muted and unknown states always take priority over it.
- This is enforced by the code's structure: only the mute check can create the type of data that can be sent.

On the device, the mute must still be shown to work with its real circuit.

## Network security

- Home Assistant: encryption only, with a random key made on first start. The key cannot be changed over the network.
- Wi-Fi: only networks with a WPA2 or WPA3 password. Open networks are refused.
- Setup opens by holding both volume buttons for 5 seconds, and only then. It closes after 10 minutes and
  its network needs a random code shown on the clock.
- A new network replaces the old one only after it has worked.

## Rust, Go and C

PC with an i5-12450HX, 64-bit Linux under WSL, median of five runs. All three computed the same results, also on
emulated ARM.

| Measurement | Rust | Go | C |
|---|---|---|---|
| Reduce 6 channels to 16 kHz, per 20 ms | 13 µs | 56 µs | 14 µs |
| Simple echo canceller, per 20 ms | 34 µs | 131 µs | 32 µs |
| Our Kalman canceller, per 16 ms | 47 µs | 102 µs | 40 µs |
| Decode a message into small objects | 8.3 µs | 2.5 µs | 0.7 µs |
| Simple canceller under load, 99th percentile | 57 µs | 444 µs | 54 µs |
| Same, worst case | 0.5 ms | 0.9 ms | 0.3 ms |
| Program size | 520 KiB | 1,552 KiB | 1,447 KiB, not stripped |

**Vector instructions for floating point found in the ARM output**

| | 32-bit | 64-bit |
|---|---|---|
| Rust | None, also with NEON switched on | Yes |
| C | None by default; yes with `-ffast-math` | Yes |

- Rust and C are level on audio. Go is 2 to 4 times slower but still far within the time limit.
- **On 32-bit, C is not faster by itself.** It needs relaxed arithmetic or hand-written NEON.
- **The language stays provisional.** A PC cannot settle it; gate G1 needs the device.

## Limits

- Nothing was tested on hardware: no real Wi-Fi chip, microphone, mute circuit or speaker.
- WebRTC removes clearly more echo than our canceller; see [audio.md](audio.md). The test recordings are not from an Echo.
- No wake word. The clock listens only after a button press, and answers appear as text because the speaker is off.
- The voice path was tested with Home Assistant's client library, not with a full voice assistant.
- Home Assistant does not find the clock by itself; its address has to be typed in.
- Network time is simulated. Real NTP is not authenticated, so someone on the network could shift the clock.
- Passwords and keys are stored unencrypted, in a file only its owner can read (on Linux). Windows does not enforce this.
- A new clock does not open setup by itself; the buttons have to be held.
- The setup page uses plain HTTP. On the device, only the code-protected setup network guards it.
- In the simulator, services are threads in one program. On the device they should be separate processes.
- The network protocol follows `api.proto`, but only the parts the clock needs.

## How to review

In PowerShell, from the project folder. Building is described in [simulator.md](simulator.md).

1. **Run the checks:** `python tools\check.py`
2. **Watch the network trouble script:** `target\release\e5-sim.exe --script crates\e5-sim\scripts\network.txt`
3. **Try the setup page:** `target\release\e5-sim.exe --setup-page --home-assistant`, press **Wi-Fi setup**, then open
   http://127.0.0.1:8053. The simulated network is `Home` with the password `correct horse`. Try a wrong one first.
4. **Try the mute:** press X, then the dot button: the clock says "Mic muted" and stays closed. Unmuted, but
   without Home Assistant, it says "No Home Assistant".
5. **Test with Home Assistant's client library:** the two commands at the top of `tools\ha_client_test.py`.

Good places to read the code: `crates/e5-link/src/mic.rs` (privacy), `secure.rs` (encryption) and
`crates/e5-net/src/manager.rs` (Wi-Fi).

## Decisions for you

1. **Echo cancellation:** may WebRTC AEC3 (BSD licence, C++) be added later if it also wins on recordings from the clock?
2. **Next phase.** Phase 3 would look at your unit without unlocking it. It needs your written approval, and first: which
   unit, which Fire OS version, and whether it is still stock.
