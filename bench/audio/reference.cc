// Runs two established libraries on the prepared recordings, for comparison only. Neither is part of this
// project: they are linked on the PC that runs the comparison and never shipped.
//
//   reference speex|speex-clean|webrtc OUT_DIRECTORY
//
// See docs/audio.md for how to build it.

#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <memory>
#include <string>
#include <vector>

#include <speex/speex_echo.h>
#include <speex/speex_preprocess.h>
#include <webrtc/modules/audio_processing/include/audio_processing.h>
#include <webrtc/modules/interface/module_common_types.h>

using Samples = std::vector<int16_t>;

static Samples Load(const std::string& path) {
  FILE* f = std::fopen(path.c_str(), "rb");
  if (!f) std::exit((std::fprintf(stderr, "cannot read %s\n", path.c_str()), 1));
  std::fseek(f, 0, SEEK_END);
  Samples s((std::ftell(f) - 44) / 2);
  std::fseek(f, 44, SEEK_SET);
  if (std::fread(s.data(), 2, s.size(), f) != s.size()) std::exit(1);
  std::fclose(f);
  return s;
}

static void Save(const std::string& path, const Samples& s) {
  FILE* f = std::fopen(path.c_str(), "wb");
  if (!f) std::exit((std::fprintf(stderr, "cannot write %s\n", path.c_str()), 1));
  const uint32_t bytes = s.size() * 2, head[] = {36 + bytes, 16, 16000, 32000};
  const uint16_t kind[] = {1, 1}, size[] = {2, 16};
  std::fwrite("RIFF", 1, 4, f);
  std::fwrite(&head[0], 4, 1, f);
  std::fwrite("WAVEfmt ", 1, 8, f);
  std::fwrite(&head[1], 4, 1, f);
  std::fwrite(kind, 2, 2, f);
  std::fwrite(&head[2], 4, 2, f);
  std::fwrite(size, 2, 2, f);
  std::fwrite("data", 1, 4, f);
  std::fwrite(&bytes, 4, 1, f);
  std::fwrite(s.data(), 2, s.size(), f);
  std::fclose(f);
}

static Samples Speex(const Samples& ref, const Samples& mic, bool clean) {
  const int hop = 256;
  int rate = 16000;
  SpeexEchoState* echo = speex_echo_state_init(hop, 4096);
  speex_echo_ctl(echo, SPEEX_ECHO_SET_SAMPLING_RATE, &rate);
  SpeexPreprocessState* pre = speex_preprocess_state_init(hop, rate);
  speex_preprocess_ctl(pre, SPEEX_PREPROCESS_SET_ECHO_STATE, echo);
  Samples out(mic.size() / hop * hop);
  for (size_t i = 0; i + hop <= mic.size(); i += hop) {
    speex_echo_cancellation(echo, &mic[i], &ref[i], &out[i]);
    if (clean) speex_preprocess_run(pre, &out[i]);
  }
  speex_preprocess_state_destroy(pre);
  speex_echo_state_destroy(echo);
  return out;
}

static Samples Webrtc(const Samples& ref, const Samples& mic) {
  const int hop = 160;
  webrtc::Config config;
  config.Set<webrtc::ExtendedFilter>(new webrtc::ExtendedFilter(true));
  std::unique_ptr<webrtc::AudioProcessing> apm(webrtc::AudioProcessing::Create(config));
  apm->high_pass_filter()->Enable(true);
  apm->echo_cancellation()->Enable(true);
  apm->echo_cancellation()->enable_drift_compensation(false);
  apm->noise_suppression()->Enable(true);
  apm->noise_suppression()->set_level(webrtc::NoiseSuppression::kModerate);
  Samples out(mic.size() / hop * hop);
  webrtc::AudioFrame frame;
  auto load = [&](const Samples& s, size_t i) {
    frame.UpdateFrame(0, 0, &s[i], hop, 16000, webrtc::AudioFrame::kNormalSpeech, webrtc::AudioFrame::kVadUnknown, 1);
  };
  for (size_t i = 0; i + hop <= mic.size(); i += hop) {
    load(ref, i);
    if (apm->ProcessReverseStream(&frame)) std::exit((std::fprintf(stderr, "reverse failed\n"), 1));
    load(mic, i);
    apm->set_stream_delay_ms(10);
    if (apm->ProcessStream(&frame)) std::exit((std::fprintf(stderr, "stream failed\n"), 1));
    std::copy(frame.data_, frame.data_ + hop, &out[i]);
  }
  return out;
}

int main(int argc, char** argv) {
  if (argc != 3) return std::fprintf(stderr, "reference speex|speex-clean|webrtc OUT\n"), 2;
  const std::string what = argv[1], out = argv[2];
  for (int i = 0;; i++) {
    const std::string first = out + "/in/" + std::to_string(i) + "_far_mic.wav";
    if (FILE* f = std::fopen(first.c_str(), "rb")) std::fclose(f); else break;
    for (const char* name : {"far", "moved", "near", "both"}) {
      const std::string id = std::to_string(i) + "_" + name;
      const Samples ref = Load(out + "/in/" + id + "_ref.wav"), mic = Load(out + "/in/" + id + "_mic.wav");
      Save(out + "/" + what + "/" + id + ".wav", what == "webrtc" ? Webrtc(ref, mic) : Speex(ref, mic, what == "speex-clean"));
    }
  }
}
