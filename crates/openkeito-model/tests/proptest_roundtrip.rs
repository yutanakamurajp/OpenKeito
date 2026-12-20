//! Property-based tests for model JSON round-trip, normalization idempotence,
//! `parse_str` / `topology` consistency, format migration, and `FormatVersion`
//! parsing.

use std::collections::BTreeMap;

use openkeito_model::version::{FormatVersion, VersionRule, SUPPORTED};
use openkeito_model::{
    load_str, migrate, normalize, parse_str, topology, validate, ActivePowerControl, BusRef,
    Capacitor, Comparator, Component, ComponentInitialization, Constant, Control, ControlledSwitch,
    ConverterOperatingPoint, CoupledRl, CurrentLimitMethod, CurrentPriority, CurrentSource,
    Diagnostic, Diode, Expression, Filter, FrequencyScan, GridFormingConverter,
    GridFormingReference, Impedance, Inductor, Initialization, LimitGainScaling, LimitValue,
    LinearSolver, Measurement, Method, Model, Output, Partitioning, Pi, PiAntiWindup, Quantity,
    Resistor, Setpoint, ShortCircuit, Simulation, Spacing, StartValue, Sum, Switch, Switching,
    Threads, ThreadsWord, ThreePhaseSource, Transformer, TriangleWave, TwoStateResistance,
    VoltageSource, Waveform, FORMAT, GROUND, VERSION,
};
use proptest::prelude::*;
use serde_json::Value;

const DEFAULT_CASES: u32 = 64;

/// Builds a `ProptestConfig` that honors `PROPTEST_CASES` and
/// `PROPTEST_RNG_SEED` while disabling `proptest-regressions/` file output.
fn proptest_config(default_cases: u32) -> ProptestConfig {
    proptest::test_runner::contextualize_config(ProptestConfig {
        cases: default_cases,
        failure_persistence: None,
        ..ProptestConfig::default()
    })
}

/// Recursive JSON equality allowing `1e-12` relative tolerance on floating-point
/// numbers (matching `tests/common/fuzz_checks.rs`).
fn assert_json_close(a: &Value, b: &Value, at: &str) {
    match (a, b) {
        (Value::Number(x), Value::Number(y)) if x != y => {
            let (x, y) = (x.as_f64().unwrap(), y.as_f64().unwrap());
            assert!(
                x.is_finite() && y.is_finite(),
                "{at}: non-finite number {x:?} vs {y:?}"
            );
            assert!(
                (x - y).abs() <= 1e-12 * x.abs().max(y.abs()),
                "{at}: {x:e} became {y:e}"
            );
        }
        (Value::Array(x), Value::Array(y)) => {
            assert_eq!(x.len(), y.len(), "{at}: length");
            for (i, (x, y)) in x.iter().zip(y).enumerate() {
                assert_json_close(x, y, &format!("{at}[{i}]"));
            }
        }
        (Value::Object(x), Value::Object(y)) => {
            assert!(x.keys().eq(y.keys()), "{at}: fields {x:?} became {y:?}");
            for (k, x) in x {
                assert_json_close(x, &y[k], &format!("{at}.{k}"));
            }
        }
        _ => assert_eq!(a, b, "{at}"),
    }
}

fn warning_codes(diagnostics: &[Diagnostic]) -> Vec<&'static str> {
    diagnostics.iter().map(|d| d.code).collect()
}

/// Checks all round-trip, normalization, `parse_str`, `topology`, and
/// `migrate(_, FormatVersion::CURRENT)` invariants on a structurally valid model.
fn assert_model_invariants(raw: Model) {
    let json1 = serde_json::to_string(&raw).expect("raw model serializes");

    let loaded1 = match load_str(&json1) {
        Ok(loaded) => loaded,
        Err(errors) => panic!("structurally valid model failed load_str: {errors:?}\n{json1}"),
    };

    // First load must preserve the raw model modulo version-dependent
    // normalization defaults and 1e-12 floating-point serialization tolerance.
    let normalized_raw = normalize(raw.clone());
    assert_json_close(
        &serde_json::to_value(&normalized_raw.model).expect("normalized raw to value"),
        &serde_json::to_value(&loaded1.model).expect("loaded1 to value"),
        "raw_to_loaded1",
    );
    assert_eq!(
        warning_codes(&validate(&normalized_raw.model)),
        warning_codes(&loaded1.warnings),
        "warning codes differ between raw normalization and load_str"
    );

    // parse_str must agree with load_str on normalized model and warnings,
    // and topology must not panic and must serialize to JSON.
    let (parsed_model, parsed_diags) =
        parse_str(&json1).expect("load_str succeeded so parse_str must succeed");
    assert_eq!(
        parsed_model,
        *loaded1.model.model(),
        "parse_str and load_str models differ"
    );
    assert_eq!(
        parsed_diags, loaded1.warnings,
        "parse_str and load_str diagnostics differ"
    );
    let topo = topology(&parsed_model, &parsed_diags);
    serde_json::to_string(&topo).expect("topology serializes");

    // Re-serialize normalized model and reload: values agree within 1e-12 and
    // warning codes stay identical.
    let json2 = serde_json::to_string(&loaded1.model).expect("loaded model serializes");
    let loaded2 = match load_str(&json2) {
        Ok(loaded) => loaded,
        Err(errors) => panic!("re-serialized model failed load_str: {errors:?}\n{json2}"),
    };
    assert_json_close(
        &serde_json::to_value(&loaded1.model).expect("loaded1 to value"),
        &serde_json::to_value(&loaded2.model).expect("loaded2 to value"),
        "model",
    );
    assert_eq!(
        warning_codes(&loaded1.warnings),
        warning_codes(&loaded2.warnings),
        "warning codes changed across round-trip"
    );

    // normalize is idempotent on an already normalized model.
    let again = normalize(loaded1.model.model().clone());
    assert!(
        again.steps.is_empty(),
        "normalize should be idempotent, got steps: {:?}",
        again.steps
    );
    assert_eq!(
        again.model,
        *loaded1.model.model(),
        "second normalize changed the model"
    );

    // migrate to CURRENT succeeds, updates version, preserves switching semantics,
    // reloads cleanly, and is a fixed point.
    let expected_from = raw.format_version().expect("declared version is supported");
    let expected_switching = loaded1.model.model().simulation.switching();
    let migrated = migrate(raw, FormatVersion::CURRENT)
        .expect("structurally valid model without blockers must migrate to CURRENT");
    assert_eq!(migrated.from, expected_from);
    assert_eq!(migrated.to, FormatVersion::CURRENT);
    assert_eq!(migrated.model.version, VERSION);
    assert_eq!(
        migrated.model.simulation.switching(),
        expected_switching,
        "migrate changed effective switching semantics"
    );

    let migrated_json = serde_json::to_string(&migrated.model).expect("migrated model serializes");
    let migrated_loaded = match load_str(&migrated_json) {
        Ok(loaded) => loaded,
        Err(errors) => panic!("migrated model failed load_str: {errors:?}\n{migrated_json}"),
    };
    assert_json_close(
        &serde_json::to_value(&migrated.model).expect("migrated to value"),
        &serde_json::to_value(&migrated_loaded.model).expect("migrated_loaded to value"),
        "migrated_model",
    );
    assert_eq!(
        warning_codes(&validate(&migrated.model)),
        warning_codes(&migrated_loaded.warnings),
        "warning codes changed across migrated model reload"
    );

    let migrated_again = migrate(migrated.model.clone(), FormatVersion::CURRENT)
        .expect("re-migrating a CURRENT model must succeed");
    assert!(
        migrated_again.steps.is_empty(),
        "re-migrating a CURRENT model should produce no steps: {:?}",
        migrated_again.steps
    );
    assert_eq!(
        migrated_again.model, migrated.model,
        "migrate(_, CURRENT) is not a fixed point"
    );
}

fn log_uniform(min: f64, max: f64) -> impl Strategy<Value = f64> {
    let lo = min.ln();
    let hi = max.ln();
    (lo..=hi).prop_map(f64::exp)
}

fn arb_supported_version() -> impl Strategy<Value = FormatVersion> {
    prop::sample::select(SUPPORTED.to_vec())
}

fn arb_format_version() -> BoxedStrategy<FormatVersion> {
    prop_oneof![
        1 => arb_supported_version(),
        1 => (any::<u16>(), any::<u16>())
            .prop_map(|(major, minor)| FormatVersion::new(major, minor)),
    ]
    .boxed()
}

fn arb_waveform(version: FormatVersion) -> BoxedStrategy<Waveform> {
    let dc = (-500.0f64..=500.0).prop_map(|value| Waveform::Dc { value });
    let step = (-1e-3f64..=5e-2, -200.0f64..=200.0, -200.0f64..=200.0).prop_map(
        |(time_s, before, after)| Waveform::Step {
            time_s,
            before,
            after,
        },
    );
    let sine = (
        -500.0f64..=500.0,
        0.0f64..=400.0,
        -180.0f64..=180.0,
        -50.0f64..=50.0,
    )
        .prop_map(
            |(amplitude, frequency_hz, phase_deg, offset)| Waveform::Sine {
                amplitude,
                frequency_hz,
                phase_deg,
                offset,
            },
        );

    if version < FormatVersion::V0_17 {
        prop_oneof![dc, step, sine].boxed()
    } else {
        let table = (
            prop::collection::vec(log_uniform(1e-5, 1e-2), 1..=5),
            prop::collection::vec(-200.0f64..=200.0, 1..=5),
        )
            .prop_map(|(dts, mut values)| {
                let len = dts.len().min(values.len());
                let mut times_s = Vec::with_capacity(len);
                let mut t = 0.0;
                for dt in dts.into_iter().take(len) {
                    t += dt;
                    times_s.push(t);
                }
                values.truncate(len);
                Waveform::Table { times_s, values }
            });
        let ramp = (
            -500.0f64..=500.0,
            log_uniform(1e-5, 1e-2),
            prop::option::of(log_uniform(1.1, 10.0)),
            0.0f64..=1e-2,
        )
            .prop_map(|(peak, front_time_s, half_mult, start_time_s)| {
                let half_value_time_s = half_mult.map(|m| front_time_s * m);
                Waveform::Ramp {
                    peak,
                    front_time_s,
                    half_value_time_s,
                    start_time_s,
                }
            });
        let double_exp = (
            -500.0f64..=500.0,
            log_uniform(10.0, 1e4),
            log_uniform(1.2, 20.0),
            0.0f64..=1e-2,
        )
            .prop_map(|(amplitude, alpha_per_s, beta_mult, start_time_s)| {
                Waveform::DoubleExponential {
                    amplitude,
                    alpha_per_s,
                    beta_per_s: alpha_per_s * beta_mult,
                    start_time_s,
                }
            });
        let heidler = (
            -500.0f64..=500.0,
            log_uniform(1e-6, 1e-3),
            log_uniform(1.5, 50.0),
            1.5f64..=15.0,
            0.0f64..=1e-2,
        )
            .prop_map(
                |(peak, front_time_constant_s, decay_mult, exponent, start_time_s)| {
                    Waveform::Heidler {
                        peak,
                        front_time_constant_s,
                        decay_time_constant_s: front_time_constant_s * decay_mult,
                        exponent,
                        start_time_s,
                    }
                },
            );
        prop_oneof![dc, step, sine, table, ramp, double_exp, heidler].boxed()
    }
}

fn arb_simulation(version: FormatVersion) -> BoxedStrategy<Simulation> {
    let time_step_s = log_uniform(1e-6, 1e-3);
    let steps = 5u64..=200;
    let method = prop_oneof![Just(Method::TwoStageDirk), Just(Method::Trapezoidal)];
    let output_interval_steps = if version >= FormatVersion::V0_2 {
        prop_oneof![Just(None), (1u64..=10).prop_map(Some)].boxed()
    } else {
        Just(None).boxed()
    };
    let linear_solver = if version >= FormatVersion::V0_3 {
        prop_oneof![
            Just(LinearSolver::Auto),
            Just(LinearSolver::Dense),
            Just(LinearSolver::Sparse),
        ]
        .boxed()
    } else {
        Just(LinearSolver::Auto).boxed()
    };
    let switching = if version >= FormatVersion::V0_5 {
        prop_oneof![
            Just(None),
            Just(Some(Switching::Grid)),
            Just(Some(Switching::Interpolated)),
        ]
        .boxed()
    } else {
        Just(None).boxed()
    };
    let partitioning = if version >= FormatVersion::V0_5 {
        prop_oneof![
            Just(None),
            Just(Some(Partitioning::Auto)),
            Just(Some(Partitioning::EveryLine)),
            Just(Some(Partitioning::Off)),
        ]
        .boxed()
    } else {
        Just(None).boxed()
    };
    let threads = if version >= FormatVersion::V0_21 {
        prop_oneof![
            Just(None),
            (1u32..=4).prop_map(|n| Some(Threads::Count(n))),
            Just(Some(Threads::Word(ThreadsWord::Auto))),
        ]
        .boxed()
    } else if version >= FormatVersion::V0_5 {
        prop_oneof![Just(None), (1u32..=4).prop_map(|n| Some(Threads::Count(n)))].boxed()
    } else {
        Just(None).boxed()
    };

    (
        time_step_s,
        steps,
        method,
        output_interval_steps,
        linear_solver,
        switching,
        partitioning,
        threads,
    )
        .prop_map(
            |(
                time_step_s,
                steps,
                method,
                output_interval_steps,
                linear_solver,
                switching,
                partitioning,
                threads,
            )| Simulation {
                time_step_s,
                end_time_s: time_step_s * steps as f64,
                method,
                output_interval_steps,
                initialization: Initialization::None,
                linear_solver,
                switching,
                partitioning,
                threads,
            },
        )
        .boxed()
}

#[derive(Debug, Clone)]
enum ExtraBranchSpec {
    Resistor {
        a: usize,
        b: usize,
        r: f64,
    },
    Inductor {
        a: usize,
        b: usize,
        l: f64,
        i0: f64,
    },
    Capacitor {
        a: usize,
        b: usize,
        c: f64,
        v0: f64,
    },
    CurrentSource {
        a: usize,
        b: usize,
        waveform: Waveform,
    },
    Transformer2W {
        a: usize,
        b: usize,
        v0_kv: f64,
        v1_kv: f64,
        s_mva: f64,
        f_hz: f64,
        z_pct: f64,
        r_frac: f64,
        i0_pct: f64,
    },
    CoupledRl2 {
        a0: usize,
        b0: usize,
        a1: usize,
        b1: usize,
        r11: f64,
        r22: f64,
        l11: f64,
        l22: f64,
        k: f64,
    },
    Transformer3W {
        v_kv: [f64; 3],
        s_mva: f64,
        f_hz: f64,
        x_star: [f64; 3],
        r_frac: f64,
    },
}

fn distinct_pair(total_nodes: usize) -> impl Strategy<Value = (usize, usize)> {
    (0..total_nodes, 1..total_nodes).prop_map(move |(a, offset)| (a, (a + offset) % total_nodes))
}

fn arb_extra_branch(version: FormatVersion, n_nodes: usize) -> BoxedStrategy<ExtraBranchSpec> {
    let total_nodes = n_nodes + 1; // 0 = gnd, 1..=n_nodes = n1..nK

    let resistor = (distinct_pair(total_nodes), log_uniform(0.1, 1e4))
        .prop_map(|((a, b), r)| ExtraBranchSpec::Resistor { a, b, r });
    let inductor = (
        distinct_pair(total_nodes),
        log_uniform(1e-5, 1.0),
        -10.0f64..=10.0,
    )
        .prop_map(|((a, b), l, i0)| ExtraBranchSpec::Inductor { a, b, l, i0 });
    let capacitor = (
        distinct_pair(total_nodes),
        log_uniform(1e-8, 1e-3),
        -50.0f64..=50.0,
    )
        .prop_map(|((a, b), c, v0)| ExtraBranchSpec::Capacitor { a, b, c, v0 });
    let current_source = (distinct_pair(total_nodes), arb_waveform(version))
        .prop_map(|((a, b), waveform)| ExtraBranchSpec::CurrentSource { a, b, waveform });

    let mut choices: Vec<BoxedStrategy<ExtraBranchSpec>> = vec![
        resistor.boxed(),
        inductor.boxed(),
        capacitor.boxed(),
        current_source.boxed(),
    ];

    if version >= FormatVersion::V0_3 {
        let tx2 = (
            1..=n_nodes,
            1..=n_nodes,
            log_uniform(0.4, 230.0),
            log_uniform(0.4, 230.0),
            log_uniform(0.1, 100.0),
            prop_oneof![Just(50.0), Just(60.0)],
            1.0f64..=15.0,
            0.0f64..=0.3,
            prop_oneof![Just(0.0), 0.1f64..=2.0],
        )
            .prop_map(|(a, b, v0_kv, v1_kv, s_mva, f_hz, z_pct, r_frac, i0_pct)| {
                ExtraBranchSpec::Transformer2W {
                    a,
                    b,
                    v0_kv,
                    v1_kv,
                    s_mva,
                    f_hz,
                    z_pct,
                    r_frac,
                    i0_pct,
                }
            });
        choices.push(tx2.boxed());
    }

    if version >= FormatVersion::V0_14 {
        let coupled = (
            distinct_pair(total_nodes),
            distinct_pair(total_nodes),
            log_uniform(0.1, 50.0),
            log_uniform(0.1, 50.0),
            log_uniform(1e-4, 0.5),
            log_uniform(1e-4, 0.5),
            -0.85f64..=0.85,
        )
            .prop_map(|((a0, b0), (a1, b1), r11, r22, l11, l22, k)| {
                ExtraBranchSpec::CoupledRl2 {
                    a0,
                    b0,
                    a1,
                    b1,
                    r11,
                    r22,
                    l11,
                    l22,
                    k,
                }
            });
        choices.push(coupled.boxed());
    }

    if version >= FormatVersion::V0_22 && n_nodes >= 3 {
        let tx3 = (
            [
                log_uniform(0.4, 230.0),
                log_uniform(0.4, 230.0),
                log_uniform(0.4, 230.0),
            ],
            log_uniform(1.0, 100.0),
            prop_oneof![Just(50.0), Just(60.0)],
            [1.0f64..=6.0, 1.0f64..=6.0, 1.0f64..=6.0],
            0.0f64..=0.25,
        )
            .prop_map(|(v_kv, s_mva, f_hz, x_star, r_frac)| {
                ExtraBranchSpec::Transformer3W {
                    v_kv,
                    s_mva,
                    f_hz,
                    x_star,
                    r_frac,
                }
            });
        choices.push(tx3.boxed());
    }

    proptest::strategy::Union::new(choices).boxed()
}

fn node_name(idx: usize) -> String {
    if idx == 0 {
        GROUND.to_string()
    } else {
        format!("n{idx}")
    }
}

fn arb_versioned_model() -> BoxedStrategy<Model> {
    (arb_supported_version(), 2usize..=5)
        .prop_flat_map(|(version, n_nodes)| {
            let sim = arb_simulation(version);
            let v0_wave = arb_waveform(version);
            let tree_r = prop::collection::vec(log_uniform(1.0, 1e4), n_nodes);
            let extras = prop::collection::vec(arb_extra_branch(version, n_nodes), 0..=5);
            let explicit_outputs = any::<bool>();
            (
                Just(version),
                Just(n_nodes),
                sim,
                v0_wave,
                tree_r,
                extras,
                explicit_outputs,
            )
        })
        .prop_map(
            |(version, n_nodes, simulation, v0_wave, tree_r, extras, explicit_outputs)| {
                let mut components = Vec::new();
                components.push(Component::VoltageSource(VoltageSource {
                    name: "V0".to_string(),
                    nodes: ["n1".to_string(), GROUND.to_string()],
                    waveform: v0_wave,
                    initialization: ComponentInitialization::Include,
                }));

                // Spanning tree tying every node to gnd via a finite resistor
                // so every node is grounded without forming voltage-source loops.
                for (k, r) in tree_r.into_iter().enumerate() {
                    let node_idx = k + 1;
                    components.push(Component::Resistor(Resistor {
                        name: format!("RT{node_idx}"),
                        nodes: [node_name(node_idx), GROUND.to_string()],
                        resistance_ohm: r,
                        initialization: ComponentInitialization::Include,
                    }));
                }

                for (i, branch) in extras.into_iter().enumerate() {
                    match branch {
                        ExtraBranchSpec::Resistor { a, b, r } => {
                            components.push(Component::Resistor(Resistor {
                                name: format!("R{i}"),
                                nodes: [node_name(a), node_name(b)],
                                resistance_ohm: r,
                                initialization: ComponentInitialization::Include,
                            }));
                        }
                        ExtraBranchSpec::Inductor { a, b, l, i0 } => {
                            components.push(Component::Inductor(Inductor {
                                name: format!("L{i}"),
                                nodes: [node_name(a), node_name(b)],
                                inductance_h: l,
                                initial_current_a: i0,
                                artificial_line: false,
                                initialization: ComponentInitialization::Include,
                            }));
                        }
                        ExtraBranchSpec::Capacitor { a, b, c, v0 } => {
                            components.push(Component::Capacitor(Capacitor {
                                name: format!("C{i}"),
                                nodes: [node_name(a), node_name(b)],
                                capacitance_f: c,
                                initial_voltage_v: v0,
                                initialization: ComponentInitialization::Include,
                            }));
                        }
                        ExtraBranchSpec::CurrentSource { a, b, waveform } => {
                            components.push(Component::CurrentSource(CurrentSource {
                                name: format!("J{i}"),
                                nodes: [node_name(a), node_name(b)],
                                waveform,
                                initialization: ComponentInitialization::Include,
                            }));
                        }
                        ExtraBranchSpec::Transformer2W {
                            a,
                            b,
                            v0_kv,
                            v1_kv,
                            s_mva,
                            f_hz,
                            z_pct,
                            r_frac,
                            i0_pct,
                        } => {
                            let r_pct = z_pct * r_frac;
                            let no_load_loss_kw = if i0_pct > 0.0 {
                                // Keep core loss strictly below no-load VA (s_mva * 1000 * i0_pct / 100).
                                0.25 * s_mva * 10.0 * i0_pct
                            } else {
                                0.0
                            };
                            components.push(Component::Transformer(Transformer {
                                name: format!("T2_{i}"),
                                windings: vec![
                                    [node_name(a), GROUND.to_string()],
                                    [node_name(b), GROUND.to_string()],
                                ],
                                rated_voltage_kv: vec![v0_kv, v1_kv],
                                rated_power_mva: s_mva,
                                rated_frequency_hz: f_hz,
                                impedance_percent: Some(z_pct),
                                resistance_percent: Some(r_pct),
                                short_circuit: Vec::new(),
                                no_load_current_percent: i0_pct,
                                no_load_loss_kw,
                                magnetizing_leakage: None,
                                saturation: None,
                                tap_changes: Vec::new(),
                                initialization: ComponentInitialization::Include,
                            }));
                        }
                        ExtraBranchSpec::CoupledRl2 {
                            a0,
                            b0,
                            a1,
                            b1,
                            r11,
                            r22,
                            l11,
                            l22,
                            k,
                        } => {
                            let l12 = k * (l11 * l22).sqrt();
                            components.push(Component::CoupledRl(CoupledRl {
                                name: format!("M{i}"),
                                buses: None,
                                nodes: Some([
                                    vec![node_name(a0), node_name(a1)],
                                    vec![node_name(b0), node_name(b1)],
                                ]),
                                impedance: Impedance::Matrix {
                                    resistance_ohm: vec![vec![r11, 0.0], vec![0.0, r22]],
                                    inductance_h: vec![vec![l11, l12], vec![l12, l22]],
                                },
                                impedance_changes: Vec::new(),
                                artificial_line: false,
                                initialization: ComponentInitialization::Include,
                            }));
                        }
                        ExtraBranchSpec::Transformer3W {
                            v_kv,
                            s_mva,
                            f_hz,
                            x_star,
                            r_frac,
                        } => {
                            let pair = |p: usize, q: usize| {
                                let x_pq = x_star[p] + x_star[q];
                                let r_pq = x_pq * r_frac;
                                ShortCircuit {
                                    windings: [p, q],
                                    impedance_percent: r_pq.hypot(x_pq),
                                    resistance_percent: r_pq,
                                    base_power_mva: None,
                                }
                            };
                            components.push(Component::Transformer(Transformer {
                                name: format!("T3_{i}"),
                                windings: vec![
                                    ["n1".to_string(), GROUND.to_string()],
                                    ["n2".to_string(), GROUND.to_string()],
                                    ["n3".to_string(), GROUND.to_string()],
                                ],
                                rated_voltage_kv: v_kv.to_vec(),
                                rated_power_mva: s_mva,
                                rated_frequency_hz: f_hz,
                                impedance_percent: None,
                                resistance_percent: None,
                                short_circuit: vec![pair(0, 1), pair(0, 2), pair(1, 2)],
                                no_load_current_percent: 0.0,
                                no_load_loss_kw: 0.0,
                                magnetizing_leakage: None,
                                saturation: None,
                                tap_changes: Vec::new(),
                                initialization: ComponentInitialization::Include,
                            }));
                        }
                    }
                }

                let outputs = if explicit_outputs {
                    let mut out = vec![
                        Output::NodeVoltage {
                            node: "n1".to_string(),
                        },
                        Output::BranchCurrent {
                            component: "V0".to_string(),
                        },
                        Output::BranchVoltage {
                            component: "RT1".to_string(),
                        },
                    ];
                    if n_nodes >= 2 {
                        out.push(Output::NodeVoltage {
                            node: "n2".to_string(),
                        });
                    }
                    Some(out)
                } else {
                    None
                };

                Model {
                    format: FORMAT.to_string(),
                    version: version.to_string(),
                    name: "proptest_model".to_string(),
                    description: String::new(),
                    simulation,
                    components,
                    controls: Vec::new(),
                    outputs,
                    frequency_scan: None,
                }
            },
        )
        .boxed()
}

fn arb_controls_switches_scan_model() -> BoxedStrategy<Model> {
    let versions: Vec<FormatVersion> = SUPPORTED
        .iter()
        .copied()
        .filter(|&v| v >= FormatVersion::V0_3)
        .collect();

    prop::sample::select(versions)
        .prop_flat_map(|version| {
            let sim = arb_simulation(version);
            let switch_spec = (
                any::<bool>(),
                prop::option::of(0.0f64..=2e-3),
                prop::option::of(1e-4f64..=2e-3),
                any::<bool>(),
                if version >= FormatVersion::V0_13 {
                    prop_oneof![
                        Just((None, None)),
                        (log_uniform(1e-4, 1.0), log_uniform(1e2, 1e6))
                            .prop_map(|(on, off)| (Some(on), Some(off))),
                        log_uniform(1e-4, 1.0).prop_map(|on| (Some(on), None)),
                    ]
                    .boxed()
                } else {
                    Just((None, None)).boxed()
                },
            );
            let diode_r = (log_uniform(1e-4, 1.0), log_uniform(1e3, 1e7));
            let csw_r = (log_uniform(1e-4, 1.0), log_uniform(1e3, 1e7));
            let ctrl_params = (
                -100.0f64..=100.0, // v_ref
                any::<bool>(),     // measure voltage or current
                -10.0f64..=10.0,   // kp
                -50.0f64..=50.0,   // ki
                -1.0f64..=0.0,     // pi min
                0.5f64..=2.0,      // pi max
                log_uniform(100.0, 2e4),
                -1.0f64..=0.0,
                0.5f64..=2.0,
                any::<bool>(), // use expression logic when >= 0.10
            );
            let scan_spec = (
                any::<bool>(), // range vs list
                prop_oneof![Just(Spacing::Linear), Just(Spacing::Log)],
                log_uniform(1.0, 500.0),
                log_uniform(1.2, 20.0),
                2u32..=25,
            );
            (
                Just(version),
                sim,
                switch_spec,
                diode_r,
                csw_r,
                ctrl_params,
                scan_spec,
                any::<bool>(),
            )
        })
        .prop_map(
            |(
                version,
                simulation,
                (initially_closed, close_time_s, open_delta, open_at_current_zero, (sw_on, sw_off)),
                (d_on, d_off),
                (cs_on, cs_off),
                (
                    v_ref,
                    measure_voltage,
                    kp,
                    ki,
                    pi_min,
                    pi_max,
                    carrier_hz,
                    car_min,
                    car_max,
                    use_logic_expr,
                ),
                (use_range_scan, spacing, f_start, f_mult, points),
                explicit_outputs,
            )| {
                let open_time_s = open_delta.map(|delta| close_time_s.unwrap_or(0.0) + delta);

                let components = vec![
                    Component::VoltageSource(VoltageSource {
                        name: "V0".to_string(),
                        nodes: ["n1".to_string(), GROUND.to_string()],
                        waveform: Waveform::Dc { value: 48.0 },
                        initialization: ComponentInitialization::Include,
                    }),
                    Component::Resistor(Resistor {
                        name: "R1".to_string(),
                        nodes: ["n1".to_string(), "n2".to_string()],
                        resistance_ohm: 2.0,
                        initialization: ComponentInitialization::Include,
                    }),
                    Component::Inductor(Inductor {
                        name: "L1".to_string(),
                        nodes: ["n2".to_string(), "n3".to_string()],
                        inductance_h: 1e-3,
                        initial_current_a: 0.0,
                        artificial_line: false,
                        initialization: ComponentInitialization::Include,
                    }),
                    Component::Capacitor(Capacitor {
                        name: "C1".to_string(),
                        nodes: ["n3".to_string(), GROUND.to_string()],
                        capacitance_f: 100e-6,
                        initial_voltage_v: 0.0,
                        initialization: ComponentInitialization::Include,
                    }),
                    Component::Resistor(Resistor {
                        name: "Rload".to_string(),
                        nodes: ["n3".to_string(), GROUND.to_string()],
                        resistance_ohm: 10.0,
                        initialization: ComponentInitialization::Include,
                    }),
                    Component::Switch(Switch {
                        name: "SW1".to_string(),
                        nodes: ["n2".to_string(), "n3".to_string()],
                        initially_closed,
                        close_time_s,
                        open_time_s,
                        open_at_current_zero,
                        command: None,
                        close_at_voltage_zero: false,
                        on_resistance_ohm: sw_on,
                        off_resistance_ohm: sw_off,
                        initialization: ComponentInitialization::Include,
                    }),
                    Component::Diode(Diode {
                        name: "D1".to_string(),
                        nodes: [GROUND.to_string(), "n2".to_string()],
                        on_resistance_ohm: TwoStateResistance::given(d_on),
                        off_resistance_ohm: TwoStateResistance::given(d_off),
                        initialization: ComponentInitialization::Include,
                    }),
                    Component::ControlledSwitch(ControlledSwitch {
                        name: "CS1".to_string(),
                        nodes: ["n1".to_string(), "n2".to_string()],
                        gate: "pwm".to_string(),
                        on_resistance_ohm: TwoStateResistance::given(cs_on),
                        off_resistance_ohm: TwoStateResistance::given(cs_off),
                        initialization: ComponentInitialization::Include,
                    }),
                ];

                let mut controls = vec![
                    Control::Constant(Constant {
                        name: "v_ref".to_string(),
                        value: v_ref,
                    }),
                    Control::Measurement(Measurement {
                        name: "meas".to_string(),
                        quantity: if measure_voltage {
                            Quantity::NodeVoltage {
                                node: "n3".to_string(),
                            }
                        } else {
                            Quantity::BranchCurrent {
                                component: "Rload".to_string(),
                                terminal: None,
                                phase: None,
                            }
                        },
                    }),
                    Control::Sum(Sum {
                        name: "err".to_string(),
                        inputs: vec!["v_ref".to_string(), "meas".to_string()],
                        signs: vec![1.0, -1.0],
                    }),
                    Control::Pi(Pi {
                        name: "duty".to_string(),
                        input: "err".to_string(),
                        proportional_gain: kp,
                        integral_gain_per_s: ki,
                        initial_integral: StartValue::Value(0.0),
                        output_min: Some(LimitValue::Value(pi_min)),
                        output_max: Some(LimitValue::Value(pi_max)),
                        anti_windup: PiAntiWindup::Conditional,
                    }),
                    Control::TriangleWave(TriangleWave {
                        name: "carrier".to_string(),
                        frequency_hz: carrier_hz,
                        minimum: car_min,
                        maximum: car_max,
                        phase_deg: 0.0,
                    }),
                    Control::Comparator(Comparator {
                        name: "pwm".to_string(),
                        inputs: ["duty".to_string(), "carrier".to_string()],
                    }),
                ];

                if version >= FormatVersion::V0_8 {
                    let expr = if version >= FormatVersion::V0_10 && use_logic_expr {
                        "(duty > 0.25) && (abs(meas) >= 0.0)".to_string()
                    } else {
                        "0.5 * duty + 0.1 * abs(meas)".to_string()
                    };
                    controls.push(Control::Expression(Expression {
                        name: "expr_out".to_string(),
                        inputs: vec!["duty".to_string(), "meas".to_string()],
                        variables: BTreeMap::new(),
                        expression: expr,
                    }));
                }

                let frequency_scan = if use_range_scan {
                    Some(FrequencyScan {
                        start_hz: Some(f_start),
                        stop_hz: Some(f_start * f_mult),
                        points: Some(points),
                        spacing,
                        frequencies_hz: None,
                        nodes: vec!["n2".to_string(), "n3".to_string()],
                        buses: Vec::new(),
                    })
                } else {
                    Some(FrequencyScan {
                        start_hz: None,
                        stop_hz: None,
                        points: None,
                        spacing: Spacing::Linear,
                        frequencies_hz: Some(vec![
                            f_start,
                            f_start * 1.5,
                            f_start * f_mult.max(2.0),
                        ]),
                        nodes: vec!["n3".to_string()],
                        buses: Vec::new(),
                    })
                };

                let outputs = if explicit_outputs {
                    let mut out = vec![
                        Output::NodeVoltage {
                            node: "n3".to_string(),
                        },
                        Output::BranchCurrent {
                            component: "L1".to_string(),
                        },
                        Output::Signal {
                            signal: "pwm".to_string(),
                        },
                        Output::Signal {
                            signal: "duty".to_string(),
                        },
                    ];
                    if version >= FormatVersion::V0_8 {
                        out.push(Output::Signal {
                            signal: "expr_out".to_string(),
                        });
                    }
                    Some(out)
                } else {
                    None
                };

                Model {
                    format: FORMAT.to_string(),
                    version: version.to_string(),
                    name: "proptest_ctrl_scan".to_string(),
                    description: String::new(),
                    simulation,
                    components,
                    controls,
                    outputs,
                    frequency_scan,
                }
            },
        )
        .boxed()
}

fn build_gfm_model(
    version: FormatVersion,
    threshold_pu: Option<f64>,
    current_limit_pu: f64,
    active_power_mw: f64,
    initialization: Initialization,
) -> Model {
    Model {
        format: FORMAT.to_string(),
        version: version.to_string(),
        name: "proptest_gfm_boundary".to_string(),
        description: String::new(),
        simulation: Simulation {
            time_step_s: 1e-5,
            end_time_s: 1e-3,
            method: Method::TwoStageDirk,
            output_interval_steps: None,
            initialization,
            linear_solver: LinearSolver::Auto,
            switching: None,
            partitioning: None,
            threads: None,
        },
        components: vec![
            Component::ThreePhaseSource(ThreePhaseSource {
                name: "G1".to_string(),
                bus: BusRef::Bus("b3".to_string()),
                neutral: GROUND.to_string(),
                line_voltage_rms_v: 6600.0,
                frequency_hz: 50.0,
                angle_deg: 0.0,
                impedance: Some(Impedance::Sequence {
                    r1_ohm: 0.05,
                    l1_h: 0.001,
                    r0_ohm: 0.1,
                    l0_h: 0.003,
                }),
                initialization: ComponentInitialization::Include,
            }),
            Component::GridFormingConverter(GridFormingConverter {
                name: "BESS1".to_string(),
                bus: BusRef::Bus("b3".to_string()),
                neutral: GROUND.to_string(),
                rated_power_mva: 2.0,
                rated_voltage_kv: 6.6,
                rated_frequency_hz: 50.0,
                reactor_resistance_pu: 0.005,
                reactor_reactance_pu: 0.15,
                active_power_control: ActivePowerControl::VirtualSynchronousMachine {
                    inertia_constant_s: 2.0,
                    damping_pu: 20.0,
                    damping_reference: Default::default(),
                    droop_gain_pu: None,
                    pll_natural_frequency_hz: None,
                    pll_damping: None,
                },
                reactive_power_droop_pu: 0.05,
                reactive_power_filter_time_constant_s: 0.02,
                voltage_integral_gain_per_s: 0.0,
                virtual_resistance_pu: 0.0,
                virtual_reactance_pu: 0.05,
                filter: Some(Filter::Lc {
                    capacitor_susceptance_pu: 0.05,
                    damping_resistance_pu: 0.5,
                    grid_side_resistance_pu: 0.005,
                    grid_side_reactance_pu: 0.15,
                    voltage_control_proportional_gain_pu: 3.0,
                    voltage_control_integral_gain_per_s: 200.0,
                    current_feedforward_gain: 0.75,
                }),
                current_limit_method: CurrentLimitMethod::VirtualImpedance {
                    threshold_pu,
                    resistance_gain_pu: None,
                    x_over_r: 5.0,
                    filter_time_constant_s: 0.02,
                },
                limit_gain_scaling: LimitGainScaling::CurrentShare,
                reference: GridFormingReference {
                    active_power_mw: Some(Setpoint::Value(active_power_mw)),
                    reactive_power_mvar: Some(Setpoint::Value(0.2)),
                    voltage_kv: Some(Setpoint::Value(6.6)),
                    frequency_hz: Some(Setpoint::Value(50.0)),
                },
                current_limit_pu,
                priority: CurrentPriority::Reactive,
                current_time_constant_s: 0.001,
                dc_voltage_kv: Some(12.0),
                modulation_limit: 1.155,
                dc_nodes: None,
                operating_point: Some(ConverterOperatingPoint {
                    active_power_mw,
                    reactive_power_mvar: 0.2,
                    voltage_kv: Some(6.55),
                    angle_deg: -3.2,
                }),
                initialization: ComponentInitialization::Include,
            }),
        ],
        controls: Vec::new(),
        outputs: Some(vec![Output::BusVoltage {
            bus: "b3".to_string(),
        }]),
        frequency_scan: None,
    }
}

proptest! {
    #![proptest_config(proptest_config(DEFAULT_CASES))]

    #[test]
    fn valid_models_across_versions_roundtrip_normalize_and_migrate(model in arb_versioned_model()) {
        assert_model_invariants(model);
    }

    #[test]
    fn controls_switches_and_frequency_scan_roundtrip(model in arb_controls_switches_scan_model()) {
        assert_model_invariants(model);
    }

    #[test]
    fn version_rule_interpolated_switching_boundary(
        from in prop::sample::select(vec![
            FormatVersion::V0_1,
            FormatVersion::V0_5,
            FormatVersion::V0_9,
            FormatVersion::V0_10,
            FormatVersion::V0_17,
            FormatVersion::V0_23,
            FormatVersion::V0_24,
        ]),
        switching_choice in 0usize..3,
        time_step_s in log_uniform(1e-6, 1e-4),
        steps in 10u64..=100,
        r_ohm in log_uniform(1.0, 1e3),
        v_dc in -200.0f64..=200.0,
    ) {
        let explicit_switching = if from < FormatVersion::V0_5 {
            None
        } else {
            match switching_choice {
                0 => None,
                1 => Some(Switching::Grid),
                _ => Some(Switching::Interpolated),
            }
        };

        let raw = Model {
            format: FORMAT.to_string(),
            version: from.to_string(),
            name: "switching_boundary".to_string(),
            description: String::new(),
            simulation: Simulation {
                time_step_s,
                end_time_s: time_step_s * steps as f64,
                method: Method::TwoStageDirk,
                output_interval_steps: None,
                initialization: Initialization::None,
                linear_solver: LinearSolver::Auto,
                switching: explicit_switching,
                partitioning: None,
                threads: None,
            },
            components: vec![
                Component::VoltageSource(VoltageSource {
                    name: "V0".to_string(),
                    nodes: ["n1".to_string(), GROUND.to_string()],
                    waveform: Waveform::Dc { value: v_dc },
                    initialization: ComponentInitialization::Include,
                }),
                Component::Resistor(Resistor {
                    name: "R1".to_string(),
                    nodes: ["n1".to_string(), GROUND.to_string()],
                    resistance_ohm: r_ohm,
                    initialization: ComponentInitialization::Include,
                }),
            ],
            controls: Vec::new(),
            outputs: None,
            frequency_scan: None,
        };

        let expected_switching = explicit_switching.unwrap_or_else(|| {
            if from.follows(VersionRule::InterpolatedSwitching) {
                Switching::Interpolated
            } else {
                Switching::Grid
            }
        });

        let norm = normalize(raw.clone());
        prop_assert_eq!(norm.model.simulation.switching(), expected_switching);
        if from < FormatVersion::V0_10 && explicit_switching.is_none() {
            prop_assert_eq!(norm.model.simulation.switching, None);
            prop_assert!(norm.steps.is_empty());
        } else if from >= FormatVersion::V0_10 && explicit_switching.is_none() {
            prop_assert_eq!(norm.model.simulation.switching, Some(Switching::Interpolated));
            prop_assert!(norm
                .steps
                .iter()
                .any(|s| s.rule == VersionRule::InterpolatedSwitching));
        }

        let migrated = migrate(raw.clone(), FormatVersion::CURRENT)
            .expect("switching boundary model migrates");
        prop_assert_eq!(migrated.model.simulation.switching, Some(expected_switching));
        if from < FormatVersion::V0_10 && explicit_switching.is_none() {
            prop_assert!(migrated
                .steps
                .iter()
                .any(|s| s.rule == VersionRule::InterpolatedSwitching
                    && s.path == "simulation.switching"));
        }

        assert_model_invariants(raw);
    }

    #[test]
    fn version_rule_threshold_from_operating_point_boundary(
        from in prop::sample::select(vec![
            FormatVersion::V0_13,
            FormatVersion::V0_15,
            FormatVersion::V0_17,
            FormatVersion::V0_18,
            FormatVersion::V0_20,
            FormatVersion::V0_23,
            FormatVersion::V0_24,
        ]),
        threshold_pu in prop_oneof![Just(None), (0.5f64..=1.05).prop_map(Some)],
        current_limit_pu in 1.1f64..=1.5,
        active_power_mw in 0.1f64..=1.4,
        steady in any::<bool>(),
    ) {
        let init = if steady {
            Initialization::SteadyState
        } else {
            Initialization::None
        };
        let raw = build_gfm_model(from, threshold_pu, current_limit_pu, active_power_mw, init);

        let expected_threshold = match threshold_pu {
            Some(t) => Some(t),
            None if !from.follows(VersionRule::ThresholdFromOperatingPoint) => Some(1.0),
            None => None,
        };

        let norm = normalize(raw.clone());
        let norm_threshold = match &norm.model.components[1] {
            Component::GridFormingConverter(g) => match g.current_limit_method {
                CurrentLimitMethod::VirtualImpedance { threshold_pu, .. } => threshold_pu,
                _ => unreachable!(),
            },
            _ => unreachable!(),
        };
        prop_assert_eq!(norm_threshold, expected_threshold);
        if threshold_pu.is_none() && !from.follows(VersionRule::ThresholdFromOperatingPoint) {
            prop_assert!(norm
                .steps
                .iter()
                .any(|s| s.rule == VersionRule::ThresholdFromOperatingPoint));
        }

        let migrated = migrate(raw.clone(), FormatVersion::CURRENT)
            .expect("GFM boundary model migrates");
        let migrated_threshold = match &migrated.model.components[1] {
            Component::GridFormingConverter(g) => match g.current_limit_method {
                CurrentLimitMethod::VirtualImpedance { threshold_pu, .. } => threshold_pu,
                _ => unreachable!(),
            },
            _ => unreachable!(),
        };
        prop_assert_eq!(migrated_threshold, expected_threshold);

        assert_model_invariants(raw);
    }

    #[test]
    fn format_version_display_and_parse_roundtrip(v in arb_format_version()) {
        let text = v.to_string();
        prop_assert_eq!(FormatVersion::parse(&text), Ok(v));
        prop_assert_eq!(text.parse::<FormatVersion>(), Ok(v));
        if v.is_supported() {
            prop_assert_eq!(FormatVersion::supported(&text), Some(v));
            prop_assert_eq!(v.as_str(), Some(text.as_str()));
        } else {
            prop_assert_eq!(FormatVersion::supported(&text), None);
            prop_assert_eq!(v.as_str(), None);
        }
        if v.minor > 0 {
            let leading_zero = format!("{}.0{}", v.major, v.minor);
            prop_assert!(FormatVersion::parse(&leading_zero).is_err());
        }
        if v.major > 0 {
            let leading_zero = format!("0{}.{}", v.major, v.minor);
            prop_assert!(FormatVersion::parse(&leading_zero).is_err());
        }
    }
}
