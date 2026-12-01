use crate::{Result, plugin, prompts};
use std::os::unix::process::CommandExt;
use std::process::Command;

pub fn run(slack: bool) -> Result<()> {
    let (instruction, first) = if slack {
        (prompts::SETUP_SLACK, prompts::SETUP_SLACK_FIRST)
    } else {
        (prompts::SETUP_NOTION, prompts::SETUP_NOTION_FIRST)
    };
    let omp = plugin::omp(instruction, Some(first))?;
    Err(Command::new(&omp[0]).args(&omp[1..]).exec().into())
}
