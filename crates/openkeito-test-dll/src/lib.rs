//! A control DLL with the IEEE/Cigre DLL interface (V1.1), for the tests of
//! OpenKeito: the control of `control` behind the functions `Model_*` of the
//! interface. Not published; nothing of it is part of OpenKeito.
//!
//! The declarations below are written from the order and the C types of the
//! fields that the public description of the interface gives (CIGRE TB 958
//! and the public examples); no header is copied.
//!
//! Ports (in this order, each a field of a C structure):
//! - inputs: `Vabc` real64_T[3] (V), `Enable` uint8_T, `Iabc` real64_T[3]
//!   (A), `Iref_dq` real64_T[2] (A). `Enable` between the arrays makes the
//!   host lay the structure out with its padding.
//! - outputs: `Eabc` real64_T[3] (V), `Theta` real64_T (rad), `Calls`
//!   uint32_T.
//!
//! Parameters: the gains of `control::Gains`, `FailAt` (real64_T: from this
//! time on `Model_Outputs` returns an error; negative: never), `FailMode`
//! (int32_T: 1 `Model_CheckParameters` returns an error, 2 `Model_Initialize`
//! returns one, 3 `Model_CheckParameters` returns a message) and `Label`
//! (c_string_T, default "test"; `Model_CheckParameters` fails unless the host
//! passed the default through).
//!
//! What a build changes (read when it is compiled, for the variants that
//! the tests make with rustc): `OPENKEITO_TEST_DLL_SAMPLE_TIME_S` (default
//! "5e-5"), `OPENKEITO_TEST_DLL_INTERFACE_MAJOR` (default "1"), the cfg
//! `openkeito_test_dll_without_outputs` (no `Model_Outputs`) and the cfg
//! `openkeito_test_dll_unknown_parameter_type` (`FailMode` has the data type
//! 11, which the interface does not define).

#![allow(non_snake_case)]

pub mod control;

use std::ffi::{c_char, c_void, CStr};
use std::sync::OnceLock;

use control::{DOUBLE_STATES, INT_STATES};

const OK: i32 = 0;
const MESSAGE: i32 = 1;
const ERROR: i32 = 2;

const UINT8: i32 = 3;
const INT32: i32 = 6;
const UINT32: i32 = 7;
const REAL64: i32 = 9;
const C_STRING: i32 = 10;

#[repr(C)]
pub struct Signal {
    name: *const c_char,
    description: *const c_char,
    unit: *const c_char,
    data_type: i32,
    width: i32,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union Value {
    real64: f64,
    int32: i32,
    string: *const c_char,
}

#[repr(C)]
#[derive(Clone, Copy)]
pub union Bound {
    real64: f64,
    int32: i32,
}

#[repr(C)]
pub struct Parameter {
    name: *const c_char,
    group_name: *const c_char,
    description: *const c_char,
    unit: *const c_char,
    data_type: i32,
    fixed_value: i32,
    default_value: Value,
    min_value: Bound,
    max_value: Bound,
}

#[repr(C)]
pub struct ModelInfo {
    interface_version: [u8; 4],
    strings: [*const c_char; 10],
    fixed_step_base_sample_time: f64,
    emt_rms_mode: u8,
    num_input_ports: i32,
    input_ports_info: *const Signal,
    num_output_ports: i32,
    output_ports_info: *const Signal,
    num_parameters: i32,
    parameters_info: *const Parameter,
    num_int_states: i32,
    num_float_states: i32,
    num_double_states: i32,
}

#[repr(C)]
pub struct Instance {
    external_inputs: *mut c_void,
    external_outputs: *mut c_void,
    parameters: *mut c_void,
    time: f64,
    sim_tool_emt_rms_mode: u8,
    last_error_message: *const c_char,
    last_general_message: *const c_char,
    int_states: *mut i32,
    float_states: *mut f32,
    double_states: *mut f64,
}

/// The structures of the ports and parameters.
#[cfg_attr(openkeito_test_dll_without_outputs, allow(dead_code))]
#[repr(C)]
struct InputValues {
    vabc: [f64; 3],
    enable: u8,
    iabc: [f64; 3],
    iref_dq: [f64; 2],
}

#[cfg_attr(openkeito_test_dll_without_outputs, allow(dead_code))]
#[repr(C)]
struct OutputValues {
    eabc: [f64; 3],
    theta: f64,
    calls: u32,
}

#[repr(C)]
struct ParameterValues {
    vpk: f64,
    f0: f64,
    kp_pll: f64,
    ki_pll: f64,
    kp: f64,
    ki: f64,
    lf: f64,
    fail_at: f64,
    fail_mode: i32,
    label: *const c_char,
}

/// The information with its arrays; the pointers point into the arrays and
/// to string literals, which live as long as the DLL.
struct Static {
    info: ModelInfo,
    _inputs: Box<[Signal]>,
    _outputs: Box<[Signal]>,
    _parameters: Box<[Parameter]>,
}

// SAFETY: the raw pointers of `info` point into the boxed arrays that
// `Static` owns (which do not move when it does) and to string literals,
// none of which is ever written: moving a `Static` to another thread moves
// no data that a pointer of another thread might reach.
unsafe impl Send for Static {}
// SAFETY: a `Static` is written once, in `OnceLock::get_or_init`, before any
// reference to it exists, and only read afterwards; reading the same
// immutable data from several threads is free of races.
unsafe impl Sync for Static {}

fn c(s: &'static CStr) -> *const c_char {
    s.as_ptr()
}

fn signal(name: &'static CStr, unit: &'static CStr, data_type: i32, width: i32) -> Signal {
    Signal {
        name: c(name),
        description: c(c""),
        unit: c(unit),
        data_type,
        width,
    }
}

fn real(name: &'static CStr, default: f64, min: f64, max: f64) -> Parameter {
    Parameter {
        name: c(name),
        group_name: c(c"Control"),
        description: c(c""),
        unit: c(c""),
        data_type: REAL64,
        fixed_value: 0,
        default_value: Value { real64: default },
        min_value: Bound { real64: min },
        max_value: Bound { real64: max },
    }
}

fn info() -> &'static Static {
    static INFO: OnceLock<Static> = OnceLock::new();
    INFO.get_or_init(|| {
        let sample_time: f64 = option_env!("OPENKEITO_TEST_DLL_SAMPLE_TIME_S")
            .unwrap_or("5e-5")
            .parse()
            .expect("a number");
        let major: u8 = option_env!("OPENKEITO_TEST_DLL_INTERFACE_MAJOR")
            .unwrap_or("1")
            .parse()
            .expect("a number");
        let inputs: Box<[Signal]> = Box::new([
            signal(c"Vabc", c"V", REAL64, 3),
            signal(c"Enable", c"", UINT8, 1),
            signal(c"Iabc", c"A", REAL64, 3),
            signal(c"Iref_dq", c"A", REAL64, 2),
        ]);
        let outputs: Box<[Signal]> = Box::new([
            signal(c"Eabc", c"V", REAL64, 3),
            signal(c"Theta", c"rad", REAL64, 1),
            signal(c"Calls", c"", UINT32, 1),
        ]);
        let parameters: Box<[Parameter]> = Box::new([
            real(c"Vpk", 1.0, 1e-3, 1e7),
            real(c"F0", 50.0, 1.0, 1000.0),
            real(c"KpPll", 100.0, 0.0, 1e5),
            real(c"KiPll", 5000.0, 0.0, 1e8),
            real(c"Kp", 1.0, 0.0, 1e6),
            real(c"Ki", 100.0, 0.0, 1e9),
            real(c"Lf", 0.0, 0.0, 10.0),
            real(c"FailAt", -1.0, -1.0, 1e9),
            Parameter {
                data_type: if cfg!(openkeito_test_dll_unknown_parameter_type) {
                    11
                } else {
                    INT32
                },
                default_value: Value { int32: 0 },
                min_value: Bound { int32: 0 },
                max_value: Bound { int32: 3 },
                ..real(c"FailMode", 0.0, 0.0, 0.0)
            },
            Parameter {
                data_type: C_STRING,
                default_value: Value { string: c(c"test") },
                min_value: Bound { int32: 0 },
                max_value: Bound { int32: 0 },
                ..real(c"Label", 0.0, 0.0, 0.0)
            },
        ]);
        let mut strings = [c(c""); 10];
        strings[0] = c(c"OpenKeito test control");
        strings[1] = c(c"1.0.0");
        strings[2] = c(c"PLL and current control in dq for the tests of OpenKeito");
        Static {
            info: ModelInfo {
                interface_version: [major, 1, 0, 0],
                strings,
                fixed_step_base_sample_time: sample_time,
                emt_rms_mode: 1,
                num_input_ports: inputs.len() as i32,
                input_ports_info: inputs.as_ptr(),
                num_output_ports: outputs.len() as i32,
                output_ports_info: outputs.as_ptr(),
                num_parameters: parameters.len() as i32,
                parameters_info: parameters.as_ptr(),
                num_int_states: INT_STATES as i32,
                num_float_states: 1,
                num_double_states: DOUBLE_STATES as i32,
            },
            _inputs: inputs,
            _outputs: outputs,
            _parameters: parameters,
        }
    })
}

#[no_mangle]
pub extern "C" fn Model_GetInfo() -> *const ModelInfo {
    &info().info
}

/// # Safety
/// `instance` points to an `Instance` that the host made for this model and
/// that nothing else reads or writes during the call. In it, `parameters`,
/// `external_inputs` and `external_outputs` point to buffers laid out, and
/// aligned, as `ParameterValues`, `InputValues` and `OutputValues` (the ports
/// and parameters that `Model_GetInfo` describes, in this order); `label` in
/// the parameters is null or points to a string that ends with 0; and
/// `int_states`, `float_states` and `double_states` point to `INT_STATES`, 1
/// and `DOUBLE_STATES` values that the call may write. (This one reads
/// nothing.)
#[no_mangle]
pub unsafe extern "C" fn Model_FirstCall(_instance: *mut Instance) -> i32 {
    OK
}

/// The instance of a call and its parameters.
///
/// # Safety
/// As for `Model_FirstCall`; the references do not outlive the call.
unsafe fn instance<'a>(instance: *mut Instance) -> (&'a mut Instance, &'a ParameterValues) {
    // SAFETY: `instance` points to an `Instance` that only this call uses
    // (the contract of the function).
    let s = unsafe { &mut *instance };
    // SAFETY: `parameters` points to a `ParameterValues` that this call only
    // reads, apart from the `Instance` itself.
    let p = unsafe { &*(s.parameters as *const ParameterValues) };
    (s, p)
}

/// # Safety
/// As for `Model_FirstCall`.
#[no_mangle]
pub unsafe extern "C" fn Model_CheckParameters(instance: *mut Instance) -> i32 {
    // SAFETY: the contract of this function is that of `instance`.
    let (s, p) = unsafe { self::instance(instance) };
    // SAFETY: `label` is not null here, so it points to a string that ends
    // with 0 (the contract of this function).
    if p.label.is_null() || unsafe { CStr::from_ptr(p.label) } != c"test" {
        s.last_error_message = c(c"Label is not the default that the DLL gave");
        return ERROR;
    }
    match p.fail_mode {
        1 => {
            s.last_error_message = c(c"FailMode 1: the parameters are refused");
            ERROR
        }
        3 => {
            s.last_general_message = c(c"FailMode 3: a message from Model_CheckParameters");
            MESSAGE
        }
        _ => OK,
    }
}

/// The states of an instance.
///
/// # Safety
/// As for `Model_FirstCall`; the slices do not outlive the call.
unsafe fn states<'a>(s: &Instance) -> (&'a mut [f64], &'a mut [i32]) {
    // SAFETY: `double_states` points to `DOUBLE_STATES` values of the
    // instance that only this call uses, apart from the `Instance` itself.
    let d = unsafe { std::slice::from_raw_parts_mut(s.double_states, DOUBLE_STATES) };
    // SAFETY: as above, `INT_STATES` values in a buffer of their own.
    let n = unsafe { std::slice::from_raw_parts_mut(s.int_states, INT_STATES) };
    (d, n)
}

/// # Safety
/// As for `Model_FirstCall`.
#[no_mangle]
pub unsafe extern "C" fn Model_Initialize(instance: *mut Instance) -> i32 {
    // SAFETY: the contract of this function is that of `instance`.
    let (s, p) = unsafe { self::instance(instance) };
    if p.fail_mode == 2 {
        s.last_error_message = c(c"FailMode 2: the initialization fails");
        return ERROR;
    }
    // SAFETY: the contract of this function is that of `states`.
    let (d, n) = unsafe { states(s) };
    d.fill(0.0);
    n.fill(0);
    // SAFETY: `float_states` points to one value of the instance that this
    // call may write.
    unsafe { *s.float_states = 0.0 };
    OK
}

/// # Safety
/// As for `Model_FirstCall`.
#[cfg(not(openkeito_test_dll_without_outputs))]
#[no_mangle]
pub unsafe extern "C" fn Model_Outputs(instance: *mut Instance) -> i32 {
    // SAFETY: the contract of this function is that of `instance`.
    let (s, p) = unsafe { self::instance(instance) };
    if p.fail_at >= 0.0 && s.time >= p.fail_at {
        s.last_error_message = c(c"FailAt: the control fails at this time");
        return ERROR;
    }
    // SAFETY: `external_inputs` points to an `InputValues` that this call
    // only reads.
    let x = unsafe { &*(s.external_inputs as *const InputValues) };
    let g = control::Gains {
        vpk: p.vpk,
        f0: p.f0,
        kp_pll: p.kp_pll,
        ki_pll: p.ki_pll,
        kp: p.kp,
        ki: p.ki,
        lf: p.lf,
    };
    let inputs = control::Inputs {
        v: x.vabc,
        i: x.iabc,
        i_ref: x.iref_dq,
        enable: x.enable != 0,
    };
    // SAFETY: the contract of this function is that of `states`.
    let (d, n) = unsafe { states(s) };
    let dt = info().info.fixed_step_base_sample_time;
    let y = control::step(&g, dt, s.time, &inputs, d, n);
    // SAFETY: `external_outputs` points to an `OutputValues` that only this
    // call uses.
    let o = unsafe { &mut *(s.external_outputs as *mut OutputValues) };
    o.eabc = y.e;
    o.theta = y.theta;
    o.calls = y.calls;
    OK
}

/// # Safety
/// As for `Model_FirstCall`.
#[no_mangle]
pub unsafe extern "C" fn Model_Iterate(_instance: *mut Instance) -> i32 {
    OK
}

/// # Safety
/// As for `Model_FirstCall`.
#[no_mangle]
pub unsafe extern "C" fn Model_Terminate(_instance: *mut Instance) -> i32 {
    OK
}

#[no_mangle]
pub extern "C" fn Model_PrintInfo() -> i32 {
    OK
}

/// A variant of this DLL, for `build`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Variant {
    /// `FixedStepBaseSampleTime` as written, such as "5e-5".
    pub sample_time_s: &'static str,
    /// The first number of the interface version.
    pub interface_major: u8,
    /// Without the function `Model_Outputs`.
    pub without_outputs: bool,
    /// `FailMode` of the data type 11, which the interface does not define.
    pub unknown_parameter_type: bool,
}

impl Default for Variant {
    fn default() -> Self {
        Variant {
            sample_time_s: "5e-5",
            interface_major: 1,
            without_outputs: false,
            unknown_parameter_type: false,
        }
    }
}

/// Builds a variant of this DLL with rustc into `dir/<name>.dll` (once in a
/// process: a later call returns the file) and returns its path. rustc is
/// `RUSTC`, or the one beside `CARGO`, or the one on the PATH.
pub fn build(dir: &std::path::Path, name: &str, v: Variant) -> std::path::PathBuf {
    use std::collections::BTreeSet;
    use std::sync::Mutex;
    static BUILT: Mutex<BTreeSet<std::path::PathBuf>> = Mutex::new(BTreeSet::new());
    let out = dir.join(format!("{name}.dll"));
    let mut built = BUILT.lock().unwrap_or_else(|e| e.into_inner());
    if built.contains(&out) {
        return out;
    }
    std::fs::create_dir_all(dir).expect("the folder of the DLL");
    let rustc = std::env::var_os("RUSTC")
        .map(std::path::PathBuf::from)
        .or_else(|| {
            let cargo = std::path::PathBuf::from(std::env::var_os("CARGO")?);
            let rustc = cargo.with_file_name(format!("rustc{}", std::env::consts::EXE_SUFFIX));
            rustc.is_file().then_some(rustc)
        })
        .unwrap_or_else(|| "rustc".into());
    let source = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/lib.rs");
    let mut c = std::process::Command::new(rustc);
    c.args([
        "--edition",
        "2021",
        "--crate-type",
        "cdylib",
        "--crate-name",
        name,
    ])
    .args(["-C", "opt-level=2", "-C", "debuginfo=0", "-o"])
    .arg(&out)
    .arg(&source)
    .env("OPENKEITO_TEST_DLL_SAMPLE_TIME_S", v.sample_time_s)
    .env(
        "OPENKEITO_TEST_DLL_INTERFACE_MAJOR",
        v.interface_major.to_string(),
    );
    if v.without_outputs {
        c.args(["--cfg", "openkeito_test_dll_without_outputs"]);
    }
    if v.unknown_parameter_type {
        c.args(["--cfg", "openkeito_test_dll_unknown_parameter_type"]);
    }
    let status = c.status().expect("rustc runs");
    assert!(status.success(), "rustc failed to build {}", out.display());
    built.insert(out.clone());
    out
}
