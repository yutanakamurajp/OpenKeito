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

use super::blocks::{carrier, compare, gain, sum_of, Tips};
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
    /// A comparison with carriers behind its inputs.
    CmpTips {
        a: usize,
        b: usize,
        tips: std::sync::Arc<Tips>,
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
    pub(super) pv: Vec<u32>,
    /// True when the preview can be the program `pv` (see the module).
    pub(super) pv_ok: bool,
    /// Producer node index in `nodes` for each signal slot (`u32::MAX` if none).
    producer_node: Vec<u32>,
    /// Input signal indices for each node in `nodes`.
    node_inputs: Vec<Vec<u32>>,
}

/// Preview sub-program for the signals read by one circuit part.
#[derive(Clone, Debug)]
pub(crate) struct PartPreview {
    /// Subset of `Program::pv` nodes needed to compute the part's signals,
    /// in the topological order of `Program::pv`.
    pub(super) pv: Vec<u32>,
    /// Non-previewed input signal indices that must be copied from `values`.
    pub(super) copy_sigs: Vec<u32>,
    /// Subset of `Controls::turning` blocks that feed the part's signals.
    pub(super) turning: Vec<usize>,
}

impl PartPreview {
    /// True when any block with turning points feeds this part's preview signals.
    pub(crate) fn has_vertices(&self) -> bool {
        !self.turning.is_empty()
    }

    #[cfg(test)]
    pub(crate) fn turning(&self) -> &[usize] {
        &self.turning
    }
}

fn bound(l: &Option<model::LimitValue>, index: &dyn Fn(&str) -> usize) -> Option<Bound> {
    l.as_ref().map(|l| match l {
        model::LimitValue::Value(v) => Bound::Value(*v),
        model::LimitValue::Signal(s) => Bound::Signal(index(s)),
    })
}

/// Compiles the blocks `controls` (with the `blocks` built from them) in the
/// order of `plan`. `names` are the signals; `measurement` maps the index of
/// a measuring block to its first measured value; `tips` are those of the
/// comparators.
pub(super) fn compile(
    controls: &[model::Control],
    blocks: &[Option<StoredBlock>],
    ranges: &[(usize, usize)],
    plan: &[model::EvaluationGroup],
    names: &[String],
    measurement: &dyn Fn(usize) -> usize,
    tips: &[Option<std::sync::Arc<Tips>>],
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
        producer_node: vec![u32::MAX; names.len()],
        node_inputs: Vec::new(),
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
                model::Control::Comparator(c) => {
                    let (a, b) = (u(&c.inputs[0]), u(&c.inputs[1]));
                    match &tips[i] {
                        Some(tips) => Op::CmpTips {
                            a,
                            b,
                            tips: tips.clone(),
                        },
                        None => Op::Cmp { a, b },
                    }
                }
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
    prog.node_inputs.reserve(prog.nodes.len());
    for (ni, nd) in prog.nodes.iter().enumerate() {
        for slot in &mut prog.producer_node[nd.o as usize..(nd.o + nd.n) as usize] {
            *slot = ni as u32;
        }
        let mut ins = Vec::new();
        for (_, s) in controls[nd.blk as usize].inputs() {
            if let Some(&k) = map.get(s) {
                ins.push(k as u32);
            }
        }
        prog.node_inputs.push(ins);
        let has_preview = match nd.op {
            // The previews of the blocks that hold their outputs.
            Op::Const(_) | Op::Meas(_) | Op::Meas3(_) | Op::Init { .. } => false,
            Op::Gen => {
                nd.n as usize <= MAX_OUTPUTS
                    && blocks[nd.blk as usize]
                        .as_ref()
                        .expect("block present")
                        .as_ref()
                        .has_preview()
            }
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
        Op::CmpTips { a, b, tips } => tips.compare(v[*a], v[*b], ctx.t),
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
        Op::CmpTips { a, b, tips } => tips.compare(v[*a], v[*b], t),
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
                        self.blocks[nd.blk as usize]
                            .as_mut()
                            .expect("block present")
                            .as_mut()
                            .evaluate(&ctx, values, &mut one);
                        values[first] = one[0];
                    }
                    Op::Gen => {
                        let out = eval_gen(
                            self.blocks[nd.blk as usize]
                                .as_mut()
                                .expect("block present")
                                .as_mut(),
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
                            self.blocks[nd.blk as usize]
                                .as_mut()
                                .expect("block present")
                                .as_mut(),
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
            if let Some((function, message)) = self.blocks[i]
                .as_mut()
                .expect("block present")
                .as_mut()
                .failure()
            {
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
                self.blocks[i]
                    .as_mut()
                    .expect("block present")
                    .as_mut()
                    .commit(&ctx, &self.values);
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
                    self.block(nd.blk as usize)
                        .preview(t, out, &mut outputs[..n]);
                    out[first..first + n].copy_from_slice(&outputs[..n]);
                }
                _ => {
                    out[first] = prev1(&nd.op, t, out, &prog.terms, &prog.prods);
                }
            }
        }
        true
    }

    /// Builds a minimal preview sub-program for the given target signals.
    ///
    /// Returns `None` when the compiled preview program cannot be used or any
    /// target index is out of range, in which case callers fall back to the
    /// full preview.
    pub(crate) fn part_preview(&self, target_signals: &[usize]) -> Option<PartPreview> {
        build_part_preview(
            &self.ir,
            &self.turning,
            self.blocks.len(),
            self.values.len(),
            target_signals,
        )
    }

    /// Evaluates only the part's preview sub-program into `out`.
    #[inline]
    pub(super) fn preview_ir_part(&self, t: f64, out: &mut [f64], plan: &PartPreview) -> bool {
        let prog = &self.ir;
        if !prog.pv_ok {
            return false;
        }
        for &s in &plan.copy_sigs {
            let s = s as usize;
            out[s] = self.values[s];
        }
        let mut outputs = [0.0; MAX_OUTPUTS];
        for &ni in &plan.pv {
            let nd = &prog.nodes[ni as usize];
            let (first, n) = (nd.o as usize, nd.n as usize);
            match nd.op {
                Op::Gen => {
                    outputs[..n].copy_from_slice(&self.values[first..first + n]);
                    self.block(nd.blk as usize)
                        .preview(t, out, &mut outputs[..n]);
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

/// Builds a minimal `PartPreview` sub-program over `prog` for `target_signals`.
fn build_part_preview(
    prog: &Program,
    turning: &[usize],
    n_blocks: usize,
    n_signals: usize,
    target_signals: &[usize],
) -> Option<PartPreview> {
    if !prog.pv_ok {
        return None;
    }
    let n_nodes = prog.nodes.len();
    let mut is_pv = vec![false; n_nodes];
    for &ni in &prog.pv {
        is_pv[ni as usize] = true;
    }
    let mut need_node = vec![false; n_nodes];
    let mut need_copy = vec![false; n_signals];
    let mut stack: Vec<usize> = target_signals.to_vec();
    while let Some(sig) = stack.pop() {
        let &ni = prog.producer_node.get(sig)?;
        if ni == u32::MAX {
            need_copy[sig] = true;
            continue;
        }
        let ni = ni as usize;
        if !is_pv[ni] {
            need_copy[sig] = true;
            continue;
        }
        if need_node[ni] {
            continue;
        }
        need_node[ni] = true;
        for &inp in &prog.node_inputs[ni] {
            stack.push(inp as usize);
        }
    }
    let pv: Vec<u32> = prog
        .pv
        .iter()
        .copied()
        .filter(|&ni| need_node[ni as usize])
        .collect();
    let copy_sigs: Vec<u32> = need_copy
        .iter()
        .enumerate()
        .filter_map(|(s, &c)| c.then_some(s as u32))
        .collect();
    let mut block_needed = vec![false; n_blocks];
    for (ni, nd) in prog.nodes.iter().enumerate() {
        if need_node[ni] {
            block_needed[nd.blk as usize] = true;
        }
    }
    let turning: Vec<usize> = turning
        .iter()
        .copied()
        .filter(|&blk| block_needed[blk])
        .collect();
    Some(PartPreview {
        pv,
        copy_sigs,
        turning,
    })
}

/// Lightweight error returned by `PartControls::evaluate` on a worker thread,
/// carrying its canonical ordering key so errors across parts are resolved in
/// the exact same order as `Controls::evaluate`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum PartControlError {
    /// Iterative group `plan_group` (index in `Controls::plan`) did not settle.
    LoopNotConverged { plan_group: usize },
    /// Global signal `signal` became NaN or infinite.
    NotFinite {
        signal: usize,
        block_type: &'static str,
    },
}

impl PartControlError {
    /// True when `self` would be reported before `other` by whole `Controls::evaluate`.
    pub(crate) fn precedes(&self, other: &Self) -> bool {
        match (self, other) {
            (
                PartControlError::LoopNotConverged { plan_group: a },
                PartControlError::LoopNotConverged { plan_group: b },
            ) => a < b,
            (PartControlError::LoopNotConverged { .. }, PartControlError::NotFinite { .. }) => true,
            (PartControlError::NotFinite { .. }, PartControlError::LoopNotConverged { .. }) => {
                false
            }
            (
                PartControlError::NotFinite { signal: a, .. },
                PartControlError::NotFinite { signal: b, .. },
            ) => a < b,
        }
    }
}

/// Measurement-dependency ownership of a control block.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum DepOwner {
    /// Depends on no circuit measurement (pure time / constant / measurement-free).
    None,
    /// Depends only on measurements owned by circuit part `p`.
    Part(usize),
    /// Depends on measurements from multiple parts or a non-part source.
    CrossPart,
}

impl DepOwner {
    fn merge(self, other: Self) -> Self {
        match (self, other) {
            (DepOwner::None, x) | (x, DepOwner::None) => x,
            (DepOwner::Part(a), DepOwner::Part(b)) if a == b => DepOwner::Part(a),
            _ => DepOwner::CrossPart,
        }
    }
}

/// How a single control block is assigned across per-part control subgraphs.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum BlockAssign {
    /// Owned exclusively by part `p` (moved into `PartControls[p]`).
    Unique(usize),
    /// Replicated across multiple parts as a stateless copy; `canonical_part`
    /// writes its outputs back to `Controls::values`.
    Shared { canonical_part: usize },
}

/// Verified partition plan produced before `t = 0+` (`Controls::plan_partition`)
/// and materialized right after `t = 0+` (`Controls::split_into_parts`).
pub(crate) struct ControlsPartitionPlan {
    n_parts: usize,
    assign: Vec<BlockAssign>,
    part_blocks: Vec<Vec<bool>>,
    part_meas_slots: Vec<Vec<usize>>,
    part_meas_map: Vec<Vec<u32>>,
    preview_targets: Vec<Option<Vec<usize>>>,
}

impl ControlsPartitionPlan {
    /// Global measurement slots read by part `p`, in local slot order.
    pub(crate) fn part_meas_slots(&self, p: usize) -> &[usize] {
        &self.part_meas_slots[p]
    }
}

/// Self-contained control subgraph evaluated independently for one circuit part.
///
/// Owns its single-part blocks (including stateful ones moved from `Controls`
/// after `t = 0+`) and local copies of any shared stateless sources. Grid
/// points are evaluated through the regular compiled `evaluate` path (preserving
/// `step_on_grid`, stateful commits and loop convergence bit-for-bit); instants
/// within a step use `preview_part` and `vertices_part`.
pub(crate) struct PartControls {
    blocks: Vec<Option<Box<dyn Block + Send>>>,
    block_types: Vec<&'static str>,
    group_plan_index: Vec<usize>,
    /// `(local_blk, global_blk)` for blocks moved exclusively from `Controls`.
    unique_blocks: Vec<(usize, usize)>,
    /// `(local_ni, global_ni)` for `Op::Init` nodes moved exclusively from `Controls`.
    unique_inits: Vec<(usize, usize)>,
    stateful: Vec<usize>,
    /// Global `(first_signal, count)` ranges canonically owned by this part for
    /// syncing back to `Controls::values`.
    sync_ranges: Vec<(u32, u32)>,
    h: f64,
    started: bool,
    values: Vec<f64>,
    loop_iterations: u64,
    ir: Program,
    preview_plan: PartPreview,
    detail_timing: bool,
    preview_calls: u64,
    preview_ns: u64,
}

impl PartControls {
    /// True when this part owns no control blocks.
    #[inline]
    pub(crate) fn is_empty(&self) -> bool {
        self.ir.nodes.is_empty()
    }

    /// Current grid-point signal values indexed by global signal index.
    #[inline]
    pub(crate) fn values(&self) -> &[f64] {
        &self.values
    }

    /// Evaluates and commits this part's control subgraph at grid point `t`,
    /// using only this part's local `measured` slice.
    #[inline(never)]
    pub(crate) fn evaluate(&mut self, t: f64, measured: &[f64]) -> Result<(), PartControlError> {
        if self.ir.nodes.is_empty() {
            return Ok(());
        }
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
                        self.blocks[nd.blk as usize]
                            .as_mut()
                            .expect("block present")
                            .evaluate(&ctx, values, &mut one);
                        values[first] = one[0];
                    }
                    Op::Gen => {
                        let out = &mut buf[..n];
                        self.blocks[nd.blk as usize]
                            .as_mut()
                            .expect("block present")
                            .evaluate(&ctx, values, out);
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
                continue;
            }
            let mut passes = 0;
            loop {
                let (mut change, mut scale) = (0.0_f64, 0.0_f64);
                let mut non_finite = false;
                for nd in ns.iter_mut() {
                    let (first, n) = (nd.o as usize, nd.n as usize);
                    if let Op::Gen = nd.op {
                        let out = &mut buf[..n];
                        self.blocks[nd.blk as usize]
                            .as_mut()
                            .expect("block present")
                            .evaluate(&ctx, values, out);
                        for (old, new) in values[first..first + n].iter_mut().zip(out.iter()) {
                            if !new.is_finite() {
                                non_finite = true;
                            }
                            change = change.max((new - *old).abs());
                            scale = scale.max(new.abs());
                            *old = *new;
                        }
                    } else {
                        let new = eval1(&mut nd.op, &ctx, values, terms, prods);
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
                    return Err(PartControlError::LoopNotConverged {
                        plan_group: self.group_plan_index[gi],
                    });
                }
            }
            self.loop_iterations += passes - 1;
        }
        let mut any_non_finite = false;
        for nd in &self.ir.nodes {
            let (first, n) = (nd.o as usize, nd.n as usize);
            for &v in &self.values[first..first + n] {
                any_non_finite |= !v.is_finite();
            }
        }
        if any_non_finite {
            return Err(self.first_non_finite());
        }
        for &i in &self.stateful {
            self.blocks[i]
                .as_mut()
                .expect("block present")
                .commit(&ctx, &self.values);
        }
        self.started = true;
        Ok(())
    }

    #[cold]
    fn first_non_finite(&self) -> PartControlError {
        let mut best: Option<(usize, &'static str)> = None;
        for nd in &self.ir.nodes {
            let (first, n) = (nd.o as usize, nd.n as usize);
            for k in first..first + n {
                if !self.values[k].is_finite() && best.is_none_or(|(b, _)| k < b) {
                    best = Some((k, self.block_types[nd.blk as usize]));
                }
            }
        }
        let (signal, block_type) = best.expect("a non-finite signal");
        PartControlError::NotFinite { signal, block_type }
    }

    /// Evaluates this part's preview sub-program at instant `t` within the step
    /// into `out`, reading this part's own grid-point values and states.
    #[inline]
    pub(crate) fn preview_part(&mut self, t: f64, out: &mut [f64]) {
        if !self.detail_timing {
            self.preview_part_untimed(t, out);
            return;
        }
        self.preview_calls += 1;
        if self.preview_calls % PREVIEW_SAMPLE == 0 {
            let started = crate::clock::Stopwatch::start();
            self.preview_part_untimed(t, out);
            self.preview_ns += (started.elapsed_s() * 1e9) as u64 * PREVIEW_SAMPLE;
        } else {
            self.preview_part_untimed(t, out);
        }
    }

    #[inline]
    fn preview_part_untimed(&self, t: f64, out: &mut [f64]) {
        let prog = &self.ir;
        let plan = &self.preview_plan;
        for &s in &plan.copy_sigs {
            let s = s as usize;
            out[s] = self.values[s];
        }
        let mut outputs = [0.0; MAX_OUTPUTS];
        for &ni in &plan.pv {
            let nd = &prog.nodes[ni as usize];
            let (first, n) = (nd.o as usize, nd.n as usize);
            match nd.op {
                Op::Gen => {
                    outputs[..n].copy_from_slice(&self.values[first..first + n]);
                    self.blocks[nd.blk as usize]
                        .as_ref()
                        .expect("block present")
                        .preview(t, out, &mut outputs[..n]);
                    out[first..first + n].copy_from_slice(&outputs[..n]);
                }
                _ => {
                    out[first] = prev1(&nd.op, t, out, &prog.terms, &prog.prods);
                }
            }
        }
    }

    /// True when any turning block (carrier) feeds this part's preview targets.
    #[inline]
    pub(crate) fn has_preview_vertices(&self) -> bool {
        self.preview_plan.has_vertices()
    }

    /// Writes the turning times strictly between `ta` and `tb` of blocks
    /// feeding this part's preview targets, in ascending order.
    pub(crate) fn vertices_part(&self, ta: f64, tb: f64, out: &mut Vec<f64>) {
        out.clear();
        for &i in &self.preview_plan.turning {
            self.blocks[i]
                .as_ref()
                .expect("block present")
                .vertices(ta, tb, out);
        }
        if self.preview_plan.turning.len() > 1 {
            out.sort_by(f64::total_cmp);
        }
    }

    /// True when signal `sig` is canonically owned by this part.
    #[inline]
    pub(crate) fn owns_signal(&self, sig: usize) -> bool {
        self.sync_ranges.iter().any(|&(first, n)| {
            let first = first as usize;
            sig >= first && sig < first + n as usize
        })
    }

    /// Copies every signal canonically owned by this part into `global_values`.
    #[inline]
    pub(crate) fn sync_outputs_to(&self, global_values: &mut [f64]) {
        for &(first, n) in &self.sync_ranges {
            let first = first as usize;
            let n = n as usize;
            global_values[first..first + n].copy_from_slice(&self.values[first..first + n]);
        }
    }

    /// Loop iterations accumulated since the last sync.
    #[inline]
    pub(crate) fn loop_iterations(&self) -> u64 {
        self.loop_iterations
    }

    /// Returns and resets loop iterations accumulated since the last sync.
    #[inline]
    pub(crate) fn take_loop_iterations(&mut self) -> u64 {
        std::mem::take(&mut self.loop_iterations)
    }

    /// Number of previews counted on this part with detail timing enabled.
    #[inline]
    pub(crate) fn preview_calls(&self) -> u64 {
        self.preview_calls
    }

    /// Estimated preview time on this part in seconds with detail timing enabled.
    #[inline]
    pub(crate) fn preview_seconds(&self) -> f64 {
        self.preview_ns as f64 * 1e-9
    }
}

impl Controls {
    /// Checks whether all control blocks can be partitioned into independent
    /// per-part `PartControls` subgraphs (allowing shared stateless sources to
    /// be replicated across parts). Returns `None` when any block depends on
    /// cross-part or non-part measurements, spans parts via a stateful block,
    /// accepts instants within a step, or uses a DLL.
    pub(crate) fn plan_partition(
        &self,
        n_parts: usize,
        interpolated: bool,
        measurement_owner: &[Option<usize>],
        part_read_signals: &[Vec<usize>],
        part_preview_signals: &[Option<Vec<usize>>],
    ) -> Option<ControlsPartitionPlan> {
        if self.is_empty()
            || !self.external.is_empty()
            || self.accepts_within_step(interpolated)
            || !self.ir.pv_ok
            || n_parts < 2
            || part_read_signals.len() != n_parts
            || part_preview_signals.len() != n_parts
        {
            return None;
        }
        let n_blocks = self.blocks.len();
        let n_signals = self.values.len();
        let prog = &self.ir;

        for targets in part_preview_signals.iter().flatten() {
            if targets.iter().any(|&s| s >= n_signals) {
                return None;
            }
        }
        let mut producer_block = vec![usize::MAX; n_signals];
        for (b, &(first, n)) in self.ranges.iter().enumerate() {
            for slot in &mut producer_block[first..first + n] {
                *slot = b;
            }
        }
        let mut node_of = vec![0usize; n_blocks];
        let mut block_group = vec![0usize; n_blocks];
        for (gi, g) in prog.groups.iter().enumerate() {
            for (offset, nd) in prog.nodes[g.start as usize..g.end as usize]
                .iter()
                .enumerate()
            {
                let blk = nd.blk as usize;
                node_of[blk] = g.start as usize + offset;
                block_group[blk] = gi;
            }
        }

        // Step 1: initial measurement ownership per block.
        let mut dep_owner = vec![DepOwner::None; n_blocks];
        for nd in &prog.nodes {
            let blk = nd.blk as usize;
            match nd.op {
                Op::Meas(slot) => {
                    dep_owner[blk] = match measurement_owner.get(slot).copied().flatten() {
                        Some(p) if p < n_parts => DepOwner::Part(p),
                        _ => DepOwner::CrossPart,
                    };
                }
                Op::Meas3(slot) => {
                    let a = measurement_owner.get(slot).copied().flatten();
                    let b = measurement_owner.get(slot + 1).copied().flatten();
                    let c = measurement_owner.get(slot + 2).copied().flatten();
                    dep_owner[blk] = match (a, b, c) {
                        (Some(p), Some(q), Some(r)) if p == q && q == r && p < n_parts => {
                            DepOwner::Part(p)
                        }
                        _ => DepOwner::CrossPart,
                    };
                }
                Op::Gen
                    if matches!(
                        self.labels[blk].1,
                        "measurement" | "three_phase_measurement"
                    ) =>
                {
                    return None;
                }
                _ => {}
            }
        }

        // Step 2: propagate measurement dependencies forward in plan order.
        for g in &prog.groups {
            let mut owner = DepOwner::None;
            for ni in g.start as usize..g.end as usize {
                let blk = prog.nodes[ni].blk as usize;
                owner = owner.merge(dep_owner[blk]);
                for &sig in &prog.node_inputs[ni] {
                    let src = producer_block[sig as usize];
                    if src != usize::MAX {
                        owner = owner.merge(dep_owner[src]);
                    }
                }
            }
            if owner == DepOwner::CrossPart {
                return None;
            }
            for ni in g.start as usize..g.end as usize {
                dep_owner[prog.nodes[ni].blk as usize] = owner;
            }
        }

        // Step 3: backward reachability from each part's signal readers and
        // measurement-owned blocks, preserving iterative groups atomically.
        let mut needed = vec![vec![false; n_blocks]; n_parts];
        let mut stack = Vec::new();
        let pull_part =
            |p: usize, seeds: &mut Vec<usize>, needed_p: &mut [bool]| -> Result<(), ()> {
                while let Some(b) = seeds.pop() {
                    if needed_p[b] {
                        continue;
                    }
                    if let DepOwner::Part(q) = dep_owner[b] {
                        if q != p {
                            return Err(());
                        }
                    }
                    let g = &prog.groups[block_group[b]];
                    for ni in g.start as usize..g.end as usize {
                        let b2 = prog.nodes[ni].blk as usize;
                        if !needed_p[b2] {
                            if let DepOwner::Part(q) = dep_owner[b2] {
                                if q != p {
                                    return Err(());
                                }
                            }
                            needed_p[b2] = true;
                            for &sig in &prog.node_inputs[ni] {
                                let src = producer_block[sig as usize];
                                if src != usize::MAX {
                                    seeds.push(src);
                                }
                            }
                        }
                    }
                }
                Ok(())
            };

        for p in 0..n_parts {
            stack.clear();
            for &sig in &part_read_signals[p] {
                let src = *producer_block.get(sig)?;
                if src == usize::MAX {
                    return None;
                }
                stack.push(src);
            }
            for (b, &owner) in dep_owner.iter().enumerate() {
                if owner == DepOwner::Part(p) {
                    stack.push(b);
                }
            }
            pull_part(p, &mut stack, &mut needed[p]).ok()?;
        }

        // Step 4: assign any remaining unreferenced measurement-free blocks
        // (e.g. blocks only observed by signal probes) to the single part
        // already using their inputs when unique, else part 0.
        for g in &prog.groups {
            let first_blk = prog.nodes[g.start as usize].blk as usize;
            if (0..n_parts).any(|p| needed[p][first_blk]) {
                continue;
            }
            let mut single_part: Option<usize> = None;
            let mut conflict = false;
            for inputs in &prog.node_inputs[g.start as usize..g.end as usize] {
                for &sig in inputs {
                    let src = producer_block[sig as usize];
                    if src == usize::MAX {
                        continue;
                    }
                    let mut users = (0..n_parts).filter(|&p| needed[p][src]);
                    if let Some(p0) = users.next() {
                        if users.next().is_none() {
                            match single_part {
                                None => single_part = Some(p0),
                                Some(prev) if prev != p0 => conflict = true,
                                _ => {}
                            }
                        }
                    }
                }
            }
            let target = if conflict {
                0
            } else {
                single_part.unwrap_or(0)
            };
            stack.clear();
            stack.push(first_blk);
            pull_part(target, &mut stack, &mut needed[target]).ok()?;
        }

        // Step 5: verify unique ownership or stateless replicability.
        let mut assign = vec![BlockAssign::Unique(0); n_blocks];
        for b in 0..n_blocks {
            let mut users = (0..n_parts).filter(|&p| needed[p][b]);
            let first = users.next().expect("every block assigned to a part");
            if users.next().is_none() {
                assign[b] = BlockAssign::Unique(first);
            } else {
                let ni = node_of[b];
                if prog.groups[block_group[b]].iterate
                    || self.block(b).has_state()
                    || matches!(
                        prog.nodes[ni].op,
                        Op::Init { .. } | Op::Meas(_) | Op::Meas3(_)
                    )
                    || self.block(b).clone_stateless().is_none()
                {
                    return None;
                }
                assign[b] = BlockAssign::Shared {
                    canonical_part: first,
                };
            }
        }

        // Step 6: build per-part local measurement mappings (contiguous triplets
        // for `ThreePhaseMeasurement`).
        let n_meas = measurement_owner.len();
        let mut part_meas_slots = vec![Vec::new(); n_parts];
        let mut part_meas_map = vec![vec![u32::MAX; n_meas]; n_parts];
        for p in 0..n_parts {
            let slots = &mut part_meas_slots[p];
            let map = &mut part_meas_map[p];
            for nd in &prog.nodes {
                if !needed[p][nd.blk as usize] {
                    continue;
                }
                match nd.op {
                    Op::Meas(slot) => {
                        let local = slots.len() as u32;
                        slots.push(slot);
                        map[slot] = local;
                    }
                    Op::Meas3(slot) => {
                        let local = slots.len() as u32;
                        slots.push(slot);
                        slots.push(slot + 1);
                        slots.push(slot + 2);
                        map[slot] = local;
                        map[slot + 1] = local + 1;
                        map[slot + 2] = local + 2;
                    }
                    _ => {}
                }
            }
        }

        Some(ControlsPartitionPlan {
            n_parts,
            assign,
            part_blocks: needed,
            part_meas_slots,
            part_meas_map,
            preview_targets: part_preview_signals.to_vec(),
        })
    }

    /// Materializes independent per-part `PartControls` from a verified `plan`,
    /// moving single-part blocks out of `self` (preserving their `t = 0+` state
    /// and `Op::Init` values) and cloning shared stateless blocks.
    pub(crate) fn split_into_parts(&mut self, plan: &ControlsPartitionPlan) -> Vec<PartControls> {
        let n_parts = plan.n_parts;
        let n_signals = self.values.len();
        let n_nodes = self.ir.nodes.len();
        let mut global_is_pv = vec![false; n_nodes];
        for &ni in &self.ir.pv {
            global_is_pv[ni as usize] = true;
        }
        let mut out = Vec::with_capacity(n_parts);
        for p in 0..n_parts {
            let selected = &plan.part_blocks[p];
            let meas_map = &plan.part_meas_map[p];
            let mut local_prog = Program {
                nodes: Vec::new(),
                groups: Vec::new(),
                terms: Vec::new(),
                prods: Vec::new(),
                pv: Vec::new(),
                pv_ok: true,
                producer_node: vec![u32::MAX; n_signals],
                node_inputs: Vec::new(),
            };
            let mut local_blocks: Vec<Option<Box<dyn Block + Send>>> = Vec::new();
            let mut block_types: Vec<&'static str> = Vec::new();
            let mut group_plan_index: Vec<usize> = Vec::new();
            let mut unique_blocks: Vec<(usize, usize)> = Vec::new();
            let mut unique_inits: Vec<(usize, usize)> = Vec::new();
            let mut stateful: Vec<usize> = Vec::new();
            let mut turning: Vec<usize> = Vec::new();
            let mut sync_ranges: Vec<(u32, u32)> = Vec::new();

            for (gi, g) in self.ir.groups.iter().enumerate() {
                let first_blk = self.ir.nodes[g.start as usize].blk as usize;
                if !selected[first_blk] {
                    debug_assert!((g.start as usize..g.end as usize)
                        .all(|ni| !selected[self.ir.nodes[ni].blk as usize]));
                    continue;
                }
                let start = local_prog.nodes.len() as u32;
                group_plan_index.push(gi);
                for ni in g.start as usize..g.end as usize {
                    let nd = &self.ir.nodes[ni];
                    let blk = nd.blk as usize;
                    debug_assert!(selected[blk]);
                    let local_blk = local_blocks.len();
                    let local_ni = local_prog.nodes.len();
                    let boxed: Box<dyn Block + Send> = match plan.assign[blk] {
                        BlockAssign::Unique(owner) => {
                            debug_assert_eq!(owner, p);
                            unique_blocks.push((local_blk, blk));
                            sync_ranges.push((nd.o, nd.n));
                            self.blocks[blk]
                                .take()
                                .expect("unique block still in Controls")
                                .into_built_in()
                        }
                        BlockAssign::Shared { canonical_part } => {
                            if canonical_part == p {
                                sync_ranges.push((nd.o, nd.n));
                            }
                            self.block(blk)
                                .clone_stateless()
                                .expect("shared block is stateless and replicable")
                        }
                    };
                    if boxed.has_state() {
                        stateful.push(local_blk);
                    }
                    if boxed.has_vertices() {
                        turning.push(local_blk);
                    }
                    local_blocks.push(Some(boxed));
                    block_types.push(self.labels[blk].1);

                    let local_op = match nd.op {
                        Op::Const(c) => Op::Const(c),
                        Op::Gain { i, k } => Op::Gain { i, k },
                        Op::Sum2 { a, b, sa, sb } => Op::Sum2 { a, b, sa, sb },
                        Op::SumN { at, len } => {
                            let new_at = local_prog.terms.len() as u32;
                            local_prog.terms.extend_from_slice(
                                &self.ir.terms[at as usize..(at + len) as usize],
                            );
                            Op::SumN { at: new_at, len }
                        }
                        Op::ProdN { at, len } => {
                            let new_at = local_prog.prods.len() as u32;
                            local_prog.prods.extend_from_slice(
                                &self.ir.prods[at as usize..(at + len) as usize],
                            );
                            Op::ProdN { at: new_at, len }
                        }
                        Op::Quot { n, d, guard } => Op::Quot { n, d, guard },
                        Op::Cmp { a, b } => Op::Cmp { a, b },
                        Op::CmpTips { a, b, ref tips } => Op::CmpTips {
                            a,
                            b,
                            tips: tips.clone(),
                        },
                        Op::Lim { i, min, max } => Op::Lim { i, min, max },
                        Op::Dead { i, lo, hi } => Op::Dead { i, lo, hi },
                        Op::Meas(slot) => {
                            let local = meas_map[slot];
                            debug_assert_ne!(local, u32::MAX);
                            Op::Meas(local as usize)
                        }
                        Op::Meas3(slot) => {
                            let local = meas_map[slot];
                            debug_assert_ne!(local, u32::MAX);
                            debug_assert_eq!(meas_map[slot + 1], local + 1);
                            debug_assert_eq!(meas_map[slot + 2], local + 2);
                            Op::Meas3(local as usize)
                        }
                        Op::Init { i, value } => {
                            if matches!(plan.assign[blk], BlockAssign::Unique(_)) {
                                unique_inits.push((local_ni, ni));
                            }
                            Op::Init { i, value }
                        }
                        Op::Tri { f, min, max, phase } => Op::Tri { f, min, max, phase },
                        Op::Sine {
                            amplitude,
                            omega,
                            phase_rad,
                            offset,
                        } => Op::Sine {
                            amplitude,
                            omega,
                            phase_rad,
                            offset,
                        },
                        Op::Step {
                            time_s,
                            before,
                            after,
                        } => Op::Step {
                            time_s,
                            before,
                            after,
                        },
                        Op::Ramp {
                            start_time_s,
                            slope_per_s,
                            initial,
                        } => Op::Ramp {
                            start_time_s,
                            slope_per_s,
                            initial,
                        },
                        Op::Gen => Op::Gen,
                    };

                    for slot in &mut local_prog.producer_node[nd.o as usize..(nd.o + nd.n) as usize]
                    {
                        *slot = local_ni as u32;
                    }
                    local_prog.node_inputs.push(self.ir.node_inputs[ni].clone());
                    if global_is_pv[ni] {
                        local_prog.pv.push(local_ni as u32);
                    }
                    local_prog.nodes.push(Node {
                        o: nd.o,
                        n: nd.n,
                        blk: local_blk as u32,
                        op: local_op,
                    });
                }
                local_prog.groups.push(Group {
                    start,
                    end: local_prog.nodes.len() as u32,
                    iterate: g.iterate,
                });
            }

            let preview_plan = match &plan.preview_targets[p] {
                Some(targets) => build_part_preview(
                    &local_prog,
                    &turning,
                    local_blocks.len(),
                    n_signals,
                    targets,
                )
                .expect("verified preview targets"),
                None => {
                    let all_targets: Vec<usize> = local_prog
                        .nodes
                        .iter()
                        .flat_map(|nd| nd.o as usize..(nd.o + nd.n) as usize)
                        .collect();
                    build_part_preview(
                        &local_prog,
                        &turning,
                        local_blocks.len(),
                        n_signals,
                        &all_targets,
                    )
                    .expect("valid local program")
                }
            };

            out.push(PartControls {
                blocks: local_blocks,
                block_types,
                group_plan_index,
                unique_blocks,
                unique_inits,
                stateful,
                sync_ranges,
                h: self.h,
                started: self.started,
                values: self.values.clone(),
                loop_iterations: 0,
                ir: local_prog,
                preview_plan,
                detail_timing: self.detail_timing,
                preview_calls: 0,
                preview_ns: 0,
            });
        }
        out
    }

    /// Reclaims single-part blocks, `Op::Init` states, signal values, loop
    /// iteration counts and preview timings from `parts` back into `self` so
    /// whole-circuit evaluation can seamlessly continue from the exact state
    /// reached by `PartControls`.
    #[allow(dead_code)]
    pub(crate) fn reclaim_from_parts(&mut self, parts: &mut [Option<Box<PartControls>>]) {
        for slot in parts.iter_mut() {
            let Some(mut pc) = slot.take() else {
                continue;
            };
            pc.sync_outputs_to(&mut self.values);
            self.loop_iterations += pc.take_loop_iterations();
            if pc.preview_calls > 0 {
                self.preview_calls
                    .fetch_add(pc.preview_calls, Ordering::Relaxed);
                self.preview_ns.fetch_add(pc.preview_ns, Ordering::Relaxed);
            }
            self.started |= pc.started;
            for &(local_blk, global_blk) in &pc.unique_blocks {
                let b = pc.blocks[local_blk].take().expect("unique block present");
                self.blocks[global_blk] = Some(StoredBlock::BuiltIn(b));
            }
            for &(local_ni, global_ni) in &pc.unique_inits {
                if let (
                    Op::Init { value: src, .. },
                    Op::Init {
                        value: ref mut dst, ..
                    },
                ) = (&pc.ir.nodes[local_ni].op, &mut self.ir.nodes[global_ni].op)
                {
                    *dst = *src;
                }
            }
        }
    }
}
