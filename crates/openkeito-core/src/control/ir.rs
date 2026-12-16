//! The execution IR of the control blocks.
//!
//! `Controls::assemble` compiles the evaluation plan into a flat program of
//! nodes in the order of the plan. The cheap and common stateless blocks
//! (constant, gain, sum, product, quotient, comparator, limiter, dead band,
//! the measurements, the value at t = 0 and the sources of time) become an
//! `Op` with the indices of their inputs and their parameters inline: a node
//! is evaluated by a `match` that writes the value straight into the signals,
//! without a call through the trait object and without the copy through the
//! scratch buffer of the block. Every other block (all with a state, the
//! transforms, the DLLs, ...) stays a `Gen` node that calls its `Block` as
//! before, so its state, `commit`, `accept`, `vertices`, `failure` and
//! `finish` are unchanged.
//!
//! The results are those of the blocks to the last bit: a node calls the
//! very functions that `evaluate` and `preview` of its block call
//! (`blocks::gain`, `nonlinear::quotient`, ...), in the same order of
//! operations, without fused multiply-adds, reassociation or coefficients
//! combined beforehand. The names, the order and the content of the errors
//! are those of the blocks as well: the program keeps the index of the block
//! of every node, and the labels, ranges and plan of `Controls` are used as
//! before. `Controls::evaluate_reference` and `preview_reference` (tests)
//! are the evaluation without the program; the tests compare the two.
//!
//! The preview (the signals at a time within the step, for
//! `simulation.switching` = "interpolated") is a program of its own: the
//! signals of the last grid point are copied once and only the nodes whose
//! block has a preview (`Block::has_preview`) are run, in the order of the
//! plan. The previews of the blocks that have none hold the signals, which
//! the copy gives. That equals the walk over the plan, which writes every
//! block, when no previewed node reads a signal that is written after it in
//! the plan (then the walk would read what the last call left in `out`):
//! `Program::pv_ok` says that this holds; otherwise the preview is the walk.
//! The blocks of today read only inputs that are direct (`Control::is_direct`)
//! when they have a preview, and the plan puts a block after the blocks that
//! it reads directly, so the check holds for every model; it keeps a block
//! type that breaks this from changing the results.

use super::blocks::{carrier, compare, gain, sum_of};
use super::nonlinear::{dead_band, initial_value, limit, product_of, quotient};
use super::time::{ramp_at, sine_at, step_at, step_on_grid};
use super::*;

/// What a node computes. `Gen` is a block that is called as a trait object.
pub(super) enum Op {
    Const(f64),
    Gain {
        i: usize,
        k: f64,
    },
    Sum2 {
        a: usize,
        b: usize,
        sa: f64,
        sb: f64,
    },
    /// `len` terms from `at` in `Program::terms`.
    SumN {
        at: u32,
        len: u32,
    },
    /// `len` inputs from `at` in `Program::prods`.
    ProdN {
        at: u32,
        len: u32,
    },
    Quot {
        n: usize,
        d: usize,
        guard: Option<f64>,
    },
    Cmp {
        a: usize,
        b: usize,
    },
    Lim {
        i: usize,
        min: Option<Bound>,
        max: Option<Bound>,
    },
    Dead {
        i: usize,
        lo: f64,
        hi: f64,
    },
    /// A measured quantity: its index among the measured values.
    Meas(usize),
    /// Three measured quantities from this index.
    Meas3(usize),
    Init {
        i: usize,
        value: f64,
    },
    Tri {
        f: f64,
        min: f64,
        max: f64,
        phase: f64,
    },
    Sine {
        amplitude: f64,
        omega: f64,
        phase_rad: f64,
        offset: f64,
    },
    Step {
        time_s: f64,
        before: f64,
        after: f64,
    },
    Ramp {
        start_time_s: f64,
        slope_per_s: f64,
        initial: f64,
    },
    Gen,
}

pub(super) struct Node {
    /// First signal of the block and the number of its signals.
    pub o: u32,
    pub n: u32,
    /// The index of the block among the controls.
    pub blk: u32,
    pub op: Op,
}

/// The nodes `start..end` are a group of the plan.
pub(super) struct Group {
    pub start: u32,
    pub end: u32,
    pub iterate: bool,
}

pub(super) struct Program {
    nodes: Vec<Node>,
    groups: Vec<Group>,
    /// Terms (signal, sign) of the sums of more than two inputs.
    terms: Vec<(u32, f64)>,
    /// Inputs of the products.
    prods: Vec<u32>,
    /// The nodes whose block has a preview, in the order of the plan.
    pv: Vec<u32>,
    /// True when the preview can be the program `pv` (see the module).
    pub(super) pv_ok: bool,
}

fn bound(l: &Option<model::LimitValue>, index: &dyn Fn(&str) -> usize) -> Option<Bound> {
    l.as_ref().map(|l| match l {
        model::LimitValue::Value(v) => Bound::Value(*v),
        model::LimitValue::Signal(s) => Bound::Signal(index(s)),
    })
}

/// Compiles the blocks `controls` (with the `blocks` built from them) in the
/// order of `plan`. `names` are the signals; `measurement` maps the index of
/// a measuring block to its first measured value.
pub(super) fn compile(
    controls: &[model::Control],
    blocks: &[Box<dyn Block>],
    ranges: &[(usize, usize)],
    plan: &[model::EvaluationGroup],
    names: &[String],
    measurement: &dyn Fn(usize) -> usize,
) -> Program {
    let map: std::collections::HashMap<&str, usize> = names
        .iter()
        .enumerate()
        .map(|(k, n)| (n.as_str(), k))
        .collect();
    let index = |s: &str| map[s];
    let index: &dyn Fn(&str) -> usize = &index;
    let u = |s: &String| index(s);
    let mut prog = Program {
        nodes: Vec::new(),
        groups: Vec::new(),
        terms: Vec::new(),
        prods: Vec::new(),
        pv: Vec::new(),
        pv_ok: true,
    };
    for g in plan {
        let start = prog.nodes.len() as u32;
        for &i in &g.blocks {
            let (first, n) = ranges[i];
            let mut op = match &controls[i] {
                model::Control::Constant(c) => Op::Const(c.value),
                model::Control::Gain(c) => Op::Gain {
                    i: u(&c.input),
                    k: c.gain,
                },
                model::Control::Sum(s) => {
                    if s.inputs.len() == 2 {
                        Op::Sum2 {
                            a: u(&s.inputs[0]),
                            b: u(&s.inputs[1]),
                            sa: s.signs[0],
                            sb: s.signs[1],
                        }
                    } else {
                        let at = prog.terms.len() as u32;
                        for (name, sign) in s.inputs.iter().zip(&s.signs) {
                            prog.terms.push((u(name) as u32, *sign));
                        }
                        Op::SumN {
                            at,
                            len: s.inputs.len() as u32,
                        }
                    }
                }
                model::Control::Product(p) => {
                    let at = prog.prods.len() as u32;
                    for name in &p.inputs {
                        prog.prods.push(u(name) as u32);
                    }
                    Op::ProdN {
                        at,
                        len: p.inputs.len() as u32,
                    }
                }
                model::Control::Quotient(q) => Op::Quot {
                    n: u(&q.inputs[0]),
                    d: u(&q.inputs[1]),
                    guard: q.minimum_denominator,
                },
                model::Control::Comparator(c) => Op::Cmp {
                    a: u(&c.inputs[0]),
                    b: u(&c.inputs[1]),
                },
                model::Control::Limiter(l) => Op::Lim {
                    i: u(&l.input),
                    min: bound(&l.minimum, index),
                    max: bound(&l.maximum, index),
                },
                model::Control::DeadBand(d) => Op::Dead {
                    i: u(&d.input),
                    lo: d.lower,
                    hi: d.upper,
                },
                model::Control::Measurement(_) => Op::Meas(measurement(i)),
                model::Control::ThreePhaseMeasurement(_) => Op::Meas3(measurement(i)),
                model::Control::InitialValue(v) => Op::Init {
                    i: u(&v.input),
                    value: 0.0,
                },
                model::Control::TriangleWave(w) => Op::Tri {
                    f: w.frequency_hz,
                    min: w.minimum,
                    max: w.maximum,
                    phase: w.phase_deg / 360.0,
                },
                model::Control::SineWave(s) => Op::Sine {
                    amplitude: s.amplitude,
                    omega: 2.0 * std::f64::consts::PI * s.frequency_hz,
                    phase_rad: s.phase_deg.to_radians(),
                    offset: s.offset,
                },
                model::Control::Step(s) => Op::Step {
                    time_s: s.time_s,
                    before: s.before,
                    after: s.after,
                },
                model::Control::Ramp(r) => Op::Ramp {
                    start_time_s: r.start_time_s,
                    slope_per_s: r.slope_per_s,
                    initial: r.initial,
                },
                _ => Op::Gen,
            };
            // Only single outputs are compiled in a loop (the loop writes
            // one value at a time).
            if g.iterate && n != 1 {
                op = Op::Gen;
            }
            prog.nodes.push(Node {
                o: first as u32,
                n: n as u32,
                blk: i as u32,
                op,
            });
        }
        prog.groups.push(Group {
            start,
            end: prog.nodes.len() as u32,
            iterate: g.iterate,
        });
    }
    // The preview program, and the check that it reads nothing that the plan
    // writes after it.
    let mut pos = vec![0usize; controls.len()];
    for (k, &i) in plan.iter().flat_map(|g| &g.blocks).enumerate() {
        pos[i] = k;
    }
    let mut producer = vec![usize::MAX; names.len()];
    for (b, &(first, n)) in ranges.iter().enumerate() {
        for slot in &mut producer[first..first + n] {
            *slot = b;
        }
    }
    for (ni, nd) in prog.nodes.iter().enumerate() {
        let has_preview = match nd.op {
            // The previews of the blocks that hold their outputs.
            Op::Const(_) | Op::Meas(_) | Op::Meas3(_) | Op::Init { .. } => false,
            Op::Gen => nd.n as usize <= MAX_OUTPUTS && blocks[nd.blk as usize].has_preview(),
            _ => true,
        };
        if !has_preview {
            continue;
        }
        prog.pv.push(ni as u32);
        for (_, s) in controls[nd.blk as usize].inputs() {
            // Inputs that name no signal are ignored (as in the plan).
            if let Some(&k) = map.get(s) {
                if pos[producer[k]] >= pos[nd.blk as usize] {
                    prog.pv_ok = false;
                }
            }
        }
    }
    prog
}

#[inline(always)]
fn terms_of<'a>(
    at: u32,
    len: u32,
    v: &'a [f64],
    terms: &'a [(u32, f64)],
) -> impl Iterator<Item = (f64, f64)> + 'a {
    terms[at as usize..(at + len) as usize]
        .iter()
        .map(|&(k, s)| (s, v[k as usize]))
}

#[inline(always)]
fn prods_of<'a>(
    at: u32,
    len: u32,
    v: &'a [f64],
    prods: &'a [u32],
) -> impl Iterator<Item = f64> + 'a {
    prods[at as usize..(at + len) as usize]
        .iter()
        .map(|&k| v[k as usize])
}

/// The value of a single-output node that is not a `Gen`, from the signals
/// `v`, at the grid point of `ctx`.
#[inline(always)]
fn eval1(op: &mut Op, ctx: &Context, v: &[f64], terms: &[(u32, f64)], prods: &[u32]) -> f64 {
    match op {
        Op::Const(c) => *c,
        Op::Gain { i, k } => gain(*k, v[*i]),
        Op::Sum2 { a, b, sa, sb } => sum_of([(*sa, v[*a]), (*sb, v[*b])].into_iter()),
        Op::SumN { at, len } => sum_of(terms_of(*at, *len, v, terms)),
        Op::ProdN { at, len } => product_of(prods_of(*at, *len, v, prods)),
        Op::Quot { n, d, guard } => quotient(v[*n], v[*d], *guard),
        Op::Cmp { a, b } => compare(v[*a], v[*b]),
        Op::Lim { i, min, max } => limit(v, *i, min, max),
        Op::Dead { i, lo, hi } => dead_band(v[*i], *lo, *hi),
        Op::Meas(s) => ctx.measured[*s],
        Op::Init { i, value } => initial_value(ctx.start, value, v[*i]),
        Op::Tri { f, min, max, phase } => carrier(*min, *max, *f, *phase, ctx.t),
        Op::Sine {
            amplitude,
            omega,
            phase_rad,
            offset,
        } => sine_at(*offset, *amplitude, *omega, *phase_rad, ctx.t),
        Op::Step {
            time_s,
            before,
            after,
        } => step_on_grid(ctx.t, ctx.h, *time_s, *before, *after),
        Op::Ramp {
            start_time_s,
            slope_per_s,
            initial,
        } => ramp_at(*start_time_s, *slope_per_s, *initial, ctx.t),
        Op::Meas3(_) | Op::Gen => unreachable!("not a single-output node"),
    }
}

/// The preview of a node of the preview program that is not a `Gen`: its
/// value at `t` from the previewed signals `v`.
#[inline(always)]
fn prev1(op: &Op, t: f64, v: &[f64], terms: &[(u32, f64)], prods: &[u32]) -> f64 {
    match op {
        Op::Gain { i, k } => gain(*k, v[*i]),
        Op::Sum2 { a, b, sa, sb } => sum_of([(*sa, v[*a]), (*sb, v[*b])].into_iter()),
        Op::SumN { at, len } => sum_of(terms_of(*at, *len, v, terms)),
        Op::ProdN { at, len } => product_of(prods_of(*at, *len, v, prods)),
        Op::Quot { n, d, guard } => quotient(v[*n], v[*d], *guard),
        Op::Cmp { a, b } => compare(v[*a], v[*b]),
        Op::Lim { i, min, max } => limit(v, *i, min, max),
        Op::Dead { i, lo, hi } => dead_band(v[*i], *lo, *hi),
        Op::Tri { f, min, max, phase } => carrier(*min, *max, *f, *phase, t),
        Op::Sine {
            amplitude,
            omega,
            phase_rad,
            offset,
        } => sine_at(*offset, *amplitude, *omega, *phase_rad, t),
        Op::Step {
            time_s,
            before,
            after,
        } => step_at(t, *time_s, *before, *after),
        Op::Ramp {
            start_time_s,
            slope_per_s,
            initial,
        } => ramp_at(*start_time_s, *slope_per_s, *initial, t),
        Op::Const(_) | Op::Meas(_) | Op::Meas3(_) | Op::Init { .. } | Op::Gen => {
            unreachable!("held in a preview")
        }
    }
}

/// Evaluates the block of a `Gen` node into `out` (a stack buffer; the
/// scratch buffer for the wide outputs of a dll block).
#[inline(always)]
fn eval_gen<'a>(
    block: &mut dyn Block,
    ctx: &Context,
    values: &[f64],
    n: usize,
    buf: &'a mut [f64; MAX_OUTPUTS],
    scratch: &'a mut [f64],
) -> &'a mut [f64] {
    let out = if n <= MAX_OUTPUTS {
        &mut buf[..n]
    } else {
        &mut scratch[..n]
    };
    block.evaluate(ctx, values, out);
    out
}

impl Controls {
    /// `evaluate_inner` with the compiled program.
    #[inline(never)]
    pub(super) fn evaluate_ir(
        &mut self,
        t: f64,
        measured: &[f64],
        overrides: &[(usize, f64)],
        commit: bool,
    ) -> Result<(), ControlError> {
        let ctx = Context {
            t,
            h: self.h,
            start: !self.started,
            measured,
        };
        let Program {
            nodes,
            groups,
            terms,
            prods,
            ..
        } = &mut self.ir;
        let values = &mut self.values[..];
        let mut buf = [0.0; MAX_OUTPUTS];
        for (gi, g) in groups.iter().enumerate() {
            let ns = &mut nodes[g.start as usize..g.end as usize];
            if !g.iterate {
                let nd = &mut ns[0];
                let (first, n) = (nd.o as usize, nd.n as usize);
                match nd.op {
                    Op::Gen if n == 1 => {
                        let mut one = [0.0];
                        self.blocks[nd.blk as usize].evaluate(&ctx, values, &mut one);
                        values[first] = one[0];
                    }
                    Op::Gen => {
                        let out = eval_gen(
                            &mut *self.blocks[nd.blk as usize],
                            &ctx,
                            values,
                            n,
                            &mut buf,
                            &mut self.scratch,
                        );
                        values[first..first + n].copy_from_slice(out);
                    }
                    Op::Meas3(s) => {
                        values[first..first + 3].copy_from_slice(&measured[s..s + 3]);
                    }
                    _ => {
                        let y = eval1(&mut nd.op, &ctx, values, terms, prods);
                        values[first] = y;
                    }
                }
                if !overrides.is_empty() {
                    for &(sig_idx, val) in overrides {
                        if (first..first + n).contains(&sig_idx) {
                            values[sig_idx] = val;
                        }
                    }
                }
                continue;
            }
            let mut passes = 0;
            loop {
                let (mut change, mut scale) = (0.0_f64, 0.0_f64);
                let mut non_finite = false;
                for nd in ns.iter_mut() {
                    let (first, n) = (nd.o as usize, nd.n as usize);
                    if let Op::Gen = nd.op {
                        let out = eval_gen(
                            &mut *self.blocks[nd.blk as usize],
                            &ctx,
                            values,
                            n,
                            &mut buf,
                            &mut self.scratch,
                        );
                        if !overrides.is_empty() {
                            for &(sig_idx, val) in overrides {
                                if (first..first + n).contains(&sig_idx) {
                                    out[sig_idx - first] = val;
                                }
                            }
                        }
                        for (old, new) in values[first..first + n].iter_mut().zip(out.iter()) {
                            // A value that is not finite ends the loop; it is
                            // reported below (f64::max discards NaN, so
                            // check it directly).
                            if !new.is_finite() {
                                non_finite = true;
                            }
                            change = change.max((new - *old).abs());
                            scale = scale.max(new.abs());
                            *old = *new;
                        }
                    } else {
                        let mut new = eval1(&mut nd.op, &ctx, values, terms, prods);
                        if !overrides.is_empty() {
                            for &(sig_idx, val) in overrides {
                                if sig_idx == first {
                                    new = val;
                                }
                            }
                        }
                        if !new.is_finite() {
                            non_finite = true;
                        }
                        let old = values[first];
                        change = change.max((new - old).abs());
                        scale = scale.max(new.abs());
                        values[first] = new;
                    }
                }
                passes += 1;
                if non_finite || change <= LOOP_TOLERANCE * scale {
                    break;
                }
                if passes >= MAX_LOOP_ITERATIONS {
                    return Err(ControlError::LoopNotConverged {
                        blocks: self.plan[gi]
                            .blocks
                            .iter()
                            .map(|&i| self.labels[i].0.clone())
                            .collect(),
                    });
                }
            }
            if commit {
                self.loop_iterations += passes - 1;
            }
        }
        for &i in &self.external {
            if let Some((function, message)) = self.blocks[i].failure() {
                return Err(ControlError::Dll {
                    block: self.labels[i].0.clone(),
                    function,
                    message,
                });
            }
        }
        // One pass over the values, which the compiler can vectorize; the
        // first one that is not finite is looked for only when there is one.
        if self.values.iter().fold(false, |a, v| a | !v.is_finite()) {
            return Err(self.not_finite());
        }
        if commit {
            for &i in &self.stateful {
                self.blocks[i].commit(&ctx, &self.values);
            }
            self.started = true;
        }
        Ok(())
    }

    /// The error for the first signal that is not finite (there is one).
    #[cold]
    pub(super) fn not_finite(&self) -> ControlError {
        let k = self
            .values
            .iter()
            .position(|v| !v.is_finite())
            .expect("a value that is not finite");
        let block = self
            .ranges
            .iter()
            .position(|&(first, n)| (first..first + n).contains(&k))
            .expect("every signal belongs to a block");
        ControlError::NotFinite {
            signal: self.names[k].clone(),
            block_type: self.labels[block].1,
        }
    }

    /// The preview with the compiled program (see the module); false, with
    /// `out` untouched, when the program cannot be used.
    pub(super) fn preview_ir(&self, t: f64, out: &mut [f64]) -> bool {
        let prog = &self.ir;
        if !prog.pv_ok {
            return false;
        }
        out[..self.values.len()].copy_from_slice(&self.values);
        let mut outputs = [0.0; MAX_OUTPUTS];
        for &ni in &prog.pv {
            let nd = &prog.nodes[ni as usize];
            let (first, n) = (nd.o as usize, nd.n as usize);
            match nd.op {
                Op::Gen => {
                    outputs[..n].copy_from_slice(&self.values[first..first + n]);
                    self.blocks[nd.blk as usize].preview(t, out, &mut outputs[..n]);
                    out[first..first + n].copy_from_slice(&outputs[..n]);
                }
                _ => {
                    out[first] = prev1(&nd.op, t, out, &prog.terms, &prog.prods);
                }
            }
        }
        true
    }
}
