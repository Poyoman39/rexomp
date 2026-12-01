//! The user's terminal after a crash left it raw (§20.4 pty edge cases): `rexomp doctor` tells,
//! `rexomp doctor --reset-tty` puts it back.

use std::io;
use std::os::fd::BorrowedFd;

use rustix::termios::{
    InputModes, LocalModes, OptionalActions, OutputModes, isatty, tcgetattr, tcsetattr,
};

/// Leaves the alternate screen, shows the cursor, stops mouse reporting and bracketed paste.
pub const RESET_SCREEN: &str =
    "\x1b[?1049l\x1b[?25h\x1b[?1000l\x1b[?1002l\x1b[?1003l\x1b[?1006l\x1b[?2004l";

pub struct Tty;

impl Tty {
    /// `None` when `fd` is not a terminal; `Some(true)` when echo or line editing is off.
    pub fn raw(fd: BorrowedFd<'_>) -> Option<bool> {
        if !isatty(fd) {
            return None;
        }
        let termios = tcgetattr(fd).ok()?;
        Some(Self::is_raw(termios.local_modes))
    }

    pub fn is_raw(local: LocalModes) -> bool {
        !local.contains(LocalModes::ECHO | LocalModes::ICANON)
    }

    /// Echo, line editing, signals and output newline translation back on, as `stty sane` does
    /// for them; the other settings are kept.
    pub fn sane(fd: BorrowedFd<'_>) -> io::Result<()> {
        let mut termios = tcgetattr(fd)?;
        termios.local_modes |= LocalModes::ECHO
            | LocalModes::ECHOE
            | LocalModes::ECHOK
            | LocalModes::ICANON
            | LocalModes::ISIG
            | LocalModes::IEXTEN;
        termios.input_modes |= InputModes::ICRNL | InputModes::BRKINT;
        termios.input_modes -= InputModes::INLCR | InputModes::IGNCR;
        termios.output_modes |= OutputModes::OPOST | OutputModes::ONLCR;
        tcsetattr(fd, OptionalActions::Now, &termios)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use rustix::termios::LocalModes;

    use super::Tty;

    #[test]
    fn raw_when_echo_or_line_editing_is_off() {
        assert!(!Tty::is_raw(
            LocalModes::ECHO | LocalModes::ICANON | LocalModes::ISIG
        ));
        assert!(Tty::is_raw(LocalModes::ICANON));
        assert!(Tty::is_raw(LocalModes::ECHO));
        assert!(Tty::is_raw(LocalModes::empty()));
    }
}
