//! Platform-independent crash details used by the console and encoder recovery.
use serde::Serialize;

/// What the crash reporter left of one process.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Fault {
    /// No dump: the process was ended, the power went, or the fault bypassed the reporter.
    NoReport,
    /// A panic of its own, or the dump doesn't say where it crashed.
    Unknown,
    /// The file name of the module whose code failed, such as `nvEncodeAPI64.dll`, then those of
    /// the modules that had called it, nearest first, up to the program itself. Read off the
    /// stack without unwinding it, so a value left there by an earlier call can name one too many.
    Modules(Vec<String>),
}

/// Where a crash happened, for the console and the support file: file names, versions and numbers,
/// never a folder or anything the process had in memory.
#[derive(Clone, Debug, PartialEq, Eq, Serialize)]
pub struct CrashPlace {
    /// The version of the program that crashed.
    pub rubylight: Option<String>,
    /// Such as `0xC0000005`. None after a panic of the program's own.
    pub code: Option<String>,
    /// None after a panic, and for an address in no module.
    pub module: Option<String>,
    pub module_version: Option<String>,
    /// How far from the module's beginning.
    pub offset: Option<String>,
    /// The module is the program itself.
    #[serde(skip)]
    pub own: bool,
}

/// A crash of the host itself that no start had seen before.
pub struct Crashed {
    /// Unix time in milliseconds.
    pub stamp: u64,
    /// None: its dump can't be read.
    pub place: Option<CrashPlace>,
}
