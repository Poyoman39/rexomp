//! Exact-width text (§17.4): display widths through `unicode-width`, every line padded or cut to
//! exactly its width with `…`, and control characters stripped from all external text.

use ratatui::buffer::Buffer;
use ratatui::style::Style;
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

/// External text made safe to draw: control and escape characters removed, tabs as a space.
pub fn clean(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            // An ANSI sequence: ESC [ … final byte, dropped whole.
            '\u{1b}' => {
                if chars.peek() == Some(&'[') {
                    chars.next();
                    for next in chars.by_ref() {
                        if ('@'..='~').contains(&next) {
                            break;
                        }
                    }
                }
            }
            '\t' | '\n' | '\r' => out.push(' '),
            c if c.is_control() => {}
            c => out.push(c),
        }
    }
    out
}

pub fn width(text: &str) -> usize {
    UnicodeWidthStr::width(text)
}

/// `text` cut to at most `max` columns, ending with `…` when cut.
pub fn cut(text: &str, max: usize) -> String {
    if width(text) <= max {
        return text.to_owned();
    }
    if max == 0 {
        return String::new();
    }
    let mut out = String::new();
    let mut used = 0;
    for c in text.chars() {
        let w = UnicodeWidthChar::width(c).unwrap_or(0);
        if used + w > max - 1 {
            break;
        }
        out.push(c);
        used += w;
    }
    out.push('…');
    out
}

/// `text` cut or padded to exactly `columns`.
pub fn fit(text: &str, columns: usize, right: bool) -> String {
    let cut = cut(text, columns);
    let pad = " ".repeat(columns.saturating_sub(width(&cut)));
    if right {
        format!("{pad}{cut}")
    } else {
        format!("{cut}{pad}")
    }
}

/// One line being built from styled spans, written to a buffer at exactly its width.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Line {
    pub spans: Vec<(String, Style)>,
}

impl Line {
    pub fn new() -> Line {
        Line::default()
    }

    pub fn push(&mut self, text: impl Into<String>, style: Style) -> &mut Line {
        let text = text.into();
        if !text.is_empty() {
            self.spans.push((text, style));
        }
        self
    }

    pub fn width(&self) -> usize {
        self.spans.iter().map(|(text, _)| width(text)).sum()
    }

    pub fn plain(&self) -> String {
        self.spans.iter().map(|(text, _)| text.as_str()).collect()
    }

    pub fn fit(&self, columns: usize, right: bool, fill: Style) -> Line {
        let spans: Vec<(String, Style)> = if self.width() <= columns {
            self.spans.clone()
        } else {
            self.spans
                .iter()
                .scan(0usize, |used, (text, style)| {
                    let room = columns.saturating_sub(*used);
                    *used += width(text);
                    (room > 0).then(|| {
                        if *used < columns {
                            (text.clone(), *style)
                        } else {
                            (cut(&format!("{text}…"), room), *style)
                        }
                    })
                })
                .collect()
        };
        let shown: usize = spans.iter().map(|(text, _)| width(text)).sum();
        let padding = (shown < columns).then(|| (" ".repeat(columns - shown), fill));
        Line {
            spans: if right {
                padding.into_iter().chain(spans).collect()
            } else {
                spans.into_iter().chain(padding).collect()
            },
        }
    }

    /// Writes the line at `(x, y)`, cut with `…` or padded with `fill` to exactly `columns`.
    pub fn draw(&self, buf: &mut Buffer, x: u16, y: u16, columns: u16, fill: Style) {
        let columns = usize::from(columns);
        let total = self.width();
        let mut used = 0;
        let mut col = x;
        for (i, (text, style)) in self.spans.iter().enumerate() {
            let room = columns.saturating_sub(used);
            if room == 0 {
                break;
            }
            let last_visible = total > columns && used + width(text) >= columns;
            let shown = if last_visible || (i + 1 == self.spans.len() && width(text) > room) {
                cut(text, room)
            } else {
                text.clone()
            };
            for c in shown.chars() {
                let w = UnicodeWidthChar::width(c).unwrap_or(0);
                if w == 0 {
                    continue;
                }
                if let Some(cell) = buf.cell_mut((col, y)) {
                    cell.set_char(c).set_style(*style);
                }
                // A wide character's second cell stays blank, as ratatui expects.
                for extra in 1..w {
                    if let Some(cell) = buf.cell_mut((col + extra as u16, y)) {
                        cell.set_symbol("").set_style(*style);
                    }
                }
                col += w as u16;
                used += w;
            }
            if last_visible {
                break;
            }
        }
        while used < columns {
            if let Some(cell) = buf.cell_mut((col, y)) {
                cell.set_char(' ').set_style(fill);
            }
            col += 1;
            used += 1;
        }
    }
}

/// A buffer as plain text, one line per row: snapshots and `dashboard render`.
pub fn plain(buf: &Buffer) -> String {
    let area = buf.area;
    let mut out = String::new();
    for y in area.y..area.y + area.height {
        let mut line = String::new();
        for x in area.x..area.x + area.width {
            if let Some(cell) = buf.cell((x, y)) {
                line.push_str(cell.symbol());
            }
        }
        out.push_str(line.trim_end());
        out.push('\n');
    }
    out
}

/// A buffer with its colors as ANSI escapes, for a terminal (`dashboard demo buttons`).
pub fn ansi(buf: &Buffer) -> String {
    use ratatui::style::{Color, Modifier};
    let color = |color: Color, fg: bool| -> String {
        let base = if fg { 30 } else { 40 };
        match color {
            Color::Rgb(r, g, b) => format!("{};2;{r};{g};{b}", base + 8),
            Color::Black => base.to_string(),
            Color::Red => (base + 1).to_string(),
            Color::Green => (base + 2).to_string(),
            Color::Yellow => (base + 3).to_string(),
            Color::Blue => (base + 4).to_string(),
            Color::Magenta => (base + 5).to_string(),
            Color::Cyan => (base + 6).to_string(),
            Color::Gray | Color::White => (base + 7).to_string(),
            Color::DarkGray => (base + 60).to_string(),
            Color::LightRed => (base + 61).to_string(),
            Color::LightGreen => (base + 62).to_string(),
            Color::LightYellow => (base + 63).to_string(),
            Color::LightBlue => (base + 64).to_string(),
            Color::LightMagenta => (base + 65).to_string(),
            Color::LightCyan => (base + 66).to_string(),
            _ => (base + 9).to_string(),
        }
    };
    let area = buf.area;
    let mut out = String::new();
    for y in area.y..area.y + area.height {
        let mut last = None;
        for x in area.x..area.x + area.width {
            let Some(cell) = buf.cell((x, y)) else {
                continue;
            };
            let style = (cell.fg, cell.bg, cell.modifier);
            if last != Some(style) {
                let mut codes = vec!["0".to_owned(), color(cell.fg, true), color(cell.bg, false)];
                for (flag, code) in [
                    (Modifier::BOLD, "1"),
                    (Modifier::DIM, "2"),
                    (Modifier::UNDERLINED, "4"),
                    (Modifier::REVERSED, "7"),
                ] {
                    if cell.modifier.contains(flag) {
                        codes.push(code.to_owned());
                    }
                }
                out.push_str(&format!("\u{1b}[{}m", codes.join(";")));
                last = Some(style);
            }
            out.push_str(cell.symbol());
        }
        out.push_str("\u{1b}[0m\n");
    }
    out
}

#[cfg(test)]
mod tests {
    use ratatui::buffer::Buffer;
    use ratatui::layout::Rect;
    use ratatui::style::Style;

    use super::{Line, clean, cut, fit, width};

    #[test]
    fn strips_controls_and_ansi_and_cuts_by_display_width() {
        assert_eq!(clean("a\u{1b}[31mred\u{1b}[0m\tb\u{7}"), "ared b");
        assert_eq!(width("日本"), 4);
        assert_eq!(cut("日本語テキスト", 5), "日本…");
        assert_eq!(cut("abc", 3), "abc");
        assert_eq!(fit("ab", 4, true), "  ab");
        assert_eq!(fit("abcdef", 4, false), "abc…");
    }

    #[test]
    fn a_line_fills_exactly_its_width() {
        let mut buf = Buffer::empty(Rect::new(0, 0, 8, 2));
        let mut line = Line::new();
        line.push("日本", Style::default())
            .push(" overflow", Style::default());
        line.draw(&mut buf, 0, 0, 8, Style::default());
        Line::new()
            .push("ok", Style::default())
            .draw(&mut buf, 0, 1, 8, Style::default());
        assert_eq!(super::plain(&buf), "日本 ov…\nok\n");
    }
}
