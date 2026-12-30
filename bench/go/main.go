// Go part of the comparison. See bench/rust/src/main.rs, which does the same work.
package main

import (
	"fmt"
	"math"
	"os"
	"slices"
	"strconv"
	"sync"
	"sync/atomic"
	"time"
)

const (
	block = 320 // 20 ms at 16 kHz
	taps  = 512
	fir   = 96
)

type random uint32

func (r *random) next() uint32 {
	x := uint32(*r)
	x ^= x << 13
	x ^= x >> 17
	x ^= x << 5
	*r = random(x)
	return x
}

func (r *random) sample() float32 { return float32(r.next()>>8)/8388608.0 - 1.0 }

// dot is a sum of products in eight lanes. Both languages use this same shape.
func dot(a, b []float32) float32 {
	var l0, l1, l2, l3, l4, l5, l6, l7 float32
	b = b[:len(a)]
	for len(a) >= 8 && len(b) >= 8 {
		l0 += a[0] * b[0]
		l1 += a[1] * b[1]
		l2 += a[2] * b[2]
		l3 += a[3] * b[3]
		l4 += a[4] * b[4]
		l5 += a[5] * b[5]
		l6 += a[6] * b[6]
		l7 += a[7] * b[7]
		a, b = a[8:], b[8:]
	}
	return l0 + l1 + l2 + l3 + l4 + l5 + l6 + l7
}

// decimate takes six channels at 96 kHz to 16 kHz, 20 ms at a time.
func decimate(input []int32, history *[6][fir + 1920]float32, t *[fir]float32, out *[6][block]float32) {
	for c := range history {
		h := &history[c]
		copy(h[:], h[1920:])
		for i, at := fir, c; at < len(input); i, at = i+1, at+6 {
			h[i] = float32(input[at]) * (1.0 / 2147483648.0)
		}
		for i := range out[c] {
			out[c][i] = dot(h[i*6:i*6+fir], t[:])
		}
	}
}

// canceller is a normalised least-mean-squares echo canceller.
type canceller struct {
	weights [taps]float32
	history [taps + block]float32
}

func (c *canceller) block(reference, mic, out *[block]float32) {
	copy(c.history[:], c.history[block:])
	copy(c.history[taps:], reference[:])
	for i := range out {
		x := c.history[i+1 : i+1+taps]
		e := mic[i] - dot(x, c.weights[:])
		step := 0.5 * e / (dot(x, x) + 1e-3)
		for j := range c.weights {
			c.weights[j] += step * x[j]
		}
		out[i] = e
	}
}

func setup() (*canceller, *[block]float32, *[block]float32, *[block]float32) {
	r := random(1)
	var reference, mic, out [block]float32
	for i := range reference {
		reference[i] = r.sample() * 0.5
	}
	for i := 8; i < block; i++ {
		mic[i] = reference[i-8] * 0.3
	}
	return &canceller{}, &reference, &mic, &out
}

// decode reads length-prefixed fields, as a network message would have, into owned values.
func decode(message []byte) map[uint32]string {
	fields := make(map[uint32]string)
	for at := 0; at+2 <= len(message); {
		key, length := uint32(message[at]), int(message[at+1])
		if at+2+length > len(message) {
			break
		}
		fields[key] = string(message[at+2 : at+2+length])
		at += 2 + length
	}
	return fields
}

func message() []byte {
	var m []byte
	for k := range 32 {
		m = append(m, byte(k), 24)
		for i := range 24 {
			m = append(m, byte('a'+(k+i)%26))
		}
	}
	return m
}

func report(name string, started time.Time, count int, checksum float64) {
	fmt.Printf("%s %.3f %.4f\n", name, time.Since(started).Seconds()*1e6/float64(count), checksum)
}

func main() {
	rounds := 1000
	if len(os.Args) > 1 {
		if n, err := strconv.Atoi(os.Args[1]); err == nil && n > 0 {
			rounds = n
		}
	}

	r := random(7)
	input := make([]int32, 1920*6)
	for i := range input {
		input[i] = int32(r.next())
	}
	var t [fir]float32
	for i := range t {
		x := (float32(i) - 47.5) / 6.0 * math.Pi
		t[i] = float32(math.Sin(float64(x))) / x / 6.0
	}
	var history [6][fir + 1920]float32
	var out [6][block]float32
	started := time.Now()
	for range rounds {
		decimate(input, &history, &t, &out)
	}
	elapsed := started
	sum := 0.0
	for c := range out {
		for _, v := range out[c] {
			sum += math.Abs(float64(v))
		}
	}
	report("decimate_us_per_20ms", elapsed, rounds, sum)

	c, reference, mic, left := setup()
	started = time.Now()
	for range rounds {
		c.block(reference, mic, left)
	}
	var weights float32
	for _, w := range c.weights {
		weights += w
	}
	report("cancel_us_per_20ms", started, rounds, float64(weights))

	filter, noise := newKalman(), random(5)
	var played [1024 + hop]float32
	var heard, result [hop]float32
	energy := 0.0
	started = time.Now()
	for i := range rounds {
		copy(played[:], played[hop:])
		for k := range hop {
			played[1024+k] = noise.sample() * 0.2
		}
		for k := range heard {
			heard[k] = played[1024+k-100]*0.4 - played[1024+k-900]*0.2
		}
		filter.process((*[hop]float32)(played[1024:]), &heard, &result)
		if i == 20 {
			for _, v := range result {
				energy += float64(v) * float64(v)
			}
		}
	}
	report("kalman_us_per_16ms", started, rounds, energy)

	text := message()
	started = time.Now()
	total := 0
	for range rounds * 10 {
		for _, v := range decode(text) {
			total += len(v)
		}
	}
	report("decode_us_per_message", started, rounds*10, float64(total)/float64(rounds))

	// Audio blocks timed one by one while another goroutine makes and drops many small objects.
	var stop atomic.Bool
	var wait sync.WaitGroup
	wait.Add(1)
	go func() {
		defer wait.Done()
		var kept []map[uint32]string
		for !stop.Load() {
			kept = append(kept, decode(text))
			if len(kept) > 2000 {
				clear(kept)
				kept = kept[:0]
			}
		}
	}()
	c, reference, mic, left = setup()
	times := make([]float64, 0, rounds)
	for range rounds {
		started := time.Now()
		c.block(reference, mic, left)
		times = append(times, time.Since(started).Seconds()*1e6)
	}
	stop.Store(true)
	wait.Wait()
	slices.Sort(times)
	for _, q := range []struct {
		name  string
		share float64
	}{{"loaded_p50_us", 0.5}, {"loaded_p99_us", 0.99}, {"loaded_p999_us", 0.999}, {"loaded_max_us", 1.0}} {
		fmt.Printf("%s %.3f 0\n", q.name, times[int(float64(len(times)-1)*q.share)])
	}
}
