//! The islands of a circuit at the start of a trapezoidal run
//! (`Simulator::damp_start`): each zone is judged by its own values, and only
//! the parts of the islands that need them take half steps after t = 0.

use super::dc::Sets;
use super::parts::{Counts, Lu, PartRun};
use super::{split, RunStats, SimError, Simulator, Stages, Work};
use crate::element::Stage;

/// The islands of a circuit: the sets of nodes that components join, a line
/// joining its two ends, whatever division the circuit is solved with.
/// Nothing electric goes from one to another. A control block that measures
/// in one and acts in another does not join them.
pub(super) struct Islands {
    pub count: usize,
    /// The island of every zone (`netlist::Netlist::zones`).
    pub of_zone: Vec<usize>,
}

impl Islands {
    /// From the zones of the elements: a line has one at each end.
    pub fn new(zone_count: usize, elements: &[[u32; 2]]) -> Islands {
        let zone_count = zone_count.max(1);
        let mut sets = Sets::new(zone_count);
        for &[from, to] in elements {
            sets.join(from as usize, to as usize);
        }
        let mut number = vec![None; zone_count];
        let mut count = 0;
        let mut of_zone = Vec::with_capacity(zone_count);
        for z in 0..zone_count {
            let island = *number[sets.find(z)].get_or_insert_with(|| {
                count += 1;
                count - 1
            });
            of_zone.push(island);
        }
        Islands { count, of_zone }
    }
}

/// The part of the largest value of its kind (voltages, currents) that a
/// change must have to count in the ratio of the probe: a value that stays
/// near zero has an alternation of rounding in place of a change.
const START_TRIAL_FLOOR: f64 = 0.05;

/// A value of the first two steps in `alternation_ratios`.
pub(super) struct Tried {
    /// The zone it belongs to (`netlist::Netlist::zones`).
    pub zone: usize,
    /// Its kind, of `KINDS_TRIED`: the voltages and the currents among the
    /// unknowns, then those of the components.
    pub kind: usize,
    /// At t = 0, then after the first and the second step.
    pub x: [f64; 3],
}

const KINDS_TRIED: usize = 4;

/// For every zone, the largest ratio of the alternation |x2 - 2 x1 + x0| / 4
/// of a value of its first two steps to the smooth change |x2 - x0| / 2 of it,
/// the change at least `START_TRIAL_FLOOR` of the largest value of the same
/// kind in the same zone. A zone is judged by its own values alone: against
/// those of a larger circuit beside it, its alternation would look like
/// rounding (#410). The other end of a line is beside it too, for what
/// happens there arrives a travel time later.
pub(super) fn alternation_ratios(values: &[Tried], zones: usize) -> Vec<f64> {
    let mut largest = vec![[0.0f64; KINDS_TRIED]; zones];
    for v in values {
        let big = &mut largest[v.zone][v.kind];
        *big = v.x.iter().fold(*big, |a, x| a.max(x.abs()));
    }
    let mut worst = vec![0.0f64; zones];
    for v in values {
        let [x0, x1, x2] = v.x;
        let of_zone = &largest[v.zone];
        // The largest unknown of the zone, against rounding.
        let big_all = of_zone[0].max(of_zone[1]);
        let floor = (START_TRIAL_FLOOR * of_zone[v.kind]).max(1e-12 * big_all);
        let change = ((x2 - x0).abs() / 2.0).max(floor);
        if change > 0.0 {
            let ratio = (x2 - 2.0 * x1 + x0).abs() / 4.0 / change;
            worst[v.zone] = worst[v.zone].max(ratio);
        }
    }
    worst
}

impl Simulator {
    /// The step after t = 0, with fixed switch states, where some parts take
    /// half steps and others the one stage of the trapezoidal rule
    /// (`undamped_parts`), as each part takes them when the parts take their
    /// own steps: `attempt` for a circuit whose steps are solved over all
    /// parts together. The first half step is solved for the damped parts
    /// alone, the second beside the stage of the others. Both have the same
    /// coefficient, so the factors are the same; a link lies within one island
    /// and takes the stages of the parts it joins.
    ///
    /// With `locate`, true when a zero crossing lies in the step: the step is
    /// then not taken, and the states have to be restored.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn start_step(
        &mut self,
        lu: &mut Lu,
        stages: &Stages,
        t0: f64,
        t1: f64,
        locate: bool,
        w: &mut Work,
        stats: &mut RunStats,
    ) -> Result<bool, SimError> {
        debug_assert_eq!(stages.half_steps[0].alpha, stages.alpha());
        w.ahead_ready = false;
        if !locate {
            self.crossings.start_valid = false;
        } else if !self.crossings.start_valid {
            self.crossings
                .evaluate(&self.elements, &self.layout, &w.x, None, split::At::Start);
        }
        // Whether an element takes the half steps.
        let layout = &self.layout;
        let damped: Vec<bool> = (0..self.elements.len())
            .map(|e| {
                let of_link = || layout.part_of_unknown(layout.unknown(e, 0));
                !self.undamped_parts[layout.part_of(e).unwrap_or_else(of_link)]
            })
            .collect();
        for (half, last) in stages.half_steps.iter().zip([false, true]) {
            let t = if last {
                t1
            } else {
                t0 + half.time_fraction * (t1 - t0)
            };
            let stage_of = |damped: bool| -> Option<&Stage> {
                if damped {
                    Some(half)
                } else {
                    last.then_some(&stages.regular[0])
                }
            };
            for link in &self.layout.links {
                if let Some(stage) = stage_of(damped[link.element]) {
                    let b = &mut w.port_b[link.buffer.clone()];
                    b.fill(0.0);
                    self.elements[link.element].rhs(t, stage, b);
                }
            }
            let together = self.common_search();
            let mut counts = Counts::default();
            let mut failed = None;
            for (p, part) in self.layout.parts.iter().enumerate() {
                let Some(stage) = stage_of(!self.undamped_parts[p]) else {
                    continue;
                };
                let unknowns = part.unknowns.clone();
                let mut run = PartRun {
                    part,
                    elements: &mut self.elements[part.elements.clone()],
                    lu: &mut lu.parts[p],
                    version: &mut self.versions[p].0,
                    boundary: &self.boundary_regular[p],
                    alpha_regular: self.alpha_regular,
                    ports: &part.ports,
                    index: p,
                    together,
                };
                let (b, x) = (&mut w.b[unknowns.clone()], &mut w.x[unknowns]);
                if let Err(e) = run.stage(stage, t, &w.port_b, b, x, &mut counts) {
                    failed = Some((p, e));
                    break;
                }
            }
            stats.solves += 1;
            if !counts.is_empty() {
                self.count(&counts, stats);
            }
            if let Some((p, e)) = failed {
                return Err(self.part_error(p, e, t));
            }
            if last {
                if locate {
                    let tol = self.tolerance(&w.x, &w.b, lu);
                    self.crossings.evaluate(
                        &self.elements,
                        &self.layout,
                        &w.x,
                        Some(&tol),
                        split::At::End,
                    );
                    self.located.clear();
                    // No look at the first half step, as `attempt_located` has one
                    // (#408): the states at t = 0 were settled with the same solution.
                    self.crossings.locate(true, &[], &mut self.located);
                    if !self.located.is_empty() {
                        return Ok(true);
                    }
                    self.crossings.accept();
                }
                self.record_by(w, |e, k, x| {
                    let stage = stage_of(damped[e]).expect("the last stage is for every part");
                    self.layout
                        .with(e, x, |x| self.elements[e].current(k, t, stage, x))
                });
                if !self.diodes.is_empty() {
                    let (v, i) = self.magnitudes(&w.x);
                    self.peaks = (self.peaks.0.max(v), self.peaks.1.max(i));
                }
            }
            for (part, undamped) in self.layout.parts.iter().zip(&self.undamped_parts) {
                if let Some(stage) = stage_of(!undamped) {
                    let x = &w.x[part.unknowns.clone()];
                    for e in &mut self.elements[part.elements.clone()] {
                        e.advance(stage, x);
                    }
                }
            }
            for link in &self.layout.links {
                if let Some(stage) = stage_of(damped[link.element]) {
                    let x = &mut w.port_x[link.buffer.clone()];
                    for (v, &unknown) in x.iter_mut().zip(&link.ports) {
                        *v = w.x[unknown];
                    }
                    self.elements[link.element].advance(stage, x);
                }
            }
        }
        self.measure_signals(w);
        Ok(false)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_line_joins_its_ends_into_one_island() {
        // Zones 0 and 2 are the ends of a line, zone 1 lies beside them.
        let islands = Islands::new(3, &[[0, 0], [1, 1], [2, 2], [2, 0]]);
        assert_eq!(islands.count, 2);
        assert_eq!(islands.of_zone, [0, 1, 0]);
        // A model whose components have no nodes but gnd.
        assert_eq!(Islands::new(0, &[]).count, 1);
    }

    #[test]
    fn a_zone_is_judged_by_its_own_largest_value() {
        // 0, 20, 0 beside 1000, 1000, 1000: 10 to a floor of 1 alone, and to a
        // floor of 50 together.
        let value = |zone, x| Tried { zone, kind: 0, x };
        let (small, large) = ([0.0, 20.0, 0.0], [1000.0; 3]);
        let apart = [value(0, small), value(1, large)];
        assert_eq!(alternation_ratios(&apart, 2), [10.0, 0.0]);
        let joined = [value(0, small), value(0, large)];
        assert_eq!(alternation_ratios(&joined, 1), [0.2]);
    }
}
