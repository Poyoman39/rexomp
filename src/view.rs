use crate::session::{self, Entry};
use std::fs::File;
use std::io::{BufRead, BufReader, Write};
use std::path::Path;
use std::thread;
use std::time::Duration;

const POLL: Duration = Duration::from_millis(200);

fn open_file(path: &Path) -> File {
    std::iter::repeat_with(|| File::open(path).inspect_err(|_| thread::sleep(POLL)))
        .find_map(Result::ok)
        .expect("repeat_with never ends")
}

fn print_entry(entry: Entry) {
    match entry {
        Entry::Text(text) => println!("{text}"),
        Entry::Tool(summary) => println!("\x1b[2m» {summary}\x1b[0m"),
    }
}

pub fn run(path: &Path) -> crate::Result<()> {
    let mut reader = BufReader::new(open_file(path));
    let mut pending = String::new();
    loop {
        if reader.read_line(&mut pending)? == 0 || !pending.ends_with('\n') {
            std::io::stdout().flush()?;
            thread::sleep(POLL);
            continue;
        }
        session::parse_entries(&pending)
            .into_iter()
            .for_each(print_entry);
        pending.clear();
    }
}
