//! Parsers of `rex … --json` outputs; field names follow Rex's API schemas.

use rexomp_domain::ports::{AppClient, Block, BlockPlace, Created, SessionInfo, WindowInfo};
use serde::Deserialize;
use serde::de::DeserializeOwned;

#[derive(Deserialize)]
struct RawBlock {
    block_id: String,
    #[serde(default)]
    window_id: String,
    #[serde(default)]
    label: String,
}

impl From<RawBlock> for Block {
    fn from(raw: RawBlock) -> Block {
        Block {
            block_id: raw.block_id,
            window_id: raw.window_id,
            label: raw.label,
        }
    }
}

#[derive(Deserialize)]
struct RawPlace {
    session_id: String,
    block: RawBlock,
}

#[derive(Deserialize)]
struct RawBlocks {
    #[serde(default)]
    blocks: Vec<RawBlock>,
}

#[derive(Deserialize)]
struct RawLayer {
    #[serde(default)]
    blocks: Vec<RawBlock>,
}

#[derive(Deserialize)]
struct RawWindow {
    window_id: String,
    #[serde(default)]
    label: String,
    #[serde(default)]
    layers: Vec<RawLayer>,
}

#[derive(Deserialize)]
struct RawSession {
    session_id: String,
    #[serde(default)]
    label: String,
    active_window_id: Option<String>,
    #[serde(default)]
    windows: Vec<RawWindow>,
}

#[derive(Deserialize)]
struct RawCreated {
    window_id: Option<String>,
    #[serde(default)]
    block_ids: Option<Vec<Option<String>>>,
}

#[derive(Deserialize)]
struct RawClientInfo {
    kind: Option<String>,
    #[serde(default)]
    label: String,
}

#[derive(Deserialize)]
struct RawClient {
    client_id: String,
    info: Option<RawClientInfo>,
}

#[derive(Deserialize)]
struct RawClients {
    #[serde(default)]
    clients: Vec<RawClient>,
}

pub struct Parse;

impl Parse {
    fn from<T: DeserializeOwned>(text: &str) -> Result<T, String> {
        serde_json::from_str(text).map_err(|error| error.to_string())
    }

    pub fn block_place(text: &str) -> Result<BlockPlace, String> {
        let raw: RawPlace = Self::from(text)?;
        Ok(BlockPlace {
            session_id: raw.session_id,
            block: raw.block.into(),
        })
    }

    pub fn blocks(text: &str) -> Result<Vec<Block>, String> {
        let raw: RawBlocks = Self::from(text)?;
        Ok(raw.blocks.into_iter().map(Block::from).collect())
    }

    pub fn session(text: &str) -> Result<SessionInfo, String> {
        let raw: RawSession = Self::from(text)?;
        Ok(SessionInfo {
            session_id: raw.session_id,
            label: raw.label,
            active_window_id: raw.active_window_id,
            windows: raw
                .windows
                .into_iter()
                .map(|window| WindowInfo {
                    window_id: window.window_id,
                    label: window.label,
                    blocks: window
                        .layers
                        .into_iter()
                        .flat_map(|layer| layer.blocks)
                        .map(|block| block.block_id)
                        .collect(),
                })
                .collect(),
        })
    }

    pub fn created(text: &str) -> Result<Created, String> {
        let raw: RawCreated = Self::from(text)?;
        Ok(Created {
            window_id: raw.window_id,
            block_ids: raw
                .block_ids
                .unwrap_or_default()
                .into_iter()
                .flatten()
                .collect(),
        })
    }

    /// Connected Rex apps only; command-line clients have no `info` or another kind.
    pub fn apps(text: &str) -> Result<Vec<AppClient>, String> {
        let raw: RawClients = Self::from(text)?;
        Ok(raw
            .clients
            .into_iter()
            .filter_map(|client| {
                let info = client.info?;
                (info.kind.as_deref() == Some("app")).then_some(AppClient {
                    client_id: client.client_id,
                    label: info.label,
                })
            })
            .collect())
    }
}
