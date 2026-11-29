//! The C side of the IEEE/Cigre DLL interface and the few Win32 functions
//! that load a DLL.
//!
//! The structures are written from the order and the C types of their
//! fields as the public description of the interface gives them (CIGRE TB
//! 958, "IEEE/CIGRE DLL Modeling Method" V1.1, and the public examples that
//! implement it); no header is copied. `#[repr(C)]` gives the layout of the
//! C compiler of the platform (x64: natural alignment).

use std::ffi::{c_char, c_void};

/// Return values of the functions of a model.
pub const RETURN_OK: i32 = 0;
pub const RETURN_MESSAGE: i32 = 1;
pub const RETURN_ERROR: i32 = 2;

/// The data type of a string (`c_string_T`); the numbers of the other types
/// are in `super::data_type`.
pub const TYPE_C_STRING: i32 = 10;

/// `SimTool_EMT_RMS_Mode` of an instance: an EMT simulation.
pub const MODE_EMT: u8 = 1;

/// An input or output port: name, description, unit, data type, width.
#[repr(C)]
pub struct Signal {
    pub name: *const c_char,
    pub description: *const c_char,
    pub unit: *const c_char,
    pub data_type: i32,
    pub width: i32,
}

/// A value of a parameter, read as the member of its data type (a char_T
/// as `int8`: char is signed on x64 Windows).
#[repr(C)]
#[derive(Clone, Copy)]
pub union Value {
    pub string: *const c_char,
    pub int8: i8,
    pub uint8: u8,
    pub int16: i16,
    pub uint16: u16,
    pub int32: i32,
    pub uint32: u32,
    pub real32: f32,
    pub real64: f64,
}

/// A minimum or a maximum: the same members without the string.
#[repr(C)]
#[derive(Clone, Copy)]
pub union Bound {
    pub int8: i8,
    pub uint8: u8,
    pub int16: i16,
    pub uint16: u16,
    pub int32: i32,
    pub uint32: u32,
    pub real32: f32,
    pub real64: f64,
}

/// A parameter: name, group, description, unit, data type, whether it is
/// fixed during the run, default, minimum and maximum.
#[repr(C)]
pub struct Parameter {
    pub name: *const c_char,
    pub group_name: *const c_char,
    pub description: *const c_char,
    pub unit: *const c_char,
    pub data_type: i32,
    pub fixed_value: i32,
    pub default_value: Value,
    pub min_value: Bound,
    pub max_value: Bound,
}

/// What `Model_GetInfo` returns.
#[repr(C)]
pub struct ModelInfo {
    pub interface_version: [u8; 4],
    pub model_name: *const c_char,
    pub model_version: *const c_char,
    pub model_description: *const c_char,
    pub general_information: *const c_char,
    pub model_created: *const c_char,
    pub model_creator: *const c_char,
    pub model_last_modified_date: *const c_char,
    pub model_last_modified_by: *const c_char,
    pub model_modified_comment: *const c_char,
    pub model_modified_history: *const c_char,
    pub fixed_step_base_sample_time: f64,
    pub emt_rms_mode: u8,
    pub num_input_ports: i32,
    pub input_ports_info: *const Signal,
    pub num_output_ports: i32,
    pub output_ports_info: *const Signal,
    pub num_parameters: i32,
    pub parameters_info: *const Parameter,
    pub num_int_states: i32,
    pub num_float_states: i32,
    pub num_double_states: i32,
}

/// One instance of a model; the host owns it and every buffer it points to.
#[repr(C)]
pub struct Instance {
    pub external_inputs: *mut c_void,
    pub external_outputs: *mut c_void,
    pub parameters: *mut c_void,
    pub time: f64,
    pub sim_tool_emt_rms_mode: u8,
    pub last_error_message: *const c_char,
    pub last_general_message: *const c_char,
    pub int_states: *mut i32,
    pub float_states: *mut f32,
    pub double_states: *mut f64,
}

pub type GetInfo = unsafe extern "C" fn() -> *const ModelInfo;
pub type Call = unsafe extern "C" fn(*mut Instance) -> i32;

pub type Module = *mut c_void;

/// Load the DLL's dependencies from its own folder first.
pub const LOAD_WITH_ALTERED_SEARCH_PATH: u32 = 0x0000_0008;
/// No dialog box when a DLL or a drive cannot be read.
pub const SEM_FAILCRITICALERRORS: u32 = 0x0001;
pub const SEM_NOOPENFILEERRORBOX: u32 = 0x8000;

#[link(name = "kernel32")]
extern "system" {
    pub fn LoadLibraryExW(name: *const u16, file: *mut c_void, flags: u32) -> Module;
    pub fn GetProcAddress(module: Module, name: *const c_char) -> *mut c_void;
    pub fn FreeLibrary(module: Module) -> i32;
    pub fn GetLastError() -> u32;
    pub fn SetThreadErrorMode(mode: u32, old: *mut u32) -> i32;
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::mem::{align_of, offset_of, size_of};

    /// The offsets that the C compiler of x64 gives the same declarations.
    #[test]
    fn the_layout_is_that_of_x64() {
        assert_eq!(size_of::<Signal>(), 32);
        assert_eq!(size_of::<Value>(), 8);
        assert_eq!(size_of::<Bound>(), 8);
        assert_eq!(offset_of!(Parameter, data_type), 32);
        assert_eq!(offset_of!(Parameter, default_value), 40);
        assert_eq!(size_of::<Parameter>(), 64);
        assert_eq!(offset_of!(ModelInfo, model_name), 8);
        assert_eq!(offset_of!(ModelInfo, fixed_step_base_sample_time), 88);
        assert_eq!(offset_of!(ModelInfo, emt_rms_mode), 96);
        assert_eq!(offset_of!(ModelInfo, num_input_ports), 100);
        assert_eq!(offset_of!(ModelInfo, input_ports_info), 104);
        assert_eq!(offset_of!(ModelInfo, num_double_states), 152);
        assert_eq!(size_of::<ModelInfo>(), 160);
        assert_eq!(offset_of!(Instance, time), 24);
        assert_eq!(offset_of!(Instance, last_error_message), 40);
        assert_eq!(size_of::<Instance>(), 80);
        assert_eq!(align_of::<Instance>(), 8);
    }
}
