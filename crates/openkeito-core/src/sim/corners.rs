//! The steps of a trapezoidal run that follow a corner of a source waveform
//! (#325) or an action within a step (#363).
//!
//! At a corner the slope of a source jumps, and with it the derivative of
//! every quantity that follows the source faster than the step: the voltage
//! of a capacitor behind a small resistance, or one that the circuit fixes
//! algebraically. The trapezoidal rule starts a step with the derivative from
//! before the corner. Its stability function is near -1 for such a quantity,
//! so what the derivative lacks stays as an alternation that hardly decays,
//! until another corner happens to cancel it.
//!
//! The steps after a corner are therefore solved with stages that use no
//! derivative from before them (`Stages::after_corner`), over
//! `DAMPED_STEPS` time steps. The corners are known before the run, so the
//! steps are a function of the time alone: nothing is kept from step to step,
//! and every way of solving a step (over the whole circuit, part by part, in
//! any number of threads) takes the same ones.
//!
//! With switching at grid points a circuit with a line whose travel time is one
//! step (an artificial line, or a `bergeron_line` with such a mode) keeps the
//! steps it had: there the three stages made more circuits worse than better
//! (ADR 0022). Its alternation after a corner stays.
//!
//! The same stages follow an action within a step (`Kink`, ADR 0030), which is
//! known only during the run. It leaves a rest of the step that can be far
//! shorter than the time constant of a fast mode: the half steps over it
//! (`Stages::after_event`) then take little of what the action started, and
//! the trapezoidal rule keeps what they leave.

use std::sync::Arc;

use openkeito_model::Method;

use super::dc::Sets;
use crate::element::Element;

/// The parts that start less than this many time steps after a corner follow
/// it: at least two whole steps. One of them leaves up to 0.106 of a mode
/// that the trapezoidal rule itself damps by less than a fifth per step (h /
/// tau >= 20), two leave 0.011 (`stages.rs` tests the numbers).
const DAMPED_STEPS: f64 = 2.0;

/// The corners that a circuit, or a part of it, follows.
#[derive(Debug, Clone, Default)]
pub(super) struct Corners {
    /// In ascending order; empty except under the trapezoidal rule. Shared by
    /// the parts of a circuit.
    times: Arc<[f64]>,
    /// No part ends at a corner within a step (switching at grid points): the
    /// step that holds the corner follows it too.
    held: bool,
}

/// What the three stages follow besides the corners known before the run.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum Kink {
    /// A switching action between two grid points, after the half steps of
    /// the rest of its step. An action at a grid point has a whole step of
    /// half steps after it, which damp enough.
    Action,
}

impl Kink {
    /// The parts of steps that start before this time follow it.
    pub fn until(self, t: f64, h: f64) -> f64 {
        match self {
            Kink::Action => t + DAMPED_STEPS * h,
        }
    }
}

/// How many steps with three stages kinks may take, one within `KINKS_APART`
/// steps of the last. A loop closed through a control can grow under three
/// stages at every step where it settles under the trapezoidal rule
/// (ADR 0030); ten actions that take two steps each are more than the
/// oscillation after any of them needs.
const FOLLOWED_STEPS: f64 = 20.0;

/// Steps without a kink after which the count of `FOLLOWED_STEPS` starts
/// again. With 4, loops that switch twice in 4 to 12 steps still grew.
const KINKS_APART: f64 = 8.0;

/// Until when the three stages follow the kinks of a part, and for how long
/// they have done so: a loop whose kinks go on, one within a few steps of the
/// last, would take them at every step, and can grow under them where it
/// settles under the trapezoidal rule.
#[derive(Debug, Clone, Copy)]
pub(super) struct Follow {
    pub until: f64,
    /// The time of the last kink, followed or not.
    last: f64,
    /// The steps with three stages since the kinks were last apart.
    taken: f64,
}

impl Follow {
    pub fn nothing() -> Self {
        Self {
            until: f64::NEG_INFINITY,
            last: f64::NEG_INFINITY,
            taken: 0.0,
        }
    }

    /// Follows `kink` at `t`, unless the kinks have gone on for too long.
    /// The same kink of a step taken again counts once.
    pub fn follow(&mut self, kink: Kink, t: f64, h: f64) {
        if t - self.last > KINKS_APART * h {
            self.taken = 0.0;
        }
        self.last = self.last.max(t);
        let until = kink.until(t, h);
        if self.taken < FOLLOWED_STEPS && until > self.until {
            self.taken += (until - self.until.max(t)) / h;
            self.until = until;
        }
    }
}

/// The corners of every circuit: what no line joins to the rest of the model
/// follows only its own. All that lines join takes one table, also where a
/// corner has not yet arrived: solved whole or divided at its lines, it takes
/// the same steps.
#[derive(Debug, Default)]
pub(super) struct CircuitCorners {
    /// By the circuit of a zone (`of_zone`); empty for the other zones.
    times: Vec<Arc<[f64]>>,
    of_zone: Vec<usize>,
    held: bool,
}

fn ascending(mut times: Vec<f64>) -> Arc<[f64]> {
    times.sort_by(f64::total_cmp);
    times.dedup();
    times.into()
}

impl CircuitCorners {
    /// `zones` are those of every element (the two ends of a line), `count` is
    /// their number (`netlist::Netlist::zones`). After `Element::prepare`,
    /// which finds the travel times in steps.
    pub fn of(
        elements: &[Box<dyn Element>],
        zones: &[[u32; 2]],
        count: usize,
        method: Method,
        interpolated: bool,
    ) -> CircuitCorners {
        let mut sets = Sets::new(count);
        for zone in zones {
            sets.join(zone[0] as usize, zone[1] as usize);
        }
        let of_zone: Vec<usize> = (0..count).map(|z| sets.find(z)).collect();
        let mut times = vec![Vec::new(); count];
        if method == Method::Trapezoidal {
            // Whatever the jump is, also none: the steps must not depend on the
            // values of a waveform, or a linear circuit would not superpose.
            for (e, zone) in elements.iter().zip(zones) {
                let circuit = of_zone[zone[0] as usize];
                times[circuit].extend(e.corners().iter().map(|c| c.time_s));
            }
            if !interpolated {
                // What makes the parts solve over the whole circuit with "a
                // travel time of one step" (`each::reason_for_whole`).
                for (e, zone) in elements.iter().zip(zones) {
                    if e.link_ends_ref().is_some_and(|line| !line.apart()) {
                        times[of_zone[zone[0] as usize]].clear();
                    }
                }
            }
        }
        CircuitCorners {
            times: times.into_iter().map(ascending).collect(),
            of_zone,
            held: !interpolated,
        }
    }

    /// The corners that what lies in `zones` follows.
    pub fn in_zones(&self, zones: impl Iterator<Item = u32>) -> Corners {
        let mut circuits: Vec<usize> = zones.map(|z| self.of_zone[z as usize]).collect();
        circuits.sort_unstable();
        circuits.dedup();
        let times = match circuits[..] {
            [circuit] => self.times[circuit].clone(),
            _ => ascending(
                circuits
                    .iter()
                    .flat_map(|&c| &*self.times[c])
                    .copied()
                    .collect(),
            ),
        };
        Corners {
            times,
            held: self.held,
        }
    }
}

impl Corners {
    /// True when a part of a step that starts at `t` follows a corner. `h` is
    /// the time step and `tol` the time by which a corner may lie after an
    /// instant and still be taken there.
    pub fn before(&self, t: f64, h: f64, tol: f64) -> bool {
        if self.times.is_empty() {
            return false;
        }
        let end = if self.held { t + h - tol } else { t + tol };
        let n = self.times.partition_point(|&c| c <= end);
        n > 0 && self.times[n - 1] > t - DAMPED_STEPS * h + tol
    }

    /// `before` with every tolerance up to half a step taken as met: false
    /// where no part of the circuit follows a corner.
    pub fn near(&self, t: f64, h: f64) -> bool {
        if self.times.is_empty() {
            return false;
        }
        let n = self.times.partition_point(|&c| c <= t + h);
        n > 0 && self.times[n - 1] >= t - DAMPED_STEPS * h
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_steps_after_an_action() {
        // Whatever the rest of the step: the two whole steps after it.
        for t in [4.001, 4.5, 4.999] {
            let until = Kink::Action.until(t, 1.0);
            let starts: Vec<u32> = (5..12).filter(|&k| f64::from(k) < until).collect();
            assert_eq!(starts, [5, 6], "{t}");
        }
    }

    /// The steps with three stages of 1,000 when actions come at `times`.
    fn followed(times: impl Iterator<Item = f64>) -> Vec<u32> {
        let mut follow = Follow::nothing();
        let mut times = times.peekable();
        let mut steps = Vec::new();
        for k in 0..1000 {
            if f64::from(k) < follow.until {
                steps.push(k);
            }
            while let Some(t) = times.next_if(|&t| t < f64::from(k + 1)) {
                follow.follow(Kink::Action, t, 1.0);
                // The step taken again finds the same action.
                follow.follow(Kink::Action, t, 1.0);
            }
        }
        steps
    }

    #[test]
    fn actions_that_go_on_are_followed_for_a_limited_time() {
        // One in every step: 20 steps with three stages in a row, no more.
        let every = followed((0..900).map(|k| f64::from(k) + 0.5));
        assert_eq!(every, (1..=20).collect::<Vec<u32>>());
        // After a pause they are followed again.
        let paused = followed(
            (0..900)
                .filter(|k| k % 100 < 50)
                .map(|k| f64::from(k) + 0.5),
        );
        assert_eq!(paused.len(), 9 * 20);
        // Actions far enough apart are all followed, for two steps each.
        let apart = followed((0..90).map(|k| f64::from(k) * 9.0 + 0.5));
        assert_eq!(apart.len(), 90 * 2);
    }

    #[test]
    fn actions_a_little_less_than_eight_steps_apart_go_on() {
        // Ten of them are followed, for two steps each, and no more.
        let near = followed((0..90).map(|k| f64::from(k) * 7.5 + 0.25));
        assert_eq!(near.len(), 20);
    }

    fn at(times: &[f64], held: bool) -> Corners {
        Corners {
            times: times.into(),
            held,
        }
    }

    #[test]
    fn the_steps_after_a_corner_are_those_that_start_within_two_steps_of_it() {
        let steps = |c: &Corners| -> Vec<u32> {
            (0..12)
                .filter(|&k| c.before(f64::from(k), 1.0, 1e-9))
                .collect()
        };
        // On a grid point: two steps, whatever the switching.
        assert_eq!(steps(&at(&[4.0], false)), [4, 5]);
        assert_eq!(steps(&at(&[4.0], true)), [4, 5]);
        // Within a step: the part from the corner and two whole steps; with
        // switching at grid points the step that holds it.
        let c = at(&[4.3], false);
        assert_eq!(steps(&c), [5, 6]);
        assert!(c.before(4.3, 1.0, 1e-9));
        assert_eq!(steps(&at(&[4.3], true)), [4, 5, 6]);
        for interpolated in [true, false] {
            let all = CircuitCorners::of(&[], &[], 1, Method::Trapezoidal, interpolated);
            assert_eq!(all.in_zones(0..1).held, !interpolated);
        }
        // At t = 0, and before it.
        assert_eq!(steps(&at(&[0.0], false)), [0, 1]);
        assert_eq!(steps(&at(&[-2.5], true)), [] as [u32; 0]);
        // A corner that the tolerance moves to a grid point on either side.
        let near = |t: f64| -> Vec<u32> {
            (0..12)
                .filter(|&k| at(&[t], false).before(f64::from(k), 1.0, 0.05))
                .collect()
        };
        assert_eq!(near(4.04), [4, 5]);
        assert_eq!(near(3.96), [4, 5]);
        // `near` never misses one.
        for i in 0..400 {
            let t = f64::from(i) * 0.03;
            for (held, tol) in [(false, 0.05), (false, 1e-9), (true, 1e-9)] {
                let c = at(&[1.0, 4.3, 7.96], held);
                assert!(!c.before(t, 1.0, tol) || c.near(t, 1.0), "{t} {held}");
            }
        }
    }
}
