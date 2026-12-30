// Runs WebRTC's AEC3 (webrtc-audio-processing 2.1) on the prepared recordings, for comparison only. The
// library is linked on the PC that runs the comparison and never shipped.
//
//   aec3 aec3|aec3-clean|aec3-linear OUT_DIRECTORY
//
// "linear" takes the signal before AEC3 suppresses what is left, "clean" adds noise reduction. See docs/audio.md for how to build it.

#include <algorithm>
#include <array>
#include <cmath>
#include <memory>
#include <optional>
#include <string>

#include <api/audio/audio_processing.h>
#include <modules/audio_processing/aec3/echo_canceller3.h>

#include "wav.h"

// The linear output has to be asked for inside the canceller as well, or the library crashes.
struct Factory : webrtc::EchoControlFactory {
  bool linear;
  explicit Factory(bool linear) : linear(linear) {}
  std::unique_ptr<webrtc::EchoControl> Create(int rate, int played, int recorded) override {
    webrtc::EchoCanceller3Config config;
    config.filter.export_linear_aec_output = linear;
    return std::make_unique<webrtc::EchoCanceller3>(config, std::nullopt, rate, played, recorded);
  }
};

static Samples Run(const Samples& ref, const Samples& mic, const std::string& what) {
  const int hop = 160;
  webrtc::AudioProcessing::Config config;
  config.echo_canceller.enabled = true;
  config.echo_canceller.mobile_mode = false;
  config.echo_canceller.export_linear_aec_output = what == "aec3-linear";
  config.high_pass_filter.enabled = true;
  config.noise_suppression.enabled = what == "aec3-clean";
  config.noise_suppression.level = webrtc::AudioProcessing::Config::NoiseSuppression::kModerate;
  webrtc::AudioProcessingBuilder builder;
  builder.SetConfig(config).SetEchoControlFactory(std::make_unique<Factory>(what == "aec3-linear"));
  auto apm = builder.Create();
  if (!apm) std::exit((std::fprintf(stderr, "cannot start\n"), 1));
  const webrtc::StreamConfig format(16000, 1);
  Samples out(mic.size() / hop * hop), unused(hop);
  for (size_t i = 0; i + hop <= mic.size(); i += hop) {
    if (apm->ProcessReverseStream(&ref[i], format, format, unused.data())) std::exit(1);
    apm->set_stream_delay_ms(10);
    if (apm->ProcessStream(&mic[i], format, format, &out[i])) std::exit(1);
    std::array<float, hop> linear;
    if (what == "aec3-linear") {
      if (!apm->GetLinearAecOutput(rtc::ArrayView<std::array<float, hop>>(&linear, 1))) std::exit(1);
      for (int j = 0; j < hop; j++) out[i + j] = std::max(-32768.f, std::min(32767.f, std::round(linear[j] * 32768.f)));
    }
  }
  return out;
}

int main(int argc, char** argv) {
  if (argc != 3) return std::fprintf(stderr, "aec3 aec3|aec3-clean|aec3-linear OUT\n"), 2;
  const std::string what = argv[1];
  return RunAll(argv[2], what, [&](const Samples& ref, const Samples& mic) { return Run(ref, mic, what); });
}
