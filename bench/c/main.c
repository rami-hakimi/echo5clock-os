// C part of the comparison. It does the same work as bench/rust and bench/go, step for step, and prints the
// same checksums. Plain C without intrinsics: the compiler has to find the vector instructions itself.

#define _POSIX_C_SOURCE 200809L

#include <math.h>
#include <pthread.h>
#include <stdatomic.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>

enum { BLOCK = 320, TAPS = 512, FIR = 96, IN = 1920 };
enum { SIZE = 512, HALF = 256, BINS = 257, HOP = 256, PARTS = 16 };

static uint32_t next(uint32_t* s) {
  *s ^= *s << 13;
  *s ^= *s >> 17;
  *s ^= *s << 5;
  return *s;
}

static float sample(uint32_t* s) { return (float)(next(s) >> 8) / 8388608.0f - 1.0f; }

static double now_us(void) {
  struct timespec t;
  clock_gettime(CLOCK_MONOTONIC, &t);
  return t.tv_sec * 1e6 + t.tv_nsec / 1e3;
}

static float dot(const float* restrict a, const float* restrict b, int n) {
  float lanes[8] = {0}, sum = 0;
  for (int i = 0; i < n; i += 8)
    for (int k = 0; k < 8; k++) lanes[k] += a[i + k] * b[i + k];
  for (int k = 0; k < 8; k++) sum += lanes[k];
  return sum;
}

static void decimate(const int32_t* input, float history[6][FIR + IN], const float* taps, float out[6][BLOCK]) {
  for (int c = 0; c < 6; c++) {
    float* h = history[c];
    memmove(h, h + IN, FIR * sizeof *h);
    for (int i = 0; i < IN; i++) h[FIR + i] = (float)input[i * 6 + c] * (1.0f / 2147483648.0f);
    for (int i = 0; i < BLOCK; i++) out[c][i] = dot(h + i * 6, taps, FIR);
  }
}

typedef struct {
  float weights[TAPS], history[TAPS + BLOCK];
} Canceller;

static void cancel(Canceller* c, const float* reference, const float* mic, float* restrict out) {
  memmove(c->history, c->history + BLOCK, TAPS * sizeof(float));
  memcpy(c->history + TAPS, reference, BLOCK * sizeof(float));
  for (int i = 0; i < BLOCK; i++) {
    const float* restrict x = c->history + i + 1;
    float* restrict w = c->weights;
    float error = mic[i] - dot(x, w, TAPS), step = 0.5f * error / (dot(x, x, TAPS) + 1e-3f);
    for (int k = 0; k < TAPS; k++) w[k] += step * x[k];
    out[i] = error;
  }
}

static void setup(Canceller* c, float* reference, float* mic) {
  uint32_t r = 1;
  memset(c, 0, sizeof *c);
  for (int i = 0; i < BLOCK; i++) reference[i] = sample(&r) * 0.5f;
  for (int i = 0; i < BLOCK; i++) mic[i] = i >= 8 ? reference[i - 8] * 0.3f : 0.0f;
}

// The Kalman canceller of crates/e5-audio.

typedef struct {
  float re[BINS], im[BINS];
} Spectrum;

static uint8_t order[HALF];
static float cosines[HALF], sines[HALF], join_cos[BINS], join_sin[BINS];

static void fft_tables(void) {
  const float pi = 3.14159265358979323846f;
  for (int i = 0; i < HALF; i++)
    for (int b = 0; b < 8; b++) order[i] |= (i >> b & 1) << (7 - b);
  for (int half = 1; half < HALF; half *= 2)
    for (int i = 0; i < half; i++) {
      cosines[half + i] = cosf(-pi * i / half);
      sines[half + i] = sinf(-pi * i / half);
    }
  for (int k = 0; k < BINS; k++) {
    join_cos[k] = cosf(-2.0f * pi * k / SIZE);
    join_sin[k] = sinf(-2.0f * pi * k / SIZE);
  }
}

static void fft(float* restrict re, float* restrict im) {
  for (int i = 0; i < HALF; i++) {
    int j = order[i];
    if (i < j) {
      float r = re[i], m = im[i];
      re[i] = re[j], im[i] = im[j], re[j] = r, im[j] = m;
    }
  }
  for (int half = 1; half < HALF; half *= 2) {
    const float *restrict c = cosines + half, *restrict s = sines + half;
    for (int at = 0; at < HALF; at += 2 * half) {
      float *restrict ra = re + at, *restrict rb = ra + half, *restrict ia = im + at, *restrict ib = ia + half;
      for (int i = 0; i < half; i++) {
        float r = rb[i] * c[i] - ib[i] * s[i], j = rb[i] * s[i] + ib[i] * c[i];
        rb[i] = ra[i] - r, ib[i] = ia[i] - j;
        ra[i] = ra[i] + r, ia[i] = ia[i] + j;
      }
    }
  }
}

static void forward(const float* x, Spectrum* restrict out) {
  float re[HALF], im[HALF];
  for (int i = 0; i < HALF; i++) re[i] = x[2 * i], im[i] = x[2 * i + 1];
  fft(re, im);
  for (int k = 0; k < BINS; k++) {
    int a = k % HALF, b = (HALF - k) % HALF;
    float er = 0.5f * (re[a] + re[b]), ei = 0.5f * (im[a] - im[b]);
    float or = 0.5f * (im[a] + im[b]), oi = -0.5f * (re[a] - re[b]);
    out->re[k] = er + or * join_cos[k] - oi * join_sin[k];
    out->im[k] = ei + or * join_sin[k] + oi * join_cos[k];
  }
}

static void inverse(const Spectrum* x, float* restrict out) {
  float re[HALF], im[HALF];
  for (int k = 0; k < HALF; k++) {
    int m = HALF - k;
    float er = x->re[k] + x->re[m], ei = x->im[k] - x->im[m], dr = x->re[k] - x->re[m], di = x->im[k] + x->im[m];
    float c = join_cos[k], s = -join_sin[k], or = dr * c - di * s, oi = dr * s + di * c;
    re[k] = er - oi;
    im[k] = -(ei + or);
  }
  fft(re, im);
  const float scale = 0.5f / HALF;
  for (int i = 0; i < HALF; i++) out[2 * i] = re[i] * scale, out[2 * i + 1] = -im[i] * scale;
}

typedef struct {
  float input[SIZE];
  Spectrum spectra[PARTS], weights[PARTS];
  float doubt[PARTS][BINS], other[BINS];
  int newest;
} Kalman;

static void power(const Spectrum* restrict x, float* restrict out) {
  for (int k = 0; k < BINS; k++) out[k] = x->re[k] * x->re[k] + x->im[k] * x->im[k];
}

static void kalman(Kalman* s, const float* reference, const float* mic, float* restrict out) {
  static Spectrum sum, error, step;
  static float powers[PARTS][BINS], total[BINS], gain[BINS], time[SIZE], weight[BINS];
  memmove(s->input, s->input + HOP, HOP * sizeof(float));
  memcpy(s->input + HOP, reference, HOP * sizeof(float));
  s->newest = (s->newest + PARTS - 1) % PARTS;
  forward(s->input, &s->spectra[s->newest]);
  memset(&sum, 0, sizeof sum);
  for (int p = 0; p < PARTS; p++) {
    const Spectrum *restrict x = &s->spectra[(s->newest + p) % PARTS], *restrict w = &s->weights[p];
    for (int k = 0; k < BINS; k++) {
      sum.re[k] += x->re[k] * w->re[k] - x->im[k] * w->im[k];
      sum.im[k] += x->re[k] * w->im[k] + x->im[k] * w->re[k];
    }
    power(x, powers[p]);
  }
  inverse(&sum, time);
  for (int i = 0; i < HOP; i++) out[i] = mic[i] - time[HOP + i];
  memset(time, 0, HOP * sizeof(float));
  memcpy(time + HOP, out, HOP * sizeof(float));
  forward(time, &error);
  power(&error, total);
  for (int k = 0; k < BINS; k++) {
    s->other[k] = 0.9f * s->other[k] + (1.0f - 0.9f) * total[k];
    total[k] = s->other[k] + 1e-10f;
  }
  for (int p = 0; p < PARTS; p++)
    for (int k = 0; k < BINS; k++) total[k] += powers[p][k] * s->doubt[p][k];
  const float keep = 0.97f * 0.97f;
  for (int p = 0; p < PARTS; p++) {
    const Spectrum* restrict x = &s->spectra[(s->newest + p) % PARTS];
    float* restrict doubt = s->doubt[p];
    for (int k = 0; k < BINS; k++) {
      gain[k] = doubt[k] / total[k];
      step.re[k] = gain[k] * (x->re[k] * error.re[k] + x->im[k] * error.im[k]);
      step.im[k] = gain[k] * (x->re[k] * error.im[k] - x->im[k] * error.re[k]);
    }
    inverse(&step, time);
    memset(time + HOP, 0, HOP * sizeof(float));
    forward(time, &step);
    Spectrum* restrict w = &s->weights[p];
    for (int k = 0; k < BINS; k++) w->re[k] += step.re[k], w->im[k] += step.im[k];
    power(w, weight);
    for (int k = 0; k < BINS; k++) {
      float left = 1.0f - 0.5f * gain[k] * powers[p][k];
      left = (left > 0 ? left : 0) * doubt[k];
      doubt[k] = keep * left + (1.0f - keep) * (weight[k] + 1e-3f);
    }
  }
}

// Fields decoded into separately allocated text, indexed by number.
static size_t decode(const uint8_t* m, size_t n, char** fields) {
  size_t total = 0;
  for (size_t at = 0; at + 2 <= n;) {
    size_t key = m[at], length = m[at + 1];
    if (at + 2 + length > n) break;
    free(fields[key]);
    if ((fields[key] = malloc(length + 1))) {
      memcpy(fields[key], m + at + 2, length);
      fields[key][length] = 0;
      total += length;
    }
    at += 2 + length;
  }
  return total;
}

static void drop(char** fields) {
  for (int i = 0; i < 256; i++) free(fields[i]), fields[i] = NULL;
}

static uint8_t message[32 * 26];
static atomic_int stop;

static void* make_garbage(void* unused) {
  (void)unused;
  enum { KEPT = 2000 };
  char*(*kept)[256] = calloc(KEPT + 1, sizeof *kept);
  int n = 0;
  while (kept && !atomic_load_explicit(&stop, memory_order_relaxed)) {
    decode(message, sizeof message, kept[n++]);
    if (n > KEPT)
      while (n) drop(kept[--n]);
  }
  while (kept && n) drop(kept[--n]);
  free(kept);
  return NULL;
}

static void report(const char* name, double started, double count, double check) {
  printf("%s %.3f %.4f\n", name, (now_us() - started) / count, check);
}

static int by_size(const void* a, const void* b) {
  double x = *(const double*)a, y = *(const double*)b;
  return (x > y) - (x < y);
}

int main(int argc, char** argv) {
  int rounds = argc > 1 ? atoi(argv[1]) : 1000;
  if (rounds < 1) return 2;
  uint32_t r = 7;
  static int32_t input[IN * 6];
  static float history[6][FIR + IN], out[6][BLOCK], taps[FIR];
  for (int i = 0; i < IN * 6; i++) input[i] = (int32_t)next(&r);
  for (int i = 0; i < FIR; i++) {
    float x = ((float)i - 47.5f) / 6.0f * 3.14159265358979323846f;
    taps[i] = sinf(x) / x / 6.0f;
  }
  double started = now_us(), check = 0;
  for (int i = 0; i < rounds; i++) decimate(input, history, taps, out);
  for (int c = 0; c < 6; c++)
    for (int i = 0; i < BLOCK; i++) check += fabsf(out[c][i]);
  report("decimate_us_per_20ms", started, rounds, check);

  static Canceller canceller;
  static float reference[BLOCK], mic[BLOCK], left[BLOCK];
  setup(&canceller, reference, mic);
  started = now_us();
  for (int i = 0; i < rounds; i++) cancel(&canceller, reference, mic, left);
  float sum = 0;
  for (int i = 0; i < TAPS; i++) sum += canceller.weights[i];
  report("cancel_us_per_20ms", started, rounds, sum);

  fft_tables();
  static Kalman filter;
  static float played[1024 + HOP], heard[HOP], result[HOP];
  for (int p = 0; p < PARTS; p++)
    for (int k = 0; k < BINS; k++) filter.doubt[p][k] = 0.01f;
  uint32_t noise = 5;
  double energy = 0;
  started = now_us();
  for (int i = 0; i < rounds; i++) {
    memmove(played, played + HOP, 1024 * sizeof(float));
    for (int k = 0; k < HOP; k++) played[1024 + k] = sample(&noise) * 0.2f;
    for (int k = 0; k < HOP; k++) heard[k] = played[1024 + k - 100] * 0.4f - played[1024 + k - 900] * 0.2f;
    kalman(&filter, played + 1024, heard, result);
    if (i == 20)
      for (int k = 0; k < HOP; k++) energy += (double)result[k] * result[k];
  }
  report("kalman_us_per_16ms", started, rounds, energy);

  for (int k = 0; k < 32; k++) {
    message[k * 26] = k, message[k * 26 + 1] = 24;
    for (int i = 0; i < 24; i++) message[k * 26 + 2 + i] = 'a' + (k + i) % 26;
  }
  started = now_us();
  size_t total = 0;
  static char* fields[256];
  for (int i = 0; i < rounds * 10; i++) total += decode(message, sizeof message, fields), drop(fields);
  report("decode_us_per_message", started, rounds * 10.0, (double)total / rounds);

  double* times = malloc(rounds * sizeof *times);
  pthread_t other;
  if (!times || pthread_create(&other, NULL, make_garbage, NULL)) return 1;
  setup(&canceller, reference, mic);
  for (int i = 0; i < rounds; i++) {
    double before = now_us();
    cancel(&canceller, reference, mic, left);
    times[i] = now_us() - before;
  }
  atomic_store(&stop, 1);
  pthread_join(other, NULL);
  qsort(times, rounds, sizeof *times, by_size);
  const char* names[] = {"loaded_p50_us", "loaded_p99_us", "loaded_p999_us", "loaded_max_us"};
  const double shares[] = {0.5, 0.99, 0.999, 1.0};
  for (int i = 0; i < 4; i++) printf("%s %.3f 0\n", names[i], times[(int)((rounds - 1) * shares[i])]);
  return 0;
}
