use crate::Result;

#[derive(Clone, Copy, PartialEq)]
pub enum Origin {
    Notion,
    Github,
}

#[derive(Clone)]
pub struct Issue {
    pub id: String,
    pub title: String,
    pub url: String,
    pub source: Origin,
}

pub trait PanelSource {
    type Item;
    fn get_heading(&self) -> String;
    fn list(&self) -> Result<Vec<Self::Item>>;
}
