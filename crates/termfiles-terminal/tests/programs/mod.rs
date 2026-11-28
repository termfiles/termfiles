//! The programs the tests run, as the flake builds them in
//! (`TERMFILES_TEST_*`), so that they run the same everywhere rather than
//! whatever the system has in `/bin`. Built without the flake, each is its
//! name, found on `PATH`. Shared by the integration tests (`mod programs;`)
//! and `src/pty.rs`'s own tests (by path).

#![allow(dead_code)]

/// A program's path from the flake, or its name.
macro_rules! program {
    ($var:literal, $name:literal) => {
        match option_env!($var) {
            Some(path) => path,
            None => $name,
        }
    };
}

/// A POSIX shell, for scripts.
pub const SH: &str = program!("TERMFILES_TEST_SH", "sh");
/// `sleep`, for a command that runs a while.
pub const SLEEP: &str = program!("TERMFILES_TEST_SLEEP", "sleep");
