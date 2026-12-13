//! Loading a control DLL and calling it (Windows x64).

use std::ffi::{c_char, c_void, CStr};
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use openkeito_model::{self as model, Diagnostic};

use super::ffi::{self, Call, GetInfo, Module};
use super::{compare, data_type, layout, DllReport, Info};

/// The functions a DLL must have; `Model_FirstCall` is called when present.
const REQUIRED: [&str; 5] = [
    "Model_GetInfo",
    "Model_CheckParameters",
    "Model_Initialize",
    "Model_Outputs",
    "Model_Terminate",
];

/// A loaded DLL and its functions. Dropping it unloads the DLL.
pub(crate) struct Library {
    module: Module,
    get_info: GetInfo,
    first_call: Option<Call>,
    check_parameters: Call,
    initialize: Call,
    outputs: Call,
    terminate: Call,
}

impl Drop for Library {
    fn drop(&mut self) {
        // SAFETY: `module` is the handle that `LoadLibraryExW` returned in
        // `load`, not null; it is released only here, once, after the last
        // use of the functions of the DLL (they live in `self`).
        unsafe {
            ffi::FreeLibrary(self.module);
        }
    }
}

/// The text of a C string that may be null.
///
/// # Safety
/// A pointer that is not null points to a string that ends with 0 and is
/// not written during the call.
unsafe fn text(p: *const c_char) -> String {
    if p.is_null() {
        String::new()
    } else {
        // SAFETY: `p` is not null, so it points to a string that ends with 0
        // and stays as it is during the call (the contract of the function).
        unsafe { CStr::from_ptr(p) }.to_string_lossy().into_owned()
    }
}

/// Why a file could not be loaded, from the code of `GetLastError`.
fn load_error(code: u32) -> String {
    match code {
        126 => "Windows could not load it or a DLL it needs (error 126: a dependency, such as \
                a runtime library of its compiler, is missing)"
            .to_string(),
        193 => "it is not a 64-bit Windows DLL (error 193: a 32-bit DLL, or not a DLL at all)"
            .to_string(),
        _ => format!("Windows could not load it (error {code})"),
    }
}

impl Library {
    /// Loads the file.
    fn load(file: &Path) -> Result<Library, String> {
        if !file.is_file() {
            return Err("the file does not exist".to_string());
        }
        let wide: Vec<u16> = file.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: `wide` is a path that ends with 0 and outlives the calls;
        // `old` is a value that `SetThreadErrorMode` may write, and a null
        // pointer is allowed for the one it returns the second time; a null
        // file handle is what `LoadLibraryExW` asks for. No dialog box is
        // shown while loading.
        let module = unsafe {
            let mut old = 0;
            ffi::SetThreadErrorMode(
                ffi::SEM_FAILCRITICALERRORS | ffi::SEM_NOOPENFILEERRORBOX,
                &mut old,
            );
            let module = ffi::LoadLibraryExW(
                wide.as_ptr(),
                std::ptr::null_mut(),
                ffi::LOAD_WITH_ALTERED_SEARCH_PATH,
            );
            let code = ffi::GetLastError();
            ffi::SetThreadErrorMode(old, std::ptr::null_mut());
            if module.is_null() {
                return Err(load_error(code));
            }
            module
        };
        let find = |name: &str| -> *mut c_void {
            let c: Vec<u8> = name.bytes().chain([0]).collect();
            // SAFETY: `module` is a loaded module (not null) and `c` a name
            // that ends with 0 and outlives the call.
            unsafe { ffi::GetProcAddress(module, c.as_ptr().cast()) }
        };
        let missing: Vec<&str> = REQUIRED
            .iter()
            .copied()
            .filter(|n| find(n).is_null())
            .collect();
        if !missing.is_empty() {
            // SAFETY: `module` was loaded above and is released once; no
            // `Library` owns it yet and nothing of it is used after this.
            unsafe {
                ffi::FreeLibrary(module);
            }
            return Err(format!(
                "it does not export {} of the IEEE/Cigre DLL interface",
                missing.join(", ")
            ));
        }
        // SAFETY: the required functions exist (`missing` is empty) and
        // `first_call` is used only when not null; their signatures are those
        // of the interface (`ffi::GetInfo`, `ffi::Call`; x64 has one C calling
        // convention), so a function pointer and the code pointer that
        // `GetProcAddress` returned are the same. They are called only while
        // `module` is loaded (`Library` owns both).
        unsafe {
            let call = |name: &str| std::mem::transmute::<*mut c_void, Call>(find(name));
            let first = find("Model_FirstCall");
            Ok(Library {
                module,
                get_info: std::mem::transmute::<*mut c_void, GetInfo>(find("Model_GetInfo")),
                first_call: (!first.is_null())
                    .then(|| std::mem::transmute::<*mut c_void, Call>(first)),
                check_parameters: call("Model_CheckParameters"),
                initialize: call("Model_Initialize"),
                outputs: call("Model_Outputs"),
                terminate: call("Model_Terminate"),
            })
        }
    }

    /// The model information, or why it cannot be read.
    fn info(&self) -> Result<(Info, *const ffi::ModelInfo), String> {
        // SAFETY: `get_info` is a function of the interface without
        // arguments. What it returns is a structure of the interface that
        // lives as long as the DLL (the interface says so): it is read only
        // when not null, its counts are checked to be between 0 and 10^6 and
        // its arrays not null when their counts are above 0 before they are
        // indexed below their counts, and its strings are null or end with 0
        // (`text`).
        unsafe {
            let p = (self.get_info)();
            if p.is_null() {
                return Err("Model_GetInfo returned a null pointer".to_string());
            }
            let i = &*p;
            let counts = [
                ("NumInputPorts", i.num_input_ports),
                ("NumOutputPorts", i.num_output_ports),
                ("NumParameters", i.num_parameters),
                ("NumIntStates", i.num_int_states),
                ("NumFloatStates", i.num_float_states),
                ("NumDoubleStates", i.num_double_states),
            ];
            if let Some((name, n)) = counts.iter().find(|c| c.1 < 0 || c.1 > 1_000_000) {
                return Err(format!("{name} is {n}"));
            }
            for (name, n, ptr) in [
                (
                    "InputPortsInfo",
                    i.num_input_ports,
                    i.input_ports_info as *const c_void,
                ),
                (
                    "OutputPortsInfo",
                    i.num_output_ports,
                    i.output_ports_info.cast(),
                ),
                ("ParametersInfo", i.num_parameters, i.parameters_info.cast()),
            ] {
                if n > 0 && ptr.is_null() {
                    return Err(format!("{name} is a null pointer for {n} entries"));
                }
            }
            let ports = |ptr: *const ffi::Signal, n: i32| -> Vec<super::Port> {
                (0..n as usize)
                    .map(|k| {
                        let s = &*ptr.add(k);
                        super::Port {
                            name: text(s.name),
                            data_type: s.data_type,
                            width: s.width,
                        }
                    })
                    .collect()
            };
            let parameters = (0..i.num_parameters as usize)
                .map(|k| {
                    let q = &*i.parameters_info.add(k);
                    super::Parameter {
                        name: text(q.name),
                        data_type: q.data_type,
                        min: bound(q.data_type, q.min_value),
                        max: bound(q.data_type, q.max_value),
                    }
                })
                .collect();
            Ok((
                Info {
                    interface_version: i.interface_version,
                    model_name: text(i.model_name),
                    model_version: text(i.model_version),
                    sample_time_s: i.fixed_step_base_sample_time,
                    emt_rms_mode: i.emt_rms_mode,
                    inputs: ports(i.input_ports_info, i.num_input_ports),
                    outputs: ports(i.output_ports_info, i.num_output_ports),
                    parameters,
                    states: [i.num_int_states, i.num_float_states, i.num_double_states],
                },
                p,
            ))
        }
    }

    /// Loads the DLL of a block and compares it with the block: E323 when
    /// it cannot be loaded, E324 when its information cannot be read, and
    /// the diagnostics of `compare`.
    pub fn load_checked(
        b: &model::Dll,
        p: &str,
        dir: &Path,
        m: &model::Model,
    ) -> Result<Opened, Vec<Diagnostic>> {
        let file = resolve(dir, &b.path);
        let lib = Library::load(&file).map_err(|reason| {
            vec![Diagnostic::error(
                "E323",
                format!("{p}.path"),
                format!(
                    "the DLL \"{}\" of \"{}\" cannot be loaded: {reason}",
                    file.display(),
                    b.name
                ),
                "Check the path (relative to the folder of the model file) and that the file is \
                 a 64-bit Windows DLL with the functions Model_GetInfo, Model_CheckParameters, \
                 Model_Initialize, Model_Outputs and Model_Terminate (the IEEE/Cigre DLL \
                 interface). A DLL it needs must lie beside it or on the PATH.",
            )]
        })?;
        let (info, raw) = lib.info().map_err(|reason| {
            vec![Diagnostic::error(
                "E324",
                format!("{p}.path"),
                format!(
                    "the model information of the DLL of \"{}\" cannot be read: {reason}",
                    b.name
                ),
                "The DLL does not follow the IEEE/Cigre DLL interface: ask its supplier.",
            )]
        })?;
        let mut d = Vec::new();
        // `compare` gives the steps from one call to the next, or E327.
        match compare(b, p, &info, m.simulation.time_step_s, &mut d) {
            Some(every) if d.is_empty() => Ok(Opened {
                loaded: Loaded { lib, raw },
                info,
                every,
            }),
            _ => Err(d),
        }
    }
}

/// A loaded DLL with the pointer to its model information.
pub(crate) struct Loaded {
    lib: Library,
    raw: *const ffi::ModelInfo,
}

/// A loaded DLL that `compare` found to fit its block: its information and
/// the number of time steps from one call to the next.
pub(crate) struct Opened {
    loaded: Loaded,
    info: Info,
    every: u64,
}

impl Opened {
    /// An instance of the DLL for the block `b` (`Instance::new`).
    pub fn instance(self, b: &model::Dll) -> Instance {
        Instance::new(self, b)
    }
}

/// The file of a path of a block: relative to `dir`, made absolute so that
/// the DLLs it needs are looked for beside it.
fn resolve(dir: &Path, path: &str) -> PathBuf {
    let joined = dir.join(path);
    std::path::absolute(&joined).unwrap_or(joined)
}

/// A minimum or a maximum as a number.
fn bound(t: i32, v: ffi::Bound) -> f64 {
    // SAFETY: `v` is a copy of a bound of the DLL, all of whose 8 bytes are
    // initialized; every member is plain data (integers and floats, valid
    // for every bit pattern) of at most 8 bytes, so reading any member is
    // defined; the member of the data type `t` is the one read.
    unsafe {
        match t {
            1 => f64::from(v.int8),
            2 => f64::from(v.int8),
            3 => f64::from(v.uint8),
            4 => f64::from(v.int16),
            5 => f64::from(v.uint16),
            6 => f64::from(v.int32),
            7 => f64::from(v.uint32),
            8 => f64::from(v.real32),
            9 => v.real64,
            _ => 0.0,
        }
    }
}

/// Writes `v` as a value of type `t` at `offset` of `buf`: rounded to the
/// nearest integer and clamped to the range of an integer type.
///
/// # Safety
/// `buf` points to a buffer that this call may write, and the bytes from
/// `offset` on that a value of type `t` takes (8 for a type above 8) lie
/// within it.
unsafe fn put(buf: *mut u8, offset: usize, t: i32, v: f64) {
    // SAFETY: `offset` lies within the buffer (the contract of the
    // function), so the pointer stays in it.
    let p = unsafe { buf.add(offset) };
    let r = v.round();
    // SAFETY: the bytes of a value of type `t` at `p` lie within the buffer,
    // which this call may write (the contract of the function); the writes
    // of more than one byte do not need `p` aligned.
    unsafe {
        match t {
            1 | 2 => p.cast::<i8>().write_unaligned(r as i8),
            3 => p.write(r as u8),
            4 => p.cast::<i16>().write_unaligned(r as i16),
            5 => p.cast::<u16>().write_unaligned(r as u16),
            6 => p.cast::<i32>().write_unaligned(r as i32),
            7 => p.cast::<u32>().write_unaligned(r as u32),
            8 => p.cast::<f32>().write_unaligned(v as f32),
            _ => p.cast::<f64>().write_unaligned(v),
        }
    }
}

/// Reads the value of type `t` at `offset` of `buf`.
///
/// # Safety
/// As for `put`, with a buffer that this call may read; the bytes it reads
/// are initialized.
unsafe fn get(buf: *const u8, offset: usize, t: i32) -> f64 {
    // SAFETY: `offset` lies within the buffer (the contract of the
    // function), so the pointer stays in it.
    let p = unsafe { buf.add(offset) };
    // SAFETY: the bytes of a value of type `t` at `p` lie within the buffer
    // and are initialized (the contract of the function); every bit pattern
    // is a value of these types, and the reads of more than one byte do not
    // need `p` aligned.
    unsafe {
        match t {
            1 | 2 => f64::from(p.cast::<i8>().read_unaligned()),
            3 => f64::from(p.read()),
            4 => f64::from(p.cast::<i16>().read_unaligned()),
            5 => f64::from(p.cast::<u16>().read_unaligned()),
            6 => f64::from(p.cast::<i32>().read_unaligned()),
            7 => f64::from(p.cast::<u32>().read_unaligned()),
            8 => f64::from(p.cast::<f32>().read_unaligned()),
            _ => p.cast::<f64>().read_unaligned(),
        }
    }
}

/// A buffer of `size` bytes aligned to 8, at least 8 bytes long.
fn buffer(size: usize) -> Vec<u64> {
    vec![0; size.div_ceil(8).max(1)]
}

/// The values of the ports of one direction, laid out as the C structure
/// of the DLL.
struct Ports {
    buf: Vec<u64>,
    slots: Vec<(usize, i32)>,
}

impl Ports {
    fn new(ports: &[super::Port]) -> Ports {
        let fields: Vec<(i32, usize)> = ports
            .iter()
            .map(|p| (p.data_type, p.width as usize))
            .collect();
        let (slots, size) = layout(&fields);
        Ports {
            buf: buffer(size),
            slots,
        }
    }
    fn ptr(&mut self) -> *mut u8 {
        self.buf.as_mut_ptr().cast()
    }
}

/// An instance of a DLL of a dll block, with the buffers it points to.
pub(crate) struct Instance {
    lib: Library,
    /// Boxed: the DLL may keep the address.
    raw: Box<ffi::Instance>,
    inputs: Ports,
    outputs: Ports,
    _parameters: Vec<u64>,
    ints: Vec<i32>,
    floats: Vec<f32>,
    doubles: Vec<f64>,
    /// The states after the last grid point at which the DLL was called.
    kept: (Vec<i32>, Vec<f32>, Vec<f64>),
    every: u64,
    report: DllReport,
    /// `initialize` was called; `Model_Terminate` is called only then.
    started: bool,
    terminated: bool,
}

impl Instance {
    /// Allocates an instance of a checked DLL and fills its parameters:
    /// the defaults of the DLL, then the values of the block. The DLL is
    /// not called yet (`initialize`).
    pub fn new(opened: Opened, b: &model::Dll) -> Instance {
        let Opened {
            loaded: Loaded { lib, raw: info_ptr },
            info,
            every,
        } = opened;
        // The parameters: defaults of the DLL, then the values of the block.
        // SAFETY: `info` was read from `info_ptr`, which stays valid while
        // the DLL is loaded; its parameter array has `info.parameters.len()`
        // entries.
        let parameter_info: Vec<&ffi::Parameter> = unsafe {
            (0..info.parameters.len())
                .map(|k| &*(*info_ptr).parameters_info.add(k))
                .collect()
        };
        let fields: Vec<(i32, usize)> = parameter_info.iter().map(|q| (q.data_type, 1)).collect();
        let (slots, size) = layout(&fields);
        let mut parameters = buffer(size);
        let base: *mut u8 = parameters.as_mut_ptr().cast();
        for ((offset, t), q) in slots.iter().zip(&parameter_info) {
            // SAFETY: the slot lies within the buffer (`layout`); the default
            // is read as the member of the type of the parameter.
            unsafe {
                if *t == ffi::TYPE_C_STRING {
                    base.add(*offset)
                        .cast::<*const c_char>()
                        .write_unaligned(q.default_value.string);
                } else if data_type(*t).is_some() {
                    let v = match *t {
                        1 => f64::from(q.default_value.int8),
                        2 => f64::from(q.default_value.int8),
                        3 => f64::from(q.default_value.uint8),
                        4 => f64::from(q.default_value.int16),
                        5 => f64::from(q.default_value.uint16),
                        6 => f64::from(q.default_value.int32),
                        7 => f64::from(q.default_value.uint32),
                        8 => f64::from(q.default_value.real32),
                        _ => q.default_value.real64,
                    };
                    put(base, *offset, *t, v);
                }
            }
        }
        for (k, (offset, t)) in slots.iter().enumerate() {
            if let Some(&v) = b.parameters.get(&info.parameters[k].name) {
                // SAFETY: as above (the slot lies within the buffer); `compare`
                // let only parameters of number types through.
                unsafe { put(base, *offset, *t, v) };
            }
        }
        let mut inputs = Ports::new(&info.inputs);
        let mut outputs = Ports::new(&info.outputs);
        let [ni, nf, nd] = info.states.map(|n| n as usize);
        let mut ints = vec![0; ni];
        let mut floats = vec![0.0; nf];
        let mut doubles = vec![0.0; nd];
        fn ptr_or_null<T>(v: &mut [T]) -> *mut T {
            if v.is_empty() {
                std::ptr::null_mut()
            } else {
                v.as_mut_ptr()
            }
        }
        let raw = Box::new(ffi::Instance {
            external_inputs: inputs.ptr().cast(),
            external_outputs: outputs.ptr().cast(),
            parameters: base.cast(),
            time: 0.0,
            sim_tool_emt_rms_mode: ffi::MODE_EMT,
            last_error_message: std::ptr::null(),
            last_general_message: std::ptr::null(),
            int_states: ptr_or_null(&mut ints),
            float_states: ptr_or_null(&mut floats),
            double_states: ptr_or_null(&mut doubles),
        });
        Instance {
            lib,
            raw,
            inputs,
            outputs,
            _parameters: parameters,
            kept: (Vec::new(), Vec::new(), Vec::new()),
            ints,
            floats,
            doubles,
            every,
            report: DllReport {
                block: b.name.clone(),
                path: b.path.clone(),
                model_name: info.model_name.clone(),
                model_version: info.model_version.clone(),
                interface_version: info.version_text(),
                sample_time_s: info.sample_time_s,
                every_steps: every,
                calls: 0,
                messages: 0,
                first_message: None,
                terminate_error: None,
            },
            started: false,
            terminated: false,
        }
    }

    /// Calls `Model_FirstCall` (when the DLL has it),
    /// `Model_CheckParameters` and `Model_Initialize`, with the outputs at
    /// 0. Returns the function that failed and its message.
    pub fn initialize(&mut self) -> Result<(), (&'static str, String)> {
        self.started = true;
        let mut steps = Vec::new();
        if let Some(f) = self.lib.first_call {
            steps.push(("Model_FirstCall", f));
        }
        steps.push(("Model_CheckParameters", self.lib.check_parameters));
        steps.push(("Model_Initialize", self.lib.initialize));
        for (function, f) in steps {
            self.invoke(f).map_err(|m| (function, m))?;
        }
        self.keep_states();
        Ok(())
    }

    /// Calls a function of the instance: a message (1) is counted, an error
    /// (2, or a value that the interface does not define) returned.
    fn invoke(&mut self, f: Call) -> Result<(), String> {
        // SAFETY: the instance and every buffer it points to live as long
        // as `self`; the DLL may write the buffers and the message pointers.
        let rc = unsafe { f(&mut *self.raw) };
        match rc {
            ffi::RETURN_OK => Ok(()),
            ffi::RETURN_MESSAGE => {
                self.report.messages += 1;
                if self.report.first_message.is_none() {
                    // SAFETY: a message pointer is null or a C string of the DLL.
                    let m = unsafe { text(self.raw.last_general_message) };
                    self.report.first_message = Some(m);
                }
                Ok(())
            }
            _ => {
                // SAFETY: as above.
                let m = unsafe { text(self.raw.last_error_message) };
                let m = if m.is_empty() {
                    "no message".to_string()
                } else {
                    m
                };
                Err(if rc == ffi::RETURN_ERROR {
                    m
                } else {
                    format!("return value {rc} ({m})")
                })
            }
        }
    }

    /// The time steps from one call to the next.
    pub fn every_steps(&self) -> u64 {
        self.every
    }

    /// Calls `Model_Outputs` at time `t` with the inputs and writes the
    /// outputs to `out`.
    pub fn call(&mut self, t: f64, inputs: &[f64], out: &mut [f64]) -> Result<(), String> {
        let base = self.inputs.ptr();
        for (&(offset, ty), &v) in self.inputs.slots.iter().zip(inputs) {
            // SAFETY: `layout` placed every slot with the bytes of its type
            // within the buffer of the inputs, which `self` owns and nothing
            // else uses during the call.
            unsafe { put(base, offset, ty, v) };
        }
        self.raw.time = t;
        self.report.calls += 1;
        self.invoke(self.lib.outputs)?;
        let base = self.outputs.ptr();
        for (&(offset, ty), o) in self.outputs.slots.iter().zip(out.iter_mut()) {
            // SAFETY: as above, in the buffer of the outputs, which is
            // initialized (zeros, then what the DLL wrote).
            *o = unsafe { get(base, offset, ty) };
        }
        Ok(())
    }

    /// The states become those to return to (`restore_states`).
    pub fn keep_states(&mut self) {
        self.kept.0.clone_from(&self.ints);
        self.kept.1.clone_from(&self.floats);
        self.kept.2.clone_from(&self.doubles);
    }

    /// Returns to the states kept last, to call the DLL again for the same
    /// instant.
    pub fn restore_states(&mut self) {
        // Copied in place: the instance points to these arrays.
        self.ints.copy_from_slice(&self.kept.0);
        self.floats.copy_from_slice(&self.kept.1);
        self.doubles.copy_from_slice(&self.kept.2);
    }

    /// Calls `Model_Terminate` (once, when the DLL was initialized) and
    /// returns the report.
    pub fn finish(&mut self) -> DllReport {
        if self.started && !self.terminated {
            self.terminated = true;
            if let Err(m) = self.invoke(self.lib.terminate) {
                self.report.terminate_error = Some(m);
            }
        }
        self.report.clone()
    }
}

impl Drop for Instance {
    fn drop(&mut self) {
        self.finish();
    }
}
