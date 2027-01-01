//! Expansion of the model's components into solver elements.
//!
//! Single-phase components become one element each. Three-phase components
//! and transformers become several elements with inner nodes, which are
//! numbered but have no name in the model (their labels use ':' so that they
//! cannot be confused with node names). Every recorded current or voltage of
//! a component is a linear combination of unknowns and element currents.
//!
//! The expansions live in one module per family of components. A new
//! component gets a function there (or in a new module) and one line in the
//! list of `build`.

mod converters;
mod dependent;
mod lines;
mod loads;
mod machines;
mod nonlinear;
mod passive;
mod sources;
mod switches;
mod transformers;

use std::cell::RefCell;
use std::collections::HashMap;
use std::ops::Range;

use openkeito_model::{self as model, BusRef, Component, GROUND, PHASES};

use crate::element::{Element, Mat, Mat3, Node};
use crate::linalg::Solver;

/// One term of a recorded quantity.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Term {
    /// coefficient * unknown.
    Unknown(usize, f64),
    /// coefficient * current k of element e.
    Current(usize, usize, f64),
}

/// A current or voltage of a component: the suffix of its column name (""
/// for a single-phase component, ".a", ".0.a", ".g" ...) and its terms.
pub(crate) struct Quantity {
    pub suffix: String,
    pub terms: Vec<Term>,
}

/// What a component is to the outputs.
pub(crate) struct Expansion {
    /// Its currents, in column order.
    pub currents: Vec<Quantity>,
    /// Its branch voltages; empty for a component without them.
    pub voltages: Vec<Quantity>,
}

impl Expansion {
    /// A component without branch voltages.
    fn currents(currents: Vec<Quantity>) -> Expansion {
        Expansion {
            currents,
            voltages: Vec::new(),
        }
    }

    /// The single element `e` between the nodes `a` and `b`: its current
    /// I(<name>) and its voltage U(<name>) = V(a) - V(b).
    fn two_terminal(e: usize, a: Node, b: Node) -> Expansion {
        Expansion {
            currents: vec![Quantity {
                suffix: String::new(),
                terms: vec![Term::Current(e, 0, 1.0)],
            }],
            voltages: vec![Quantity {
                suffix: String::new(),
                terms: Builder::difference(a, b),
            }],
        }
    }
}

/// A part of a circuit that is solved on its own: no element joins it to
/// another part but elements with decoupled ends (travelling-wave lines).
/// Its elements and its unknowns lie together, and its elements number
/// their unknowns from the first unknown of the part: an element of the
/// part is given `x[unknowns]` of a solution `x` of the circuit.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PartOf {
    pub elements: Range<usize>,
    pub unknowns: Range<usize>,
}

/// An element with decoupled ends that joins parts. It numbers the nodes of
/// its ends on its own, from 0 (its ports); `ports[k]` is the unknown of the
/// circuit behind port k. The links follow the elements of the parts.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct LinkOf {
    pub element: usize,
    pub ports: Vec<usize>,
}

/// The solver's elements and unknowns of a model.
pub(crate) struct Netlist {
    /// The elements of every part, part after part, then the links.
    pub elements: Vec<Box<dyn Element>>,
    /// True for elements whose component has `"initialization": "exclude"`.
    pub excluded_from_steady_state: Vec<bool>,
    /// True for elements whose component has `"initialization":
    /// "zero_state"`.
    pub zero_state: Vec<bool>,
    /// True for the elements of the dc part of the steady state
    /// (`model::dc_part`): the dc side of a converter, and the components on
    /// the sets of nodes that hold a dc source.
    pub dc_part: Vec<bool>,
    /// The unknowns of the nodes that the dc part reads and that are at 0 V
    /// dc (`model::DcPart::at_rest`).
    pub dc_at_rest: Vec<usize>,
    /// The parts the circuit is divided into: one, unless the model asks
    /// for the division and has lines that allow it.
    pub parts: Vec<PartOf>,
    /// The zone of every element, for each end of one with decoupled ends
    /// (the same twice for the others): the sets of nodes that components
    /// join, where a travelling-wave line joins the nodes of each of its
    /// ends but not one end with the other. They are the parts of the
    /// circuit divided at every line, whatever division it is solved with,
    /// and tell a line which of its ends a switching action is behind
    /// (`Element::after_action_at_ends`).
    pub zones: Vec<[u32; 2]>,
    /// The component of the model that made every element.
    pub component: Vec<usize>,
    /// The number of zones.
    pub zone_count: usize,
    /// The zone of every unknown.
    pub unknown_zones: Vec<u32>,
    pub links: Vec<LinkOf>,
    /// The elements in the order in which the components of the model made
    /// them (the order of `elements` when the circuit is one part).
    pub order: Vec<usize>,
    /// Name of every unknown, for error messages.
    pub labels: Vec<String>,
    /// True for the unknowns that are node voltages (named or inner).
    pub is_voltage: Vec<bool>,
    /// Unknown of every named node except gnd.
    pub node_index: HashMap<String, usize>,
    /// Named nodes in the order in which the components name them (the
    /// order of their unknowns when the circuit is one part).
    pub named_nodes: Vec<String>,
    /// Elements whose state follows from the solution (diodes).
    pub diodes: Vec<usize>,
    /// Every element with two states (diodes, controlled switches and
    /// thyristors).
    pub two_state: Vec<usize>,
    /// Branch currents of every component, in column order.
    pub currents: HashMap<String, Vec<Quantity>>,
    /// Branch voltages of the components that have them.
    pub voltages: HashMap<String, Vec<Quantity>>,
    /// Index of every control signal, in the order of `model::signal_names`.
    pub signal_index: HashMap<String, usize>,
    pub roles: Roles,
    /// For `component_nodes`: of every component, in the order of the model,
    /// the nodes its expansion asked for (gnd too), in the order it asked.
    /// Empty unless the circuit was built for that.
    pub asked: Vec<(String, Vec<String>)>,
    /// Series branches expanded as artificial one-step travelling-wave lines.
    pub artificial_lines: Vec<crate::sim::ArtificialLineReport>,
}

/// An internal quantity of an element offered as a signal.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ElementSignal {
    /// `<element name>.<signal name>`.
    pub name: String,
    pub element: usize,
    /// Index among the signals of the element.
    pub index: usize,
}

/// What the solver asks only some of the elements for. Found once, so that
/// a run without such elements does no work for them.
#[derive(Debug, Default)]
pub(crate) struct Roles {
    /// Elements with an operating point that follows from the solution of
    /// each stage.
    pub operating_points: Vec<usize>,
    /// Elements that read control signals at the start of a step.
    pub signal_readers: Vec<usize>,
    /// Elements that are told the time before their states change
    /// (`Element::needs_time`).
    pub timed: Vec<usize>,
    /// Elements whose `pre_step_changed` can act (`Element::acts_at_steps`),
    /// in the order of their indices.
    pub steppers: Vec<usize>,
    /// The internal quantities that elements offer as signals.
    pub signals: Vec<ElementSignal>,
}

impl Roles {
    pub fn of(elements: &[Box<dyn Element>]) -> Roles {
        let mut roles = Roles::default();
        for (i, e) in elements.iter().enumerate() {
            if e.has_operating_point() {
                roles.operating_points.push(i);
            }
            if e.reads_signals() {
                roles.signal_readers.push(i);
            }
            if e.needs_time() {
                roles.timed.push(i);
            }
            if e.acts_at_steps() {
                roles.steppers.push(i);
            }
            for (index, signal) in e.signal_names().into_iter().enumerate() {
                roles.signals.push(ElementSignal {
                    name: format!("{}.{signal}", e.name()),
                    element: i,
                    index,
                });
            }
        }
        roles
    }
}

impl Netlist {
    /// The linear solver for the equations of these elements, for a circuit
    /// that is one part.
    pub fn solver(&self, choice: model::LinearSolver) -> Solver {
        assert_eq!(self.parts.len(), 1, "one solver per part");
        let n = self.labels.len();
        Solver::new(choice.is_sparse(n), n, |s| {
            for e in &self.elements {
                e.structure(s);
            }
        })
    }
}

/// The unknowns of a part while it is built.
#[derive(Default)]
struct PartUnknowns {
    labels: Vec<String>,
    is_voltage: Vec<bool>,
    /// The zone of every unknown (`Netlist::zones`).
    zones: Vec<u32>,
}

/// What the expansions of the components build on.
///
/// The unknowns are numbered within the part of the component being
/// expanded (`current`). A component whose ends lie in different parts (a
/// travelling-wave line when the circuit is divided) is expanded with
/// `ports`: its nodes are then numbered from 0 in the order in which it asks
/// for them, and its element becomes a link.
struct Builder<'a> {
    elements: Vec<Box<dyn Element>>,
    /// The part of every element; `None` for a link.
    element_part: Vec<Option<usize>>,
    /// Whether each pushed element is excluded from steady-state initialization.
    element_excluded: Vec<bool>,
    current_excluded: bool,
    /// Whether each pushed element starts from zero state.
    element_zero_state: Vec<bool>,
    current_zero_state: bool,
    /// Whether each pushed element is on the dc part of the steady state.
    element_dc: Vec<bool>,
    /// The zones of every element (`Netlist::zones`), and those of the
    /// component being expanded.
    element_zones: Vec<[u32; 2]>,
    current_zones: [u32; 2],
    current_dc: bool,
    /// The component being expanded is on the dc part (for a converter: its
    /// dc side).
    component_dc: bool,
    parts: Vec<PartUnknowns>,
    /// The part of the component being expanded.
    current: usize,
    /// Part and unknown within the part of every named node.
    node_index: HashMap<String, (usize, usize)>,
    /// For a component that joins parts: the part and unknown behind every
    /// port handed out so far.
    ports: RefCell<Option<Vec<(usize, usize)>>>,
    /// The links: element and the part and unknown behind each of its ports.
    links: Vec<(usize, Vec<(usize, usize)>)>,
    signal_index: &'a HashMap<String, usize>,
    diodes: Vec<usize>,
    two_state: Vec<usize>,
    /// The nodes the component being expanded has asked for, when they are
    /// recorded (`component_nodes`).
    asked: Option<RefCell<Vec<String>>>,
}

impl Builder<'_> {
    fn node(&self, n: &str) -> Node {
        if let Some(asked) = &self.asked {
            asked.borrow_mut().push(n.to_string());
        }
        if n == GROUND {
            return None;
        }
        let place = self.node_index[n];
        match self.ports.borrow_mut().as_mut() {
            None => {
                debug_assert_eq!(place.0, self.current, "node {n} lies in another part");
                Some(place.1)
            }
            Some(ports) => Some(ports.iter().position(|p| *p == place).unwrap_or_else(|| {
                ports.push(place);
                ports.len() - 1
            })),
        }
    }

    /// The nodes of a component with `nodes` [from, to].
    fn two_nodes(&self, nodes: &[String; 2]) -> (Node, Node) {
        (self.node(&nodes[0]), self.node(&nodes[1]))
    }

    fn bus(&self, b: &BusRef) -> [Node; 3] {
        let n = b.nodes();
        [self.node(&n[0]), self.node(&n[1]), self.node(&n[2])]
    }

    /// The nodes `names` of the conductors of a coupled element of up to M
    /// branches; the rest are gnd and never used.
    fn conductor_nodes<const M: usize>(&self, names: &[String]) -> [Node; M] {
        let mut nodes = [None; M];
        for (node, name) in nodes.iter_mut().zip(names) {
            *node = self.node(name);
        }
        nodes
    }

    /// Runs `build` as if the component lay in the part of the nodes
    /// `names` (of one end of a line that joins parts): its nodes are
    /// numbered within that part and its elements belong to it. Without
    /// ports (the component lies in one part) it is `build` itself.
    fn within_part_of<T>(&mut self, names: &[String], build: impl FnOnce(&mut Self) -> T) -> T {
        let ports = self.ports.borrow_mut().take();
        if ports.is_none() {
            return build(self);
        }
        let current = self.current;
        if let Some(n) = names.iter().find(|n| *n != GROUND) {
            self.current = self.node_index[n].0;
        }
        let made = build(self);
        self.current = current;
        *self.ports.borrow_mut() = ports;
        made
    }

    /// A new inner node.
    fn inner(&mut self, label: String) -> Node {
        assert!(
            self.ports.borrow().is_none(),
            "a component that joins parts has no inner nodes"
        );
        let part = &mut self.parts[self.current];
        part.labels.push(label);
        part.is_voltage.push(true);
        part.zones.push(self.current_zones[0]);
        Some(part.labels.len() - 1)
    }

    /// Adds an element and its extra unknowns; returns its index.
    fn push(&mut self, mut e: Box<dyn Element>) -> usize {
        let n = e.aux_count();
        let index = self.elements.len();
        if let Some(ports) = self.ports.borrow().as_ref() {
            assert!(
                n == 0 && !e.has_operating_point() && e.conducting().is_none(),
                "an element that joins parts has no unknowns and no states of its own"
            );
            self.links.push((index, ports.clone()));
            self.element_part.push(None);
        } else {
            let part = &mut self.parts[self.current];
            if n > 0 {
                e.set_aux(part.labels.len());
                for k in 0..n {
                    part.labels.push(e.aux_label(k));
                    part.is_voltage.push(false);
                    part.zones.push(self.current_zones[0]);
                }
            }
            self.element_part.push(Some(self.current));
        }
        self.elements.push(e);
        self.element_excluded.push(self.current_excluded);
        self.element_zero_state.push(self.current_zero_state);
        self.element_dc.push(self.current_dc);
        self.element_zones.push(self.current_zones);
        index
    }

    /// The extra unknown that the next element pushed gets first (within
    /// the part, for a component that does not join parts).
    fn next_aux(&self) -> usize {
        self.parts[self.current].labels.len()
    }

    /// Adds an element with two states that is driven by a gate signal.
    fn push_two_state(&mut self, e: Box<dyn Element>) -> usize {
        let index = self.push(e);
        self.two_state.push(index);
        index
    }

    /// Adds an element with two states whose state follows from the
    /// solution.
    fn push_diode(&mut self, e: Box<dyn Element>) -> usize {
        let index = self.push_two_state(e);
        self.diodes.push(index);
        index
    }

    /// Index of the control signal `name`.
    fn signal(&self, name: &str) -> usize {
        self.signal_index[name]
    }

    /// V(a) - V(b), without the terms of gnd.
    fn difference(a: Node, b: Node) -> Vec<Term> {
        a.map(|i| Term::Unknown(i, 1.0))
            .into_iter()
            .chain(b.map(|i| Term::Unknown(i, -1.0)))
            .collect()
    }
}

fn scaled<const M: usize>(m: &Mat<M>, f: f64) -> Mat<M> {
    m.map(|row| row.map(|v| v * f))
}

/// The matrix `m` of n <= M conductors in an M x M array (zeros beyond).
fn fixed<const M: usize>(m: &[Vec<f64>]) -> Mat<M> {
    let mut a = [[0.0; M]; M];
    for (row, given) in a.iter_mut().zip(m) {
        for (v, x) in row.iter_mut().zip(given) {
            *v = *x;
        }
    }
    a
}

/// Calls `$f::<M>(...)` with the size M of the arrays of a coupled element
/// of `$n` conductors: 3 for three phases (and for one or two conductors),
/// 6, or `MAX_CONDUCTORS`. Three phases keep the elements they always had.
macro_rules! by_conductors {
    ($n:expr, $f:ident($($arg:expr),*)) => {{
        const _: () = assert!(openkeito_model::MAX_CONDUCTORS == 12);
        let n: usize = $n;
        if n <= 3 {
            $f::<3>($($arg),*)
        } else if n <= 6 {
            $f::<6>($($arg),*)
        } else {
            $f::<12>($($arg),*)
        }
    }};
}
pub(super) use by_conductors;

/// The currents `prefix.label` of the first `labels.len()` currents of
/// element `e`, from current `first` on.
fn conductor_quantities(
    e: usize,
    prefix: &str,
    first: usize,
    sign: f64,
    labels: &[String],
) -> Vec<Quantity> {
    labels
        .iter()
        .enumerate()
        .map(|(p, label)| Quantity {
            suffix: format!("{prefix}.{label}"),
            terms: vec![Term::Current(e, first + p, sign)],
        })
        .collect()
}

/// U(<name>.label) = V(from[k]) - V(to[k]) of every conductor.
fn conductor_differences(from: &[Node], to: &[Node], labels: &[String]) -> Vec<Quantity> {
    labels
        .iter()
        .enumerate()
        .map(|(p, label)| Quantity {
            suffix: format!(".{label}"),
            terms: Builder::difference(from[p], to[p]),
        })
        .collect()
}

fn one(v: f64) -> Mat3 {
    [[v, 0.0, 0.0], [0.0; 3], [0.0; 3]]
}

fn phase_quantities(e: usize, prefix: &str, sign: f64) -> impl Iterator<Item = Quantity> + '_ {
    PHASES.iter().enumerate().map(move |(p, ph)| Quantity {
        suffix: format!("{prefix}.{ph}"),
        terms: vec![Term::Current(e, p, sign)],
    })
}

/// Phase angles of the phases a, b and c of a balanced set against phase a,
/// in degrees: b lags by 120, c leads by 120.
const PHASE_SHIFT_DEG: [f64; 3] = [0.0, -120.0, 120.0];

/// U(<name>.p) = V(from.p) - V(to.p).
fn phase_differences(from: [Node; 3], to: [Node; 3]) -> Vec<Quantity> {
    PHASES
        .iter()
        .enumerate()
        .map(|(p, ph)| Quantity {
            suffix: format!(".{ph}"),
            terms: Builder::difference(from[p], to[p]),
        })
        .collect()
}

/// The largest number of named nodes of a part that "auto" makes by joining
/// two parts across a line: 16 three-phase buses. A ring of buses with one
/// line each way is solved 3 to 30 % slower on one thread when every bus is
/// a part than when it is one part, and within -8 to +3 % with parts of this
/// size; the gain from threads is the same (docs/performance.md).
const MERGED_PART_NODES: usize = 48;

/// The parts of a model. When the circuit is divided, they are the sets of
/// nodes that components join, where a travelling-wave line joins the nodes
/// of each of its ends but not one end with the other. Islands of a circuit
/// that nothing joins are parts as well. With `merge`, parts that a line
/// joins are put together again while they are small.
struct Division {
    /// Number of parts, at least 1.
    parts: usize,
    /// Part of every named node, in the order in which the components name
    /// them. The parts are numbered in the order of their first nodes.
    nodes: Vec<(String, usize)>,
    /// Part of every component (of its first end for one that joins parts).
    component_part: Vec<usize>,
    /// True for a component whose ends lie in different parts.
    joins: Vec<bool>,
}

impl Division {
    /// `divide`: at the lines; `merge`: small parts are joined again.
    fn of(m: &model::Model, divide: bool, merge: bool) -> Division {
        let mut index: HashMap<String, usize> = HashMap::new();
        let mut names = Vec::new();
        for c in &m.components {
            for n in c.node_names() {
                if n != GROUND && !index.contains_key(&n) {
                    index.insert(n.clone(), names.len());
                    names.push(n);
                }
            }
        }
        // Union-find over the nodes.
        let mut parent: Vec<usize> = (0..names.len()).collect();
        fn root(parent: &mut [usize], mut i: usize) -> usize {
            while parent[i] != i {
                parent[i] = parent[parent[i]];
                i = parent[i];
            }
            i
        }
        if !divide {
            // One part, also when the circuit has islands.
            return Division {
                parts: 1,
                nodes: names.into_iter().map(|n| (n, 0)).collect(),
                component_part: vec![0; m.components.len()],
                joins: vec![false; m.components.len()],
            };
        }
        let mut join = |nodes: &[String]| {
            let mut first = None;
            for n in nodes.iter().filter(|n| *n != GROUND) {
                let r = root(&mut parent, index[n]);
                match first {
                    None => first = Some(r),
                    Some(f) => parent[r] = f,
                }
            }
        };
        let ends = line_ends;
        for c in &m.components {
            match ends(c) {
                Some(ends) => ends.iter().for_each(|end| join(end)),
                None => join(&c.node_names()),
            }
        }
        // Small parts that a line joins are solved together: the line then
        // lies within a part like any other element. Every part and every
        // line between parts costs a little in each step, which only pays
        // when the part has some work of its own (docs/performance.md).
        let limit = if merge { MERGED_PART_NODES } else { 0 };
        let mut size = vec![0; names.len()];
        for i in 0..names.len() {
            size[root(&mut parent, i)] += 1;
        }
        // Explicitly specified artificial lines must never be merged back
        // together under `partitioning: "auto"`, even across a parallel
        // physical travelling-wave line.
        let mut explicit_cuts: Vec<(usize, usize)> = Vec::new();
        if limit > 0 {
            for c in &m.components {
                if !is_artificial_line(c) {
                    continue;
                }
                let Some(ends) = ends(c) else { continue };
                let mut reps = ends
                    .iter()
                    .map(|end| end.iter().find(|n| *n != GROUND).map(|n| index[n]));
                if let (Some(Some(u)), Some(Some(v))) = (reps.next(), reps.next()) {
                    if root(&mut parent, u) != root(&mut parent, v) {
                        explicit_cuts.push((u, v));
                    }
                }
            }
        }
        for c in &m.components {
            if is_artificial_line(c) {
                continue;
            }
            let Some(ends) = ends(c) else { continue };
            let mut roots = ends.iter().map(|end| {
                end.iter()
                    .find(|n| *n != GROUND)
                    .map(|n| root(&mut parent, index[n]))
            });
            if let (Some(Some(a)), Some(Some(b))) = (roots.next(), roots.next()) {
                if a != b && size[a] + size[b] <= limit {
                    let blocked = explicit_cuts.iter().any(|&(u, v)| {
                        let ru = root(&mut parent, u);
                        let rv = root(&mut parent, v);
                        (ru == a && rv == b) || (ru == b && rv == a)
                    });
                    if !blocked {
                        parent[b] = a;
                        size[a] += size[b];
                    }
                }
            }
        }
        let mut number: HashMap<usize, usize> = HashMap::new();
        let mut nodes = Vec::with_capacity(names.len());
        for (i, n) in names.iter().enumerate() {
            let r = root(&mut parent, i);
            let next = number.len();
            nodes.push((n.clone(), *number.entry(r).or_insert(next)));
        }
        let part_of = |n: &String| nodes[index[n]].1;
        let mut component_part = Vec::with_capacity(m.components.len());
        let mut joins = Vec::with_capacity(m.components.len());
        for c in &m.components {
            let own: Vec<usize> = c
                .node_names()
                .iter()
                .filter(|n| *n != GROUND)
                .map(part_of)
                .collect();
            component_part.push(own.first().copied().unwrap_or(0));
            joins.push(own.iter().any(|p| *p != own[0]));
        }
        Division {
            parts: number.len().max(1),
            nodes,
            component_part,
            joins,
        }
    }
}

fn is_artificial_line(c: &Component) -> bool {
    matches!(c, Component::Inductor(l) if l.artificial_line)
        || matches!(c, Component::CoupledRl(r) if r.artificial_line)
}

/// The nodes of each end of a component with decoupled ends (a
/// travelling-wave line or an explicitly decoupled artificial one-step line).
fn line_ends(c: &Component) -> Option<[Vec<String>; 2]> {
    match c {
        Component::BergeronLine(l) => Some(l.ends().node_lists()),
        Component::FrequencyDependentLine(l) => Some(l.ends().node_lists()),
        Component::PhaseDomainLine(l) => Some(l.ends().node_lists()),
        Component::Inductor(l) if l.artificial_line => {
            Some([vec![l.nodes[0].clone()], vec![l.nodes[1].clone()]])
        }
        Component::CoupledRl(r) if r.artificial_line => Some(r.ends().node_lists()),
        _ => None,
    }
}

/// What the builder reads of a model: the model with the control blocks of
/// its converters, and what its validation found of its components. A
/// `ValidatedModel` outside the tests; the tests of the expansion of single
/// components, which are no valid circuits, give their own (`columns_tests`).
pub(crate) trait Source {
    fn expanded(&self) -> &model::Model;
    fn line_modes(&self, component: usize) -> &model::LineModes;
    fn vector_group(&self, component: usize) -> (model::VectorGroup, model::VectorGroupKind);
    fn shaft(&self, component: usize) -> Option<(&model::Shaft, usize)>;
}

impl Source for model::ValidatedModel {
    fn expanded(&self) -> &model::Model {
        model::ValidatedModel::expanded(self)
    }
    fn line_modes(&self, component: usize) -> &model::LineModes {
        model::ValidatedModel::line_modes(self, component)
    }
    fn vector_group(&self, component: usize) -> (model::VectorGroup, model::VectorGroupKind) {
        model::ValidatedModel::vector_group(self, component)
    }
    fn shaft(&self, component: usize) -> Option<(&model::Shaft, usize)> {
        model::ValidatedModel::shaft(self, component)
    }
}

/// Builds the elements of a validated model as one part, whatever the model
/// says about its division.
pub(crate) fn build(m: &impl Source) -> Netlist {
    build_parts(m, model::Partitioning::Off, false)
}

/// Builds the elements of a validated model, divided into parts as its
/// `simulation.partitioning` says.
pub(crate) fn build_divided(m: &model::ValidatedModel) -> Netlist {
    build_parts(m, m.simulation.partitioning(), false)
}

/// What the solver connects a component to: the nodes its expansion into
/// elements asked for, and its branch voltages as differences of node
/// voltages. For checks of what describes the connections of a model
/// (`openkeito topology`) against the circuit that is solved.
#[derive(Debug, Clone, PartialEq)]
pub struct ComponentNodes {
    pub name: String,
    /// The nodes in the order in which the expansion asked for them, each
    /// once; "gnd" where it was asked for by name (a component that is
    /// grounded inside does not ask).
    pub nodes: Vec<String>,
    /// Its branch voltages `U(<name><suffix>)`: the suffix and the terms
    /// (node, coefficient); a term of gnd is left out.
    pub voltages: Vec<(String, Vec<(String, f64)>)>,
}

/// The nodes of every component of a validated model as the solver builds
/// the circuit, in the order of the model. Nothing is solved. (A model that
/// is not valid cannot be built: it is no `ValidatedModel`.)
pub fn component_nodes(m: &model::ValidatedModel) -> Vec<ComponentNodes> {
    let netlist = build_parts(m, model::Partitioning::Off, true);
    let mut name_of: HashMap<usize, &str> = HashMap::new();
    for (n, i) in &netlist.node_index {
        name_of.insert(*i, n.as_str());
    }
    netlist
        .asked
        .iter()
        .map(|(name, asked)| {
            let mut nodes: Vec<String> = Vec::new();
            for n in asked {
                if !nodes.contains(n) {
                    nodes.push(n.clone());
                }
            }
            let voltages = netlist.voltages.get(name).map(|quantities| {
                let terms = |q: &Quantity| {
                    q.terms
                        .iter()
                        .map(|t| match t {
                            Term::Unknown(i, c) => {
                                // An unknown that is no named node: an inner
                                // node or a current, by its label.
                                let node = name_of
                                    .get(i)
                                    .map_or_else(|| netlist.labels[*i].clone(), |n| n.to_string());
                                (node, *c)
                            }
                            Term::Current(e, k, c) => (format!("current {k} of element {e}"), *c),
                        })
                        .collect()
                };
                quantities
                    .iter()
                    .map(|q| (q.suffix.clone(), terms(q)))
                    .collect()
            });
            ComponentNodes {
                name: name.clone(),
                nodes,
                voltages: voltages.unwrap_or_default(),
            }
        })
        .collect()
}

fn build_parts(
    validated: &impl Source,
    partitioning: model::Partitioning,
    record: bool,
) -> Netlist {
    // With the control blocks of the converters, whose signals their
    // sources follow.
    let m = validated.expanded();
    let signal_index: HashMap<String, usize> = model::signal_names(&m.controls)
        .into_iter()
        .enumerate()
        .map(|(i, name)| (name, i))
        .collect();
    let division = Division::of(
        m,
        partitioning != model::Partitioning::Off,
        partitioning == model::Partitioning::Auto,
    );
    let mut b = Builder {
        elements: Vec::with_capacity(m.components.len()),
        element_part: Vec::with_capacity(m.components.len()),
        element_excluded: Vec::with_capacity(m.components.len()),
        element_zero_state: Vec::with_capacity(m.components.len()),
        current_zero_state: false,
        current_excluded: false,
        element_dc: Vec::with_capacity(m.components.len()),
        current_dc: false,
        element_zones: Vec::with_capacity(m.components.len()),
        current_zones: [0; 2],
        component_dc: false,
        parts: (0..division.parts)
            .map(|_| PartUnknowns::default())
            .collect(),
        current: 0,
        node_index: HashMap::new(),
        ports: RefCell::new(None),
        links: Vec::new(),
        signal_index: &signal_index,
        diodes: Vec::new(),
        two_state: Vec::new(),
        asked: record.then(|| RefCell::new(Vec::new())),
    };
    let dc = model::dc_part(m);
    let mut asked = Vec::new();
    let mut named_nodes = Vec::new();
    // The zones: the parts of the circuit divided at every line.
    let zoning = Division::of(m, true, false);
    let zone_of: HashMap<&str, usize> =
        zoning.nodes.iter().map(|(n, z)| (n.as_str(), *z)).collect();
    for (n, part) in &division.nodes {
        let unknowns = &mut b.parts[*part];
        b.node_index
            .insert(n.clone(), (*part, unknowns.labels.len()));
        unknowns.labels.push(format!("V({n})"));
        unknowns.is_voltage.push(true);
        unknowns.zones.push(zone_of[n.as_str()] as u32);
        named_nodes.push(n.clone());
    }

    let end_zone = |end: &[String], or: usize| {
        end.iter()
            .find_map(|n| zone_of.get(n.as_str()).copied())
            .unwrap_or(or) as u32
    };

    let mut raw_currents: Raw = Vec::new();
    let mut raw_voltages: Raw = Vec::new();
    let mut artificial_lines = Vec::new();
    let mut element_component = Vec::with_capacity(m.components.len());
    let h = m.simulation.time_step_s;
    for (index, c) in m.components.iter().enumerate() {
        b.current = division.component_part[index];
        let own = zoning.component_part[index];
        b.current_zones = match line_ends(c) {
            Some([from, to]) => [end_zone(&from, own), end_zone(&to, own)],
            None => [own as u32; 2],
        };
        b.current_excluded = c.initialization() == model::ComponentInitialization::Exclude;
        b.current_zero_state = c.initialization() == model::ComponentInitialization::ZeroState;
        b.component_dc = dc.component[index];
        b.current_dc = b.component_dc && !model::is_converter(c);
        *b.ports.borrow_mut() = division.joins[index].then(Vec::new);
        if is_artificial_line(c) {
            let modes = validated.line_modes(index);
            let added_capacitance_f: Vec<f64> = modes
                .modes
                .iter()
                .map(|mode| mode.travel_time_s / mode.surge_impedance_ohm)
                .collect();
            artificial_lines.push(crate::sim::ArtificialLineReport {
                component: c.name().to_string(),
                delay_steps: 1,
                delay_s: h,
                added_capacitance_f,
                self_resonance_hz: 1.0 / (2.0 * std::f64::consts::PI * h),
                quarter_wave_hz: 1.0 / (4.0 * h),
                decouples_parts: division.joins[index],
            });
        }
        // One line per component type.
        let x = match c {
            Component::Resistor(c) => passive::resistor(&mut b, c),
            Component::ControlledResistor(c) => passive::controlled_resistor(&mut b, c),
            Component::Inductor(c) => {
                if c.artificial_line {
                    passive::inductor_artificial_line(&mut b, c, validated.line_modes(index))
                } else {
                    passive::inductor(&mut b, c)
                }
            }
            Component::Capacitor(c) => passive::capacitor(&mut b, c),
            Component::ControlledInductor(c) => passive::controlled_inductor(&mut b, c),
            Component::ControlledCapacitor(c) => passive::controlled_capacitor(&mut b, c),
            Component::VoltageSource(c) => sources::voltage_source(&mut b, c),
            Component::CurrentSource(c) => sources::current_source(&mut b, c),
            Component::Switch(c) => switches::switch(&mut b, c),
            Component::Diode(c) => switches::diode(&mut b, c),
            Component::ControlledSwitch(c) => switches::controlled_switch(&mut b, c),
            Component::TwoLevelBridge(c) => switches::two_level_bridge(&mut b, c),
            Component::ThreePhaseSwitch(c) => switches::three_phase_switch(&mut b, c),
            Component::Thyristor(c) => switches::thyristor(&mut b, c),
            Component::ThreePhaseSource(c) => sources::three_phase_source(&mut b, c),
            Component::CoupledRl(c) => {
                if c.artificial_line {
                    passive::coupled_rl_artificial_line(&mut b, c, validated.line_modes(index))
                } else {
                    passive::coupled_rl(&mut b, c)
                }
            }
            Component::PiLine(c) => lines::pi_line(&mut b, c),
            Component::Transformer(c) => transformers::transformer(&mut b, c),
            Component::ThreePhaseTransformer(c) => {
                transformers::three_phase_transformer(&mut b, c, validated.vector_group(index))
            }
            Component::Fault(c) => switches::fault(&mut b, c),
            Component::ThreePhaseLoad(c) => loads::three_phase_load(&mut b, c),
            Component::VoltageDependentLoad(c) => loads::voltage_dependent_load(&mut b, c),
            Component::ThreePhaseCurrentSource(c) => loads::three_phase_current_source(&mut b, c),
            Component::ThreePhaseIdealTransformer(c) => {
                transformers::three_phase_ideal_transformer(&mut b, c)
            }
            Component::NonlinearResistor(c) => nonlinear::nonlinear_resistor(&mut b, c),
            Component::NonlinearInductor(c) => nonlinear::nonlinear_inductor(&mut b, c),
            Component::ElectrolyzerStack(c) => nonlinear::electrolyzer_stack(&mut b, c),
            Component::BergeronLine(c) => {
                lines::bergeron_line(&mut b, c, validated.line_modes(index))
            }
            Component::FrequencyDependentLine(c) => lines::frequency_dependent_line(&mut b, c),
            Component::PhaseDomainLine(c) => lines::phase_domain_line(&mut b, c),
            Component::ControlledVoltageSource(c) => sources::controlled_voltage_source(&mut b, c),
            Component::ControlledCurrentSource(c) => sources::controlled_current_source(&mut b, c),
            Component::ThreePhaseControlledSource(c) => {
                sources::three_phase_controlled_source(&mut b, c)
            }
            Component::ThreePhaseControlledCurrentSource(c) => {
                sources::three_phase_controlled_current_source(&mut b, c)
            }
            Component::SynchronousMachine(c) => {
                machines::synchronous_machine(&mut b, c, validated.shaft(index))
            }
            Component::InductionMachine(c) => machines::induction_machine(&mut b, c),
            Component::GridFollowingConverter(_) | Component::GridFormingConverter(_) => {
                let circuit =
                    model::converter_circuit(c).expect("a converter of a valid model (E291)");
                converters::converter(&mut b, &circuit)
            }
            Component::Vcvs(c) => dependent::vcvs(&mut b, c),
            Component::Vccs(c) => dependent::vccs(&mut b, c),
            Component::Cccs(c) => dependent::cccs(&mut b, c),
            Component::Ccvs(c) => dependent::ccvs(&mut b, c),
        };
        element_component.resize(b.elements.len(), index);
        let name = c.name().to_string();
        if let Some(a) = &b.asked {
            asked.push((name.clone(), std::mem::take(&mut *a.borrow_mut())));
        }
        // The unknowns of the terms as the component numbered them.
        let ports = b.ports.borrow_mut().take();
        let part = b.current;
        let place = move |i: usize| match &ports {
            Some(ports) => ports[i],
            None => (part, i),
        };
        let placed = |q: Vec<Quantity>| -> Vec<RawQuantity> {
            q.into_iter()
                .map(|q| {
                    let places = q
                        .terms
                        .iter()
                        .filter_map(|t| match t {
                            Term::Unknown(i, _) => Some(place(*i)),
                            Term::Current(..) => None,
                        })
                        .collect();
                    (q.suffix, q.terms, places)
                })
                .collect()
        };
        raw_currents.push((name.clone(), placed(x.currents)));
        if !x.voltages.is_empty() {
            raw_voltages.push((name, placed(x.voltages)));
        }
    }

    // The unknowns of the parts one after the other.
    let mut first = Vec::with_capacity(b.parts.len());
    let mut labels = Vec::new();
    let mut is_voltage = Vec::new();
    let mut unknown_zones = Vec::new();
    for part in &mut b.parts {
        first.push(labels.len());
        labels.append(&mut part.labels);
        is_voltage.append(&mut part.is_voltage);
        unknown_zones.append(&mut part.zones);
    }
    let unknown = |(part, i): (usize, usize)| first[part] + i;
    // The elements of the parts one after the other, then the links; within
    // a part and among the links in the order in which they were made.
    let count = b.elements.len();
    let part_count = b.parts.len();
    let element_part = b.element_part;
    let key = |e: usize| element_part[e].unwrap_or(part_count);
    let mut made: Vec<usize> = (0..count).collect();
    made.sort_by_key(|&e| key(e));
    let mut moved = vec![0; count];
    for (new, &old) in made.iter().enumerate() {
        moved[old] = new;
    }
    let mut slots: Vec<Option<Box<dyn Element>>> = b.elements.into_iter().map(Some).collect();
    let elements: Vec<Box<dyn Element>> = made
        .iter()
        .map(|&old| slots[old].take().expect("each element once"))
        .collect();
    let excluded_from_steady_state: Vec<bool> =
        made.iter().map(|&old| b.element_excluded[old]).collect();
    let zero_state: Vec<bool> = made.iter().map(|&old| b.element_zero_state[old]).collect();
    let dc_part: Vec<bool> = made.iter().map(|&old| b.element_dc[old]).collect();
    let zones: Vec<[u32; 2]> = made.iter().map(|&old| b.element_zones[old]).collect();
    let component = made.iter().map(|&old| element_component[old]).collect();
    let dc_at_rest = (dc.at_rest.iter())
        .map(|n| unknown(b.node_index[n]))
        .collect();
    let mut parts = Vec::with_capacity(part_count);
    let mut from = 0;
    for p in 0..part_count {
        let to = from + made[from..].iter().take_while(|&&e| key(e) == p).count();
        let end = first.get(p + 1).copied().unwrap_or(labels.len());
        parts.push(PartOf {
            elements: from..to,
            unknowns: first[p]..end,
        });
        from = to;
    }
    let links = b
        .links
        .iter()
        .map(|(e, ports)| LinkOf {
            element: moved[*e],
            ports: ports.iter().map(|p| unknown(*p)).collect(),
        })
        .collect();
    let finish = |raw: Raw| {
        raw.into_iter()
            .map(|(name, quantities)| {
                let quantities = quantities
                    .into_iter()
                    .map(|(suffix, terms, places)| {
                        let mut places = places.into_iter();
                        let terms = terms
                            .into_iter()
                            .map(|t| match t {
                                Term::Unknown(_, c) => {
                                    Term::Unknown(unknown(places.next().expect("placed")), c)
                                }
                                Term::Current(e, k, c) => Term::Current(moved[e], k, c),
                            })
                            .collect();
                        Quantity { suffix, terms }
                    })
                    .collect();
                (name, quantities)
            })
            .collect::<HashMap<String, Vec<Quantity>>>()
    };

    Netlist {
        roles: Roles::of(&elements),
        elements,
        excluded_from_steady_state,
        zero_state,
        dc_part,
        dc_at_rest,
        parts,
        unknown_zones,
        zones,
        component,
        zone_count: zoning.parts,
        links,
        labels,
        is_voltage,
        node_index: b
            .node_index
            .iter()
            .map(|(n, p)| (n.clone(), unknown(*p)))
            .collect(),
        named_nodes,
        diodes: b.diodes.iter().map(|&e| moved[e]).collect(),
        two_state: b.two_state.iter().map(|&e| moved[e]).collect(),
        currents: finish(raw_currents),
        voltages: finish(raw_voltages),
        order: moved,
        signal_index,
        asked,
        artificial_lines,
    }
}

/// A quantity of a component while the circuit is built: its suffix, its
/// terms, and for every term that is an unknown its part and number there.
type RawQuantity = (String, Vec<Term>, Vec<(usize, usize)>);
type Raw = Vec<(String, Vec<RawQuantity>)>;

#[cfg(test)]
mod columns_tests;
#[cfg(test)]
mod trial_tests;
