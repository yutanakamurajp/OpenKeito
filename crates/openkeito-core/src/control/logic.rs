//! The blocks with a discrete state: timer, flip-flop, hysteresis, track and
//! hold, periodic sampler and derivative (format "0.14"). Each computes its
//! next state in `evaluate` from the state committed at the grid point
//! before, and keeps it at `commit`.

use openkeito_model as model;

use super::{Block, Build, Context};

/// Rounding allowed when a time is compared with a grid point, as a fraction
/// of the time step (as for the step block and the switching actions).
const GRID_TOLERANCE: f64 = 1e-9;

#[inline]
fn truth(v: f64) -> bool {
    v >= 0.5
}

#[inline]
fn logical(b: bool) -> f64 {
    if b {
        1.0
    } else {
        0.0
    }
}

/// On-delay or off-delay timer.
pub(super) struct Timer {
    input: usize,
    delay: f64,
    off_delay: bool,
    /// On-delay: the first grid point of the present run of true inputs.
    /// Off-delay: the first grid point of the present run of false inputs
    /// after a true one. `None` when there is no such run.
    since: Option<f64>,
    next_since: Option<f64>,
    /// The input at the grid point before was true.
    on: bool,
    next_on: bool,
    /// The delay starts at an instant within a step (`accept`).
    from_instant: bool,
    /// The instants within the present step that `take_instant` took in,
    /// in increasing order, each with the state (`on`, `since`) before it:
    /// `rewind` goes back to them when the solver discards a part.
    taken: Vec<(f64, bool, Option<f64>)>,
}

impl Timer {
    pub fn new(t: &model::Timer, b: &Build) -> Self {
        Timer {
            input: b.signal(&t.input),
            delay: t.delay_s,
            off_delay: t.mode == model::TimerMode::OffDelay,
            since: None,
            next_since: None,
            on: false,
            next_on: false,
            from_instant: t.count_from == model::TimerStart::Instant,
            taken: Vec::new(),
        }
    }

    /// The output at `t` for a run that started at `since`, with `tol` of
    /// rounding.
    fn output(&self, on: bool, since: Option<f64>, t: f64, tol: f64) -> f64 {
        let elapsed = |s: f64| t - s >= self.delay - tol;
        if self.off_delay {
            logical(on || since.is_some_and(|s| !elapsed(s)))
        } else {
            logical(on && since.is_some_and(elapsed))
        }
    }
}

impl Block for Timer {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        let on = truth(signals[self.input]);
        let (was_on, since) = if ctx.start {
            (false, None)
        } else {
            (self.on, self.since)
        };
        self.next_since = if self.off_delay {
            match (on, was_on) {
                (true, _) => None,
                // The input has just become false.
                (false, true) => Some(ctx.t),
                (false, false) => since,
            }
        } else if on {
            since.or(Some(ctx.t))
        } else {
            None
        };
        self.next_on = on;
        out[0] = self.output(on, self.next_since, ctx.t, GRID_TOLERANCE * ctx.h);
    }
    fn has_state(&self) -> bool {
        true
    }
    fn commit(&mut self, _ctx: &Context, _signals: &[f64]) {
        self.since = self.next_since;
        self.on = self.next_on;
        self.taken.clear();
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn preview(&self, t: f64, signals: &[f64], out: &mut [f64]) {
        let on = truth(signals[self.input]);
        // A run that begins within the step began at an instant that the
        // preview does not know: an on-delay of 0 follows the input, a longer
        // one waits for the grid point; an off-delay holds its 1.
        let since = if self.off_delay {
            if on {
                None
            } else if self.on {
                (self.delay > 0.0).then_some(t)
            } else {
                self.since
            }
        } else if on {
            self.since.or((self.delay == 0.0).then_some(t))
        } else {
            None
        };
        out[0] = self.output(on, since, t, 0.0);
    }
    fn accept(&mut self, t: f64, signals: &[f64]) {
        // The input at an instant within a step at which the solver switched
        // elements: a run that begins here starts its delay here, and the
        // state goes on from it (as if this were a grid point). A timer that
        // counts from grid points (the default) takes nothing in here.
        if !self.from_instant {
            return;
        }
        let on = truth(signals[self.input]);
        self.since = if self.off_delay {
            match (on, self.on) {
                (true, _) => None,
                (false, true) => Some(t),
                (false, false) => self.since,
            }
        } else if on {
            self.since.or(Some(t))
        } else {
            None
        };
        self.on = on;
    }
    fn accepts(&self) -> bool {
        self.from_instant && self.delay > 0.0
    }
    fn accepts_only_at_instants(&self) -> bool {
        true
    }
    fn instant_pending(&self, signals: &[f64]) -> bool {
        self.from_instant && self.delay > 0.0 && truth(signals[self.input]) != self.on
    }
    fn take_instant(&mut self, t: f64, signals: &[f64]) {
        if !self.from_instant || self.delay <= 0.0 {
            return;
        }
        self.taken.push((t, self.on, self.since));
        self.accept(t, signals);
    }
    fn rewind(&mut self, t: f64) {
        while let Some(&(at, on, since)) = self.taken.last() {
            if at <= t {
                break;
            }
            self.on = on;
            self.since = since;
            self.taken.pop();
        }
    }
    fn has_vertices(&self) -> bool {
        self.delay > 0.0
    }
    fn vertices(&self, ta: f64, tb: f64, out: &mut Vec<f64>) {
        // The delay of a run that began at a grid point runs out at a known
        // time: an on-delay rises there, an off-delay falls.
        let running = if self.off_delay { !self.on } else { self.on };
        if let Some(s) = self.since.filter(|_| running) {
            let mut v = s + self.delay;
            // The first time at which `preview` sees the delay run out.
            while v - s < self.delay {
                v = f64::from_bits(v.to_bits() + 1);
            }
            if ta < v && v < tb {
                out.push(v);
            }
        }
    }
}

/// The output of a flip-flop or of a hysteresis: `set` and `reset` at once
/// give the dominant one.
#[inline]
fn bistable(set: bool, reset: bool, set_dominant: bool, before: f64) -> f64 {
    match (set, reset) {
        (true, true) => logical(set_dominant),
        (true, false) => 1.0,
        (false, true) => 0.0,
        (false, false) => before,
    }
}

/// Set-reset flip-flop.
pub(super) struct FlipFlop {
    set: usize,
    reset: Option<usize>,
    set_dominant: bool,
    initial: f64,
    q: f64,
    next: f64,
}

impl FlipFlop {
    pub fn new(f: &model::FlipFlop, b: &Build) -> Self {
        FlipFlop {
            set: b.signal(&f.set),
            reset: f.reset.as_deref().map(|r| b.signal(r)),
            set_dominant: f.dominant == model::Dominant::Set,
            initial: f.initial_output,
            q: f.initial_output,
            next: f.initial_output,
        }
    }

    fn output(&self, signals: &[f64], before: f64) -> f64 {
        let set = truth(signals[self.set]);
        let reset = self.reset.is_some_and(|r| truth(signals[r]));
        bistable(set, reset, self.set_dominant, before)
    }
}

impl Block for FlipFlop {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        let before = if ctx.start { self.initial } else { self.q };
        self.next = self.output(signals, before);
        out[0] = self.next;
    }
    fn has_state(&self) -> bool {
        true
    }
    fn commit(&mut self, _ctx: &Context, _signals: &[f64]) {
        self.q = self.next;
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        out[0] = self.output(signals, self.q);
    }
    fn accept(&mut self, _t: f64, signals: &[f64]) {
        self.q = self.output(signals, self.q);
    }
    fn accepts(&self) -> bool {
        true
    }
}

/// Two-threshold switch.
pub(super) struct Hysteresis {
    input: usize,
    lower: f64,
    upper: f64,
    initial: f64,
    q: f64,
    next: f64,
}

impl Hysteresis {
    pub fn new(h: &model::Hysteresis, b: &Build) -> Self {
        Hysteresis {
            input: b.signal(&h.input),
            lower: h.lower,
            upper: h.upper,
            initial: h.initial_output,
            q: h.initial_output,
            next: h.initial_output,
        }
    }

    fn output(&self, signals: &[f64], before: f64) -> f64 {
        let u = signals[self.input];
        // upper > lower: never both.
        bistable(u > self.upper, u < self.lower, false, before)
    }
}

impl Block for Hysteresis {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        let before = if ctx.start { self.initial } else { self.q };
        self.next = self.output(signals, before);
        out[0] = self.next;
    }
    fn has_state(&self) -> bool {
        true
    }
    fn commit(&mut self, _ctx: &Context, _signals: &[f64]) {
        self.q = self.next;
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        out[0] = self.output(signals, self.q);
    }
    fn accept(&mut self, _t: f64, signals: &[f64]) {
        self.q = self.output(signals, self.q);
    }
    fn accepts(&self) -> bool {
        true
    }
}

/// Track and hold.
pub(super) struct SampleHold {
    input: usize,
    hold: usize,
    initial: Option<f64>,
    /// The output and the hold signal at the grid point before.
    y: f64,
    held: bool,
    next: f64,
    next_held: bool,
}

impl SampleHold {
    pub fn new(s: &model::SampleHold, b: &Build) -> Self {
        SampleHold {
            input: b.signal(&s.input),
            hold: b.signal(&s.hold),
            initial: s.initial_output,
            y: 0.0,
            held: false,
            next: 0.0,
            next_held: false,
        }
    }
}

impl Block for SampleHold {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        let u = signals[self.input];
        let hold = truth(signals[self.hold]);
        self.next = if ctx.start {
            if hold {
                self.initial.unwrap_or(u)
            } else {
                u
            }
        } else if hold && self.held {
            self.y
        } else {
            u
        };
        self.next_held = hold;
        out[0] = self.next;
    }
    fn has_state(&self) -> bool {
        true
    }
    fn commit(&mut self, _ctx: &Context, _signals: &[f64]) {
        self.y = self.next;
        self.held = self.next_held;
    }
    fn has_preview(&self) -> bool {
        true
    }
    fn preview(&self, _t: f64, signals: &[f64], out: &mut [f64]) {
        out[0] = if truth(signals[self.hold]) && self.held {
            self.y
        } else {
            signals[self.input]
        };
    }
}

/// Periodic sampler with a zero-order hold.
pub(super) struct Sampler {
    input: usize,
    period: f64,
    offset: f64,
    initial: f64,
    /// The input at the grid point before.
    u: f64,
    /// The output.
    y: f64,
    /// Index of the first sampling instant not yet taken: a whole number,
    /// kept as a float so that a period far shorter than the time step
    /// (whose indices exceed every integer type) cannot overflow.
    n: f64,
    next_y: f64,
    next_n: f64,
}

impl Sampler {
    pub fn new(s: &model::Sampler, b: &Build) -> Self {
        Sampler {
            input: b.signal(&s.input),
            period: s.period_s,
            offset: s.offset_s,
            initial: s.initial_output,
            u: 0.0,
            y: s.initial_output,
            n: 0.0,
            next_y: s.initial_output,
            next_n: 0.0,
        }
    }

    /// The sampling instant `n`.
    #[inline]
    fn instant(&self, n: f64) -> f64 {
        self.offset + n * self.period
    }

    /// The last sampling instant at or before `t` (within `tol`), when it is
    /// not before instant `from`.
    fn last_instant(&self, t: f64, tol: f64, from: f64) -> Option<f64> {
        if t + tol < self.offset {
            return None;
        }
        let mut n = ((t + tol - self.offset) / self.period).floor();
        // Rounding of the quotient: step to the exact last instant. It is
        // off by one at most; beyond 2^53, where n - 1 is n, the bound ends
        // the search.
        for _ in 0..4 {
            if n > 0.0 && self.instant(n) > t + tol {
                n -= 1.0;
            } else {
                break;
            }
        }
        for _ in 0..4 {
            if self.instant(n + 1.0) <= t + tol {
                n += 1.0;
            } else {
                break;
            }
        }
        (n >= from).then_some(n)
    }
}

impl Block for Sampler {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        let u = signals[self.input];
        let tol = GRID_TOLERANCE * ctx.h;
        let (from, before) = if ctx.start {
            (0.0, self.initial)
        } else {
            (self.n, self.y)
        };
        (self.next_y, self.next_n) = match self.last_instant(ctx.t, tol, from) {
            Some(n) => {
                let tn = self.instant(n);
                let y = if ctx.start || tn >= ctx.t - tol {
                    u
                } else {
                    // The input in a straight line between the grid points
                    // around the instant.
                    let t0 = ctx.t - ctx.h;
                    self.u + (u - self.u) * ((tn - t0) / ctx.h)
                };
                (y, n + 1.0)
            }
            None => (before, from),
        };
        out[0] = self.next_y;
    }
    fn has_state(&self) -> bool {
        true
    }
    fn commit(&mut self, _ctx: &Context, signals: &[f64]) {
        self.u = signals[self.input];
        self.y = self.next_y;
        self.n = self.next_n;
    }
}

/// Backward difference.
pub(super) struct Derivative {
    input: usize,
    initial: f64,
    /// The input at the grid point before.
    u: f64,
}

impl Derivative {
    pub fn new(d: &model::Derivative, b: &Build) -> Self {
        Derivative {
            input: b.signal(&d.input),
            initial: d.initial_output,
            u: 0.0,
        }
    }
}

impl Block for Derivative {
    fn evaluate(&mut self, ctx: &Context, signals: &[f64], out: &mut [f64]) {
        out[0] = if ctx.start {
            self.initial
        } else {
            (signals[self.input] - self.u) / ctx.h
        };
    }
    fn has_state(&self) -> bool {
        true
    }
    fn commit(&mut self, _ctx: &Context, signals: &[f64]) {
        self.u = signals[self.input];
    }
}
