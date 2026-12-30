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
| webrtc | webrtc-audio-processing 0.3.1, an older WebRTC canceller. For comparison only |
| aec3, aec3-clean | WebRTC AEC3 from webrtc-audio-processing 2.1, without and with its noise reduction. For evaluation only |
| aec3-linear | AEC3's filter alone, without the part that turns the sound down |

Our code was written from published papers: Enzner and Vary, *Signal Processing* 86 (2006); Kuech et al., ICASSP 2014;
Ephraim and Malah, IEEE TASSP 32 (1984); Martin, IEEE TSAP 9 (2001). No code was taken from the libraries.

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
| webrtc | **29.8 (20)** | **31.8 (15)** | 21.5 (9) | -1.1 (-23) | 0.0 | 9.9 | not measured |
| aec3 | 17.8 (8) | 18.6 (13) | 15.1 (11) | -0.7 (-24) | -0.2 | 3.6 | not measured |
| aec3-clean | 23.7 (17) | 27.4 (13) | **21.7 (11)** | -0.8 (-25) | -0.4 | 10.2 | not measured |
| aec3-linear | 1.5 (0) | 13.5 (0) | 6.1 (0) | -0.5 (-24) | -0.2 | 3.8 | not measured |

Times are from a PC and say nothing about the Echo. "Full" is left out: its automatic level raises quiet remains, so its
echo figures cannot be compared. On Linux on the same PC, one at a time, aec3 needed 54 µs and aec3-clean 66 µs per 16 ms.

## Is the wake word still heard?

This matters more than decibels. "Alexa" was added to the echo of devices 5-9, and the detector in
[wake-word.md](wake-word.md) listened to each result, at the model's own cutoff. The
table shows all words together, with the worst device in brackets.

| Method | Word as loud as the echo | 10 dB quieter | 20 dB quieter |
|---|---|---|---|
| Nothing | 77 % (50) | 37 % (14) | 7 % (0) |
| Kalman | 89 % (67) | 61 % (25) | 26 % (0) |
| **KalmanClean** | 93 % (82) | **76 % (42)** | 44 % (7) |
| Full | 91 % (82) | 75 % (39) | **54 % (14)** |
| aec3 | 77 % (42) | 56 % (21) | 36 % (10) |
| aec3-clean | 74 % (39) | 51 % (17) | 31 % (10) |
| aec3-linear | 91 % (75) | 69 % (28) | 35 % (0) |
| speex-clean | **94 % (82)** | 73 % (14) | 48 % (0) |
| webrtc | 72 % (53) | 46 % (32) | 19 % (0) |

No method caused a false alarm. There were 140 words at each level, so differences of a few percent mean nothing.

## What this means

- **WebRTC, old and new, removes far more echo than ours**, from the first second. That is what a person at the other end
  of a call would notice.
- **For the wake word, ours was better.** AEC3 removes echo partly by turning everything down, and the word with it. Its filter
  alone does better, but not better than ours.
- **Ours keeps the voice best while both talk**, but the worst device still lost 10 dB. No method was good on every device.
- On the five devices used for choosing, KalmanClean gave 24.9 dB later echo and 7.5 dB clearer voice. The drop on new
  devices shows how much such figures depend on the recordings.
- The simple methods get worse than doing nothing as soon as someone speaks. They are ruled out.

**No final choice yet.** These are laptops and phones, each with an unknown delay and separate clocks. The Echo has a
playback copy on the same converter, which should be easier.

**Both are kept until they have been measured on the clock** (decided by the owner, 2026-12-30). Ours runs in the simulator
meanwhile. AEC3 must be compared again on recordings from the clock itself. It is not part of our programs: it would add
C++ code and about 1.4 MB. AEC3's licence and parts are listed in [provenance.md](provenance.md).

## Repeat it

1. Put the recordings in `recordings/` and check them: `sha256sum -c ../bench/audio/recordings.sha256`.
2. `cargo build --release -p e5-audio`
3. `target/release/e5-audio-eval prepare recordings recordings/prepared`
4. Optional, on Linux, for the older libraries:

```sh
g++ -O2 -std=c++17 -DWEBRTC_POSIX -DWEBRTC_LINUX -DWEBRTC_AUDIO_PROCESSING_ONLY_BUILD \
    $(pkg-config --cflags webrtc-audio-processing speexdsp) bench/audio/reference.cc -o reference \
    $(pkg-config --libs webrtc-audio-processing speexdsp) -lpthread
for m in speex speex-clean webrtc; do ./reference $m recordings/prepared; done
```

5. Optional, on Linux, for AEC3. Get webrtc-audio-processing 2.1 from freedesktop.org and check it
   against [provenance.md](provenance.md). `$W` is its folder, `$P` a new folder:

```sh
(cd $W && meson setup $P/build . --prefix=$P --default-library=static --buildtype=release --force-fallback-for=absl \
    && ninja -C $P/build install)
g++ -O2 -std=c++17 -DWEBRTC_POSIX -DWEBRTC_APM_DEBUG_DUMP=0 -I$P/include/webrtc-audio-processing-2 -I$W/webrtc \
    -I$W/subprojects/abseil-cpp-20240722.0 bench/audio/aec3.cc -o aec3 \
    $(find $P -name libwebrtc-audio-processing-2.a) -lrt -pthread
for m in aec3 aec3-clean aec3-linear; do ./aec3 $m recordings/prepared; done
```

6. `target/release/e5-audio-eval score recordings/prepared 5 10`
7. For the wake word: `e5-wake-eval mix`, then steps 4 and 5 on its output, then `e5-wake-eval echo`.

To hear the result for your own recordings (16 kHz, one channel, 16 bits):
`target/release/e5-audio-eval run played.wav microphone.wav result.wav`.
