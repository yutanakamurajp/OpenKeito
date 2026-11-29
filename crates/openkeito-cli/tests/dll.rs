//! The block `dll` through the command: `validate` and `run` with a model
//! file whose DLL lies in a folder below it, `summary.json` of a completed
//! and of a stopped run (a closed loop whose current is bounded, reaches its
//! reference and equals that of the same control built from blocks), two
//! blocks of the same DLL, a batch, also on four threads; and, in a build
//! without the feature dll (the default, and the browser module), the
//! diagnostic E321.

use std::path::{Path, PathBuf};
use std::process::Command;

use serde_json::{json, Value};

fn openkeito_in(dir: &Path, args: &[&str]) -> (Value, i32) {
    let out = Command::new(env!("CARGO_BIN_EXE_openkeito"))
        .current_dir(dir)
        .args(args)
        .output()
        .expect("openkeito starts");
    let text = String::from_utf8(out.stdout).expect("output is UTF-8");
    let json = serde_json::from_str(&text).unwrap_or_else(|e| panic!("not JSON ({e}): {text}"));
    (json, out.status.code().expect("exit code"))
}

/// A fresh directory under the build's temporary folder.
fn scratch(name: &str) -> PathBuf {
    let dir = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    dir
}

/// The time step and the end of the runs, and the d current reference (A)
/// into the grid.
const H: f64 = 5e-5;
const END: f64 = 0.1;
const ID_REF: f64 = 20.0;

/// The gains of the test DLL: a PLL of 20 Hz (damping 0.7) and a current
/// control of 2 / 0.003 = 667 rad/s on the filter and the grid reactor.
const VPK: f64 = 326.6;
const KP_PLL: f64 = 175.9;
const KI_PLL: f64 = 15791.0;
const KP: f64 = 2.0;
const KI: f64 = 200.0;
const LF: f64 = 0.002;

/// A 400 V source behind a reactor of 1 mH and a controlled source behind
/// its filter of 2 mH, whose voltages are the signals `e.a`, `e.b`, `e.c`
/// of `control`. The control reads the voltages of the point of connection
/// (`v`), the currents into the grid (`ia`, `ib`, `ic`: those of a source
/// flow into it, so I(VSC) is minus them) and the references `id_ref` and
/// `iq_ref`. 0.1 s at 50 us.
fn circuit(control: Vec<Value>, outputs: Value) -> Value {
    let mut controls = vec![
        json!({"type": "three_phase_measurement", "name": "v", "quantity": {"type": "bus_voltage", "bus": "pcc"}}),
        json!({"type": "three_phase_measurement", "name": "i", "quantity": {"type": "branch_current", "component": "VSC"}}),
        json!({"type": "gain", "name": "ia", "input": "i.a", "gain": -1.0}),
        json!({"type": "gain", "name": "ib", "input": "i.b", "gain": -1.0}),
        json!({"type": "gain", "name": "ic", "input": "i.c", "gain": -1.0}),
        json!({"type": "constant", "name": "one", "value": 1.0}),
        json!({"type": "constant", "name": "id_ref", "value": ID_REF}),
        json!({"type": "constant", "name": "iq_ref", "value": 0.0}),
    ];
    controls.extend(control);
    json!({
        "format": "openkeito-model", "version": "0.11", "name": "dll through the command",
        "simulation": {"time_step_s": H, "end_time_s": END},
        "components": [
            {"type": "three_phase_source", "name": "G", "bus": "pcc", "line_voltage_rms_v": 400.0,
             "frequency_hz": 50.0,
             "impedance": {"type": "sequence", "r1_ohm": 0.01, "l1_h": 0.001, "r0_ohm": 0.01, "l0_h": 0.001}},
            {"type": "three_phase_controlled_source", "name": "VSC", "bus": "pcc",
             "signals": ["e.a", "e.b", "e.c"],
             "impedance": {"type": "sequence", "r1_ohm": 0.01, "l1_h": LF, "r0_ohm": 0.01, "l0_h": LF}}
        ],
        "controls": controls,
        "outputs": outputs
    })
}

/// A dll block `name` with the test DLL at `path` (at `controls[8]` of the
/// model when it is the first).
fn dll_block(name: &str, path: &str, extra: &Value) -> Value {
    let mut parameters = json!({"Vpk": VPK, "F0": 50.0, "KpPll": KP_PLL, "KiPll": KI_PLL,
                                "Kp": KP, "Ki": KI, "Lf": LF});
    for (k, v) in extra.as_object().unwrap() {
        parameters[k] = v.clone();
    }
    json!({"type": "dll", "name": name, "path": path,
           "inputs": ["v.a", "v.b", "v.c", "one", "ia", "ib", "ic", "id_ref", "iq_ref"],
           "outputs": ["ea", "eb", "ec", "theta", "calls"], "parameters": parameters})
}

/// The circuit with the test DLL at `path` (`controls[8]`), whose outputs
/// set the source; the outputs are I(VSC) and the count of the DLL.
fn model(path: &str, extra: Value) -> Value {
    circuit(
        vec![
            dll_block("ctl", path, &extra),
            json!({"type": "gain", "name": "e.a", "input": "ctl.ea", "gain": 1.0}),
            json!({"type": "gain", "name": "e.b", "input": "ctl.eb", "gain": 1.0}),
            json!({"type": "gain", "name": "e.c", "input": "ctl.ec", "gain": 1.0}),
        ],
        json!([{"type": "branch_current", "component": "VSC"}, {"type": "signal", "signal": "ctl.calls"}]),
    )
}

fn write(dir: &Path, name: &str, model: &Value) -> PathBuf {
    let file = dir.join(name);
    std::fs::write(&file, serde_json::to_string_pretty(model).unwrap()).unwrap();
    file
}

fn codes(doc: &Value, key: &str) -> Vec<String> {
    doc[key]
        .as_array()
        .unwrap()
        .iter()
        .map(|d| d["code"].as_str().unwrap().to_string())
        .collect()
}

#[cfg(not(feature = "dll"))]
#[test]
fn a_build_without_the_feature_refuses_a_dll_block() {
    let dir = scratch("dll_off");
    let file = write(&dir, "m.json", &model("ctl.dll", json!({})));
    let file = file.to_str().unwrap();
    let (doc, code) = openkeito_in(&dir, &["validate", file]);
    assert_eq!((doc["valid"].as_bool(), code), (Some(false), 2), "{doc}");
    assert_eq!(codes(&doc, "errors"), ["E321"]);
    assert_eq!(doc["errors"][0]["path"], "controls[8]");
    let out = dir.join("out");
    let (summary, code) = openkeito_in(&dir, &["run", file, "--out", out.to_str().unwrap()]);
    assert_eq!((summary["status"].as_str(), code), (Some("failed"), 2));
    assert_eq!(codes(&summary, "errors"), ["E321"]);
    // The library without files, as the browser module uses it.
    let text = model("ctl.dll", json!({})).to_string();
    let (loaded, sha) = openkeito_cli::load_text(&text).unwrap();
    let output = openkeito_cli::run_texts("<inline>", &loaded, &sha, None);
    assert_eq!(codes(&output.summary, "errors"), ["E321"]);
    let (doc, _) = openkeito_cli::validate_report("<inline>", openkeito_cli::load_text(&text));
    assert_eq!(codes(&doc, "errors"), ["E321"]);
}

#[cfg(all(feature = "dll", windows, target_arch = "x86_64"))]
mod with_dll {
    use super::*;
    use openkeito_test_dll::{build, Variant};

    /// The time steps of a run.
    const STEPS: u64 = 2000;

    /// The same control built from the blocks of OpenKeito, with the same
    /// arithmetic as the test DLL (crates/openkeito-test-dll/src/control.rs).
    fn blocks_model() -> Value {
        let wl = 2.0 * std::f64::consts::PI * 50.0 * LF;
        circuit(
            vec![
                json!({"type": "pll", "name": "pll", "inputs": ["v.a", "v.b", "v.c"], "nominal_frequency_hz": 50.0,
                       "rated_amplitude": VPK, "proportional_gain": KP_PLL, "integral_gain_per_s": KI_PLL}),
                json!({"type": "abc_to_dq0", "name": "idq", "inputs": ["ia", "ib", "ic"], "angle": "pll.theta"}),
                json!({"type": "sum", "name": "err_d", "inputs": ["id_ref", "idq.d"], "signs": [1.0, -1.0]}),
                json!({"type": "sum", "name": "err_q", "inputs": ["iq_ref", "idq.q"], "signs": [1.0, -1.0]}),
                json!({"type": "gain", "name": "wl_iq", "input": "idq.q", "gain": wl}),
                json!({"type": "gain", "name": "wl_id", "input": "idq.d", "gain": wl}),
                json!({"type": "sum", "name": "ff_d", "inputs": ["pll.d", "wl_iq"], "signs": [1.0, -1.0]}),
                json!({"type": "sum", "name": "ff_q", "inputs": ["pll.q", "wl_id"], "signs": [1.0, 1.0]}),
                json!({"type": "pi_dq", "name": "u", "inputs": ["err_d", "err_q"], "feedforward": ["ff_d", "ff_q"],
                       "proportional_gain": KP, "integral_gain_per_s": KI}),
                json!({"type": "dq0_to_abc", "name": "e", "d": "u.d", "q": "u.q", "angle": "pll.theta"}),
            ],
            json!([{"type": "branch_current", "component": "VSC"}]),
        )
    }

    /// A folder with `controls/ctl.dll` (and, with `four`, `controls/ctl4.dll`
    /// of four time steps).
    fn folder(name: &str) -> PathBuf {
        let dir = scratch(name);
        let built = Path::new(env!("CARGO_TARGET_TMPDIR")).join("cli-dll");
        let dll = build(&built, "ctl", Variant::default());
        std::fs::create_dir_all(dir.join("controls")).unwrap();
        std::fs::copy(dll, dir.join("controls/ctl.dll")).unwrap();
        dir
    }

    fn summary(out: &Path) -> Value {
        serde_json::from_str(&std::fs::read_to_string(out.join("summary.json")).unwrap()).unwrap()
    }

    #[test]
    fn a_model_file_finds_its_dll_relative_to_its_folder() {
        let dir = folder("dll_run");
        let file = write(&dir, "m.json", &model("controls/ctl.dll", json!({})));
        let file = file.to_str().unwrap();
        // From another folder: the path is relative to that of the model.
        let elsewhere = scratch("dll_run_cwd");
        let (doc, code) = openkeito_in(&elsewhere, &["validate", file]);
        assert_eq!((doc["valid"].as_bool(), code), (Some(true), 0), "{doc}");
        let out = dir.join("out");
        let (_, code) = openkeito_in(&elsewhere, &["run", file, "--out", out.to_str().unwrap()]);
        let s = summary(&out);
        assert_eq!((s["status"].as_str(), code), (Some("completed"), 0), "{s}");
        let r = &s["control_dlls"][0];
        assert_eq!(r["block"], "ctl");
        assert_eq!(r["calls"], STEPS + 1);
        assert_eq!(r["every_steps"], 1);
        assert_eq!(r["interface_version"], "1.1.0.0");
        assert_eq!(r["model_name"], "OpenKeito test control");
        assert_eq!(
            s["result"]["statistics"][3]["last"],
            (STEPS + 1) as f64,
            "{}",
            s["result"]
        );
        assert!(s["warnings"].as_array().unwrap().is_empty());

        // The current stays bounded and reaches its reference.
        let with_dll = Csv::read(&out);
        let largest = with_dll.largest_current(0.0, END);
        let last_cycle = with_dll.largest_current(END - 0.02, END);
        println!("largest phase current {largest} A, in the last cycle {last_cycle} A");
        assert!(largest < 2.0 * ID_REF, "{largest}");
        assert!((last_cycle / ID_REF - 1.0).abs() < 0.02, "{last_cycle}");
        // The count of the DLL is one more at every grid point.
        let k = with_dll.col("S(ctl.calls)");
        for (n, row) in with_dll.rows.iter().enumerate() {
            assert_eq!(row[k], (n + 1) as f64);
        }
        // The same control from the blocks: every input and output of the
        // DLL is at its place (a shifted value would change the currents).
        let blocks = write(&dir, "blocks.json", &blocks_model());
        let out_blocks = dir.join("out_blocks");
        let (_, code) = openkeito_in(
            &dir,
            &[
                "run",
                blocks.to_str().unwrap(),
                "--out",
                out_blocks.to_str().unwrap(),
            ],
        );
        assert_eq!(code, 0);
        let with_blocks = Csv::read(&out_blocks);
        assert_eq!(with_blocks.rows.len(), with_dll.rows.len());
        let mut worst = 0.0f64;
        for ph in ["a", "b", "c"] {
            let name = format!("I(VSC.{ph})");
            let (ka, kb) = (with_dll.col(&name), with_blocks.col(&name));
            for (a, b) in with_dll.rows.iter().zip(&with_blocks.rows) {
                worst = worst.max((a[ka] - b[kb]).abs());
            }
        }
        println!("DLL vs blocks: largest difference {worst:e} A");
        assert!(worst <= 1e-9 * ID_REF, "{worst}");
    }

    /// The columns and the rows of `result.csv`.
    struct Csv {
        header: Vec<String>,
        rows: Vec<Vec<f64>>,
    }

    impl Csv {
        fn read(out: &Path) -> Csv {
            let text = std::fs::read_to_string(out.join("result.csv")).unwrap();
            let mut lines = text.lines();
            let header = lines
                .next()
                .unwrap()
                .split(',')
                .map(str::to_string)
                .collect();
            let rows = lines
                .map(|l| l.split(',').map(|x| x.parse().unwrap()).collect())
                .collect();
            Csv { header, rows }
        }
        fn col(&self, name: &str) -> usize {
            self.header
                .iter()
                .position(|h| h == name)
                .unwrap_or_else(|| panic!("no column {name} in {:?}", self.header))
        }
        /// The largest phase current of the source from `t0` to `t1`.
        fn largest_current(&self, t0: f64, t1: f64) -> f64 {
            let t = self.col("time_s");
            let ks = ["a", "b", "c"].map(|ph| self.col(&format!("I(VSC.{ph})")));
            self.rows
                .iter()
                .filter(|r| r[t] >= t0 - 1e-12 && r[t] <= t1 + 1e-12)
                .flat_map(|r| ks.map(|k| r[k].abs()))
                .fold(0.0, f64::max)
        }
    }

    #[test]
    fn two_blocks_with_the_same_dll_have_their_own_instances() {
        let dir = folder("dll_two");
        // The circuit is set by the blocks of OpenKeito; the DLL blocks only
        // read it, so every run below sees the same inputs. The second block
        // has another gain of its PLL: a swap of the outputs or a shared
        // state of the two instances changes what each of them gives alone.
        let observe = |blocks: &[(&str, f64)]| {
            let mut m = blocks_model();
            let mut outputs = vec![];
            for (name, kp) in blocks {
                m["controls"].as_array_mut().unwrap().push(dll_block(
                    name,
                    "controls/ctl.dll",
                    &json!({"KpPll": kp}),
                ));
                for port in ["ea", "theta", "calls"] {
                    outputs.push(json!({"type": "signal", "signal": format!("{name}.{port}")}));
                }
            }
            m["outputs"] = Value::Array(outputs);
            m
        };
        let run = |name: &str, m: &Value| -> (Value, Csv) {
            let file = write(&dir, &format!("{name}.json"), m);
            let out = dir.join(name);
            let (_, code) = openkeito_in(
                &dir,
                &[
                    "run",
                    file.to_str().unwrap(),
                    "--out",
                    out.to_str().unwrap(),
                ],
            );
            let s = summary(&out);
            assert_eq!((s["status"].as_str(), code), (Some("completed"), 0), "{s}");
            (s, Csv::read(&out))
        };
        let kp2 = 2.0 * KP_PLL;
        let (s, both) = run("both", &observe(&[("ctl", KP_PLL), ("ctl2", kp2)]));
        let blocks: Vec<&str> = s["control_dlls"]
            .as_array()
            .unwrap()
            .iter()
            .map(|r| r["block"].as_str().unwrap())
            .collect();
        assert_eq!(blocks, ["ctl", "ctl2"]);
        for r in s["control_dlls"].as_array().unwrap() {
            assert_eq!(r["calls"], STEPS + 1, "{r}");
        }
        let (_, alone) = run("ctl_alone", &observe(&[("ctl", KP_PLL)]));
        let (_, alone2) = run("ctl2_alone", &observe(&[("ctl2", kp2)]));
        assert_eq!(both.rows.len(), alone.rows.len());
        assert_eq!(both.rows.len(), alone2.rows.len());
        for (name, single) in [("ctl", &alone), ("ctl2", &alone2)] {
            for port in ["ea", "theta", "calls"] {
                let col = format!("S({name}.{port})");
                let (ka, kb) = (both.col(&col), single.col(&col));
                for (a, b) in both.rows.iter().zip(&single.rows) {
                    assert_eq!(a[ka].to_bits(), b[kb].to_bits(), "{col}");
                }
            }
        }
        // The two PLLs do differ.
        let (k1, k2) = (both.col("S(ctl.theta)"), both.col("S(ctl2.theta)"));
        let apart = both
            .rows
            .iter()
            .map(|r| (r[k1] - r[k2]).abs())
            .fold(0.0, f64::max);
        println!("largest difference of the two angles {apart:e} rad");
        assert!(apart > 1e-4, "{apart}");
        let k = both.col("S(ctl2.calls)");
        assert_eq!(both.rows.last().unwrap()[k], (STEPS + 1) as f64);
        assert!(both
            .rows
            .iter()
            .any(|r| r[both.col("S(ctl.ea)")].abs() > 100.0));
    }

    #[test]
    fn a_batch_on_four_threads_gives_what_it_gives_on_one() {
        let dir = folder("dll_jobs");
        let cases: Vec<Value> = [5.0, 10.0, 15.0, 20.0, 25.0, 30.0]
            .iter()
            .map(|id| {
                let mut m = model("controls/ctl.dll", json!({}));
                m["controls"][6]["value"] = (*id).into();
                json!({"name": format!("id_{id}"), "model": m})
            })
            .collect();
        let names: Vec<String> = cases
            .iter()
            .map(|c| c["name"].as_str().unwrap().to_string())
            .collect();
        let batch = json!({"format": "openkeito-batch", "version": "0.1", "name": "jobs",
                           "cases": cases});
        let file = write(&dir, "batch.json", &batch);
        let mut texts = Vec::new();
        for jobs in ["1", "4"] {
            let out = dir.join(format!("out_{jobs}"));
            let (s, code) = openkeito_in(
                &dir,
                &[
                    "batch",
                    file.to_str().unwrap(),
                    "--out",
                    out.to_str().unwrap(),
                    "--jobs",
                    jobs,
                ],
            );
            assert_eq!(code, 0, "{s}");
            let mut files = Vec::new();
            for case in &names {
                let s = summary(&out.join(case));
                assert_eq!(s["status"], "completed", "{s}");
                assert_eq!(s["control_dlls"][0]["calls"], STEPS + 1);
                for f in ["result.csv", "events.csv"] {
                    files.push(std::fs::read(out.join(case).join(f)).unwrap());
                }
            }
            texts.push(files);
        }
        assert!(texts[0] == texts[1], "jobs 1 and 4 differ");
        // The cases differ from one another.
        assert!(texts[0][0] != texts[0][2]);
    }

    #[test]
    fn what_the_dll_does_not_accept_is_said_by_validate() {
        let dir = folder("dll_validate");
        let mut m = model("controls/ctl.dll", json!({"F0": 2000.0}));
        m["controls"][8]["inputs"].as_array_mut().unwrap().pop();
        m["simulation"]["time_step_s"] = 2e-5.into();
        let file = write(&dir, "m.json", &m);
        let (doc, code) = openkeito_in(&dir, &["validate", file.to_str().unwrap()]);
        assert_eq!(code, 2);
        assert_eq!(codes(&doc, "errors"), ["E325", "E326", "E327"], "{doc}");
        let file = write(&dir, "missing.json", &model("controls/none.dll", json!({})));
        let (doc, _) = openkeito_in(&dir, &["validate", file.to_str().unwrap()]);
        assert_eq!(codes(&doc, "errors"), ["E323"]);
        let out = dir.join("out");
        let (s, code) = openkeito_in(
            &dir,
            &[
                "run",
                file.to_str().unwrap(),
                "--out",
                out.to_str().unwrap(),
            ],
        );
        assert_eq!((s["status"].as_str(), code), (Some("failed"), 2));
        assert_eq!(codes(&s, "errors"), ["E323"]);
    }

    #[test]
    fn an_error_of_the_dll_is_in_summary_json() {
        let dir = folder("dll_fail");
        for (name, extra, function, rows) in [
            ("at.json", json!({"FailAt": 0.005}), "Model_Outputs", 100),
            ("init.json", json!({"FailMode": 2}), "Model_Initialize", 0),
            (
                "check.json",
                json!({"FailMode": 1}),
                "Model_CheckParameters",
                0,
            ),
        ] {
            let file = write(&dir, name, &model("controls/ctl.dll", extra));
            let out = dir.join(format!("out_{name}"));
            let (_, code) = openkeito_in(
                &dir,
                &[
                    "run",
                    file.to_str().unwrap(),
                    "--out",
                    out.to_str().unwrap(),
                ],
            );
            let s = summary(&out);
            assert_eq!((s["status"].as_str(), code), (Some("failed"), 1), "{s}");
            assert_eq!(codes(&s, "errors"), ["E328"]);
            let message = s["errors"][0]["message"].as_str().unwrap();
            assert!(message.contains(function), "{message}");
            let written = s["result"]["rows"].as_u64().unwrap();
            assert!(written.abs_diff(rows) <= 1, "{name}: {written} rows");
            assert_eq!(s["control_dlls"][0]["block"], "ctl");
        }
    }

    #[test]
    fn a_message_of_the_dll_is_a_warning_of_the_run() {
        let dir = folder("dll_message");
        let file = write(
            &dir,
            "m.json",
            &model("controls/ctl.dll", json!({"FailMode": 3})),
        );
        let out = dir.join("out");
        let (_, code) = openkeito_in(
            &dir,
            &[
                "run",
                file.to_str().unwrap(),
                "--out",
                out.to_str().unwrap(),
            ],
        );
        let s = summary(&out);
        assert_eq!((s["status"].as_str(), code), (Some("completed"), 0));
        assert_eq!(codes(&s, "warnings"), ["W320"]);
        assert_eq!(s["control_dlls"][0]["messages"], 1);
    }

    #[test]
    fn a_batch_case_finds_the_dll_of_its_model_file() {
        let dir = folder("dll_batch");
        let models = dir.join("models");
        std::fs::create_dir_all(models.join("controls")).unwrap();
        std::fs::copy(
            dir.join("controls/ctl.dll"),
            models.join("controls/ctl.dll"),
        )
        .unwrap();
        write(&models, "m.json", &model("controls/ctl.dll", json!({})));
        let batch = json!({"format": "openkeito-batch", "version": "0.1", "name": "b",
            "cases": [{"name": "from_file", "model": "models/m.json"},
                      {"name": "inline", "model": model("controls/ctl.dll", json!({}))}]});
        let file = write(&dir, "batch.json", &batch);
        let (doc, code) = openkeito_in(&dir, &["validate", file.to_str().unwrap()]);
        assert_eq!((doc["valid"].as_bool(), code), (Some(true), 0), "{doc}");
        let out = dir.join("out");
        let (s, code) = openkeito_in(
            &dir,
            &[
                "batch",
                file.to_str().unwrap(),
                "--out",
                out.to_str().unwrap(),
            ],
        );
        assert_eq!(code, 0, "{s}");
        for case in ["from_file", "inline"] {
            assert_eq!(summary(&out.join(case))["status"], "completed");
        }
    }
}
