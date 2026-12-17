use std::{
    env::consts::{ARCH, OS},
    io::IsTerminal,
};

const ART: &str = include_str!(concat!(env!("OUT_DIR"), "/release-art.ans"));
const GAP: &str = "   ";
const RESET: &str = "\x1b[0m";

type Rgb = (u8, u8, u8);

pub fn print_details() {
    print!("{}", render(ART, std::io::stdout().is_terminal()));
}

fn render(art: &str, terminal: bool) -> String {
    if !terminal {
        return String::new();
    }
    let rows: Vec<&str> = art.lines().collect();
    let info = build_info(&find_palette(art));
    let padding = " ".repeat(rows.first().map_or(0, |row| measure_width(row)));
    let gap = if rows.is_empty() {
        String::new()
    } else {
        format!("{RESET}{GAP}")
    };
    let offset = rows.len().saturating_sub(info.len()) / 2;
    (0..rows.len().max(info.len()))
        .map(|index| {
            let left = rows.get(index).copied().unwrap_or(padding.as_str());
            let right = index
                .checked_sub(offset)
                .and_then(|line| info.get(line))
                .map_or("", String::as_str);
            format!("{left}{gap}{right}{RESET}\n")
        })
        .collect()
}

fn build_info(palette: &[Rgb]) -> Vec<String> {
    let key_style = palette
        .iter()
        .find(|color| !is_neutral(color))
        .map_or("\x1b[1m".to_owned(), |(r, g, b)| {
            format!("\x1b[1;38;2;{r};{g};{b}m")
        });
    let strip = palette
        .iter()
        .map(|(r, g, b)| format!("\x1b[38;2;{r};{g};{b}m███"))
        .collect::<String>();
    [
        ("Version", Some(env!("CARGO_PKG_VERSION").to_owned())),
        ("Release", Some(env!("REXOMP_RELEASE_NAME").to_owned())),
        ("Target", Some(format!("{ARCH}-{OS}"))),
        (
            "Binary",
            std::env::current_exe()
                .ok()
                .map(|path| path.display().to_string()),
        ),
        ("Homepage", Some(env!("CARGO_PKG_REPOSITORY").to_owned())),
    ]
    .into_iter()
    .filter_map(|(key, value)| value.map(|value| format!("{key_style}{key}{RESET}: {value}")))
    .chain(
        (!palette.is_empty())
            .then(|| [String::new(), strip])
            .into_iter()
            .flatten(),
    )
    .collect()
}

fn find_palette(art: &str) -> Vec<Rgb> {
    let colors: Vec<Rgb> = art
        .split('\x1b')
        .filter_map(|segment| segment.strip_prefix('[')?.split_once('m'))
        .flat_map(|(params, _)| {
            params
                .split(';')
                .collect::<Vec<_>>()
                .windows(5)
                .filter_map(|window| match window {
                    ["38" | "48", "2", r, g, b] => {
                        Some((r.parse().ok()?, g.parse().ok()?, b.parse().ok()?))
                    }
                    _ => None,
                })
                .collect::<Vec<_>>()
        })
        .collect();
    colors
        .iter()
        .enumerate()
        .filter(|(index, color)| !colors[..*index].contains(color))
        .map(|(_, color)| *color)
        .take(8)
        .collect()
}

fn is_neutral(&(r, g, b): &Rgb) -> bool {
    r.max(g).max(b) < 80 || r.min(g).min(b) > 230
}

fn measure_width(row: &str) -> usize {
    row.split('\x1b')
        .enumerate()
        .map(|(index, segment)| match index {
            0 => segment,
            _ => segment.split_once('m').map_or("", |(_, text)| text),
        })
        .map(|text| text.chars().count())
        .sum()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROW: &str = "\x1b[38;2;20;20;30m▀\x1b[48;2;200;40;40m▀▀\x1b[0m";

    #[test]
    fn piped_output_has_no_details() {
        assert_eq!(render(ROW, false), "");
    }

    #[test]
    fn no_art_prints_info_alone() {
        let output = render("", true);
        let lines: Vec<&str> = output.lines().collect();
        assert_eq!(lines.len(), 5);
        assert!(lines[0].starts_with("\x1b[1mVersion"));
        assert!(lines.iter().all(|line| !line.starts_with(' ')));
    }

    #[test]
    fn art_puts_centered_info_on_the_right() {
        let art = vec![ROW; 11].join("\n");
        let output = render(&art, true);
        let lines: Vec<&str> = output.lines().collect();
        assert_eq!(lines.len(), 11);
        assert!(lines.iter().all(|line| line.starts_with(ROW)));
        assert_eq!(lines[1], format!("{ROW}{RESET}{GAP}{RESET}"));
        assert!(lines[2].starts_with(&format!(
            "{ROW}{RESET}{GAP}\x1b[1;38;2;200;40;40mVersion{RESET}: "
        )));
        assert!(lines[8].contains("\x1b[38;2;20;20;30m███\x1b[38;2;200;40;40m███"));
        assert_eq!(measure_width(ROW), 3);
    }
}
