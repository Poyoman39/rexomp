use std::io;
use std::path::{Path, PathBuf};

#[derive(Debug, thiserror::Error)]
pub enum StoreError {
    #[error("{}: {source}", path.display())]
    Io { path: PathBuf, source: io::Error },
    #[error("{}: {source}", path.display())]
    Json {
        path: PathBuf,
        source: serde_json::Error,
    },
    #[error("{}: {reason}", path.display())]
    Migrate { path: PathBuf, reason: String },
    #[error("not inside a git repository, and REXOMP_STATE is not set")]
    NoProject,
    #[error("no home directory, and XDG_STATE_HOME is not set")]
    NoHome,
    #[error("invalid rexompTab slug {0:?}")]
    Slug(String),
    #[error("invalid inbox name {0:?}")]
    InboxName(String),
}

pub type Result<T, E = StoreError> = std::result::Result<T, E>;

pub(crate) trait At<T> {
    fn at(self, path: &Path) -> Result<T>;
}

impl<T> At<T> for io::Result<T> {
    fn at(self, path: &Path) -> Result<T> {
        self.map_err(|source| StoreError::Io {
            path: path.to_owned(),
            source,
        })
    }
}

impl<T> At<T> for serde_json::Result<T> {
    fn at(self, path: &Path) -> Result<T> {
        self.map_err(|source| StoreError::Json {
            path: path.to_owned(),
            source,
        })
    }
}
