use std::time::{Duration, Instant};

const ESC: u8 = 0x1b;
const BEL: u8 = 0x07;
const KEEP: usize = 256;
const PASTE_START: &[u8] = b"\x1b[200~";
const PASTE_END: &[u8] = b"\x1b[201~";

pub(super) const QUIET: Duration = Duration::from_secs(3);

enum Parse {
    Ground,
    Esc,
    Csi(Vec<u8>),
    Osc(Vec<u8>),
    OscEsc(Vec<u8>),
}

pub(super) struct Screen {
    parse: Parse,
    pub(super) paste: bool,
}

impl Screen {
    pub(super) fn new() -> Screen {
        Screen {
            parse: Parse::Ground,
            paste: false,
        }
    }

    pub(super) fn feed(&mut self, bytes: &[u8]) -> Vec<String> {
        bytes.iter().filter_map(|&byte| self.step(byte)).collect()
    }

    fn step(&mut self, byte: u8) -> Option<String> {
        let (next, state) = match (std::mem::replace(&mut self.parse, Parse::Ground), byte) {
            (Parse::Ground | Parse::Esc | Parse::Csi(_) | Parse::OscEsc(_), ESC) => {
                (Parse::Esc, None)
            }
            (Parse::Ground, _) => (Parse::Ground, None),
            (Parse::Esc | Parse::OscEsc(_), b'[') => (Parse::Csi(Vec::new()), None),
            (Parse::Esc | Parse::OscEsc(_), b']') => (Parse::Osc(Vec::new()), None),
            (Parse::Esc, _) => (Parse::Ground, None),
            (Parse::OscEsc(payload), b'\\') => (Parse::Ground, Self::state(&payload)),
            (Parse::OscEsc(_), _) => (Parse::Ground, None),
            (Parse::Csi(params), 0x40..=0x7e) => {
                self.csi(&params, byte);
                (Parse::Ground, None)
            }
            (Parse::Csi(params), 0x20..=0x3f) => (Parse::Csi(Self::keep(params, byte)), None),
            (Parse::Csi(params), _) => (Parse::Csi(params), None),
            (Parse::Osc(payload), BEL) => (Parse::Ground, Self::state(&payload)),
            (Parse::Osc(payload), ESC) => (Parse::OscEsc(payload), None),
            (Parse::Osc(payload), _) => (Parse::Osc(Self::keep(payload, byte)), None),
        };
        self.parse = next;
        state
    }

    fn keep(mut buffer: Vec<u8>, byte: u8) -> Vec<u8> {
        if buffer.len() < KEEP {
            buffer.push(byte);
        }
        buffer
    }

    fn csi(&mut self, params: &[u8], last: u8) {
        if let (Some(modes), b'h' | b'l') = (params.strip_prefix(b"?"), last)
            && modes
                .split(|byte| *byte == b';')
                .any(|mode| mode == b"2004")
        {
            self.paste = last == b'h';
        }
    }

    fn state(payload: &[u8]) -> Option<String> {
        payload
            .strip_prefix(b"7501;")?
            .split(|byte| matches!(byte, b':' | b';'))
            .find_map(|field| field.strip_prefix(b"state="))
            .map(|state| String::from_utf8_lossy(state).into_owned())
    }
}

pub(super) struct Idle {
    osc: Option<bool>,
    key: Instant,
    output: Instant,
    spent: bool,
    announced: bool,
}

impl Idle {
    pub(super) fn new(now: Instant) -> Idle {
        Idle {
            osc: None,
            key: now,
            output: now,
            spent: false,
            announced: false,
        }
    }

    pub(super) fn output(&mut self, now: Instant, states: &[String]) -> bool {
        self.osc = states
            .last()
            .map(|state| matches!(state.as_str(), "idle" | "done"))
            .or(self.osc);
        let busy = match self.osc {
            None => {
                self.output = now;
                true
            }
            Some(idle) => !idle,
        };
        if busy {
            self.spent = false;
            self.announced = false;
        }
        busy
    }

    pub(super) fn key(&mut self, now: Instant) {
        self.key = now;
        self.spent = false;
        self.announced = false;
    }

    fn since(&self) -> Option<Instant> {
        match self.osc {
            Some(false) => None,
            Some(true) => Some(self.key + QUIET),
            None => Some(self.key.max(self.output) + QUIET),
        }
    }

    pub(super) fn deadline(&self) -> Option<Instant> {
        self.since().filter(|_| !self.announced)
    }

    pub(super) fn announce(&mut self, now: Instant) -> bool {
        let fresh = !self.announced && self.since().is_some_and(|at| at <= now);
        self.announced |= fresh;
        fresh
    }

    pub(super) fn ready(&self, now: Instant) -> bool {
        !self.spent && self.since().is_some_and(|at| at <= now)
    }

    pub(super) fn spend(&mut self) {
        self.spent = true;
    }
}

pub(super) fn typed(text: &str, paste: bool) -> Vec<u8> {
    if paste {
        [
            PASTE_START,
            text.replace(char::from(ESC), "").as_bytes(),
            PASTE_END,
            b"\r",
        ]
        .concat()
    } else {
        text.chars()
            .map(|c| if c.is_control() { ' ' } else { c })
            .chain(['\r'])
            .collect::<String>()
            .into_bytes()
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use super::{Idle, QUIET, Screen, typed};

    fn split_everywhere(bytes: &[u8]) -> Vec<(Vec<String>, bool)> {
        (0..=bytes.len())
            .map(|at| {
                let mut screen = Screen::new();
                let states = [&bytes[..at], &bytes[at..]]
                    .iter()
                    .flat_map(|chunk| screen.feed(chunk))
                    .collect();
                (states, screen.paste)
            })
            .collect()
    }

    #[test]
    fn reads_program_states_ended_by_bel_or_st_across_any_split() {
        let bytes = b"hi\x1b]7501;state=working:app=omp\x07x\x1b]7501;?\x1b\\\x1b]7501;state=idle:app=omp\x1b\\\x1b]0;title\x07";
        split_everywhere(bytes).into_iter().for_each(|(states, _)| {
            assert_eq!(states, ["working", "idle"]);
        });
    }

    #[test]
    fn follows_bracketed_paste_across_any_split_and_inside_mode_lists() {
        split_everywhere(b"a\x1b[?2004hb")
            .into_iter()
            .for_each(|(_, paste)| assert!(paste));
        split_everywhere(b"\x1b[?1049;2004h\x1b[?2004l")
            .into_iter()
            .for_each(|(_, paste)| assert!(!paste));
        let mut screen = Screen::new();
        screen.feed(b"\x1b[2004h\x1b[?20045h");
        assert!(!screen.paste);
        screen.feed(b"\x1b[?1049;2004h");
        assert!(screen.paste);
    }

    #[test]
    fn an_escape_inside_a_sequence_starts_a_new_one() {
        let mut screen = Screen::new();
        assert_eq!(
            screen.feed(b"\x1b]7501;state=working\x1b[?2004h\x1b]7501;state=done\x07"),
            ["done"]
        );
        assert!(screen.paste);
    }

    #[test]
    fn without_program_states_idle_means_three_quiet_seconds_after_output_and_keys() {
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        let mut idle = Idle::new(start);
        assert_eq!(idle.deadline(), Some(at(3)));
        assert!(!idle.announce(at(2)));
        assert!(idle.output(at(2), &[]));
        idle.key(at(4));
        assert_eq!(idle.deadline(), Some(at(4) + QUIET));
        assert!(!idle.ready(at(6)));
        assert!(idle.announce(at(7)));
        assert!(!idle.announce(at(8)));
        assert_eq!(idle.deadline(), None);
        assert!(idle.ready(at(8)));
        idle.spend();
        assert!(!idle.ready(at(9)));
        assert!(idle.output(at(10), &[]));
        assert!(idle.announce(at(13)));
        assert!(idle.ready(at(13)));
    }

    #[test]
    fn with_program_states_idle_means_an_idle_state_and_three_seconds_without_keys() {
        let start = Instant::now();
        let at = |secs: u64| start + Duration::from_secs(secs);
        let mut idle = Idle::new(start);
        assert!(idle.output(at(1), &["working".to_owned()]));
        assert_eq!(idle.deadline(), None);
        assert!(!idle.ready(at(60)));
        assert!(!idle.output(at(61), &["working".to_owned(), "done".to_owned()]));
        assert!(idle.ready(at(61)));
        idle.spend();
        assert!(!idle.output(at(62), &[]));
        assert!(!idle.ready(at(70)));
        idle.key(at(70));
        assert!(!idle.ready(at(72)));
        assert!(idle.ready(at(73)));
        assert!(idle.output(at(74), &["blocked".to_owned()]));
        assert!(!idle.ready(at(80)));
    }

    #[test]
    fn types_a_bracketed_paste_or_one_flat_line_then_enter() {
        assert_eq!(
            typed("a\nb\x1b[201~c", true),
            b"\x1b[200~a\nb[201~c\x1b[201~\r".to_vec()
        );
        assert_eq!(typed("a\nb\tc", false), b"a b c\r".to_vec());
    }
}
