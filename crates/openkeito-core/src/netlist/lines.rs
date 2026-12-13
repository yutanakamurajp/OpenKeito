//! Lines: the pi line as cascaded sections and the travelling-wave line, of
//! three phases or N conductors.

use openkeito_model as model;

use super::{
    by_conductors, conductor_differences, conductor_quantities, fixed, scaled, Builder, Expansion,
    Quantity, Term,
};
use crate::element::{
    BergeronLine, CapacitanceMatrix, CoupledRl, FdEnd, FdLink, MatrixRational, PdEnd, PdLink,
    Rational,
};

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
/// `modes`: the modes of `l` (`ValidatedModel::line_modes`).
pub(super) fn bergeron_line(
    b: &mut Builder,
    l: &model::BergeronLine,
    modes: &model::LineModes,
) -> Expansion {
    by_conductors!(l.ends().count(), bergeron_line_of(b, l, modes))
}

fn bergeron_line_of<const M: usize>(
    b: &mut Builder,
    l: &model::BergeronLine,
    modes: &model::LineModes,
) -> Expansion {
    let ends = l.ends();
    let labels = ends.labels();
    let [from_names, to_names] = ends.node_lists();
    let from: [_; M] = b.conductor_nodes(&from_names);
    let to: [_; M] = b.conductor_nodes(&to_names);
    let e = b.push(Box::new(BergeronLine::<M>::new(
        l.name.clone(),
        from,
        to,
        modes,
    )));
    let mut currents = conductor_quantities(e, ".0", 0, 1.0, &labels);
    currents.extend(conductor_quantities(e, ".1", labels.len(), 1.0, &labels));
    Expansion {
        currents,
        voltages: conductor_differences(&from, &to, &labels),
    }
}

/// Three elements: an `FdEnd` at each end, in the part of its nodes, and the
/// `FdLink` between them, which joins the parts when they differ. The link
/// gives the currents into the line (it solves the states of the ends
/// too).
pub(super) fn frequency_dependent_line(
    b: &mut Builder,
    l: &model::FrequencyDependentLine,
) -> Expansion {
    by_conductors!(l.ends().count(), frequency_dependent_line_of(b, l))
}

fn frequency_dependent_line_of<const M: usize>(
    b: &mut Builder,
    l: &model::FrequencyDependentLine,
) -> Expansion {
    let ends = l.ends();
    let labels = ends.labels();
    let n = labels.len();
    let [from_names, to_names] = ends.node_lists();
    let mut w = [[0.0; M]; M];
    for (row, given) in w.iter_mut().zip(&l.transform) {
        for (v, x) in row.iter_mut().zip(given) {
            *v = *x;
        }
    }
    let yc: Vec<Rational> = l
        .modes
        .iter()
        .map(|m| {
            let y = &m.characteristic_admittance;
            Rational::new(y.constant_s, &y.poles_per_s, &y.residues_s_per_s)
        })
        .collect();
    let propagation: Vec<Rational> = l
        .modes
        .iter()
        .map(|m| {
            let p = &m.propagation;
            Rational::new(p.constant, &p.poles_per_s, &p.residues_per_s)
        })
        .collect();
    let taus: Vec<f64> = l.modes.iter().map(|m| m.travel_time_s).collect();
    // The ends lie each in one part: their elements are built there, with
    // the nodes numbered in it.
    for (k, names) in [&from_names, &to_names].into_iter().enumerate() {
        b.within_part_of(names, |b| {
            let nodes: [_; M] = b.conductor_nodes(names);
            b.push(Box::new(FdEnd::<M>::new(
                format!("{}:end{k}", l.name),
                nodes,
                w,
                yc.clone(),
            )))
        });
    }
    let from: [_; M] = b.conductor_nodes(&from_names);
    let to: [_; M] = b.conductor_nodes(&to_names);
    let link = b.push(Box::new(FdLink::<M>::new(
        l.name.clone(),
        from,
        to,
        w,
        yc,
        propagation,
        taus,
    )));
    let mut currents = conductor_quantities(link, ".0", 0, 1.0, &labels);
    currents.extend(conductor_quantities(link, ".1", n, 1.0, &labels));
    Expansion {
        currents,
        voltages: conductor_differences(&from, &to, &labels),
    }
}

/// Three elements, as the `frequency_dependent_line`: a `PdEnd` at each end,
/// in the part of its nodes, and the `PdLink` between them, which gives the
/// currents into the line (it solves the states of the ends too).
pub(super) fn phase_domain_line(b: &mut Builder, l: &model::PhaseDomainLine) -> Expansion {
    by_conductors!(l.ends().count(), phase_domain_line_of(b, l))
}

fn phase_domain_line_of<const M: usize>(b: &mut Builder, l: &model::PhaseDomainLine) -> Expansion {
    let ends = l.ends();
    let labels = ends.labels();
    let n = labels.len();
    let [from_names, to_names] = ends.node_lists();
    let admittance = |a: &model::AdmittanceMatrix| {
        MatrixRational::new(n, Some(&a.constant_s), &a.poles_per_s, &a.residues_s_per_s)
    };
    let yc = admittance(&l.characteristic_admittance);
    let yp = l.passivity_correction.as_ref().map(admittance);
    let propagation: Vec<MatrixRational> = l
        .propagation
        .iter()
        .map(|g| MatrixRational::new(n, g.constant.as_deref(), &g.poles_per_s, &g.residues_per_s))
        .collect();
    let taus: Vec<f64> = l.propagation.iter().map(|g| g.travel_time_s).collect();
    for (k, names) in [&from_names, &to_names].into_iter().enumerate() {
        b.within_part_of(names, |b| {
            let nodes: [_; M] = b.conductor_nodes(names);
            b.push(Box::new(PdEnd::<M>::new(
                format!("{}:end{k}", l.name),
                nodes,
                yc.clone(),
                yp.clone(),
            )))
        });
    }
    let from: [_; M] = b.conductor_nodes(&from_names);
    let to: [_; M] = b.conductor_nodes(&to_names);
    let link = b.push(Box::new(PdLink::<M>::new(
        l.name.clone(),
        from,
        to,
        yc,
        yp,
        propagation,
        taus,
    )));
    let mut currents = conductor_quantities(link, ".0", 0, 1.0, &labels);
    currents.extend(conductor_quantities(link, ".1", n, 1.0, &labels));
    Expansion {
        currents,
        voltages: conductor_differences(&from, &to, &labels),
    }
}
