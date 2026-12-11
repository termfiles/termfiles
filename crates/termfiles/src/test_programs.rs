//! The programs the tests run, as the flake builds them in
//! (`TERMFILES_TEST_*`), so that they run the same everywhere rather than
//! whatever the system has in `/bin`. Built without the flake, each is its
//! name, found on `PATH`.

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
/// `cat`: a terminal's quiet stand-in for a shell, echoing what it is sent.
pub const CAT: &str = program!("TERMFILES_TEST_CAT", "cat");
/// bash, built with readline.
pub const BASH: &str = program!("TERMFILES_TEST_BASH", "bash");
pub const ZSH: &str = program!("TERMFILES_TEST_ZSH", "zsh");
pub const FISH: &str = program!("TERMFILES_TEST_FISH", "fish");
pub const NU: &str = program!("TERMFILES_TEST_NU", "nu");
/// `sleep`: a program a shell waits on for a moment.
pub const SLEEP: &str = program!("TERMFILES_TEST_SLEEP", "sleep");
