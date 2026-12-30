// Reads and writes 16-bit, one-channel, 16 kHz WAV files for the comparison programs, and runs a method on
// every pair of recordings in OUT/in, writing to OUT/<name>.

#pragma once

#include <chrono>
#include <cstdint>
#include <cstdio>
#include <cstdlib>
#include <filesystem>
#include <string>
#include <vector>

using Samples = std::vector<int16_t>;

inline Samples Load(const std::string& path) {
  FILE* f = std::fopen(path.c_str(), "rb");
  if (!f) std::exit((std::fprintf(stderr, "cannot read %s\n", path.c_str()), 1));
  std::fseek(f, 0, SEEK_END);
  Samples s((std::ftell(f) - 44) / 2);
  std::fseek(f, 44, SEEK_SET);
  if (std::fread(s.data(), 2, s.size(), f) != s.size()) std::exit(1);
  std::fclose(f);
  return s;
}

inline void Save(const std::string& path, const Samples& s) {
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

// Runs `method(reference, microphone)` on all recordings and prints the time for each 16 ms.
template <typename Method>
int RunAll(const std::string& out, const std::string& name, Method method) {
  namespace fs = std::filesystem;
  fs::create_directories(out + "/" + name);
  double seconds = 0, sound = 0;
  for (const auto& entry : fs::directory_iterator(out + "/in")) {
    const std::string file = entry.path().filename().string(), end = "_mic.wav";
    if (file.size() <= end.size() || file.compare(file.size() - end.size(), end.size(), end) != 0) continue;
    const std::string id = file.substr(0, file.size() - end.size());
    const Samples ref = Load(out + "/in/" + id + "_ref.wav"), mic = Load(out + "/in/" + file);
    const auto start = std::chrono::steady_clock::now();
    const Samples result = method(ref, mic);
    seconds += std::chrono::duration<double>(std::chrono::steady_clock::now() - start).count();
    sound += mic.size() / 16000.0;
    Save(out + "/" + name + "/" + id + ".wav", result);
  }
  std::printf("%s: %.0f us for each 16 ms\n", name.c_str(), seconds / sound * 16000);
  return 0;
}
