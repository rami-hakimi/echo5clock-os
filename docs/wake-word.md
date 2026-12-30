# Wake word

Status: works on recordings on a PC and in the simulator. **Not measured on an Echo.** Code: `crates/e5-wake`, and
`crates/e5-link/src/mic.rs` for privacy.

## How it works

- Detection runs on the clock. Nothing is sent anywhere to find out whether the wake word was said.
- It runs models in the **microWakeWord version 2** format, with our own Rust runtime. The TensorFlow C++ library is not needed.
- **No model is in this repository.** The simulator loads one from a file you choose. The official models, with their
  weights, are Apache-2.0: https://github.com/esphome/micro-wake-word-models, tested at commit `40ff33f57f8f`.
- The model file is treated as hostile: every size and position is checked before it runs. Damaged files are refused.

## Privacy

| Rule | How it is enforced |
|---|---|
| Off until switched on **at the clock** | Home Assistant can switch it off, never on |
| The mute always wins | It is read for every 16 ms of sound. Muted or unreadable: nothing is heard, and earlier sound is forgotten |
| Waiting sound cannot be sent | It has its own data type, which the network code does not accept |
| Only the detector can report a wake word | The proof of it can only be created behind the mute check |
| No sound from before the wake word is sent | Home Assistant gets the name of the wake word and what is said afterwards |

**Open question:** how a person switches it on at the real clock. The simulator uses the command `wake on`.

## Results

Wake word "Alexa", chosen only because free recordings of real people exist. It is not a proposed default: the word is
Amazon's trademark, and a stock Echo nearby would answer too.

**In quiet:** 315 recordings of the word, and 5.4 hours of other speech by 40 people.

| Cutoff | 0.5 | 0.7 | 0.8 | 0.9 | 0.95 | 0.97 |
|---|---|---|---|---|---|---|
| Heard | 99.7 % | 99.7 % | 98.7 % | 97.8 % | 96.2 % | 94.6 % |
| False alarms in 5.4 h | 7 | 3 | 2 | 2 | 0 | 0 |

These people read books aloud. Television and conversation at home will give other figures.

**While the clock itself is playing:** see [audio.md](audio.md).

**Compared with the originals:** with the same input, our runtime gave exactly the same output as TensorFlow Lite over
6,300 steps of two models. Our sound features differ slightly from the original's; the result changes by 0.0015 on average, 0.13 at most.

**Speed:** about 12 ms of one PC core for each second of sound. On the Echo it is unknown.

## Try it

```powershell
target\release\e5-sim.exe --home-assistant --wake-word path\to\okay_nabu.json --state my-clock.txt
```

Type `wake on`, then `say recording.wav` with your own recording (16 kHz, one channel, 16 bits). The `.tflite` file must
be next to the `.json` file. Your real microphone is never used.

## Repeat the measurements

| Data | Source | Licence |
|---|---|---|
| "Alexa" recordings | Picovoice/wake-word-benchmark, commit `84919190fb18`. 14 of 329 files could not be read | Apache-2.0 |
| Other speech | LibriSpeech dev-clean, https://www.openslr.org/12 | CC BY 4.0 |

Convert them to 16 kHz WAV files, then:

```sh
cargo build --release -p e5-wake
target/release/e5-wake-eval words alexa.json FOLDER
target/release/e5-wake-eval speech alexa.json FOLDER
```

Run `e5-wake-eval` without arguments for the rest, including the test over echo.
