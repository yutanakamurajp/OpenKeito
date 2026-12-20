//! End-to-end verification of artificial one-step travelling-wave lines
//! (`artificial_line: true`, format "0.24"):
//! 1. `openkeito scan` short-circuit impedance matches `tan(omega*h)/(omega*h) - 1`
//!    to 1e-12 and stays within 1% for `f <= 1/(50*h)` on single-phase `inductor`,
//!    balanced 3-phase `coupled_rl`, and strongly asymmetric 3-phase `coupled_rl`.
//! 2. 50 Hz two-area 3-phase power system (one tie decoupled) stays within 1e-4
//!    in steady state and 1% during a fault under both `2s-dirk` and `trapezoidal`,
//!    with bit-identical outputs across `threads = 1, 2, 4, "auto"`.
//! 3. `validate` and `run` report W350/W351 consistently, and `summary.json`
//!    includes `solver.artificial_lines` only when artificial lines are used.
//! 4. `partitioning: "auto"` never merges small parts across an explicit
//!    `artificial_line` (even with a parallel physical `bergeron_line`).

use std::f64::consts::PI;
use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

fn openkeito(args: &[&str]) -> (Value, i32) {
    let out = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .args(args)
        .output()
        .expect("openkeito starts");
    let text = String::from_utf8(out.stdout).expect("output is UTF-8");
    let json = serde_json::from_str(&text).unwrap_or_else(|e| panic!("not JSON ({e}): {text}"));
    (json, out.status.code().expect("exit code"))
}

fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(format!("artificial_line_{name}"));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

fn write_model(dir: &Path, name: &str, model: &Value) -> String {
    let path = dir.join(name);
    std::fs::write(&path, serde_json::to_string_pretty(model).unwrap()).unwrap();
    path.display().to_string()
}

/// Parses `scan.csv` into rows of `(frequency_hz, Vec<(re, im)>)` for each
/// magnitude/angle column pair after `frequency_hz`.
fn read_scan_complex(csv_path: &Path) -> Vec<(f64, Vec<(f64, f64)>)> {
    let text = std::fs::read_to_string(csv_path).unwrap();
    let mut lines = text.lines();
    let header: Vec<&str> = lines.next().unwrap().split(',').collect();
    assert_eq!(header[0], "frequency_hz");
    assert!((header.len() - 1) % 2 == 0);
    let pairs = (header.len() - 1) / 2;
    let mut rows = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        let cols: Vec<f64> = line.split(',').map(|s| s.parse().unwrap()).collect();
        let f = cols[0];
        let mut vals = Vec::with_capacity(pairs);
        for k in 0..pairs {
            let mag = cols[1 + 2 * k];
            let deg = cols[2 + 2 * k];
            let rad = deg.to_radians();
            vals.push((mag * rad.cos(), mag * rad.sin()));
        }
        rows.push((f, vals));
    }
    rows
}

fn c_div(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    let denom = b.0 * b.0 + b.1 * b.1;
    (
        (a.0 * b.0 + a.1 * b.1) / denom,
        (a.1 * b.0 - a.0 * b.1) / denom,
    )
}

fn c_sub(a: (f64, f64), b: (f64, f64)) -> (f64, f64) {
    (a.0 - b.0, a.1 - b.1)
}

fn c_norm(a: (f64, f64)) -> f64 {
    a.0.hypot(a.1)
}

#[test]
fn scan_short_circuit_impedance_matches_tan_formula_for_single_and_three_phase() {
    let dir = scratch("scan_tan");
    let h = 20e-6;
    let freqs = [50.0, 200.0, 500.0, 1000.0, 2000.0, 5000.0];
    let f_1pct = 1.0 / (50.0 * h); // 1000 Hz

    // 1. Single-phase lossless inductor (L = 10 mH) with an ideal closed switch as 0-ohm short.
    // `openkeito scan` injects 1 A at `n1` and outputs `Zmag(n1),Zdeg(n1)` = Z_sc(omega) directly.
    let make_1ph_exact = |art: bool| {
        json!({
            "format": "openkeito-model",
            "version": "0.24",
            "simulation": {"time_step_s": h, "end_time_s": 1e-3},
            "components": [
                {"type": "inductor", "name": "L1", "nodes": ["n1", "n2"],
                 "inductance_h": 0.01, "artificial_line": art},
                {"type": "switch", "name": "Sshort", "nodes": ["n2", "gnd"], "initially_closed": true}
            ],
            "frequency_scan": {
                "frequencies_hz": freqs,
                "nodes": ["n1"]
            }
        })
    };
    let ref_path = write_model(&dir, "ind_exact_ref.json", &make_1ph_exact(false));
    let art_path = write_model(&dir, "ind_exact_art.json", &make_1ph_exact(true));
    let ref_out = dir.join("ind_exact_ref_out");
    let art_out = dir.join("ind_exact_art_out");
    let (s_ref, c_ref) = openkeito(&["scan", &ref_path, "--out", ref_out.to_str().unwrap()]);
    let (s_art, c_art) = openkeito(&["scan", &art_path, "--out", art_out.to_str().unwrap()]);
    assert_eq!(c_ref, 0, "{s_ref}");
    assert_eq!(c_art, 0, "{s_art}");
    let r_rows = read_scan_complex(&ref_out.join("scan.csv"));
    let a_rows = read_scan_complex(&art_out.join("scan.csv"));
    assert_eq!(r_rows.len(), freqs.len());
    for ((f, r_vals), (_, a_vals)) in r_rows.iter().zip(&a_rows) {
        let z_ref = r_vals[0];
        let z_art = a_vals[0];
        let rel = c_div(c_sub(z_art, z_ref), z_ref);
        let wh = 2.0 * PI * f * h;
        let theory = (wh.tan() / wh - 1.0, 0.0);
        let diff = c_norm(c_sub(rel, theory));
        assert!(
            diff < 1e-12,
            "1ph inductor f={f}: rel={rel:?}, theory={theory:?}, diff={diff:e}"
        );
        if *f <= f_1pct + 1e-9 {
            assert!(c_norm(rel) <= 0.01, "1ph inductor f={f}: rel={rel:?}");
        }
    }

    // 2. Balanced 3-phase lossless coupled_rl (sequence) and
    // 3. Strongly asymmetric 3-phase lossless coupled_rl (matrix).
    // Scanning all three sending nodes ["b1.a", "b1.b", "b1.c"] with far end `b2`
    // grounded returns all 3 driving-point and 3 transfer short-circuit impedances
    // Z_sc,ij(omega). Because C_phase = h^2 * L^{-1}, EVERY non-zero entry scales by
    // tan(omega*h) / (omega*h).
    let cases: [(&str, Value); 2] = [
        (
            "balanced_seq",
            json!({
                "type": "sequence",
                "r1_ohm": 0.0,
                "l1_h": 0.01,
                "r0_ohm": 0.0,
                "l0_h": 0.03
            }),
        ),
        (
            "asymmetric_mat",
            json!({
                "type": "matrix",
                "resistance_ohm": [[0.0, 0.0, 0.0], [0.0, 0.0, 0.0], [0.0, 0.0, 0.0]],
                "inductance_h": [
                    [0.015, 0.004, 0.002],
                    [0.004, 0.022, 0.006],
                    [0.002, 0.006, 0.011]
                ]
            }),
        ),
    ];

    for (label, impedance) in cases {
        let make_3ph = |art: bool| {
            json!({
                "format": "openkeito-model",
                "version": "0.24",
                "simulation": {"time_step_s": h, "end_time_s": 1e-3},
                "components": [
                    {
                        "type": "coupled_rl",
                        "name": "RL1",
                        "buses": ["b1", "b2"],
                        "impedance": impedance,
                        "artificial_line": art
                    },
                    {"type": "switch", "name": "Sb2a", "nodes": ["b2.a", "gnd"], "initially_closed": true},
                    {"type": "switch", "name": "Sb2b", "nodes": ["b2.b", "gnd"], "initially_closed": true},
                    {"type": "switch", "name": "Sb2c", "nodes": ["b2.c", "gnd"], "initially_closed": true}
                ],
                "frequency_scan": {
                    "frequencies_hz": freqs,
                    "nodes": ["b1.a", "b1.b", "b1.c"]
                }
            })
        };

        let ref_path = write_model(&dir, &format!("{label}_ref.json"), &make_3ph(false));
        let art_path = write_model(&dir, &format!("{label}_art.json"), &make_3ph(true));
        let ref_out = dir.join(format!("{label}_ref_out"));
        let art_out = dir.join(format!("{label}_art_out"));
        let (s_ref, c_ref) = openkeito(&["scan", &ref_path, "--out", ref_out.to_str().unwrap()]);
        let (s_art, c_art) = openkeito(&["scan", &art_path, "--out", art_out.to_str().unwrap()]);
        assert_eq!(c_ref, 0, "{label}: {s_ref}");
        assert_eq!(c_art, 0, "{label}: {s_art}");

        let r_rows = read_scan_complex(&ref_out.join("scan.csv"));
        let a_rows = read_scan_complex(&art_out.join("scan.csv"));
        assert_eq!(r_rows.len(), freqs.len());
        for ((f, r_vals), (_, a_vals)) in r_rows.iter().zip(&a_rows) {
            assert_eq!(r_vals.len(), 6, "{label}: 3 self + 3 transfer impedances");
            let wh = 2.0 * PI * f * h;
            let theory = (wh.tan() / wh - 1.0, 0.0);
            for (k, (&z_ref, &z_art)) in r_vals.iter().zip(a_vals).enumerate() {
                if c_norm(z_ref) < 1e-12 {
                    continue;
                }
                let rel = c_div(c_sub(z_art, z_ref), z_ref);
                let diff = c_norm(c_sub(rel, theory));
                assert!(
                    diff < 1e-12,
                    "{label} entry={k} f={f}: rel={rel:?}, theory={theory:?}, diff={diff:e}"
                );
                if *f <= f_1pct + 1e-9 {
                    assert!(c_norm(rel) <= 0.01, "{label} entry={k} f={f}: rel={rel:?}");
                }
            }
        }
    }
}

fn two_area_50hz_model(artificial_line: bool, method: &str, threads: Value) -> Value {
    // Two 66 kV 50 Hz areas (each a chain of 12 buses joined by pi_line feeders,
    // with a source behind impedance and constant-impedance loads), joined by ONE
    // 3-phase coupled_rl tie branch (`TIE_RL`). 3-phase fault to ground at interior
    // bus `a1_6` from 0.04 s to 0.08 s (clearing at current zeros).
    let buses_per_area = 12usize;
    let mut comps = Vec::new();
    for area in 0..2 {
        let angle_deg = if area == 0 { 0.0 } else { -10.0 };
        comps.push(json!({
            "type": "three_phase_source",
            "name": format!("G{area}"),
            "bus": format!("a{area}_0"),
            "line_voltage_rms_v": 66_000.0,
            "frequency_hz": 50.0,
            "angle_deg": angle_deg,
            "impedance": {
                "type": "sequence",
                "r1_ohm": 0.5, "l1_h": 0.015,
                "r0_ohm": 1.5, "l0_h": 0.045
            }
        }));
        for i in 0..buses_per_area {
            if i > 0 {
                comps.push(json!({
                    "type": "pi_line",
                    "name": format!("PL_{area}_{i}"),
                    "buses": [format!("a{area}_{}", i - 1), format!("a{area}_{i}")],
                    "length_km": 5.0,
                    "sections": 1,
                    "per_km": {
                        "type": "sequence",
                        "r1_ohm_per_km": 0.06, "l1_h_per_km": 0.001, "c1_f_per_km": 1.1e-8,
                        "r0_ohm_per_km": 0.25, "l0_h_per_km": 0.003, "c0_f_per_km": 6.0e-9
                    }
                }));
            }
            comps.push(json!({
                "type": "three_phase_load",
                "name": format!("LD_{area}_{i}"),
                "bus": format!("a{area}_{i}"),
                "rated_voltage_kv": 66.0,
                "rated_frequency_hz": 50.0,
                "active_power_mw": 5.0,
                "reactive_power_mvar": 1.5
            }));
        }
    }
    let last = buses_per_area - 1;
    comps.push(json!({
        "type": "coupled_rl",
        "name": "TIE_RL",
        "buses": [format!("a0_{last}"), format!("a1_{last}")],
        "impedance": {
            "type": "sequence",
            "r1_ohm": 0.3, "l1_h": 0.015,
            "r0_ohm": 1.2, "l0_h": 0.045
        },
        "artificial_line": artificial_line
    }));
    comps.push(json!({
        "type": "fault",
        "name": "F1",
        "bus": "a1_6",
        "phases": ["a", "b", "c"],
        "ground": true,
        "fault_resistance_ohm": 1.0,
        "start_time_s": 0.04,
        "clear_time_s": 0.08,
        "clear_at_current_zero": true
    }));
    json!({
        "format": "openkeito-model",
        "version": "0.24",
        "name": "two_area_50hz",
        "simulation": {
            "time_step_s": 1e-5,
            "end_time_s": 0.12,
            "method": method,
            "initialization": "steady_state",
            "switching": "interpolated",
            "partitioning": "auto",
            "threads": threads
        },
        "components": comps,
        "outputs": [
            {"type": "bus_voltage", "bus": format!("a0_{last}")},
            {"type": "bus_voltage", "bus": format!("a1_{last}")},
            {"type": "bus_voltage", "bus": "a1_6"},
            {"type": "bus_voltage", "bus": "a0_0"},
            {"type": "branch_current", "component": "TIE_RL"},
            {"type": "branch_voltage", "component": "TIE_RL"}
        ]
    })
}

fn read_csv_rows(path: &Path) -> (Vec<String>, Vec<Vec<f64>>) {
    let text = std::fs::read_to_string(path).unwrap();
    let mut lines = text.lines();
    let headers: Vec<String> = lines
        .next()
        .unwrap()
        .split(',')
        .map(str::to_string)
        .collect();
    let mut rows = Vec::new();
    for line in lines {
        if line.trim().is_empty() {
            continue;
        }
        rows.push(line.split(',').map(|s| s.parse::<f64>().unwrap()).collect());
    }
    (headers, rows)
}

#[test]
fn two_area_50hz_accuracy_and_thread_bit_exactness() {
    let dir = scratch("two_area");

    for method in ["2s-dirk", "trapezoidal"] {
        let ref_model = two_area_50hz_model(false, method, json!(1));
        let art_1_model = two_area_50hz_model(true, method, json!(1));
        let ref_path = write_model(&dir, &format!("ref_{method}.json"), &ref_model);
        let art_1_path = write_model(&dir, &format!("art1_{method}.json"), &art_1_model);
        let ref_out = dir.join(format!("ref_{method}_out"));
        let art_1_out = dir.join(format!("art1_{method}_out"));

        let (s_ref, c_ref) = openkeito(&["run", &ref_path, "--out", ref_out.to_str().unwrap()]);
        let (s_art, c_art) = openkeito(&["run", &art_1_path, "--out", art_1_out.to_str().unwrap()]);
        assert_eq!(c_ref, 0, "{method} ref: {s_ref}");
        assert_eq!(c_art, 0, "{method} art: {s_art}");
        assert_eq!(s_ref["status"], "completed");
        assert_eq!(s_art["status"], "completed");

        // Verify partitioning & summary.json artificial_lines presence/omission
        assert_eq!(s_ref["solver"]["parts"], 1);
        assert!(
            s_ref["solver"].get("artificial_lines").is_none(),
            "unused model must omit solver.artificial_lines: {}",
            s_ref["solver"]
        );
        assert_eq!(s_art["solver"]["parts"], 2, "{method}: {}", s_art["solver"]);
        assert_eq!(s_art["solver"]["links"], 1, "{method}: {}", s_art["solver"]);
        assert_eq!(s_art["solver"]["switching_by_parts"], false);
        assert_eq!(
            s_art["solver"]["switching_whole_reason"],
            "a travel time of one step"
        );
        let al = s_art["solver"]["artificial_lines"].as_array().unwrap();
        assert_eq!(al.len(), 1);
        assert_eq!(al[0]["component"], "TIE_RL");
        assert_eq!(al[0]["delay_steps"], 1);
        assert_eq!(al[0]["delay_s"], 1e-5);
        assert_eq!(al[0]["decouples_parts"], true);
        let caps = al[0]["added_capacitance_f"].as_array().unwrap();
        assert_eq!(caps.len(), 3);
        let h = 1e-5_f64;
        assert!((al[0]["self_resonance_hz"].as_f64().unwrap() - 1.0 / (2.0 * PI * h)).abs() < 1e-6);
        assert!((al[0]["quarter_wave_hz"].as_f64().unwrap() - 1.0 / (4.0 * h)).abs() < 1e-6);

        // Compare all 12 bus voltage columns (a0_5, a1_5, a1_3, a0_0: columns 1..=12)
        let (h_ref, r_rows) = read_csv_rows(&ref_out.join("result.csv"));
        let (h_art, a_rows) = read_csv_rows(&art_1_out.join("result.csv"));
        assert_eq!(h_ref, h_art, "output column names must stay identical");
        assert_eq!(r_rows.len(), a_rows.len());

        let v_nom_peak = 66_000.0 * (2.0_f64 / 3.0).sqrt();
        let mut ss_max_diff = 0.0_f64;
        let mut fault_max_diff = 0.0_f64;
        for (r, a) in r_rows.iter().zip(&a_rows) {
            let t = r[0];
            for col in 1..=12 {
                let d = (a[col] - r[col]).abs();
                if t < 0.04 - 1e-9 {
                    ss_max_diff = ss_max_diff.max(d);
                } else {
                    fault_max_diff = fault_max_diff.max(d);
                }
            }
        }
        let ss_rel = ss_max_diff / v_nom_peak;
        let fault_rel = fault_max_diff / v_nom_peak;
        assert!(
            ss_rel <= 1e-4,
            "{method}: steady-state relative diff {ss_rel:e} > 1e-4"
        );
        assert!(
            fault_rel <= 0.01,
            "{method}: fault max relative diff {fault_rel:e} > 1%"
        );

        // Bit-for-bit identity across threads = 1, 2, 4, "auto"
        let csv_1 = std::fs::read(art_1_out.join("result.csv")).unwrap();
        let ev_1 = std::fs::read(art_1_out.join("events.csv")).unwrap();
        for (tag, threads) in [("2", json!(2)), ("4", json!(4)), ("auto", json!("auto"))] {
            let m_t = two_area_50hz_model(true, method, threads);
            let p_t = write_model(&dir, &format!("art_{tag}_{method}.json"), &m_t);
            let o_t = dir.join(format!("art_{tag}_{method}_out"));
            let (s_t, c_t) = openkeito(&["run", &p_t, "--out", o_t.to_str().unwrap()]);
            assert_eq!(c_t, 0, "{method} threads={tag}: {s_t}");
            assert_eq!(
                std::fs::read(o_t.join("result.csv")).unwrap(),
                csv_1,
                "{method} threads={tag} result.csv differs from 1T"
            );
            assert_eq!(
                std::fs::read(o_t.join("events.csv")).unwrap(),
                ev_1,
                "{method} threads={tag} events.csv differs from 1T"
            );
        }
    }
}

#[test]
fn validate_and_run_report_w350_w351_and_auto_does_not_merge_artificial_lines() {
    let dir = scratch("diag_and_auto");

    // 1. Small single-phase 2-node circuit with partitioning: "auto" -> must stay 2 parts (not merged)
    let m_small = json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 5e-4, "partitioning": "auto"},
        "components": [
            {"type": "voltage_source", "name": "E1", "nodes": ["n1", "gnd"],
             "waveform": {"type": "sine", "amplitude": 100.0, "frequency_hz": 50.0}},
            {"type": "inductor", "name": "L1", "nodes": ["n1", "n2"],
             "inductance_h": 0.01, "artificial_line": true},
            {"type": "resistor", "name": "R1", "nodes": ["n2", "gnd"], "resistance_ohm": 10.0}
        ],
        "outputs": [
            {"type": "node_voltage", "node": "n2"},
            {"type": "branch_current", "component": "L1"},
            {"type": "branch_voltage", "component": "L1"}
        ]
    });
    let p_small = write_model(&dir, "small_auto.json", &m_small);
    let (v_small, vc_small) = openkeito(&["validate", &p_small]);
    assert_eq!(vc_small, 0, "{v_small}");
    let v_codes: Vec<&str> = v_small["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect();
    assert_eq!(v_codes, ["W350"], "{v_small}");

    let out_small = dir.join("small_auto_out");
    let (r_small, rc_small) = openkeito(&["run", &p_small, "--out", out_small.to_str().unwrap()]);
    assert_eq!(rc_small, 0, "{r_small}");
    let r_codes: Vec<&str> = r_small["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect();
    assert_eq!(r_codes, ["W350"], "{r_small}");
    assert_eq!(
        r_small["solver"]["parts"], 2,
        "auto must not merge explicit artificial_line"
    );
    assert_eq!(r_small["solver"]["links"], 1);
    let al = r_small["solver"]["artificial_lines"].as_array().unwrap();
    assert_eq!(al.len(), 1);
    assert_eq!(al[0]["component"], "L1");
    assert_eq!(al[0]["decouples_parts"], true);
    assert_eq!(al[0]["added_capacitance_f"].as_array().unwrap().len(), 1);
    let c_val = al[0]["added_capacitance_f"][0].as_f64().unwrap();
    assert!((c_val - 1e-10 / 0.01).abs() < 1e-22);

    // 2. Small 2-area 3-phase circuit with BOTH an explicit artificial_line and a parallel
    // physical bergeron_line: partitioning: "auto" must NOT merge the two parts across the
    // physical line either.
    let m_par_phys = json!({
        "format": "openkeito-model",
        "version": "0.24",
        "simulation": {"time_step_s": 1e-5, "end_time_s": 5e-4, "partitioning": "auto"},
        "components": [
            {"type": "three_phase_source", "name": "G1", "bus": "b1",
             "line_voltage_rms_v": 10000.0, "frequency_hz": 50.0},
            {"type": "coupled_rl", "name": "TIE_ART", "buses": ["b1", "b2"],
             "impedance": {"type": "sequence", "r1_ohm": 0.5, "l1_h": 0.01, "r0_ohm": 1.5, "l0_h": 0.03},
             "artificial_line": true},
            {"type": "bergeron_line", "name": "LINE_PHYS", "buses": ["b1", "b2"],
             "length_km": 10.0,
             "per_km": {"type": "sequence",
                        "r1_ohm_per_km": 0.05, "l1_h_per_km": 1e-3, "c1_f_per_km": 1e-8,
                        "r0_ohm_per_km": 0.2, "l0_h_per_km": 3e-3, "c0_f_per_km": 6e-9}},
            {"type": "three_phase_load", "name": "LD1", "bus": "b2",
             "rated_voltage_kv": 10.0, "rated_frequency_hz": 50.0,
             "active_power_mw": 1.0, "reactive_power_mvar": 0.1}
        ]
    });
    let p_par_phys = write_model(&dir, "par_phys.json", &m_par_phys);
    let out_par_phys = dir.join("par_phys_out");
    let (r_par_phys, rc_par_phys) =
        openkeito(&["run", &p_par_phys, "--out", out_par_phys.to_str().unwrap()]);
    assert_eq!(rc_par_phys, 0, "{r_par_phys}");
    assert_eq!(r_par_phys["solver"]["parts"], 2);
    assert_eq!(r_par_phys["solver"]["links"], 2);
    assert_eq!(
        r_par_phys["solver"]["artificial_lines"][0]["decouples_parts"],
        true
    );

    // 3. partitioning: "off" -> W350 + W351 in both validate and run, decouples_parts == false
    let mut m_off = m_small.clone();
    m_off["simulation"]["partitioning"] = json!("off");
    let p_off = write_model(&dir, "small_off.json", &m_off);
    let (v_off, vc_off) = openkeito(&["validate", &p_off]);
    assert_eq!(vc_off, 0, "{v_off}");
    let v_off_codes: Vec<&str> = v_off["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect();
    assert_eq!(v_off_codes, ["W350", "W351"], "{v_off}");

    let out_off = dir.join("small_off_out");
    let (r_off, rc_off) = openkeito(&["run", &p_off, "--out", out_off.to_str().unwrap()]);
    assert_eq!(rc_off, 0, "{r_off}");
    let r_off_codes: Vec<&str> = r_off["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect();
    assert_eq!(r_off_codes, ["W350", "W351"], "{r_off}");
    assert_eq!(r_off["solver"]["parts"], 1);
    assert_eq!(
        r_off["solver"]["artificial_lines"][0]["decouples_parts"],
        false
    );
}

#[test]
fn example_artificial_line_two_area_meets_accuracy_diagnostics_and_bit_exactness() {
    let dir = scratch("example_two_area");
    let ex_path =
        Path::new(env!("CARGO_MANIFEST_DIR")).join("../../examples/artificial_line_two_area.json");
    let ex_str = ex_path.display().to_string();

    // Validate: valid, W350 present, W351 absent
    let (v, vc) = openkeito(&["validate", &ex_str]);
    assert_eq!(vc, 0, "{v}");
    let v_codes: Vec<&str> = v["warnings"]
        .as_array()
        .unwrap()
        .iter()
        .map(|w| w["code"].as_str().unwrap())
        .collect();
    assert_eq!(v_codes, ["W350"], "{v}");

    // Run on 1 and 2 threads -> bit-identical result.csv and events.csv
    let out1 = dir.join("art_1t");
    let out2 = dir.join("art_2t");
    let (s1, c1) = openkeito(&[
        "run",
        &ex_str,
        "--out",
        out1.to_str().unwrap(),
        "--threads",
        "1",
    ]);
    let (s2, c2) = openkeito(&[
        "run",
        &ex_str,
        "--out",
        out2.to_str().unwrap(),
        "--threads",
        "2",
    ]);
    assert_eq!(c1, 0, "{s1}");
    assert_eq!(c2, 0, "{s2}");
    assert_eq!(s1["status"], "completed");
    assert_eq!(s2["status"], "completed");
    assert_eq!(s1["solver"]["parts"], 2);
    assert_eq!(s1["solver"]["links"], 1);
    assert_eq!(s1["solver"]["artificial_lines"][0]["component"], "TIE_RL");
    assert_eq!(s1["solver"]["artificial_lines"][0]["decouples_parts"], true);
    assert_eq!(
        std::fs::read(out1.join("result.csv")).unwrap(),
        std::fs::read(out2.join("result.csv")).unwrap(),
        "1T and 2T result.csv must be bit-identical"
    );
    assert_eq!(
        std::fs::read(out1.join("events.csv")).unwrap(),
        std::fs::read(out2.join("events.csv")).unwrap(),
        "1T and 2T events.csv must be bit-identical"
    );

    // Compare against identical model with artificial_line: false
    let mut ref_model: Value =
        serde_json::from_str(&std::fs::read_to_string(&ex_path).unwrap()).unwrap();
    for comp in ref_model["components"].as_array_mut().unwrap() {
        if comp["name"] == "TIE_RL" {
            comp["artificial_line"] = json!(false);
        }
    }
    let ref_path = write_model(&dir, "ref.json", &ref_model);
    let out_ref = dir.join("ref_out");
    let (sr, cr) = openkeito(&[
        "run",
        &ref_path,
        "--out",
        out_ref.to_str().unwrap(),
        "--threads",
        "1",
    ]);
    assert_eq!(cr, 0, "{sr}");
    assert_eq!(sr["solver"]["parts"], 1);
    assert!(sr["solver"].get("artificial_lines").is_none());

    let (hr, rr) = read_csv_rows(&out_ref.join("result.csv"));
    let (ha, ra) = read_csv_rows(&out1.join("result.csv"));
    assert_eq!(hr, ha);
    let v_cols: Vec<usize> = hr
        .iter()
        .enumerate()
        .filter_map(|(i, h)| h.starts_with("V(").then_some(i))
        .collect();
    let v_nom_peak = 66_000.0 * (2.0_f64 / 3.0).sqrt();
    let mut ss_max = 0.0_f64;
    let mut flt_max = 0.0_f64;
    for (r, a) in rr.iter().zip(&ra) {
        let t = r[0];
        for &col in &v_cols {
            let d = (a[col] - r[col]).abs();
            if t < 0.04 - 1e-9 {
                ss_max = ss_max.max(d);
            } else {
                flt_max = flt_max.max(d);
            }
        }
    }
    assert!(
        ss_max / v_nom_peak <= 1e-4,
        "steady-state rel diff {:e} > 1e-4",
        ss_max / v_nom_peak
    );
    assert!(
        flt_max / v_nom_peak <= 0.01,
        "fault rel diff {:e} > 1%",
        flt_max / v_nom_peak
    );
}
