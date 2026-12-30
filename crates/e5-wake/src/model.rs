//! Loads a microWakeWord model file.
//!
//! The file is not trusted. Every size, position and setting is checked here, so that running the model
//! cannot fail afterwards. Field and operation numbers are facts of the TensorFlow Lite file format.

use crate::Refused;
use crate::features::BANDS;
use crate::flat::At;
use crate::net::{Layer, MOST_CHANNELS, Step, Window};

const MOST_BYTES: usize = 1024 * 1024;
const MOST_ITEMS: usize = 1024;
/// Multiplications in one run. The official models need about 40,000.
const MOST_WORK: usize = 4_000_000;

/// Operations, by their number in the file format.
mod op {
    pub const JOIN: i32 = 2;
    pub const CONVOLVE: i32 = 3;
    pub const CONVOLVE_CHANNELS: i32 = 4;
    pub const DENSE: i32 = 9;
    pub const LOGISTIC: i32 = 14;
    pub const RESHAPE: i32 = 22;
    pub const SLICE: i32 = 45;
    pub const SPLIT: i32 = 102;
    pub const QUANTIZE: i32 = 114;
    pub const CALL_ONCE: i32 = 129;
    pub const VARIABLE: i32 = 142;
    pub const READ: i32 = 143;
    pub const ASSIGN: i32 = 144;
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Kind {
    Signed,
    Unsigned,
    Int,
    Variable,
}

struct Tensor<'a> {
    shape: Vec<usize>,
    kind: Kind,
    scale: Vec<f32>,
    zero: i32,
    fixed: &'a [u8],
    slot: usize,
}

impl Tensor<'_> {
    fn size(&self) -> usize {
        self.shape.iter().product()
    }

    fn ints(&self) -> Result<Vec<i32>, Refused> {
        if self.kind != Kind::Int || self.fixed.len() != self.size() * 4 {
            return Err(Refused::new("expected fixed numbers"));
        }
        Ok(self.fixed.as_chunks::<4>().0.iter().map(|b| i32::from_le_bytes(*b)).collect())
    }

    fn weights(&self) -> Result<Vec<i8>, Refused> {
        if self.kind != Kind::Signed || self.fixed.len() != self.size() || self.zero != 0 || self.scale.is_empty() {
            return Err(Refused::new("expected weights"));
        }
        Ok(self.fixed.iter().map(|b| *b as i8).collect())
    }

    /// A value that changes while running, with one scale.
    fn live(&self) -> Result<&Self, Refused> {
        let ok = matches!(self.kind, Kind::Signed | Kind::Unsigned) && self.fixed.is_empty() && self.scale.len() == 1;
        if ok { Ok(self) } else { Err(Refused::new("unexpected kind of value")) }
    }

    fn same_scale(&self, other: &Self) -> Result<(), Refused> {
        let same = self.kind == other.kind && self.scale == other.scale && self.zero == other.zero;
        if same { Ok(()) } else { Err(Refused::new("scales differ")) }
    }
}

/// A loaded model with its memory.
#[derive(Clone, Debug)]
pub struct Model {
    steps: Vec<Step>,
    slots: Vec<Vec<i8>>,
    start: Vec<Vec<i8>>,
    input: usize,
    rows: usize,
    scale: f32,
    zero: i32,
    output: usize,
    out_scale: f32,
    out_zero: i32,
    out_unsigned: bool,
}

struct Loader<'a> {
    tensors: Vec<Tensor<'a>>,
    slots: Vec<Vec<i8>>,
    /// Memory that lasts from run to run: name and slot, once its size is known.
    variables: Vec<(&'a [u8], Option<usize>)>,
    /// Which variable a tensor stands for.
    handles: Vec<Option<usize>>,
    steps: Vec<Step>,
    work: usize,
}

fn ensure(ok: bool, why: &str) -> Result<(), Refused> {
    if ok { Ok(()) } else { Err(Refused::new(why)) }
}

fn read_tensors<'a>(graph: At<'a>, buffers: &[At<'a>], slots: &mut Vec<Vec<i8>>) -> Result<Vec<Tensor<'a>>, Refused> {
    let list = graph.tables(0)?;
    ensure(list.len() <= MOST_ITEMS, "too many values")?;
    let mut tensors = Vec::new();
    for t in list {
        let shape: Vec<usize> = t
            .ints(0)?
            .into_iter()
            .map(|d| usize::try_from(d).ok().filter(|d| (1..=MOST_BYTES).contains(d)))
            .collect::<Option<_>>()
            .ok_or_else(|| Refused::new("unusable shape"))?;
        let size = shape.iter().try_fold(1usize, |n, d| n.checked_mul(*d)).filter(|n| *n <= MOST_BYTES);
        ensure(shape.len() <= 4 && size.is_some(), "a value is too large")?;
        let kind = match t.byte(1, 0)? {
            9 => Kind::Signed,
            3 => Kind::Unsigned,
            2 => Kind::Int,
            13 => Kind::Variable,
            other => return Err(Refused::new(format!("value type {other}"))),
        };
        let fixed = buffers.get(t.int(2, 0)? as usize).ok_or_else(|| Refused::new("missing content"))?.raw(0)?;
        let (mut scale, mut zeros) = (Vec::new(), Vec::new());
        if let Some(q) = t.table(4)? {
            (scale, zeros) = (q.floats(2)?, q.longs(3)?);
        }
        let zero = zeros.first().copied().unwrap_or(0);
        let range = if kind == Kind::Unsigned { 0..=255 } else { -128..=127 };
        ensure(range.contains(&zero) && zeros.iter().all(|z| *z == zero), "unusable zero point")?;
        ensure(scale.iter().all(|s| s.is_finite() && *s > 0.0 && *s < 1e6), "unusable scale")?;
        let slot = slots.len();
        let live = fixed.is_empty() && matches!(kind, Kind::Signed | Kind::Unsigned);
        slots.push(if live { vec![zero as i8; size.unwrap_or(0)] } else { Vec::new() });
        ensure(slots.iter().map(Vec::len).sum::<usize>() <= MOST_BYTES, "needs too much memory")?;
        tensors.push(Tensor { shape, kind, scale, zero: zero as i32, fixed, slot });
    }
    Ok(tensors)
}

impl<'a> Loader<'a> {
    fn tensor(&self, index: i32) -> Result<&Tensor<'a>, Refused> {
        usize::try_from(index).ok().and_then(|i| self.tensors.get(i)).ok_or_else(|| Refused::new("missing value"))
    }

    fn handle(&self, index: i32) -> Result<usize, Refused> {
        self.tensor(index)?;
        self.handles[index as usize].ok_or_else(|| Refused::new("unknown memory"))
    }

    fn copy(&mut self, from: usize, to: usize, length: usize) {
        self.steps.push(Step::Copy { from, to, count: 1, length, from_at: (0, 0), to_at: (0, 0) });
    }

    /// Splits a shape at an axis: how often it repeats, its length, and what one position holds.
    fn around(shape: &[usize], axis: usize) -> (usize, usize, usize) {
        (shape[..axis].iter().product(), shape[axis], shape[axis + 1..].iter().product())
    }

    fn axis(axis: i32, shape: &[usize]) -> Result<usize, Refused> {
        let wrapped = if axis < 0 { axis.checked_add(shape.len() as i32) } else { Some(axis) };
        wrapped
            .and_then(|a| usize::try_from(a).ok())
            .filter(|a| *a < shape.len())
            .ok_or_else(|| Refused::new("unusable axis"))
    }

    fn same_but(a: &[usize], b: &[usize], axis: usize) -> bool {
        a.len() == b.len() && a.iter().zip(b).enumerate().all(|(i, (a, b))| i == axis || a == b)
    }

    fn layer(&self, parts: &[i32], outputs: usize, inputs: usize, relu: u8) -> Result<Layer, Refused> {
        let &[x, w, b, y] = parts else { return Err(Refused::new("a layer needs a bias")) };
        let (x, w, b, y) = (self.tensor(x)?.live()?, self.tensor(w)?, self.tensor(b)?, self.tensor(y)?.live()?);
        ensure(x.kind == Kind::Signed && y.kind == Kind::Signed, "unexpected kind of value")?;
        ensure(relu <= 1, "unknown activation")?;
        // Keeps the largest possible sum within 32 bits.
        ensure(inputs <= 60_000, "a layer is too large")?;
        let (weights, bias) = (w.weights()?, b.ints()?);
        ensure(bias.len() == outputs, "bias does not fit")?;
        ensure(w.scale.len() == 1 || w.scale.len() == outputs, "scales do not fit")?;
        let scale = |o: usize| f64::from(w.scale[o % w.scale.len()]) * f64::from(x.scale[0]) / f64::from(y.scale[0]);
        // Weights lie output by output, or channel next to channel.
        let sum = |o: usize| -> i64 {
            let own: Box<dyn Iterator<Item = &i8>> = if weights.len() == outputs * inputs && w.shape[0] == outputs {
                Box::new(weights[o * inputs..(o + 1) * inputs].iter())
            } else {
                Box::new(weights.iter().skip(o).step_by(outputs))
            };
            own.map(|w| i64::from(*w)).sum()
        };
        let bias = (0..outputs)
            .map(|o| i32::try_from(i64::from(bias[o]) - i64::from(x.zero) * sum(o)))
            .collect::<Result<_, _>>()
            .map_err(|_| Refused::new("bias too large"))?;
        Ok(Layer {
            bias,
            scale: (0..outputs).map(scale).collect(),
            zero: y.zero,
            lowest: if relu == 1 { y.zero } else { -128 },
            weights,
        })
    }

    /// Checks a sliding layer and returns where it looks. All these models are one value wide.
    fn window(&self, x: i32, y: i32, height: usize, stride: i32, same: bool) -> Result<Window, Refused> {
        let (x, y) = (self.tensor(x)?, self.tensor(y)?);
        let (&[1, rows, 1, channels], &[1, out_rows, 1, _]) = (&x.shape[..], &y.shape[..]) else {
            return Err(Refused::new("unexpected shape"));
        };
        let stride = usize::try_from(stride).ok().filter(|s| *s > 0).ok_or_else(|| Refused::new("bad stride"))?;
        ensure(!same || (height == 1 && stride == 1), "padding is not supported")?;
        ensure(rows >= height && (rows - height) / stride + 1 == out_rows, "shapes do not fit")?;
        Ok(Window { rows: out_rows, channels, height, stride })
    }

    fn table(&self, from: i32, to: i32, change: impl Fn(f64) -> f64) -> Result<Step, Refused> {
        let (x, y) = (self.tensor(from)?.live()?, self.tensor(to)?.live()?);
        ensure(x.size() == y.size() && from != to, "shapes do not fit")?;
        let table = std::array::from_fn(|i| {
            let raw = if x.kind == Kind::Unsigned { i as i32 } else { i32::from(i as u8 as i8) };
            let value = change(f64::from(raw - x.zero) * f64::from(x.scale[0]));
            let out = (value / f64::from(y.scale[0])).round() as i32;
            let out = out.saturating_add(y.zero);
            if y.kind == Kind::Unsigned { out.clamp(0, 255) as u8 as i8 } else { out.clamp(-128, 127) as i8 }
        });
        Ok(Step::Table { from: x.slot, to: y.slot, table: Box::new(table) })
    }

    fn operation(&mut self, code: i32, node: At<'a>) -> Result<(), Refused> {
        let (inputs, outputs) = (node.ints(1)?, node.ints(2)?);
        ensure(inputs.len() <= 8 && outputs.len() <= 8, "too many parts")?;
        let options = node.table(4)?;
        let byte = |n, default| options.map_or(Ok(default), |o| o.byte(n, default));
        let int = |n, default| options.map_or(Ok(default), |o| o.int(n, default));
        match (code, &inputs[..], &outputs[..]) {
            (op::VARIABLE, [], &[to]) => {
                self.tensor(to)?;
                let name = options.ok_or_else(|| Refused::new("memory without a name"))?.raw(1)?;
                let known = self.variables.iter().position(|v| v.0 == name);
                self.handles[to as usize] = Some(known.unwrap_or_else(|| {
                    self.variables.push((name, None));
                    self.variables.len() - 1
                }));
            }
            (op::READ, &[from], &[to]) => {
                let (variable, y) = (self.handle(from)?, self.tensor(to)?.live()?);
                let (slot, size) = (y.slot, y.size());
                let memory = self.variables[variable].1.ok_or_else(|| Refused::new("memory without a start"))?;
                ensure(self.slots[memory].len() == size, "memory has another size")?;
                self.copy(memory, slot, size);
            }
            (op::ASSIGN, &[to, from], []) => {
                let (variable, x) = (self.handle(to)?, self.tensor(from)?.live()?);
                let (slot, size) = (x.slot, x.size());
                let memory = self.variables[variable].1.ok_or_else(|| Refused::new("memory without a start"))?;
                ensure(self.slots[memory].len() == size, "memory has another size")?;
                self.copy(slot, memory, size);
            }
            (op::RESHAPE, &[from, ..], &[to]) => {
                let (x, y) = (self.tensor(from)?.live()?, self.tensor(to)?.live()?);
                x.same_scale(y)?;
                ensure(x.size() == y.size() && x.slot != y.slot, "shapes do not fit")?;
                let (a, b, size) = (x.slot, y.slot, x.size());
                self.copy(a, b, size);
            }
            (op::JOIN, parts, &[to]) => {
                ensure(byte(1, 0)? == 0, "unknown activation")?;
                let y = self.tensor(to)?.live()?;
                let axis = Self::axis(int(0, 0)?, &y.shape)?;
                let (count, total, inner) = Self::around(&y.shape, axis);
                let (mut at, mut steps) = (0, Vec::new());
                for part in parts {
                    let x = self.tensor(*part)?.live()?;
                    x.same_scale(y)?;
                    ensure(Self::same_but(&x.shape, &y.shape, axis) && x.slot != y.slot, "shapes do not fit")?;
                    let length = x.shape[axis] * inner;
                    let to_at = (at, total * inner);
                    steps.push(Step::Copy { from: x.slot, to: y.slot, count, length, from_at: (0, length), to_at });
                    at += length;
                }
                ensure(at == total * inner, "shapes do not fit")?;
                self.steps.extend(steps);
            }
            (op::SPLIT, &[from, sizes, axis], parts) => {
                let x = self.tensor(from)?.live()?;
                let axis = self.tensor(axis)?.ints()?;
                let axis = Self::axis(*axis.first().ok_or_else(|| Refused::new("no axis"))?, &x.shape)?;
                let (count, total, inner) = Self::around(&x.shape, axis);
                let sizes = self.tensor(sizes)?.ints()?;
                ensure(sizes.len() == parts.len(), "shapes do not fit")?;
                let (mut at, mut steps) = (0, Vec::new());
                for (part, size) in parts.iter().zip(sizes) {
                    let y = self.tensor(*part)?.live()?;
                    x.same_scale(y)?;
                    ensure(Self::same_but(&x.shape, &y.shape, axis) && x.slot != y.slot, "shapes do not fit")?;
                    ensure(usize::try_from(size) == Ok(y.shape[axis]), "shapes do not fit")?;
                    let length = y.shape[axis] * inner;
                    let from_at = (at, total * inner);
                    steps.push(Step::Copy { from: x.slot, to: y.slot, count, length, from_at, to_at: (0, length) });
                    at += length;
                }
                ensure(at == total * inner, "shapes do not fit")?;
                self.steps.extend(steps);
            }
            (op::SLICE, &[from, begin, end, stride], &[to]) => {
                let step = self.slice(from, [begin, end, stride], to, [int(0, 0)?, int(1, 0)?])?;
                ensure(int(2, 0)? == 0 && int(3, 0)? == 0 && int(4, 0)? == 0 && byte(5, 0)? == 0, "unknown slice")?;
                self.steps.push(step);
            }
            (op::CONVOLVE, &[x, w, b], &[y]) => {
                let &[outputs, height, 1, channels] = &self.tensor(w)?.shape[..] else {
                    return Err(Refused::new("unexpected shape"));
                };
                ensure(int(4, 1)? == 1 && int(5, 1)? == 1, "dilation is not supported")?;
                let window = self.window(x, y, height, int(2, 0)?, byte(0, 0)? == 0)?;
                ensure(window.channels == channels && self.tensor(y)?.shape[3] == outputs, "shapes do not fit")?;
                let layer = self.layer(&[x, w, b, y], outputs, height * channels, byte(3, 0)?)?;
                self.work += window.rows * layer.weights.len();
                self.steps.push(Step::Dense { from: self.tensor(x)?.slot, to: self.tensor(y)?.slot, window, layer });
            }
            (op::CONVOLVE_CHANNELS, &[x, w, b], &[y]) => {
                let &[1, height, 1, channels] = &self.tensor(w)?.shape[..] else {
                    return Err(Refused::new("unexpected shape"));
                };
                ensure(int(5, 1)? == 1 && int(6, 1)? == 1 && int(3, 0)? == 1, "dilation is not supported")?;
                let window = self.window(x, y, height, int(2, 0)?, byte(0, 0)? == 0)?;
                ensure(window.channels == channels && self.tensor(y)?.shape[3] == channels, "shapes do not fit")?;
                ensure(channels <= MOST_CHANNELS, "too many channels")?;
                let layer = self.layer(&[x, w, b, y], channels, height, byte(4, 0)?)?;
                self.work += window.rows * layer.weights.len();
                self.steps.push(Step::Channels { from: self.tensor(x)?.slot, to: self.tensor(y)?.slot, window, layer });
            }
            (op::DENSE, &[x, w, b], &[y]) => {
                ensure(byte(1, 0)? == 0, "unknown order of weights")?;
                let &[outputs, channels] = &self.tensor(w)?.shape[..] else {
                    return Err(Refused::new("unexpected shape"));
                };
                ensure(self.tensor(x)?.size() == channels && self.tensor(y)?.size() == outputs, "shapes do not fit")?;
                let window = Window { rows: 1, channels, height: 1, stride: 1 };
                let layer = self.layer(&[x, w, b, y], outputs, channels, byte(0, 0)?)?;
                self.work += layer.weights.len();
                self.steps.push(Step::Dense { from: self.tensor(x)?.slot, to: self.tensor(y)?.slot, window, layer });
            }
            (op::LOGISTIC, &[x], &[y]) => {
                let step = self.table(x, y, |v| 1.0 / (1.0 + (-v).exp()))?;
                self.steps.push(step);
            }
            (op::QUANTIZE, &[x], &[y]) => {
                let step = self.table(x, y, |v| v)?;
                self.steps.push(step);
            }
            // Handled before everything else.
            (op::CALL_ONCE, [], []) => {}
            _ => return Err(Refused::new(format!("operation {code}"))),
        }
        ensure(self.steps.len() <= MOST_ITEMS && self.work <= MOST_WORK, "too much work")
    }

    /// A piece along one axis; every other axis must be taken whole.
    fn slice(&self, from: i32, ranges: [i32; 3], to: i32, masks: [i32; 2]) -> Result<Step, Refused> {
        let (x, y) = (self.tensor(from)?.live()?, self.tensor(to)?.live()?);
        x.same_scale(y)?;
        let [begin, end, stride] = ranges.map(|r| self.tensor(r)?.ints());
        let (begin, end, stride) = (begin?, end?, stride?);
        let dims = x.shape.len();
        ensure([&begin, &end, &stride].iter().all(|r| r.len() == dims) && y.shape.len() == dims, "unknown slice")?;
        ensure(stride.iter().all(|s| *s == 1), "unknown slice")?;
        let mut cut = None;
        for axis in 0..dims {
            let size = x.shape[axis] as i32;
            let place = |v: i32| if v < 0 { v.saturating_add(size) } else { v }.clamp(0, size);
            let first = if masks[0] >> axis & 1 == 1 { 0 } else { place(begin[axis]) };
            let last = if masks[1] >> axis & 1 == 1 { size } else { place(end[axis]) };
            ensure(last > first && y.shape[axis] == (last - first) as usize, "shapes do not fit")?;
            if (first, last) != (0, size) {
                ensure(cut.is_none(), "unknown slice")?;
                cut = Some((axis, first as usize));
            }
        }
        ensure(x.slot != y.slot, "unknown slice")?;
        let (axis, first) = cut.unwrap_or((0, 0));
        let (count, total, inner) = Self::around(&x.shape, axis);
        let length = y.shape[axis] * inner;
        let from_at = (first * inner, total * inner);
        Ok(Step::Copy { from: x.slot, to: y.slot, count, length, from_at, to_at: (0, length) })
    }

    /// Reads the part of the model that fills its memory for the first time.
    fn beginnings(&mut self, graph: At<'a>, codes: &[i32], buffers: &[At<'a>]) -> Result<(), Refused> {
        let mut unused = Vec::new();
        let tensors = read_tensors(graph, buffers, &mut unused)?;
        let mut names: Vec<Option<&[u8]>> = vec![None; tensors.len()];
        for node in graph.tables(3)? {
            let code = codes.get(node.int(0, 0)? as usize).copied().unwrap_or(-1);
            match (code, &node.ints(1)?[..], &node.ints(2)?[..]) {
                (op::VARIABLE, [], &[to]) => {
                    let name = node.table(4)?.ok_or_else(|| Refused::new("memory without a name"))?.raw(1)?;
                    *names.get_mut(to as usize).ok_or_else(|| Refused::new("missing value"))? = Some(name);
                }
                (op::ASSIGN, &[to, from], []) => {
                    let name = names.get(to as usize).copied().flatten().ok_or_else(|| Refused::new("memory"))?;
                    let value = tensors.get(from as usize).ok_or_else(|| Refused::new("missing value"))?;
                    ensure(value.kind == Kind::Signed && value.fixed.len() == value.size(), "memory without a start")?;
                    ensure(self.variables.len() < MOST_ITEMS, "too much memory")?;
                    self.slots.push(value.fixed.iter().map(|b| *b as i8).collect());
                    self.variables.push((name, Some(self.slots.len() - 1)));
                }
                _ => return Err(Refused::new(format!("operation {code} at the start"))),
            }
        }
        Ok(())
    }
}

impl Model {
    /// Loads a model file.
    pub fn load(data: &[u8]) -> Result<Self, Refused> {
        ensure(data.len() <= MOST_BYTES, "the file is too large")?;
        ensure(data.get(4..8) == Some(b"TFL3"), "not a TensorFlow Lite file")?;
        let root = At::root(data)?;
        let codes = root
            .tables(1)?
            .into_iter()
            .map(|c| Ok(c.int(3, 0)?.max(c.byte(0, 0)?.into())))
            .collect::<Result<Vec<i32>, Refused>>()?;
        let (graphs, buffers) = (root.tables(2)?, root.tables(4)?);
        let graph = *graphs.first().ok_or_else(|| Refused::new("empty"))?;
        let mut slots = Vec::new();
        let tensors = read_tensors(graph, &buffers, &mut slots)?;
        let handles = vec![None; tensors.len()];
        let mut loader = Loader { tensors, slots, variables: Vec::new(), handles, steps: Vec::new(), work: 0 };
        let nodes = graph.tables(3)?;
        ensure(nodes.len() <= MOST_ITEMS, "too many operations")?;
        let code = |node: &At| Ok(codes.get(node.int(0, 0)? as usize).copied().unwrap_or(-1));
        for node in &nodes {
            if code(node)? == op::CALL_ONCE {
                let which = node.table(4)?.map_or(Ok(0), |o| o.int(0, 0))?;
                let start = usize::try_from(which).ok().filter(|n| *n > 0).and_then(|n| graphs.get(n));
                loader.beginnings(*start.ok_or_else(|| Refused::new("no start"))?, &codes, &buffers)?;
            }
        }
        for node in &nodes {
            loader.operation(code(node)?, *node)?;
        }
        let (&[input], &[output]) = (&graph.ints(1)?[..], &graph.ints(2)?[..]) else {
            return Err(Refused::new("needs one input and one output"));
        };
        let (x, y) = (loader.tensor(input)?.live()?, loader.tensor(output)?.live()?);
        let &[1, rows, BANDS] = &x.shape[..] else { return Err(Refused::new("unexpected input")) };
        ensure(x.kind == Kind::Signed && y.size() == 1, "unexpected input or output")?;
        ensure((1..=10).contains(&rows), "unexpected input")?;
        Ok(Self {
            input: x.slot,
            rows,
            scale: x.scale[0],
            zero: x.zero,
            output: y.slot,
            out_scale: y.scale[0],
            out_zero: y.zero,
            out_unsigned: y.kind == Kind::Unsigned,
            steps: loader.steps,
            start: loader.slots.clone(),
            slots: loader.slots,
        })
    }

    /// Sets of features needed for one run.
    pub fn rows(&self) -> usize {
        self.rows
    }

    /// Memory used for values and weights, in bytes.
    pub fn memory(&self) -> usize {
        let weights = self.steps.iter().map(|s| match s {
            Step::Dense { layer, .. } | Step::Channels { layer, .. } => layer.weights.len() + 12 * layer.bias.len(),
            Step::Table { .. } => 256,
            Step::Copy { .. } => 0,
        });
        2 * self.slots.iter().map(Vec::len).sum::<usize>() + weights.sum::<usize>()
    }

    /// Forgets everything heard so far.
    pub fn reset(&mut self) {
        self.slots.clone_from(&self.start);
    }

    /// Runs on [`Model::rows`] sets of features and returns a probability. Missing features count as silence.
    pub fn run(&mut self, features: &[[f32; BANDS]]) -> f32 {
        let input = &mut self.slots[self.input];
        for (i, value) in input.iter_mut().enumerate() {
            let v = features.get(i / BANDS).map_or(0.0, |row| row[i % BANDS]);
            *value = ((v / self.scale).round() as i32).saturating_add(self.zero).clamp(-128, 127) as i8;
        }
        for step in &self.steps {
            step.run(&mut self.slots);
        }
        let raw = self.slots[self.output][0];
        let raw = if self.out_unsigned { i32::from(raw as u8) } else { i32::from(raw) };
        ((raw - self.out_zero) as f32 * self.out_scale).clamp(0.0, 1.0)
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Content of a FlatBuffers file.
    #[derive(Clone)]
    enum V {
        Byte(u8),
        Int(i32),
        Raw(Vec<u8>),
        Ints(Vec<i32>),
        Longs(Vec<i64>),
        Table(Vec<Option<V>>),
        Tables(Vec<V>),
    }

    fn put(out: &mut [u8], at: usize, v: usize) {
        out[at..at + 4].copy_from_slice(&(v as u32).to_le_bytes());
    }

    /// Appends a value and returns where it is.
    fn write(out: &mut Vec<u8>, value: &V) -> usize {
        let list = |out: &mut Vec<u8>, n: usize, content: Vec<u8>| {
            let at = out.len();
            out.extend((n as u32).to_le_bytes());
            out.extend(content);
            at
        };
        match value {
            V::Raw(b) => list(out, b.len(), b.clone()),
            V::Ints(v) => list(out, v.len(), v.iter().flat_map(|v| v.to_le_bytes()).collect()),
            V::Longs(v) => list(out, v.len(), v.iter().flat_map(|v| v.to_le_bytes()).collect()),
            V::Tables(v) => {
                let at = list(out, v.len(), vec![0; 4 * v.len()]);
                for (i, table) in v.iter().enumerate() {
                    let place = write(out, table);
                    put(out, at + 4 + 4 * i, place - (at + 4 + 4 * i));
                }
                at
            }
            V::Table(fields) => {
                let index = out.len();
                let size = 4 + 2 * fields.len();
                out.extend([size as u16, 4 + 4 * fields.len() as u16].iter().flat_map(|v| v.to_le_bytes()));
                for (i, f) in fields.iter().enumerate() {
                    out.extend(if f.is_some() { 4 + 4 * i as u16 } else { 0 }.to_le_bytes());
                }
                let at = out.len();
                out.extend((size as u32).to_le_bytes());
                assert_eq!(at - index, size);
                out.resize(at + 4 + 4 * fields.len(), 0);
                for (i, field) in fields.iter().enumerate() {
                    let place = at + 4 + 4 * i;
                    match field {
                        None => {}
                        Some(V::Byte(b)) => out[place] = *b,
                        Some(V::Int(v)) => put(out, place, *v as usize),
                        Some(other) => {
                            let to = write(out, other);
                            put(out, place, to - place);
                        }
                    }
                }
                at
            }
            V::Byte(_) | V::Int(_) => unreachable!("only inside tables"),
        }
    }

    const CODES: [i32; 12] = [
        op::JOIN,
        op::CONVOLVE,
        op::CONVOLVE_CHANNELS,
        op::DENSE,
        op::LOGISTIC,
        op::RESHAPE,
        op::SLICE,
        op::SPLIT,
        op::QUANTIZE,
        op::CALL_ONCE,
        op::VARIABLE,
        op::READ,
    ];

    fn node(code: i32, inputs: &[i32], outputs: &[i32], options: Vec<Option<V>>) -> V {
        let index = CODES.iter().position(|c| *c == code).unwrap_or(CODES.len());
        let part = |v: &[i32]| Some(V::Ints(v.to_vec()));
        V::Table(vec![Some(V::Int(index as i32)), part(inputs), part(outputs), None, Some(V::Table(options))])
    }

    #[derive(Default)]
    struct Values {
        tensors: Vec<V>,
        buffers: Vec<V>,
    }

    impl Values {
        fn add(&mut self, shape: &[i32], kind: u8, scale: f32, zero: i64, content: Vec<u8>) -> i32 {
            let quantized = (scale > 0.0).then(|| {
                let scale = V::Ints(vec![scale.to_bits() as i32]);
                V::Table(vec![None, None, Some(scale), Some(V::Longs(vec![zero]))])
            });
            self.buffers.push(V::Table(vec![Some(V::Raw(content))]));
            let buffer = V::Int(self.buffers.len() as i32 - 1);
            let shape = V::Ints(shape.to_vec());
            self.tensors.push(V::Table(vec![Some(shape), Some(V::Byte(kind)), Some(buffer), None, quantized]));
            self.tensors.len() as i32 - 1
        }
        fn live(&mut self, shape: &[i32], scale: f32) -> i32 {
            self.add(shape, 9, scale, -128, vec![])
        }
        fn weights(&mut self, shape: &[i32], scale: f32, values: &[i8]) -> i32 {
            self.add(shape, 9, scale, 0, values.iter().map(|v| *v as u8).collect())
        }
        fn ints(&mut self, values: &[i32]) -> i32 {
            let content = values.iter().flat_map(|v| v.to_le_bytes()).collect();
            self.add(&[values.len() as i32], 2, 0.0, 0, content)
        }
    }

    /// A made-up model with every supported operation. For the last six sets of features it finds the averages
    /// `a` of each three in a row, and answers `sigmoid(mean(a) - mean(max(0, 5 - a)) - 1)`.
    pub(crate) fn example(rows: i32) -> Vec<u8> {
        let mut v = Values::default();
        let (byte, int) = (|b| Some(V::Byte(b)), |i| Some(V::Int(i)));
        let input = v.live(&[1, rows, BANDS as i32], 0.1);
        let tall = v.live(&[1, 3, 1, 40], 0.1);
        let handle = v.add(&[1], 13, 0.0, 0, vec![]);
        let old = v.live(&[1, 3, 1, 40], 0.1);
        let six = v.live(&[1, 6, 1, 40], 0.1);
        let last = v.live(&[1, 3, 1, 40], 0.1);
        let ranges = [v.ints(&[0, 3, 0, 0]), v.ints(&[1, 6, 1, 40]), v.ints(&[1, 1, 1, 1])];
        let both: Vec<i8> = [[1i8; 120], [-1; 120]].concat();
        let w1 = v.weights(&[2, 3, 1, 40], 1.0 / 120.0, &both);
        let b1 = v.ints(&[0, 6000]); // 5 in units of 0.1 / 120
        // Room below zero, which only the layer's own limit keeps out.
        let averages = v.add(&[1, 4, 1, 2], 9, 0.05, -100, vec![]);
        let w2 = v.weights(&[1, 4, 1, 2], 0.25, &[1; 8]);
        let b2 = v.ints(&[0, 0]);
        let means = v.live(&[1, 1, 1, 2], 0.05);
        let (sizes, axis) = (v.ints(&[1, 1]), v.ints(&[-1]));
        let (one, two) = (v.live(&[1, 1, 1, 1], 0.05), v.live(&[1, 1, 1, 1], 0.05));
        let again = v.live(&[1, 1, 1, 2], 0.05);
        let w3 = v.weights(&[1, 2], 1.0, &[1, -1]);
        let b3 = v.ints(&[-20]);
        let logit = v.add(&[1, 1], 9, 0.1, 0, vec![]);
        let chance = v.live(&[1, 1], 1.0 / 256.0);
        let output = v.add(&[1, 1], 3, 1.0 / 256.0, 0, vec![]);
        let name = || vec![None, Some(V::Raw(b"memory".to_vec()))];
        let assign = |to, from| node(op::ASSIGN, &[to, from], &[], vec![]);
        let slice = [six, ranges[0], ranges[1], ranges[2]];
        let nodes = vec![
            node(op::CALL_ONCE, &[], &[], vec![int(1)]),
            node(op::VARIABLE, &[], &[handle], name()),
            node(op::RESHAPE, &[input], &[tall], vec![]),
            node(op::READ, &[handle], &[old], vec![]),
            node(op::JOIN, &[old, tall], &[six], vec![int(1), byte(0)]),
            node(op::SLICE, &slice, &[last], vec![int(1), int(0), int(0), int(0), int(0), byte(0)]),
            assign(handle, last),
            node(op::CONVOLVE, &[six, w1, b1], &[averages], vec![byte(1), int(1), int(1), byte(1)]),
            node(op::CONVOLVE_CHANNELS, &[averages, w2, b2], &[means], vec![byte(1), int(1), int(1), int(1), byte(0)]),
            node(op::SPLIT, &[means, sizes, axis], &[one, two], vec![int(2)]),
            node(op::JOIN, &[one, two], &[again], vec![int(-1), byte(0)]),
            node(op::DENSE, &[again, w3, b3], &[logit], vec![byte(0), byte(0)]),
            node(op::LOGISTIC, &[logit], &[chance], vec![]),
            node(op::QUANTIZE, &[chance], &[output], vec![]),
        ];
        let main = V::Table(vec![
            Some(V::Tables(std::mem::take(&mut v.tensors))),
            Some(V::Ints(vec![input])),
            Some(V::Ints(vec![output])),
            Some(V::Tables(nodes)),
        ]);
        let handle = v.add(&[1], 13, 0.0, 0, vec![]);
        let silence = v.add(&[1, 3, 1, 40], 9, 0.1, -128, vec![0x80; 120]);
        let nodes = vec![node(op::VARIABLE, &[], &[handle], name()), assign(handle, silence)];
        let start = V::Table(vec![Some(V::Tables(v.tensors)), None, None, Some(V::Tables(nodes))]);
        file(vec![main, start], v.buffers)
    }

    fn file(graphs: Vec<V>, buffers: Vec<V>) -> Vec<u8> {
        let code = |c: &i32| V::Table(vec![Some(V::Byte((*c).min(127) as u8)), None, None, Some(V::Int(*c))]);
        let codes = CODES.iter().chain([&op::ASSIGN]).map(code).collect();
        let parts = [V::Tables(codes), V::Tables(graphs), V::Tables(buffers)].map(Some);
        let [codes, graphs, buffers] = parts;
        let mut out = b"\0\0\0\0TFL3".to_vec();
        let at = write(&mut out, &V::Table(vec![Some(V::Int(3)), codes, graphs, None, buffers]));
        put(&mut out, 0, at);
        out
    }

    /// What the example model should say, calculated directly.
    fn expected(rows: &[f32]) -> f32 {
        let averages: Vec<f32> = rows.windows(3).map(|w| w.iter().sum::<f32>() / 3.0).collect();
        let mean = |f: &dyn Fn(f32) -> f32| averages.iter().map(|a| f(*a)).sum::<f32>() / 4.0;
        let logit = mean(&|a| a) - mean(&|a| (5.0 - a).max(0.0)) - 1.0;
        1.0 / (1.0 + (-logit).exp())
    }

    #[test]
    fn every_operation_calculates_what_it_should() {
        let mut model = Model::load(&example(3)).unwrap();
        assert_eq!(model.rows(), 3);
        let sound = [
            0.0, 0.0, 0.0, 1.0, 4.0, 2.5, 3.0, 5.0, 2.0, 4.0, 3.5, 3.0, 9.0, 2.0, 0.0, 0.5, 1.0, 6.0, 0.0, 0.0, 0.0,
            0.0, 20.0, 0.0,
        ];
        let run = |model: &mut Model| -> Vec<f32> {
            let sets = |c: &[f32]| c.iter().map(|v| [*v; BANDS]).collect::<Vec<_>>();
            sound[3..].chunks(3).map(|c| model.run(&sets(c))).collect()
        };
        let first = run(&mut model);
        for (i, got) in first.iter().enumerate() {
            let want = expected(&sound[3 * i..3 * i + 6]);
            assert!((got - want).abs() < 0.04, "run {i}: {got} instead of {want}");
        }
        assert!(first.iter().any(|p| *p > 0.6) && first.iter().any(|p| *p < 0.4), "{first:?}");
        assert_ne!(run(&mut model)[0], first[0], "it remembers");
        model.reset();
        assert_eq!(run(&mut model), first, "it forgets");
    }

    #[test]
    fn unsuitable_files_are_refused() {
        assert!(Model::load(&[]).is_err() && Model::load(b"\x08\0\0\0TFL3").is_err());
        assert!(Model::load(&example(4)).is_err(), "shapes that do not fit");
        assert!(Model::load(&vec![0; MOST_BYTES + 1]).is_err());
        let good = example(3);
        for length in 0..good.len() {
            // The very end may be unused.
            assert!(Model::load(&good[..length]).is_err() || length + 8 > good.len(), "{length}");
        }
    }

    #[test]
    fn damaged_files_never_panic() {
        let good = example(3);
        let (mut seed, mut loaded) = (5u64, 0);
        for n in 0..60_000 {
            let mut data = good.clone();
            for _ in 0..1 + n % 3 {
                seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
                let at = (seed >> 33) as usize % data.len();
                // Small numbers reach deeper than random ones.
                data[at] = if n % 2 == 0 { (seed >> 50) as u8 } else { (seed >> 50) as u8 % 8 };
            }
            if let Ok(mut model) = Model::load(&data) {
                loaded += 1;
                let p = model.run(&[[3.0; BANDS]; 3]);
                assert!((0.0..=1.0).contains(&p), "{p}");
            }
        }
        assert!(loaded > 1000 && loaded < 59_000, "{loaded}");
    }
}
