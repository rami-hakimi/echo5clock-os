# Running the simulator on Windows

The simulator runs the real clock code on simulated hardware. It cannot reach or change an Echo.

## Start it

If `target\release\e5-sim.exe` exists, no installation is needed. In PowerShell, from the project folder:

```powershell
powershell -ExecutionPolicy Bypass -File tools\run-simulator.ps1
```

This uses your PC's time and time zone. Add `--state my-clock.txt` to keep alarms between runs, or `--cold` to start as
if after a power cut.

## Build it

1. Install Rust from https://rustup.rs. If the installer mentions Visual Studio C++ tools, you can skip them.
2. In the project folder, use the GNU toolchain, which brings its own linker:

```powershell
rustup toolchain install 1.101.0-x86_64-pc-windows-gnu --component clippy,rustfmt
$env:RUSTUP_TOOLCHAIN = "1.101.0-x86_64-pc-windows-gnu"
cargo build --release -p e5-sim
```

`link.exe failed` means the Microsoft toolchain was used without its linker: set `RUSTUP_TOOLCHAIN` as above.

## Use it

| Action | Mouse | Key |
|---|---|---|
| Snooze an alarm, stop a timer, show a running timer, otherwise talk | Dot button | Space |
| Stop an alarm | Hold the dot button 1.5 s | Hold Space |
| Volume | + and - | Up, Down |
| Microphone mute | X | M |
| Quit | Close the window | Esc |

The boxes at the bottom add alarms and timers, change the light, cut the power, speed up time and fit other hardware.
**No sound is played.** "Sound wanted" shows when the clock would like to.

You can also type commands in the terminal while the window is open:

```
alarm 07:30 weekdays
timer 5m
message Dinner is ready
powercut 10m
sync
help
```

## Network and Home Assistant

```powershell
target\release\e5-sim.exe --setup-page --home-assistant --state my-clock.txt
```

- Everything listens on this PC only (127.0.0.1). Wi-Fi is simulated: network `Home`, password `correct horse`.
- **Setup page:** press **Wi-Fi setup** and open http://127.0.0.1:8053. On a real clock, hold both volume buttons.
- **Home Assistant on this PC:** add the ESPHome integration with host 127.0.0.1 and port 6053. Type `key` in the terminal
  for the encryption key. Home Assistant on another computer cannot reach the simulator, on purpose.
- **Microphone:** a test tone, or `--microphone FILE.wav`. `say FILE.wav` plays a recording once. Your real microphone is
  never used.
- **Wake word:** `--wake-word MODEL.json`, then type `wake on`, or use the setup page. See [wake-word.md](wake-word.md).
- **Being found:** `--announce` lets Home Assistant on the same computer find the simulator. Linux only.
- **Voice assistant in Home Assistant:** choose a speech recogniser **and** speech output. Home Assistant refuses to start without
  speech output, although the clock only shows the answer.
- With `--state`, passwords and the key are kept in `my-clock.txt.secrets`. Do not share that file.

Commands for trouble: `wifi off`, `wifi internet off`, `wifi password new`, `link cut`, `link crash`. `help` lists all.

## Without a window

```powershell
target\release\e5-sim.exe --script crates\e5-sim\scripts\tour.txt   # checked tour of all features
target\release\e5-sim.exe --script crates\e5-sim\scripts\network.txt # network trouble
target\release\e5-sim.exe --updates                                 # update and rollback cases
```

## Run the checks

```powershell
python tools\check.py          # format, lints, tests
python tools\check.py --arm    # also compile for 32- and 64-bit ARM
```

`tools\ha_client_test.py`, `tools/ha_full_test.py` and `tools/ha_voice_test.py` test against Home Assistant; each says at the
top how to run it.

`tools/discovery_test.py` tests discovery between two computers, or five virtual ones on Linux:

```sh
cargo build --release -p e5-net --example announce
python3 tools/discovery_test.py rehearse target/release/examples/announce
```

For two real computers see the top of the script. Its `--attack` sends forged and damaged messages to every device on the
network: use it only on your own.

The ARM check needs these once:
`rustup target add armv7-unknown-linux-musleabihf aarch64-unknown-linux-musl`.
