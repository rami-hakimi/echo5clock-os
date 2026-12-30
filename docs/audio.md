# Echo cancellation and noise reduction

Status: tested on recordings on a PC. **Nothing here has been measured on an Echo**, and no loudspeaker is ever driven.
Code: `crates/e5-audio`.

## What was compared

| Name | What it is |
|---|---|
| Nlms | The classic time-domain canceller, 128 ms long. A baseline |
| FixedStep | Frequency-domain canceller, 256 ms long, with a constant step |
| Kalman | The same, but it estimates how sure it is and adapts accordingly |
| KalmanClean | Kalman, then reduction of leftover echo and steady noise |
| Full | KalmanClean with a rumble filter and automatic level. Used by the simulator |
| speex, speex-clean | SpeexDSP 1.2.1, without and with its noise reduction. For comparison only |
| webrtc | webrtc-audio-processing 0.3.1. For comparison only |

Our code was written from published papers: Enzner and Vary, *Signal Processing* 86 (2006); Kuech et al., ICASSP 2014;
Ephraim and Malah, IEEE TASSP 32 (1984); Martin, IEEE TSAP 9 (2001). No code was taken from the two libraries.

## Recordings

Seven recordings from each of ten devices in the Microsoft AEC Challenge (`datasets/real`,
https://github.com/microsoft/AEC-Challenge). `bench/audio/recordings.sha256` lists them. They are **not** in this
repository, because their terms for redistribution are unclear.

Settings were chosen on devices 0-4 only. **The table shows devices 5-9, which were not used for choosing.** For "both",
echo and voice from the same device were added together, so that the wanted voice is known exactly.

## Results

Median in dB, worst device in brackets. Higher is better; "voice" should stay near 0.

| Method | Echo removed, first 3 s | Echo removed, later | Echo removed, things moving | Voice clearer while both talk | Voice changed | Noise removed | Time per 16 ms |
|---|---|---|---|---|---|---|---|
| Nlms | 3.5 (0) | 4.9 (0) | 2.1 (-2) | -9.0 (-32) | 0.0 | 0.0 | 197 µs |
| FixedStep | 0.2 (-4) | 0.5 (-4) | -3.3 (-8) | -13.7 (-36) | 0.0 | 0.0 | 86 µs |
| Kalman | 0.8 (-1) | 5.8 (0) | 2.5 (-1) | 2.8 (-3) | 0.0 | 0.0 | 98 µs |
| **KalmanClean** | 3.4 (1) | 18.4 (3) | 10.1 (5) | **3.3 (-10)** | -0.3 | 5.7 | 112 µs |
| speex-clean | 6.0 (-1) | 24.7 (1) | 9.6 (4) | 2.5 (-22) | -0.4 | 6.8 | not measured |
| webrtc | **29.8 (20)** | **31.8 (15)** | **21.5 (9)** | -1.1 (-23) | 0.0 | 9.9 | not measured |

Times are from a PC and say nothing about the Echo. "Full" is left out: its automatic level raises quiet remains, so its
echo figures cannot be compared.

## What this means

- **WebRTC removes far more echo than ours**, from the first second. If the clock must hear its wake word over loud
  music, this matters most.
- **Ours keeps the voice best while both talk**, but the worst device still lost 10 dB. No method was good on every device.
- On the five devices used for choosing, KalmanClean gave 24.9 dB later echo and 7.5 dB clearer voice. The drop on new
  devices shows how much such figures depend on the recordings.
- The simple methods get worse than doing nothing as soon as someone speaks. They are ruled out.

**No final choice yet.** These are laptops and phones, each with an unknown delay and separate clocks. The Echo has a
playback copy on the same converter, which should be easier. Ours is the working choice in the simulator. WebRTC's newer
AEC3 should be compared on recordings from the clock itself. Adding it needs the owner's approval.

## Repeat it

1. Put the recordings in `recordings/` and check them: `sha256sum -c ../bench/audio/recordings.sha256`.
2. `cargo build --release -p e5-audio`
3. `target/release/e5-audio-eval prepare recordings recordings/prepared`
4. Optional, on Linux, for the two libraries:

```sh
g++ -O2 -std=c++14 -DWEBRTC_POSIX -DWEBRTC_LINUX -DWEBRTC_AUDIO_PROCESSING_ONLY_BUILD \
    $(pkg-config --cflags webrtc-audio-processing speexdsp) bench/audio/reference.cc -o reference \
    $(pkg-config --libs webrtc-audio-processing speexdsp) -lpthread
for m in speex speex-clean webrtc; do ./reference $m recordings/prepared; done
```

5. `target/release/e5-audio-eval score recordings/prepared 5 10`

To hear the result for your own recordings (16 kHz, one channel, 16 bits):
`target/release/e5-audio-eval run played.wav microphone.wav result.wav`.
