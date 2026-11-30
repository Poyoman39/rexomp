use clap::Parser;

/// Development build of rexomp's next architecture (docs/architecture.md). It has no commands yet.
#[derive(Parser)]
#[command(name = "rexomp-next", version)]
struct Cli {}

fn main() {
    Cli::parse();
}
