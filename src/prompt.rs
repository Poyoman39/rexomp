use crate::Result;
use std::io::{self, IsTerminal, Write};

pub fn ask(question: &str) -> Result<String> {
    print!("{question}");
    io::stdout().flush()?;
    let mut answer = String::new();
    if io::stdin().read_line(&mut answer)? == 0 {
        return Err("no input".into());
    }
    Ok(answer.trim().to_owned())
}

pub fn confirm(question: &str) -> bool {
    ask(&format!("{question} [y/N] "))
        .is_ok_and(|answer| answer.eq_ignore_ascii_case("y") || answer.eq_ignore_ascii_case("yes"))
}

pub fn approve(question: &str, yes: bool) -> Result<bool> {
    if yes {
        return Ok(true);
    }
    if !io::stdin().is_terminal() {
        println!("{question}");
        return Err("Not written: confirm with the user, then rerun with --yes.".into());
    }
    Ok(confirm(question))
}
