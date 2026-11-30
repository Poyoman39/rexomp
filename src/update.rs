use crate::{Result, prompt, whats_new};
use axoupdater::{AxoUpdater, AxoupdateError};
use std::env;
use std::io::{self, IsTerminal};
use std::os::unix::process::CommandExt;
use std::process::Command;

const UPDATED: &str = "REXOMP_UPDATED";

const CURRENT: &str = env!("CARGO_PKG_VERSION");
const INSTALL: &str = "curl --proto '=https' --tlsv1.2 -LsSf https://github.com/Poyoman39/rexomp/releases/latest/download/rexomp-installer.sh | sh";

enum Receipt {
    Ours(Box<AxoUpdater>),
    Missing,
    Other(String),
}

fn receipt() -> Result<Receipt> {
    let mut updater = AxoUpdater::new_for("rexomp");
    match updater.load_receipt() {
        Err(AxoupdateError::NoReceipt { .. }) => return Ok(Receipt::Missing),
        result => result?,
    };
    if updater.check_receipt_is_for_this_executable()? {
        Ok(Receipt::Ours(Box::new(updater)))
    } else {
        let prefix = updater.install_prefix_root().map_or_else(
            |_| "another install".to_owned(),
            |prefix| prefix.to_string(),
        );
        Ok(Receipt::Other(prefix))
    }
}

fn automatic() -> Result<()> {
    match receipt()? {
        Receipt::Ours(mut updater) => {
            if updater.run_sync()?.is_some() {
                let error = Command::new(env::current_exe()?)
                    .args(env::args_os().skip(1))
                    .env(UPDATED, "1")
                    .exec();
                return Err(error.into());
            }
        }
        Receipt::Other(prefix) => eprintln!(
            "rexomp: not updating: the install receipt points to {prefix}, not this binary. Reinstall with the curl line to fix it."
        ),
        Receipt::Missing => {}
    }
    Ok(())
}

pub fn run() {
    if env::var_os(UPDATED).is_some() {
        return;
    }
    if let Err(error) = automatic() {
        eprintln!("rexomp: update failed: {error}");
    }
}

fn reinstall(reason: &str) -> Result<()> {
    println!("{reason}");
    if !io::stdin().is_terminal() {
        println!("Run this to reinstall the latest version:\n{INSTALL}");
        return Err("not updated".into());
    }
    let answer = prompt::ask("Reinstall the latest version with the official installer? [Y/n] ")?;
    if answer.eq_ignore_ascii_case("n") || answer.eq_ignore_ascii_case("no") {
        return Ok(());
    }
    let status = Command::new("sh").arg("-c").arg(INSTALL).status()?;
    if !status.success() {
        return Err("the installer failed".into());
    }
    Ok(())
}

pub fn now() -> Result<()> {
    println!("rexomp {CURRENT}");
    match receipt()? {
        Receipt::Ours(mut updater) => {
            if !updater.is_update_needed_sync()? {
                println!("rexomp {CURRENT} is up to date.");
                return Ok(());
            }
            updater.enable_installer_output();
            if let Some(result) = updater.run_sync()? {
                let new = result.new_version.to_string();
                println!("Updated {CURRENT} → {new}");
                if let Some(notes) = whats_new::between(CURRENT, &new) {
                    println!("\n{notes}");
                }
            }
            Ok(())
        }
        Receipt::Missing => {
            reinstall("No install receipt was found, so rexomp cannot update itself in place.")
        }
        Receipt::Other(prefix) => reinstall(&format!(
            "The install receipt points to {prefix}, not this binary, so rexomp cannot update itself in place."
        )),
    }
}
