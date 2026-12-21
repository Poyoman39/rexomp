use std::{env, error::Error, fs, path::Path};

fn main() -> Result<(), Box<dyn Error>> {
    let art = format!("assets/releases/v{}.ans", env::var("CARGO_PKG_VERSION")?);
    println!("cargo:rerun-if-changed=assets");
    let content = fs::read_to_string(&art)
        .map(|art| art.trim_end_matches('\n').to_owned())
        .unwrap_or_default();
    fs::write(
        Path::new(&env::var("OUT_DIR")?).join("release-art.ans"),
        content,
    )?;
    Ok(())
}
