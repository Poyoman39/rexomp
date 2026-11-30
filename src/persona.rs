use crate::config::Persona;
use std::sync::OnceLock;

const RULES: &str = include_str!("../plugin/personas/rules.md");

const PERSONAS: [(&str, &str); 2] = [
    ("poirot", include_str!("../plugin/personas/poirot.md")),
    ("pistache", include_str!("../plugin/personas/pistache.md")),
];

static SELECTED: OnceLock<Option<String>> = OnceLock::new();

pub fn select(persona: Option<&Persona>) {
    let text = persona
        .and_then(|persona| persona.name.as_deref())
        .and_then(|name| {
            let found = PERSONAS
                .iter()
                .find(|(known, _)| *known == name)
                .map(|(_, character)| format!("{RULES}\n{character}"));
            if found.is_none() {
                eprintln!("rexomp: unknown persona \"{name}\", none used");
            }
            found
        });
    let _ = SELECTED.set(text);
}

pub fn text() -> Option<&'static str> {
    SELECTED.get()?.as_deref()
}
