//! The part of tetanus that has to understand Rust.
//!
//! Blood calls what is `pub` here as `scanner.scan(..)`, through a bridge that tetanus generated for
//! itself. So this file is also the tool's first user.

mod cfg;
mod convert;
mod diag;
mod krate;

use serde::Serialize;

/// A type that crosses the boundary. `kind` picks the codec; `args` index into `Api.types`.
#[derive(Clone, Debug, Serialize)]
pub struct Ty {
    /// unit, bool, int, f32, f64, str, bytes, list, option, tuple, map, record, enum, handle,
    /// iter or duration.
    pub kind: String,
    /// How Blood spells it.
    pub blood: String,
    /// How the bridge spells the owned Rust type.
    pub rust: String,
    pub args: Vec<u32>,
    pub fields: Vec<Field>,
    pub variants: Vec<Variant>,
    pub docs: String,
    /// For a named type: the modules it is in (`regex.bytes`), and its own name.
    pub ns: String,
    pub name: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Field {
    pub name: String,
    /// The Rust field: a name, or an index for a tuple struct.
    pub rust: String,
    pub ty: u32,
}

#[derive(Clone, Debug, Serialize)]
pub struct Variant {
    pub name: String,
    pub fields: Vec<Field>,
    pub tuple: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct Param {
    pub name: String,
    pub ty: u32,
    /// read, mut (a handle), move (a handle) or inout (a value Rust edits in place).
    pub mode: String,
    /// The Rust expression that passes it, with `{}` for the decoded value.
    pub pass: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Func {
    /// The modules it is in, as in `regex.bytes`, or "".
    pub ns: String,
    /// The type it is a method of, or "" for a free function.
    pub owner: String,
    pub name: String,
    pub docs: String,
    pub params: Vec<Param>,
    pub ret: u32,
    /// The Rust expression that adapts the result, with `{}` for the call.
    pub wrap: String,
    /// Path of the Rust item to call.
    pub call: String,
    /// "" (cannot fail), "text" (becomes `Error`), or "typed" (`err` is the type).
    pub fails: String,
    pub err: u32,
    pub is_async: bool,
    pub is_const: bool,
}

/// Something public that Blood cannot call, and why.
#[derive(Clone, Debug, Serialize)]
pub struct Skip {
    pub item: String,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct Api {
    pub types: Vec<Ty>,
    pub funcs: Vec<Func>,
    pub skipped: Vec<Skip>,
}

/// One compiler error, tied to the generated region (`//@ name`) it is in, or "" for elsewhere.
#[derive(Clone, Debug)]
pub struct Failure {
    pub region: String,
    pub message: String,
    pub file: String,
    pub line: u32,
}

/// Works out what the crate described by `cargo metadata` output exposes to Blood.
pub fn scan(metadata: &str) -> Result<Api, String> {
    convert::scan(metadata)
}

/// `Api` as JSON, for tools and agents.
pub fn api_json(api: &Api) -> String {
    serde_json::to_string_pretty(api).unwrap_or_default()
}

/// Reads `cargo --message-format=json` output. `source` is the generated bridge.
pub fn failures(messages: &str, source: &str) -> Vec<Failure> {
    diag::failures(messages, source)
}

/// The linker flags rustc says a static library needs, such as `-lm` or `-framework Security`.
pub fn native_libs(messages: &str) -> Vec<String> {
    diag::native_libs(messages)
}

/// The key of a dependency as Rust code spells it (`rust-stemmers` is `rust_stemmers`), if the
/// crate depends on it.
pub fn dep_name(metadata: &str, package: &str) -> Option<String> {
    krate::dep_name(metadata, package)
}
