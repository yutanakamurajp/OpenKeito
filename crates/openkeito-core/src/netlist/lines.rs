//! Lines: the pi line as cascaded sections and the travelling-wave line, of
//! three phases or N conductors.

use openkeito_model as model;

use super::{
    by_conductors, conductor_differences, conductor_quantities, fixed, scaled, Builder, Expansion,
    Quantity, Term,
};
use crate::element::{BergeronLine, CapacitanceMatrix, CoupledRl};

pub(super) fn pi_line(b: &mut Builder, l: &model::PiLine) -> Expansion {
    by_conductors!(l.ends().count(), pi_line_of(b, l))
}

fn pi_line_of<const M: usize>(b: &mut Builder, l: &model::PiLine) -> Expansion {
    let ends = l.ends();
    let labels = ends.labels();
    let conductors = labels.len();
    let [from_names, to_names] = ends.node_lists();
    let n = l.sections as usize;
    let (r, ind, c) = l.per_km.matrices();
    let (r, ind, c) = (fixed::<M>(&r), fixed::<M>(&ind), fixed::<M>(&c));
    let seg = l.length_km / n as f64;
    let from: [_; M] = b.conductor_nodes(&from_names);
    let to: [_; M] = b.conductor_nodes(&to_names);
    let mut sets = vec![from];
    for k in 1..n {
        let mut s = [None; M];
        for (p, label) in labels.iter().enumerate() {
            s[p] = b.inner(format!("V({}:{k}.{label})", l.name));
        }
        sets.push(s);
    }
    sets.push(to);
    let mut series = Vec::with_capacity(n);
    for k in 0..n {
        series.push(b.push(Box::new(CoupledRl::<M>::new(
            format!("{}:{}", l.name, k + 1),
            conductors,
            sets[k],
            sets[k + 1],
            scaled(&r, seg),
            scaled(&ind, seg),
        ))));
    }
    let mut shunt = Vec::with_capacity(n + 1);
    for (k, set) in sets.iter().enumerate() {
        let weight = if k == 0 || k == n { 0.5 } else { 1.0 };
        shunt.push(b.push(Box::new(CapacitanceMatrix::<M>::new(
            format!("{}:c{k}", l.name),
            conductors,
            *set,
            [None; M],
            scaled(&c, seg * weight),
        ))));
    }
    let mut currents = Vec::with_capacity(2 * conductors);
    for (p, label) in labels.iter().enumerate() {
        currents.push(Quantity {
            suffix: format!(".0.{label}"),
            terms: vec![
                Term::Current(series[0], p, 1.0),
                Term::Current(shunt[0], p, 1.0),
            ],
        });
    }
    for (p, label) in labels.iter().enumerate() {
        currents.push(Quantity {
            suffix: format!(".1.{label}"),
            terms: vec![
                Term::Current(series[n - 1], p, -1.0),
                Term::Current(shunt[n], p, 1.0),
            ],
        });
    }
    Expansion {
        currents,
        voltages: conductor_differences(&from, &to, &labels),
    }
}

/// One element: the currents 0 to n - 1 flow into the line at its first
/// end, n to 2n - 1 at its second.
pub(super) fn bergeron_line(b: &mut Builder, l: &model::BergeronLine) -> Expansion {
    by_conductors!(l.ends().count(), bergeron_line_of(b, l))
}

fn bergeron_line_of<const M: usize>(b: &mut Builder, l: &model::BergeronLine) -> Expansion {
    let ends = l.ends();
    let labels = ends.labels();
    let [from_names, to_names] = ends.node_lists();
    let from: [_; M] = b.conductor_nodes(&from_names);
    let to: [_; M] = b.conductor_nodes(&to_names);
    let modes = l.modes().expect("validated line parameters");
    let e = b.push(Box::new(BergeronLine::<M>::new(
        l.name.clone(),
        from,
        to,
        &modes,
    )));
    let mut currents = conductor_quantities(e, ".0", 0, 1.0, &labels);
    currents.extend(conductor_quantities(e, ".1", labels.len(), 1.0, &labels));
    Expansion {
        currents,
        voltages: conductor_differences(&from, &to, &labels),
    }
}
