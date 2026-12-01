//! How the core stands, for `core status` and the dashboard's `core offline · N pending` (§5.1).

use rexomp_proto::rpc::CoreStatus as Live;
use rexomp_store::paths::StateDir;
use rexomp_store::status::CoreStatus;

use crate::rpc::Core;

pub struct CoreHealth {
    /// The core's own answer over the socket; `None` when it did not answer.
    pub live: Option<Live>,
    pub pending: usize,
}

impl CoreHealth {
    pub fn read(dir: &StateDir) -> CoreHealth {
        match Core::status(dir) {
            Some(live) => CoreHealth {
                pending: live.pending,
                live: Some(live),
            },
            None => CoreHealth {
                live: None,
                pending: CoreStatus::read(dir).map_or(0, |report| report.pending),
            },
        }
    }

    /// The dashboard's warning; nothing while the core answers.
    pub fn banner(&self) -> Option<String> {
        self.live
            .is_none()
            .then(|| format!("core offline · {} pending", self.pending))
    }
}
