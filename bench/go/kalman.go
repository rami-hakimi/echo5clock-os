package main

import "math"

// The Kalman canceller of crates/e5-audio, for comparison with it.

const (
	size  = 512
	half  = size / 2
	bins  = half + 1
	hop   = 256
	parts = 16
)

type spectrum struct{ re, im [bins]float32 }

func (s *spectrum) power(out *[bins]float32) {
	for k := range out {
		out[k] = s.re[k]*s.re[k] + s.im[k]*s.im[k]
	}
}

type fourier struct {
	order            [half]uint8
	cos, sin         [half]float32
	joinCos, joinSin [bins]float32
}

func newFourier() *fourier {
	f := &fourier{}
	for i := range f.order {
		for b := range 8 {
			f.order[i] |= uint8(i>>b&1) << (7 - b)
		}
	}
	for h := 1; h < half; h *= 2 {
		for i := range h {
			s, c := math.Sincos(-math.Pi * float64(i) / float64(h))
			f.cos[h+i], f.sin[h+i] = float32(c), float32(s)
		}
	}
	for k := range bins {
		s, c := math.Sincos(-2 * math.Pi * float64(k) / size)
		f.joinCos[k], f.joinSin[k] = float32(c), float32(s)
	}
	return f
}

func (f *fourier) complex(re, im *[half]float32) {
	for i, o := range f.order {
		if j := int(o); i < j {
			re[i], re[j] = re[j], re[i]
			im[i], im[j] = im[j], im[i]
		}
	}
	for h := 1; h < half; h *= 2 {
		cos, sin := f.cos[h:2*h], f.sin[h:2*h]
		for at := 0; at < half; at += 2 * h {
			ra, rb := re[at:at+h], re[at+h:at+2*h]
			ia, ib := im[at:at+h], im[at+h:at+2*h]
			// Tells the compiler that the indices below are in range.
			sin, ra, rb, ia, ib := sin[:len(cos)], ra[:len(cos)], rb[:len(cos)], ia[:len(cos)], ib[:len(cos)]
			for i, c := range cos {
				r := rb[i]*c - ib[i]*sin[i]
				j := rb[i]*sin[i] + ib[i]*c
				rb[i], ib[i] = ra[i]-r, ia[i]-j
				ra[i], ia[i] = ra[i]+r, ia[i]+j
			}
		}
	}
}

func (f *fourier) forward(x *[size]float32, out *spectrum) {
	var re, im [half]float32
	for i := range half {
		re[i], im[i] = x[2*i], x[2*i+1]
	}
	f.complex(&re, &im)
	for k := range bins {
		a, b := k%half, (half-k)%half
		er, ei := 0.5*(re[a]+re[b]), 0.5*(im[a]-im[b])
		or, oi := 0.5*(im[a]+im[b]), -0.5*(re[a]-re[b])
		c, s := f.joinCos[k], f.joinSin[k]
		out.re[k] = er + or*c - oi*s
		out.im[k] = ei + or*s + oi*c
	}
}

func (f *fourier) inverse(x *spectrum, out *[size]float32) {
	var re, im [half]float32
	for k := range half {
		m := half - k
		er, ei := x.re[k]+x.re[m], x.im[k]-x.im[m]
		dr, di := x.re[k]-x.re[m], x.im[k]+x.im[m]
		c, s := f.joinCos[k], -f.joinSin[k]
		or, oi := dr*c-di*s, dr*s+di*c
		re[k], im[k] = er-oi, -(ei + or)
	}
	f.complex(&re, &im)
	const scale = 0.5 / half
	for i := range half {
		out[2*i], out[2*i+1] = re[i]*scale, -im[i]*scale
	}
}

type kalman struct {
	fft              *fourier
	input            [size]float32
	spectra, weights [parts]spectrum
	doubt            [parts][bins]float32
	other            [bins]float32
	newest           int
	// Working space, kept so that nothing is allocated per block.
	powers [parts][bins]float32
}

func newKalman() *kalman {
	f := &kalman{fft: newFourier()}
	for p := range f.doubt {
		for k := range f.doubt[p] {
			f.doubt[p][k] = 0.01
		}
	}
	return f
}

func (f *kalman) process(reference, mic, out *[hop]float32) {
	copy(f.input[:hop], f.input[hop:])
	copy(f.input[hop:], reference[:])
	f.newest = (f.newest + parts - 1) % parts
	f.fft.forward(&f.input, &f.spectra[f.newest])
	var sum, failure, step spectrum
	for p := range parts {
		x, w := &f.spectra[(f.newest+p)%parts], &f.weights[p]
		for k := range bins {
			sum.re[k] += x.re[k]*w.re[k] - x.im[k]*w.im[k]
			sum.im[k] += x.re[k]*w.im[k] + x.im[k]*w.re[k]
		}
		x.power(&f.powers[p])
	}
	var time [size]float32
	f.fft.inverse(&sum, &time)
	for i := range out {
		out[i] = mic[i] - time[hop+i]
	}
	clear(time[:hop])
	copy(time[hop:], out[:])
	f.fft.forward(&time, &failure)
	var total, gain, weight [bins]float32
	failure.power(&total)
	const smooth = float32(0.9)
	for k := range bins {
		f.other[k] = smooth*f.other[k] + (1-smooth)*total[k]
		total[k] = f.other[k] + 1e-10
	}
	for p := range parts {
		x, doubt := &f.powers[p], &f.doubt[p]
		for k := range bins {
			total[k] += x[k] * doubt[k]
		}
	}
	const keep = float32(0.97) * float32(0.97)
	for p := range parts {
		x, w, doubt := &f.spectra[(f.newest+p)%parts], &f.weights[p], &f.doubt[p]
		for k := range bins {
			gain[k] = doubt[k] / total[k]
			step.re[k] = gain[k] * (x.re[k]*failure.re[k] + x.im[k]*failure.im[k])
			step.im[k] = gain[k] * (x.re[k]*failure.im[k] - x.im[k]*failure.re[k])
		}
		f.fft.inverse(&step, &time)
		clear(time[hop:])
		f.fft.forward(&time, &step)
		for k := range bins {
			w.re[k] += step.re[k]
			w.im[k] += step.im[k]
		}
		w.power(&weight)
		for k := range bins {
			left := max(1-0.5*gain[k]*f.powers[p][k], 0) * doubt[k]
			doubt[k] = keep*left + (1-keep)*(weight[k]+1e-3)
		}
	}
}
