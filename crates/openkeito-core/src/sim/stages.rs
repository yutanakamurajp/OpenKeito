//! The stages of every kind of step of a run.

use openkeito_model::Method;

use crate::element::Stage;

/// The conditions of a run that its elements receive in `prepare`: the time
/// step, the method and the stages of every kind of step. A stage at
/// `time_fraction` f of a step from t0 to t1 is solved at t0 + f (t1 - t0);
/// t1 - t0 is `time_step_s` except at t = 0+.
#[derive(Debug, Clone)]
pub struct Stages {
    /// The fixed time step h in seconds.
    pub time_step_s: f64,
    pub method: Method,
    /// A regular step.
    pub regular: Vec<Stage>,
    /// The step that follows a switching action.
    pub after_event: Vec<Stage>,
    /// Two backward-Euler half steps. They follow every action under the
    /// trapezoidal rule, and a diode that stopped conducting at a current
    /// zero under 2S-DIRK.
    pub half_steps: Vec<Stage>,
    /// A step of 2S-DIRK, whatever the method of the run: the short parts in
    /// which a step that overshot is solved again (`overshoot.rs`).
    pub graded: Vec<Stage>,
    /// The steps that follow a corner of a source under the trapezoidal rule
    /// (`after_corner`).
    pub after_corner: Vec<Stage>,
    /// The solution at t = 0+: backward Euler over a negligible interval
    /// eps = 1e-6 h, with the sources at its end, which gives the voltages
    /// and currents for the first output row. States are not changed. A
    /// capacitor whose voltage a source dictates carries C dv/dt there,
    /// which needs the source at eps, not at 0.
    ///
    /// The trapezoidal rule needs the derivatives at t = 0+. A first
    /// negligible step, with the sources at t = 0, takes up any jump caused
    /// by initial conditions that contradict the sources and keeps the
    /// states (they then belong to t = 0, where the first step starts); the
    /// second one, with the sources at eps and not kept, yields consistent
    /// derivatives.
    pub initial: Vec<Stage>,
    /// Length eps of the interval of `initial`.
    pub initial_interval: f64,
    /// Solution that decides the diode states after a switching action: one
    /// backward-Euler step of length 1/alpha with the matrix of the regular
    /// stages, not kept.
    pub probe: Stage,
}

/// The coefficient gamma of `after_corner`: the root in (0.18, 0.19) of
/// u + b = 1, with u and b as there.
const CORNER_GAMMA: f64 = 0.185_547_626_761_475_7;

/// A step that uses no derivative from before it, for the trapezoidal rule
/// after a corner of a source: three stages of a diagonally implicit
/// Runge-Kutta method with one coefficient gamma,
///
///   Y1 = y0 + h gamma f1
///   Y2 = y0 + h ((u - gamma) f1 + gamma f2)
///   y1 = y0 + h ((1 - gamma - b) f1 + b f2 + gamma f3)
///
/// at the fractions gamma, u and 1 of the step. Four conditions fix gamma, u
/// and b:
/// - order 2: gamma (1 - gamma - b) + b u + gamma = 1/2;
/// - the derivative f3 that the next step starts with is of order 2 also for
///   a quantity that the circuit fixes algebraically. The backward-Euler half
///   steps and 2S-DIRK are of order 1 there (h/4 and 0.35 h times the second
///   derivative), an error that the trapezoidal rule would keep as an
///   alternation;
/// - 1 - gamma - b = u - gamma: y1 = Y2 + h ((b - gamma) f2 + gamma f3), so
///   that an element keeps one derivative, as in every other step.
///
/// The conditions have three other solutions. gamma = 0.2244 and 0.4195
/// overshoot by 14 %, and gamma = 0.4195 has u < gamma: its second stage goes
/// back in time. gamma = 0.9062 has u = 1.66, beyond the end of the step.
///
/// The last stage ends the step, so a mode far faster than the step is damped
/// to zero (L-stable); on the negative real axis the stability function is
/// never below -0.0082 (2S-DIRK: -0.207), so it hardly overshoots.
fn after_corner(h: f64) -> Vec<Stage> {
    let g = CORNER_GAMMA;
    let d = 0.5 - 2.0 * g + g * g;
    let u = g * (1.0 - 3.0 * g + g * g) / d;
    let b = d / (u - g);
    let stage = |c, time_fraction, commit| Stage {
        alpha: 1.0 / (g * h),
        c,
        time_fraction,
        commit,
    };
    vec![
        stage(0.0, g, false),
        stage((u - g) / g, u, true),
        stage((b - g) / g, 1.0, true),
    ]
}

impl Stages {
    pub fn new(method: Method, h: f64) -> Stages {
        let gamma = 1.0 - std::f64::consts::FRAC_1_SQRT_2;
        let graded = {
            let alpha = 1.0 / (gamma * h);
            vec![
                Stage {
                    alpha,
                    c: 0.0,
                    time_fraction: gamma,
                    commit: false,
                },
                Stage {
                    alpha,
                    c: (1.0 - gamma) / gamma,
                    time_fraction: 1.0,
                    commit: true,
                },
            ]
        };
        let (regular, after_event): (Vec<Stage>, Vec<Stage>) = match method {
            Method::TwoStageDirk => (graded.clone(), graded.clone()),
            Method::Trapezoidal => {
                let alpha = 2.0 / h;
                let half = |time_fraction| Stage {
                    alpha,
                    c: 0.0,
                    time_fraction,
                    commit: true,
                };
                (
                    vec![Stage {
                        alpha,
                        c: 1.0,
                        time_fraction: 1.0,
                        commit: true,
                    }],
                    vec![half(0.5), half(1.0)],
                )
            }
        };
        let alpha = regular[0].alpha;
        let half_alpha = 2.0 / h;
        let initial_alpha = 1.0 / (1e-6 * h);
        let initial = Stage {
            alpha: initial_alpha,
            c: 0.0,
            time_fraction: 1.0,
            commit: false,
        };
        let initial_stages = match method {
            Method::TwoStageDirk => vec![initial],
            Method::Trapezoidal => vec![
                Stage {
                    commit: true,
                    time_fraction: 0.0,
                    ..initial
                },
                initial,
            ],
        };
        let half_steps: Vec<Stage> = [0.5, 1.0]
            .iter()
            .map(|&time_fraction| Stage {
                alpha: half_alpha,
                c: 0.0,
                time_fraction,
                commit: true,
            })
            .collect();
        Stages {
            time_step_s: h,
            method,
            regular,
            after_event,
            half_steps,
            graded,
            after_corner: after_corner(h),
            initial: initial_stages,
            initial_interval: 1.0 / initial_alpha,
            probe: Stage {
                alpha,
                c: 0.0,
                time_fraction: 1.0 / (alpha * h),
                commit: false,
            },
        }
    }

    /// The stage coefficient of the regular stages.
    pub fn alpha(&self) -> f64 {
        self.regular[0].alpha
    }

    /// Every stage coefficient of the run: the regular stages, the
    /// backward-Euler half steps and the negligible step at t = 0+.
    pub fn alphas(&self) -> [f64; 3] {
        [
            self.alpha(),
            self.half_steps[0].alpha,
            self.initial[0].alpha,
        ]
    }
}

/// The kinds of step of a run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum StepKind {
    Regular,
    AfterEvent,
    HalfSteps,
    /// `HalfSteps` after another element acted at the instant at which a diode
    /// stopped conducting, or for a `Damping` that has nothing to do with a
    /// gap: what was cut or closed there may overshoot in them.
    HalfStepsAfterCut,
    Graded,
    AfterCorner,
}

impl StepKind {
    /// True for half steps that hide an overshoot (`overshoot.rs`): those that
    /// follow an action under the trapezoidal rule, those after a diode
    /// opened at a current zero while something else acted, and those of
    /// a `Damping` that has nothing to do with what else acts in them. (A diode
    /// alone cuts no more than the current that is left at the grid point after
    /// its zero: the half steps take that away, as they should.)
    pub fn hides_overshoot(self, method: Method) -> bool {
        match self {
            StepKind::AfterEvent => method == Method::Trapezoidal,
            StepKind::HalfStepsAfterCut => true,
            _ => false,
        }
    }
}

/// The stages of a part of a time step (at most three).
#[derive(Debug, Clone, Copy)]
pub(super) struct Part {
    stages: [Stage; 3],
    len: usize,
}

impl Part {
    pub fn stages(&self) -> &[Stage] {
        &self.stages[..self.len]
    }

    /// The stage coefficient, the same in every stage.
    pub fn alpha(&self) -> f64 {
        self.stages[0].alpha
    }
}

/// Why a stretch of time is taken with backward-Euler half steps under
/// either method (`Simulator::damping`). A new reason is a variant here with
/// its length in `until`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Damping {
    /// The start of a trapezoidal run (`Simulator::damp_start`).
    Start,
    /// A gap sparked over (`Simulator::diode_events`).
    Sparkover,
    /// The voltage of a gap that sparked over still falls fast
    /// (`Simulator::extend_damping`).
    Falling,
    /// In a step whose states were settled again at one instant, a part ends
    /// without an action (`Simulator::step_split`); under the trapezoidal rule
    /// not at a corner of a source, after which `after_corner` damps.
    SettledAgain,
    /// An action is followed by a rest of the step shorter than `min_part`
    /// (`is_short`), or, in a part that floated, than `SAFE_PART`: too short to
    /// damp a mode that is slower than it and faster than the step.
    ShortRest,
    /// A short part before the end of the step was solved with the stage
    /// coefficient of a longer one (`Stages::stiff_part`): what is fast waits for
    /// the rest of the step.
    StiffPart,
}

impl Damping {
    /// True when the half steps are for the voltage of a gap, which must not
    /// come to zero in them: nothing goes before them. The others are looked
    /// at for an overshoot, and short parts go before them.
    pub(super) fn of_gap(self) -> bool {
        matches!(self, Damping::Sparkover | Damping::Falling)
    }

    /// The time up to which the damping lasts that begins at `t`, for steps
    /// of `h`; `t1` is the end of the step that holds `t`.
    pub(super) fn until(self, method: Method, t: f64, t1: f64, h: f64) -> f64 {
        match self {
            Damping::Start | Damping::Sparkover | Damping::Falling => t + h,
            // The trapezoidal rule keeps what the rest of the step, which
            // can be short, leaves of a fast mode, with a change of sign at
            // every step: the next step is damped too. 2S-DIRK damps such a
            // mode itself after one overshoot, and a longer stretch would
            // only take energy from the slow modes of the same matrix.
            Damping::SettledAgain => match method {
                Method::Trapezoidal => t1 + h,
                Method::TwoStageDirk => t1,
            },
            Damping::StiffPart => match method {
                Method::Trapezoidal => t1,
                Method::TwoStageDirk => t,
            },
            // 2S-DIRK damps such a mode in the next step itself.
            Damping::ShortRest => match method {
                Method::Trapezoidal => t1 + h,
                Method::TwoStageDirk => t,
            },
        }
    }
}

impl Stages {
    /// The part of a time step from `t0` to `t1`: 1 for a whole one.
    pub(super) fn fraction(&self, t0: f64, t1: f64) -> f64 {
        let fraction = (t1 - t0) / self.time_step_s;
        if fraction > 1.0 - 1e-9 {
            1.0
        } else {
            fraction
        }
    }

    pub(super) fn of(&self, kind: StepKind) -> &[Stage] {
        match kind {
            StepKind::Regular => &self.regular,
            StepKind::AfterEvent => &self.after_event,
            StepKind::HalfSteps | StepKind::HalfStepsAfterCut => &self.half_steps,
            StepKind::Graded => &self.graded,
            StepKind::AfterCorner => &self.after_corner,
        }
    }

    /// The stages of a part that covers `fraction` of the time step: the
    /// method applied to the shorter interval, so `alpha` is divided by
    /// `fraction`; `c`, `time_fraction` (now a fraction of the part) and
    /// `commit` stay.
    ///
    /// After a corner, a part shorter than `SAFE_PART` takes the half steps:
    /// their error is of the order of the square of its length, and no part
    /// has a larger stage coefficient than without corners (`min_part` and the
    /// validation, E139, count on it).
    pub(super) fn part(&self, kind: StepKind, fraction: f64) -> Part {
        let whole = match kind {
            StepKind::AfterCorner if fraction < super::split::SAFE_PART => &self.half_steps,
            _ => self.of(kind),
        };
        let mut stages = [whole[0]; 3];
        for (s, w) in stages.iter_mut().zip(whole) {
            *s = Stage {
                alpha: w.alpha / fraction,
                ..*w
            };
        }
        Part {
            stages,
            len: whole.len(),
        }
    }

    /// The stage of a part of the time step whose matrix can only be solved with
    /// the stage coefficient of a longer one, of `wide` of the step: one step of
    /// backward Euler of that length, which gives the derivatives. The states
    /// then go on by them over the length of the part itself
    /// (`Element::keep_share`): a mode with the time constant T keeps
    /// 1 - x / (1 + z) of its value, with the length of the part over T for x and
    /// that of the step for z > x. That lies between 0 and 1, and the mode never
    /// goes further than the exact solution does; what is slow against `wide`
    /// moves on as it should, and what is fast waits for the next part.
    pub(super) fn stiff_part(&self, wide: f64) -> Part {
        let stage = Stage {
            alpha: 1.0 / (wide * self.time_step_s),
            c: 0.0,
            time_fraction: 1.0,
            commit: true,
        };
        Part {
            stages: [stage; 3],
            len: 1,
        }
    }

    /// The solution that decides the diode states at the start of a part
    /// that covers `fraction` of the time step (see `probe`).
    pub(super) fn probe_of_part(&self, fraction: f64) -> Stage {
        Stage {
            alpha: self.probe.alpha / fraction,
            ..self.probe
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_validation_knows_the_stage_coefficients_of_a_run() {
        // `Simulation::stage_coefficients` of openkeito-model, with which
        // the validation checks the series impedances (E139), gives the
        // values that the elements are prepared with, to the last bit.
        for method in [Method::TwoStageDirk, Method::Trapezoidal] {
            for h in [1e-6, 2e-5, 1e-4, 3.3e-3] {
                let text = format!(
                    r#"{{"time_step_s": {h:e}, "end_time_s": 1.0, "method": "{}", "switching": "interpolated"}}"#,
                    method.as_str()
                );
                let simulation: openkeito_model::Simulation = serde_json::from_str(&text).unwrap();
                let known = simulation.stage_coefficients();
                let stages = Stages::new(method, h);
                assert_eq!(known[..3], stages.alphas());
                // The shortest part of a split step, of every kind of step.
                let shortest = openkeito_model::SHORTEST_STEP_PART;
                let kinds = [
                    StepKind::Regular,
                    StepKind::AfterEvent,
                    StepKind::HalfSteps,
                    StepKind::AfterCorner,
                ];
                let largest = kinds
                    .map(|kind| stages.part(kind, shortest).alpha())
                    .into_iter()
                    .chain([stages.probe_of_part(shortest).alpha])
                    .fold(0.0, f64::max);
                assert_eq!(known[3], largest);
                assert_eq!(known.len(), 4);
                // Nor has a part after a corner that keeps its stages.
                let safe = stages.part(StepKind::AfterCorner, crate::sim::split::SAFE_PART);
                assert_eq!(safe.stages().len(), 3);
                assert!(safe.alpha() < largest);
            }
        }
    }

    /// The value and the derivative at the end of a step of `stages` from
    /// y = 1 (h = 1) of y' = -x y, computed as an element does; the derivative
    /// from before the step is `before`.
    fn decay(stages: &[Stage], x: f64, before: f64) -> (f64, f64) {
        let (mut y0, mut f) = (1.0, before);
        let mut y = y0;
        for s in stages {
            // alpha (y - y0) - c f = -x y
            y = (s.alpha * y0 + s.c * f) / (s.alpha + x);
            f = s.alpha * (y - y0) - s.c * f;
            if s.commit {
                y0 = y;
            }
        }
        (y, f)
    }

    /// The derivative at the end of a step of a quantity that follows `v`.
    fn fixed(stages: &[Stage], v: impl Fn(f64) -> f64, before: f64) -> f64 {
        let (mut y0, mut f) = (v(0.0), before);
        for s in stages {
            let y = v(s.time_fraction);
            f = s.alpha * (y - y0) - s.c * f;
            if s.commit {
                y0 = y;
            }
        }
        f
    }

    #[test]
    fn a_part_with_the_coefficient_of_a_longer_one_stays_short_of_the_exact_solution() {
        let s = Stages::new(Method::TwoStageDirk, 1.0);
        for (length, wide) in [(1e-5, 1e-4), (1e-3, 0.05), (0.04, 0.05), (0.01, 1.0)] {
            let part = s.stiff_part(wide);
            assert_eq!(part.stages().len(), 1);
            assert!((part.alpha() * wide - 1.0).abs() < 1e-15);
            assert!(part.stages()[0].commit && !part.stages()[0].is_initial());
            let share = length / wide;
            let mut x = 1e-6;
            while x < 1e12 {
                let kept = 1.0 - share * (1.0 - decay(part.stages(), x, 1e9).0);
                let exact = (-x * length).exp();
                assert!(kept <= 1.0 && kept >= exact - 1e-15, "{x}: {kept}, {exact}");
                // What is slow against `wide` moves on by the length of the part.
                if x * wide < 1e-3 {
                    let moved = x * length;
                    assert!((1.0 - kept - moved).abs() < 2e-3 * moved + 1e-15, "{x}");
                }
                x *= 1.7;
            }
        }
    }

    #[test]
    fn a_short_rest_damps_the_step_after_it_under_the_trapezoidal_rule_only() {
        let until = |d: Damping, m| d.until(m, 5.98, 6.0, 1.0);
        assert_eq!(until(Damping::ShortRest, Method::Trapezoidal), 7.0);
        assert_eq!(until(Damping::StiffPart, Method::Trapezoidal), 6.0);
        // 2S-DIRK damps by itself: the step after it keeps its order.
        for d in [Damping::ShortRest, Damping::StiffPart] {
            assert_eq!(until(d, Method::TwoStageDirk), 5.98);
        }
    }

    #[test]
    fn only_a_sparkover_damps_for_the_voltage_of_a_gap() {
        assert!(Damping::Sparkover.of_gap() && Damping::Falling.of_gap());
        for d in [
            Damping::Start,
            Damping::SettledAgain,
            Damping::ShortRest,
            Damping::StiffPart,
        ] {
            assert!(!d.of_gap(), "{d:?}");
        }
    }

    #[test]
    fn a_step_after_a_corner_is_of_order_2_and_forgets_the_derivative_before_it() {
        let s = Stages::new(Method::Trapezoidal, 1.0);
        let corner = &s.after_corner;
        assert_eq!(corner.last().unwrap().time_fraction, 1.0);
        // The derivative from before the step does not matter, for any mode.
        for x in [0.0, 1.0, 1e6] {
            assert_eq!(decay(corner, x, 0.0), decay(corner, x, 1e9));
        }
        // Order 2: the error of e^-x goes as x^3, below that of the rule.
        let error = |x: f64| (decay(corner, x, 0.0).0 - (-x).exp()).abs();
        assert!((error(0.02) / error(0.01) - 8.0).abs() < 0.2);
        assert!(error(0.01) < 0.5 * 0.01_f64.powi(3) / 12.0);
        // A quantity that the circuit fixes: the derivative of a parabola is
        // exact; 1/4 and 0.354 off after the half steps and 2S-DIRK.
        let parabola = |t: f64| 0.5 * t * t;
        assert!((fixed(corner, parabola, 1e9) - 1.0).abs() < 1e-6);
        assert!((fixed(&s.half_steps, parabola, 1e9) - 0.75).abs() < 1e-12);
        let dirk = Stages::new(Method::TwoStageDirk, 1.0).regular;
        assert!((fixed(&dirk, parabola, 1e9) - 1.3536).abs() < 1e-4);
        // Damping: hardly an overshoot, 0.106 at most of a mode with h / tau
        // >= 20 in one step, and A-stable for real modes.
        let mut x = 1e-3;
        let (mut low, mut fast) = (0.0_f64, 0.0_f64);
        while x < 1e8 {
            let r = decay(corner, x, 0.0).0;
            assert!(r.abs() < 1.0);
            low = low.min(r);
            if x >= 20.0 {
                fast = fast.max(r.abs());
            }
            x *= 1.01;
        }
        assert!((-0.0083..-0.0080).contains(&low), "{low}");
        assert!((0.105..0.107).contains(&fast), "{fast}");
    }
}
