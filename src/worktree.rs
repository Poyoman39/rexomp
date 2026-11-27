use crate::{Result, git, rex};

pub fn new(branch: &str) -> Result<()> {
    let root = git::root()?;
    let path = root
        .with_file_name(format!(
            "{}-{}",
            git::project_name(&root),
            branch.replace('/', "-")
        ))
        .to_string_lossy()
        .into_owned();
    git::add_worktree(&path, branch)?;
    rex::new_window(branch, &path, "omp")?;
    println!("{path}");
    Ok(())
}
