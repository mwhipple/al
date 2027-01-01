//! Minimal bindings for the vendored tr7 scheme interpreter.
//!
//! `build.rs` compiles tr7 into a static library; this module exposes only the
//! surface needed to run Scheme code and read back the values it composes. The
//! bindings exist as a means to that end rather than as a general Rust
//! interface to tr7, and are deliberately not grown beyond what that requires.
//!
//! tr7 is created with its default configuration. tr7's own `tr7_engine_create`
//! applies those defaults when handed a null config, so no configuration
//! surface is exposed here and the opaque `tr7_config_t` never has to be sized
//! from Rust.

use std::ffi::CString;
use std::os::raw::c_char;
use std::os::raw::c_int;
use std::os::raw::c_void;
use std::slice;

use anyhow::{Result, bail};

/// Represents a tr7 value. The C API defines `tr7_t` as `intptr_t`.
pub type Value = isize;

unsafe extern "C" {
    fn tr7_engine_create(config: *const c_void) -> *mut c_void;
    fn tr7_engine_destroy(engine: *mut c_void);
    fn tr7_load_string(engine: *mut c_void, program: *const c_char) -> c_int;
    fn tr7_set_standard_ports(engine: *mut c_void);
    fn tr7_run_string(engine: *mut c_void, program: *const c_char) -> c_int;
    fn tr7_get_last_value(engine: *mut c_void) -> Value;
    fn tr7_is_string(item: Value) -> c_int;
    fn tr7_string_size(string: Value) -> usize;
    fn tr7_string_buffer(string: Value) -> *const c_char;
    fn tr7_car_or_void(item: Value) -> Value;
    fn tr7_cdr_or_void(item: Value) -> Value;
    fn tr7_list_length(list: Value) -> c_int;
    fn tr7_to_int(item: Value) -> i64;
}

/// Represents a running tr7 interpreter.
///
/// Destroying the engine releases the interpreter; the value returned by
/// [`Engine::run`] belongs to that interpreter and must not outlive it.
pub struct Engine {
    raw: *mut c_void,
}

impl Engine {
    /// Create an interpreter using tr7's default configuration.
    pub fn new() -> Result<Self> {
        let raw = unsafe { tr7_engine_create(std::ptr::null()) };
        if raw.is_null() {
            bail!("tr7 engine creation failed");
        }

        // A freshly created engine has no R7RS libraries bound, so the
        // procedures a caller expects are undefined until they are imported.
        // tr7 resolves this against the libraries compiled into it, so no
        // library search path has to be supplied. Only the base library is
        // imported: it is what the example needs, and importing the rest would
        // widen the surface for no benefit.
        let import = CString::new("(import (scheme base))").expect("library form is a literal");
        if unsafe { tr7_load_string(raw, import.as_ptr()) } == 0 {
            bail!("tr7 could not import scheme/base");
        }

        // tr7's own embedding example sets up standard ports before evaluating
        // anything. Without them the read and write the evaluator performs have
        // nowhere to go.
        unsafe { tr7_set_standard_ports(raw) };

        Ok(Self { raw })
    }

    /// Evaluate `program` and return the value it produced.
    ///
    /// tr7's `tr7_run_string` reports success or failure only; the value it
    /// produced is retrieved separately, which is why this returns it.
    pub fn run(&mut self, program: &str) -> Result<Value> {
        let program = CString::new(program)?;
        let succeeded = unsafe { tr7_run_string(self.raw, program.as_ptr()) };
        if succeeded == 0 {
            bail!("tr7 failed to run the program");
        }
        Ok(unsafe { tr7_get_last_value(self.raw) })
    }
}

impl Drop for Engine {
    fn drop(&mut self) {
        unsafe { tr7_engine_destroy(self.raw) };
    }
}

/// Returns whether `value` is a tr7 string.
pub fn is_string(value: Value) -> bool {
    unsafe { tr7_is_string(value) != 0 }
}

/// Copy the contents of a tr7 string out into an owned Rust string.
///
/// The buffer belongs to tr7's heap, so it is copied rather than borrowed.
pub fn string_to_owned(value: Value) -> Option<String> {
    if !is_string(value) {
        return None;
    }
    unsafe {
        let buffer = tr7_string_buffer(value);
        if buffer.is_null() {
            return None;
        }
        // tr7 documents `tr7_string_size` as the count of bytes of the UTF8
        // buffer, which is what a byte slice needs.
        let size = tr7_string_size(value);
        let bytes = slice::from_raw_parts(buffer as *const u8, size);
        std::str::from_utf8(bytes).ok().map(|s| s.to_owned())
    }
}

/// Returns the head of a list, or the void tr7 yields when the value is not a pair.
pub fn car(value: Value) -> Value {
    unsafe { tr7_car_or_void(value) }
}

/// Returns the tail of a list, or the void tr7 yields when the value is not a pair.
pub fn cdr(value: Value) -> Value {
    unsafe { tr7_cdr_or_void(value) }
}

/// Returns the number of elements in a proper list.
///
/// A negative result means the value is not a proper list: tr7 reports a
/// circular list as -1 and a dotted or non-list value as a negative count.
///
/// tr7 exposes no predicate for its empty list, so this is how a caller bounds
/// a walk over a composed list without depending on how tr7 represents the
/// value that terminates one.
pub fn list_length(value: Value) -> i64 {
    unsafe { tr7_list_length(value) as i64 }
}

/// Returns the integer value of `value`.
pub fn to_int(value: Value) -> i64 {
    unsafe { tr7_to_int(value) }
}
