use axoupdater::{AxoUpdater, AxoupdateError};

fn update() -> Result<(), Box<AxoupdateError>> {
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

fn main() {
    if let Err(error) = update() {
        eprintln!("rexomp: update failed: {error}");
    }
    println!("Hello, world!");
}
