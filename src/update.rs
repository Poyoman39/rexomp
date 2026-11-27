use crate::Result;
use axoupdater::{AxoUpdater, AxoupdateError};

fn update() -> Result<()> {
    let mut updater = AxoUpdater::new_for("rexomp");
    match updater.load_receipt() {
        Err(AxoupdateError::NoReceipt { .. }) => return Ok(()),
        result => result?,
    };
    if updater.check_receipt_is_for_this_executable()? {
        updater.run_sync()?;
    }
    Ok(())
}

pub fn run() {
    if let Err(error) = update() {
        eprintln!("rexomp: update failed: {error}");
    }
}
