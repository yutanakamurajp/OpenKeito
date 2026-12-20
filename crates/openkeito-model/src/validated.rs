//! A model that has been through [`normalize`] and [`validate`] without
//! errors ([`ValidatedModel`]).

use std::ops::Deref;

use serde::{Serialize, Serializer};

use crate::components::{expanded, LineModes, Shaft, VectorGroup, VectorGroupKind};
use crate::controls::{evaluation_plan, CompiledExpression, Control, EvaluationGroup};
use crate::diagnostic::{Diagnostic, Severity};
use crate::migrate::normalize;
use crate::model::{Component, Model};
use crate::validate::validate;
use crate::version::FormatVersion;

/// A model with what its declared version leaves out written in
/// ([`normalize`]) and without errors of [`validate`]: what the solver
/// builds a circuit from.
///
/// [`ValidatedModel::new`] is the only way to make one: the fields are
/// private, and there is no conversion from a [`Model`], no
/// deserialization and no mutable access. It reads as the [`Model`] it holds
/// (`Deref`); to change it, take the model out with
/// [`ValidatedModel::into_model`], change it and validate it again.
///
/// ```
/// use openkeito_model::{Model, ValidatedModel};
///
/// let text = r#"{"format": "openkeito-model", "version": "0.23", "name": "rc",
///   "simulation": {"time_step_s": 1e-6, "end_time_s": 1e-3},
///   "components": [
///     {"type": "voltage_source", "name": "V1", "nodes": ["n1", "gnd"],
///      "waveform": {"type": "dc", "value": 1.0}},
///     {"type": "resistor", "name": "R1", "nodes": ["n1", "n2"], "resistance_ohm": 1e3},
///     {"type": "capacitor", "name": "C1", "nodes": ["n2", "gnd"], "capacitance_f": 1e-6}
///   ]}"#;
/// let model: Model = serde_json::from_str(text).unwrap();
/// let validated = ValidatedModel::new(model).unwrap();
/// assert_eq!(validated.components.len(), 3);
/// assert!(validated.warnings().is_empty());
///
/// // A change goes through `new` again.
/// let mut model = validated.into_model();
/// model.simulation.time_step_s = -1.0;
/// let errors = ValidatedModel::new(model).unwrap_err();
/// assert!(errors.iter().any(|d| d.code == "E110"));
/// ```
///
/// Safe code cannot make one any other way, nor change the model it holds.
/// Each of the following fails to compile for the reason in its code
/// (stable rustdoc does not compare the code; it says what is meant): the
/// fields are private (E0451, whatever other fields there are),
///
/// ```compile_fail,E0451
/// # use openkeito_model::{Model, ValidatedModel};
/// fn forged(model: Model) -> ValidatedModel {
///     ValidatedModel { model, ..unimplemented!() }
/// }
/// ```
///
/// there is no default (E0599),
///
/// ```compile_fail,E0599
/// # use openkeito_model::ValidatedModel;
/// fn made() -> ValidatedModel {
///     ValidatedModel::default()
/// }
/// ```
///
/// no conversion from a model (E0277),
///
/// ```compile_fail,E0277
/// # use openkeito_model::{Model, ValidatedModel};
/// fn converted(model: Model) -> ValidatedModel {
///     model.into()
/// }
/// ```
///
/// no deserialization (E0277),
///
/// ```compile_fail,E0277
/// # use openkeito_model::ValidatedModel;
/// fn read(text: &str) -> ValidatedModel {
///     serde_json::from_str(text).unwrap()
/// }
/// ```
///
/// and no mutable access to the model, by assignment (E0594) or as a
/// `&mut Model` (E0596):
///
/// ```compile_fail,E0594
/// # use openkeito_model::ValidatedModel;
/// fn changed(validated: &mut ValidatedModel) {
///     validated.simulation.time_step_s = -1.0;
/// }
/// ```
///
/// ```compile_fail,E0596
/// # use openkeito_model::{Model, ValidatedModel};
/// fn borrowed(validated: &mut ValidatedModel) -> &mut Model {
///     &mut *validated
/// }
/// ```
#[derive(Debug, Clone)]
pub struct ValidatedModel {
    model: Model,
    warnings: Vec<Diagnostic>,
    version: FormatVersion,
    facts: Facts,
}

/// What the solver needs of a valid model that its validation has found:
/// derived once, when the model is validated ([`Facts::of`]).
#[derive(Debug, Clone)]
struct Facts {
    /// The model with the control blocks of its converters
    /// ([`expanded`]), when it has any.
    expanded: Option<Model>,
    /// The order in which the blocks of the expanded model are evaluated.
    plan: Vec<EvaluationGroup>,
    /// The compiled expression of every `expression` block of the expanded
    /// model, by the index of the block.
    expressions: Vec<Option<CompiledExpression>>,
    /// By the index of the component: the modes of a `bergeron_line` or of an
    /// `inductor`/`coupled_rl` with `artificial_line: true`, the vector group
    /// of a `three_phase_transformer` and the generator mass of the shaft of a
    /// `synchronous_machine`.
    line_modes: Vec<Option<LineModes>>,
    vector_groups: Vec<Option<(VectorGroup, VectorGroupKind)>>,
    shaft_generators: Vec<Option<usize>>,
}

impl Facts {
    /// The facts of `model`, which has no errors of [`validate`]. Each value
    /// here exists by a check of the validation; one that does not is a
    /// hole in the validation, found here when the model is read (and by
    /// the fuzz targets of `load_str`) instead of while a circuit is built.
    fn of(model: &Model, version: FormatVersion) -> Facts {
        let with_blocks = expanded(model);
        let controls = &with_blocks.controls;
        let plan = evaluation_plan(controls, model.simulation.time_step_s)
            .expect("validated: no algebraic loop (E171)");
        let expressions = controls
            .iter()
            .map(|c| match c {
                Control::Expression(e) => Some(
                    e.compile_in(version)
                        .expect("validated: the expression compiles (E243)"),
                ),
                _ => None,
            })
            .collect();
        let h = model.simulation.time_step_s;
        let line_modes = model
            .components
            .iter()
            .map(|c| match c {
                Component::BergeronLine(l) => {
                    Some(l.modes().expect("validated: line parameters (E230, E231)"))
                }
                Component::Inductor(l) if l.artificial_line => Some(
                    crate::components::artificial_line_modes(
                        &[vec![0.0]],
                        &[vec![l.inductance_h]],
                        h,
                    )
                    .expect("validated: artificial_line parameters (E350)"),
                ),
                Component::CoupledRl(r) if r.artificial_line => Some(
                    crate::components::artificial_line_modes_of_impedance(&r.impedance, h)
                        .expect("validated: artificial_line parameters (E350)"),
                ),
                _ => None,
            })
            .collect();
        let vector_groups = model
            .components
            .iter()
            .map(|c| match c {
                Component::ThreePhaseTransformer(t) => {
                    let group = VectorGroup::parse(&t.vector_group)
                        .expect("validated: a supported vector group (E135)");
                    let kind = group.kind().expect("parse gives supported groups");
                    Some((group, kind))
                }
                _ => None,
            })
            .collect();
        let shaft_generators = model
            .components
            .iter()
            .map(|c| match c {
                Component::SynchronousMachine(m) => m
                    .shaft
                    .as_ref()
                    .map(|s| s.generator().expect("validated: one generator mass (E283)")),
                _ => None,
            })
            .collect();
        Facts {
            expanded: match with_blocks {
                std::borrow::Cow::Owned(m) => Some(m),
                std::borrow::Cow::Borrowed(_) => None,
            },
            plan,
            expressions,
            line_modes,
            vector_groups,
            shaft_generators,
        }
    }
}

impl ValidatedModel {
    /// Writes into `model` what its declared version leaves out
    /// ([`normalize`]) and validates it ([`validate`]). Returns the model
    /// with its warnings, or every error and warning found.
    pub fn new(model: Model) -> Result<ValidatedModel, Vec<Diagnostic>> {
        let model = normalize(model).model;
        let diagnostics = validate(&model);
        if diagnostics.iter().any(|d| d.severity == Severity::Error) {
            return Err(diagnostics);
        }
        // A version that is not supported is an error (E101).
        let Some(version) = model.format_version() else {
            return Err(diagnostics);
        };
        let facts = Facts::of(&model, version);
        Ok(ValidatedModel {
            model,
            warnings: diagnostics,
            version,
            facts,
        })
    }

    /// The model.
    pub fn model(&self) -> &Model {
        &self.model
    }

    /// The model, to change it (it is validated again by
    /// [`ValidatedModel::new`]).
    pub fn into_model(self) -> Model {
        self.model
    }

    /// The warnings of the validation.
    pub fn warnings(&self) -> &[Diagnostic] {
        &self.warnings
    }

    /// The format version that the model declares, a supported one.
    pub fn version(&self) -> FormatVersion {
        self.version
    }

    /// The model with the control blocks of its converters after its own
    /// ([`expanded`]): what the solver builds its blocks and signals from.
    /// The model itself when it has none.
    pub fn expanded(&self) -> &Model {
        self.facts.expanded.as_ref().unwrap_or(&self.model)
    }

    /// The order in which the control blocks of [`ValidatedModel::expanded`]
    /// are evaluated ([`evaluation_plan`]; a valid model has no loop
    /// without a state).
    pub fn evaluation_plan(&self) -> &[EvaluationGroup] {
        &self.facts.plan
    }

    /// The compiled expression of the `expression` block `block` of
    /// [`ValidatedModel::expanded`], compiled at the declared version.
    ///
    /// For the solver (`openkeito-core`), which asks for it only in the
    /// branch of a component or block of that kind; hidden from the
    /// documentation, as it is not meant for other callers.
    ///
    /// # Panics
    ///
    /// When `block` is not the index of an `expression` block.
    #[doc(hidden)]
    pub fn compiled_expression(&self, block: usize) -> &CompiledExpression {
        match &self.facts.expressions[block] {
            Some(e) => e,
            None => panic!("controls[{block}] is not an expression block"),
        }
    }

    /// The modes of the `bergeron_line` (or `inductor`/`coupled_rl` with
    /// `artificial_line: true`) at `component` (the index of the component).
    ///
    /// For the solver (`openkeito-core`), which asks for it only in the
    /// branch of a component or block of that kind; hidden from the
    /// documentation, as it is not meant for other callers.
    ///
    /// # Panics
    ///
    /// When `component` is not the index of a `bergeron_line` or artificial
    /// line.
    #[doc(hidden)]
    pub fn line_modes(&self, component: usize) -> &LineModes {
        match &self.facts.line_modes[component] {
            Some(m) => m,
            None => panic!("components[{component}] is not a bergeron_line or artificial line"),
        }
    }

    /// The vector group of the `three_phase_transformer` `component`, with
    /// its kind.
    ///
    /// For the solver (`openkeito-core`), which asks for it only in the
    /// branch of a component or block of that kind; hidden from the
    /// documentation, as it is not meant for other callers.
    ///
    /// # Panics
    ///
    /// When `component` is not the index of a `three_phase_transformer`.
    #[doc(hidden)]
    pub fn vector_group(&self, component: usize) -> (VectorGroup, VectorGroupKind) {
        match self.facts.vector_groups[component] {
            Some(g) => g,
            None => panic!("components[{component}] is not a three_phase_transformer"),
        }
    }

    /// The shaft of the component `component` with the index of its
    /// generator mass: `Some` for a `synchronous_machine` with a shaft,
    /// `None` for any other component.
    pub fn shaft(&self, component: usize) -> Option<(&Shaft, usize)> {
        match (
            &self.model.components[component],
            self.facts.shaft_generators[component],
        ) {
            (Component::SynchronousMachine(m), Some(generator)) => {
                m.shaft.as_ref().map(|s| (s, generator))
            }
            _ => None,
        }
    }
}

impl Deref for ValidatedModel {
    type Target = Model;

    fn deref(&self) -> &Model {
        &self.model
    }
}

impl AsRef<Model> for ValidatedModel {
    fn as_ref(&self) -> &Model {
        &self.model
    }
}

/// Written as the model it holds.
impl Serialize for ValidatedModel {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.model.serialize(serializer)
    }
}
