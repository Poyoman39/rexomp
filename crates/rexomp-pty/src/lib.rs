//! pty runner of rexomp-next (architecture §15.2), replacing `script -F`, the perl shim and the `stty` loop.

/// Child spawn in a new session on the inner pty, output tee and exit codes.
pub mod runner {}

/// Signal forwarding, resize and owner watch.
pub mod signals {}
