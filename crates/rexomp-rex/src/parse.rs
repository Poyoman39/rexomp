//! Parsers of `rex … --json` outputs; field names follow Rex's API schemas.

use rexomp_domain::layout::{Dir, Node, Rect, RexView, ViewWindow};
use rexomp_domain::ports::{
    AppClient, Block, BlockPlace, BlockSize, Created, SessionInfo, WindowInfo,
};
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
struct RawRecords {
    records: Vec<serde_json::Value>,
}

#[derive(Deserialize)]
struct RawNewBlock {
    block_id: String,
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
struct RawWindowId {
    window_id: String,
}

#[derive(Deserialize)]
struct RawNewSession {
    session_id: String,
    #[serde(default)]
    initial_windows: Vec<RawWindowId>,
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

#[derive(Deserialize)]
struct RawViewLayer {
    #[serde(default)]
    kind: String,
    layout: Option<serde_json::Value>,
    #[serde(default)]
    blocks: Option<Vec<RawBlock>>,
}

#[derive(Deserialize)]
struct RawViewWindow {
    window_id: String,
    #[serde(default)]
    layers: Option<Vec<RawViewLayer>>,
}

#[derive(Deserialize)]
struct RawView {
    session_id: Option<String>,
    #[serde(default)]
    revision: u64,
    #[serde(default)]
    windows: Option<Vec<RawViewWindow>>,
}

#[derive(Deserialize)]
struct RawSize {
    columns: u16,
    rows: u16,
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

    pub fn new_block(text: &str) -> Result<String, String> {
        let raw: RawNewBlock = Self::from(text)?;
        Ok(raw.block_id)
    }

    pub fn records(text: &str) -> Result<Vec<serde_json::Value>, String> {
        let raw: RawRecords = Self::from(text)?;
        Ok(raw.records)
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

    pub fn new_session(text: &str) -> Result<(String, String), String> {
        let raw: RawNewSession = Self::from(text)?;
        let window = raw
            .initial_windows
            .into_iter()
            .next()
            .map(|window| window.window_id)
            .unwrap_or_default();
        Ok((raw.session_id, window))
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

    pub fn foreground(text: &str) -> Result<String, String> {
        let raw: serde_json::Value = Self::from(text)?;
        let name = raw["foreground"]["name"].as_str();
        name.map(str::to_owned)
            .ok_or_else(|| "no foreground program".to_owned())
    }

    pub fn size(text: &str) -> Result<BlockSize, String> {
        let raw: RawSize = Self::from(text)?;
        Ok(BlockSize {
            columns: raw.columns,
            rows: raw.rows,
        })
    }

    /// `session.view`: every block of each window, and the tiled layer's layout tree.
    pub fn view(text: &str) -> Result<RexView, String> {
        let raw: RawView = Self::from(text)?;
        let mut windows = Vec::new();
        for window in raw.windows.unwrap_or_default() {
            let mut blocks = Vec::new();
            let mut layout = None;
            for layer in window.layers.unwrap_or_default() {
                blocks.extend(
                    layer
                        .blocks
                        .unwrap_or_default()
                        .into_iter()
                        .map(|b| b.block_id),
                );
                if layer.kind == "tiled"
                    && let Some(tree) = layer.layout.filter(|v| !v.is_null())
                {
                    layout = Some(Self::node(&tree)?);
                }
            }
            windows.push(ViewWindow {
                window_id: window.window_id,
                blocks,
                layout,
            });
        }
        Ok(RexView {
            session_id: raw.session_id.unwrap_or_default(),
            revision: raw.revision,
            windows,
        })
    }

    fn node(value: &serde_json::Value) -> Result<Node, String> {
        if let Some(split) = value.get("split") {
            let text = |key: &str| {
                split
                    .get(key)
                    .and_then(|v| v.as_str())
                    .ok_or_else(|| format!("split without {key}"))
            };
            let dir = match text("direction")? {
                "horizontal" => Dir::Horizontal,
                "vertical" => Dir::Vertical,
                other => return Err(format!("unknown split direction {other:?}")),
            };
            let child = |key: &str| {
                split
                    .get(key)
                    .ok_or_else(|| format!("split without {key}"))
                    .and_then(Self::node)
            };
            return Ok(Node::Split {
                id: text("split_id")?.to_owned(),
                dir,
                ratio: split.get("ratio").and_then(|v| v.as_f64()).unwrap_or(0.5),
                before: Box::new(child("before")?),
                after: Box::new(child("after")?),
            });
        }
        let block = value
            .get("block_id")
            .and_then(|v| v.as_str())
            .ok_or("layout node with neither split nor block_id")?;
        let rect: Vec<f64> = value
            .get("rect")
            .and_then(|v| v.as_array())
            .map(|r| r.iter().filter_map(|n| n.as_f64()).collect())
            .unwrap_or_default();
        let [x, y, w, h] = rect[..] else {
            return Err(format!("block {block} without a rect"));
        };
        Ok(Node::Leaf {
            block: block.to_owned(),
            rect: Rect { x, y, w, h },
        })
    }
}
