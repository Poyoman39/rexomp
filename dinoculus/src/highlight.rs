use std::ops::Range;
use std::path::Path;
use std::str::FromStr;

use syntect::easy::HighlightLines;
use syntect::highlighting::{
    Color, ScopeSelectors, Style, StyleModifier, Theme, ThemeItem, ThemeSettings,
};
use syntect::parsing::{SyntaxReference, SyntaxSet};

use crate::diff::{FileDiff, Hunk, LineKind};

const MAX_LINES: usize = 5000;
const MAX_LINE_LENGTH: usize = 2000;
const SCOPE_TOKENS: [(&str, Token); 7] = [
    ("comment, punctuation.definition.comment", Token::Comment),
    (
        "keyword - keyword.operator, storage, entity.name.tag",
        Token::Keyword,
    ),
    ("string, markup.inline.raw", Token::String),
    ("constant, support.constant", Token::Constant),
    (
        "entity.name.function, support.function, variable.function, markup.heading",
        Token::Function,
    ),
    (
        "entity.name.type, entity.name.struct, entity.name.enum, entity.name.trait, \
         entity.name.class, support.type, support.class, entity.other.attribute-name",
        Token::Type,
    ),
    (
        "keyword.operator, support.macro, entity.name.macro, meta.annotation, meta.attribute",
        Token::Operator,
    ),
];

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Token {
    Comment,
    Keyword,
    String,
    Constant,
    Function,
    Type,
    Operator,
}

pub type LineSpans = Vec<(Range<usize>, Token)>;
pub type FileSpans = Vec<Vec<LineSpans>>;

pub struct Highlighter {
    syntaxes: SyntaxSet,
    theme: Theme,
}

impl Highlighter {
    pub fn load() -> Self {
        Self {
            syntaxes: two_face::syntax::extra_newlines(),
            theme: build_theme(),
        }
    }

    pub fn highlight_file(&self, file: &FileDiff) -> Option<FileSpans> {
        let line_count: usize = file.hunks.iter().map(|hunk| hunk.lines.len()).sum();
        let fits = !file.binary
            && (1..=MAX_LINES).contains(&line_count)
            && file
                .hunks
                .iter()
                .flat_map(|hunk| &hunk.lines)
                .all(|line| line.text.len() <= MAX_LINE_LENGTH);
        let syntax = fits.then(|| self.find_syntax(file)).flatten()?;
        file.hunks
            .iter()
            .map(|hunk| self.highlight_hunk(syntax, hunk))
            .collect()
    }

    fn find_syntax(&self, file: &FileDiff) -> Option<&SyntaxReference> {
        let path = Path::new(file.path.as_ref());
        path.extension()
            .or_else(|| path.file_name())
            .and_then(|name| name.to_str())
            .and_then(|name| self.syntaxes.find_syntax_by_extension(name))
            .or_else(|| {
                file.hunks
                    .first()?
                    .lines
                    .iter()
                    .find(|line| line.kind != LineKind::Removed)
                    .and_then(|line| self.syntaxes.find_syntax_by_first_line(&line.text))
            })
    }

    fn highlight_hunk(&self, syntax: &SyntaxReference, hunk: &Hunk) -> Option<Vec<LineSpans>> {
        let new_side = self.highlight_side(syntax, hunk, LineKind::Removed)?;
        let old_side = self.highlight_side(syntax, hunk, LineKind::Added)?;
        Some(
            new_side
                .into_iter()
                .zip(old_side)
                .zip(&hunk.lines)
                .map(|((new, old), line)| {
                    if line.kind == LineKind::Removed {
                        old
                    } else {
                        new
                    }
                })
                .collect(),
        )
    }

    fn highlight_side(
        &self,
        syntax: &SyntaxReference,
        hunk: &Hunk,
        skipped: LineKind,
    ) -> Option<Vec<LineSpans>> {
        let mut side = HighlightLines::new(syntax, &self.theme);
        hunk.lines
            .iter()
            .map(|line| {
                if line.kind == skipped {
                    return Some(Vec::new());
                }
                let text = format!("{}\n", line.text);
                side.highlight_line(&text, &self.syntaxes)
                    .ok()
                    .map(|pieces| collect_spans(&pieces, line.text.len()))
            })
            .collect()
    }
}

fn collect_spans(pieces: &[(Style, &str)], length: usize) -> LineSpans {
    pieces
        .iter()
        .scan(0, |start, (style, piece)| {
            let range = *start..*start + piece.len();
            *start = range.end;
            Some((range, decode_token(style.foreground)))
        })
        .filter(|(range, _)| range.start < length)
        .filter_map(|(range, token)| Some((range.start..range.end.min(length), token?)))
        .collect()
}

fn build_theme() -> Theme {
    Theme {
        settings: ThemeSettings {
            foreground: Some(encode_token(0)),
            ..ThemeSettings::default()
        },
        scopes: SCOPE_TOKENS
            .iter()
            .zip(1..)
            .filter_map(|((selectors, _), code)| {
                ScopeSelectors::from_str(selectors)
                    .ok()
                    .map(|scope| ThemeItem {
                        scope,
                        style: StyleModifier {
                            foreground: Some(encode_token(code)),
                            ..StyleModifier::default()
                        },
                    })
            })
            .collect(),
        ..Theme::default()
    }
}

fn encode_token(code: u8) -> Color {
    Color {
        r: code,
        g: 0,
        b: 0,
        a: 0xff,
    }
}

fn decode_token(color: Color) -> Option<Token> {
    SCOPE_TOKENS
        .get(usize::from(color.r).wrapping_sub(1))
        .map(|(_, token)| *token)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff::parse_diff;

    fn marks_keyword_on_both_sides(path: &str, old: &str, new: &str, keyword: &str) -> bool {
        let text = format!(
            "diff --git a/{path} b/{path}\n--- a/{path}\n+++ b/{path}\n@@ -1,1 +1,1 @@\n-{old}\n+{new}\n"
        );
        Highlighter::load()
            .highlight_file(&parse_diff(&text)[0])
            .is_some_and(|spans| {
                spans[0].len() == 2
                    && spans[0].iter().all(|line| {
                        line.iter().any(|(range, token)| {
                            *range == (0..keyword.len()) && *token == Token::Keyword
                        })
                    })
            })
    }

    #[test]
    fn marks_keywords_on_both_sides() {
        assert!(marks_keyword_on_both_sides(
            "src/lib.rs",
            "fn old() {}",
            "fn new() {}",
            "fn"
        ));
        assert!(marks_keyword_on_both_sides(
            "src/App.tsx",
            "const App = () => <div />;",
            "const App = () => <span />;",
            "const"
        ));
    }

    #[test]
    fn finds_syntaxes_for_web_and_config_files() {
        let highlighter = Highlighter::load();
        let name_syntax = |path: &str| {
            let text = format!("diff --git a/{path} b/{path}\n+++ b/{path}\n@@ -0,0 +1 @@\n+x\n");
            highlighter
                .find_syntax(&parse_diff(&text)[0])
                .map(|syntax| syntax.name.clone())
        };
        assert_eq!(
            ["a.ts", "a.tsx", "Cargo.toml", "a.scss"].map(name_syntax),
            ["TypeScript", "TypeScriptReact", "TOML", "SCSS"].map(|name| Some(name.to_string()))
        );
    }
}
