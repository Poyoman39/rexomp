use std::io::{self, Write};
use std::time::{Duration, Instant};

use ratatui::crossterm::terminal::enable_raw_mode;
use rustix::event::{PollFd, PollFlags, Timespec, poll};

const QUERY: &str = "\x1b_Gi=31,s=1,v=1,a=q,t=d,f=24;AAAA\x1b\\\x1b[16t\x1b[c";
const KITTY_OK: &str = "\x1b_Gi=31;OK";
const CELL_REPLY: &str = "\x1b[6;";
const TIMEOUT: Duration = Duration::from_millis(1000);

pub(crate) fn get_cell() -> Option<(u16, u16)> {
    enable_raw_mode().ok()?;
    let mut stdout = io::stdout();
    stdout.write_all(QUERY.as_bytes()).ok()?;
    stdout.flush().ok()?;
    let answer = read_answer(Instant::now() + TIMEOUT);
    answer
        .contains(KITTY_OK)
        .then(|| parse_cell(&answer))
        .flatten()
}

fn read_answer(deadline: Instant) -> String {
    std::iter::repeat_with(|| read_chunk(deadline))
        .map_while(|chunk| chunk)
        .scan(Vec::new(), |answer: &mut Vec<u8>, chunk| {
            answer.extend_from_slice(&chunk);
            Some(String::from_utf8_lossy(answer).into_owned())
        })
        .find(|answer| has_device_attributes(answer))
        .unwrap_or_default()
}

fn read_chunk(deadline: Instant) -> Option<Vec<u8>> {
    let stdin = io::stdin();
    let remaining = Timespec::try_from(deadline.checked_duration_since(Instant::now())?).ok()?;
    let mut fds = [PollFd::new(&stdin, PollFlags::IN)];
    let events = poll(&mut fds, Some(&remaining)).ok()?;
    let mut chunk = [0u8; 256];
    let length = (events > 0)
        .then(|| rustix::io::read(&stdin, &mut chunk).ok())
        .flatten()?;
    (length > 0).then(|| chunk[..length].to_vec())
}

fn has_device_attributes(answer: &str) -> bool {
    answer.match_indices("\x1b[?").any(|(start, _)| {
        answer[start + 3..]
            .trim_start_matches(|c: char| c.is_ascii_digit() || c == ';')
            .starts_with('c')
    })
}

fn parse_cell(answer: &str) -> Option<(u16, u16)> {
    let start = answer.find(CELL_REPLY)? + CELL_REPLY.len();
    let reply = &answer[start..];
    let end = reply.find('t')?;
    let (height, width) = reply[..end].split_once(';')?;
    let size = (width.parse().ok()?, height.parse().ok()?);
    (size.0 > 0 && size.1 > 0).then_some(size)
}
