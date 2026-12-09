use std::num::NonZeroU16;

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use ratatui::buffer::{Buffer, CellDiffOption};
use ratatui::layout::Rect;
use ratatui::style::Color;

const PLACEHOLDER: char = '\u{10EEEE}';
const CHUNK: usize = 4096;
const DIACRITICS: [char; 64] = [
    '\u{305}', '\u{30D}', '\u{30E}', '\u{310}', '\u{312}', '\u{33D}', '\u{33E}', '\u{33F}',
    '\u{346}', '\u{34A}', '\u{34B}', '\u{34C}', '\u{350}', '\u{351}', '\u{352}', '\u{357}',
    '\u{35B}', '\u{363}', '\u{364}', '\u{365}', '\u{366}', '\u{367}', '\u{368}', '\u{369}',
    '\u{36A}', '\u{36B}', '\u{36C}', '\u{36D}', '\u{36E}', '\u{36F}', '\u{483}', '\u{484}',
    '\u{485}', '\u{486}', '\u{487}', '\u{592}', '\u{593}', '\u{594}', '\u{595}', '\u{597}',
    '\u{598}', '\u{599}', '\u{59C}', '\u{59D}', '\u{59E}', '\u{59F}', '\u{5A0}', '\u{5A1}',
    '\u{5A8}', '\u{5A9}', '\u{5AB}', '\u{5AC}', '\u{5AF}', '\u{5C4}', '\u{610}', '\u{611}',
    '\u{612}', '\u{613}', '\u{614}', '\u{615}', '\u{616}', '\u{617}', '\u{657}', '\u{658}',
];

pub fn get_transmission(id: u32, png: &[u8], cols: u16, rows: u16) -> String {
    let encoded = STANDARD.encode(png);
    let chunks: Vec<_> = encoded
        .as_bytes()
        .chunks(CHUNK)
        .map(String::from_utf8_lossy)
        .collect();
    let last = chunks.len().saturating_sub(1);
    let transmission: String = chunks
        .iter()
        .enumerate()
        .map(|(index, chunk)| {
            let more = u8::from(index < last);
            if index == 0 {
                format!("\x1b_Ga=t,f=100,t=d,i={id},q=2,m={more};{chunk}\x1b\\")
            } else {
                format!("\x1b_Gm={more};{chunk}\x1b\\")
            }
        })
        .collect();
    format!("{transmission}\x1b_Ga=p,U=1,i={id},c={cols},r={rows},q=2\x1b\\")
}

pub fn get_deletion(id: u32) -> String {
    format!("\x1b_Ga=d,d=I,i={id},q=2\x1b\\")
}

pub fn draw(buf: &mut Buffer, area: Rect, id: u32) {
    let [_, red, green, blue] = id.to_be_bytes();
    let color = Color::Rgb(red, green, blue);
    area.positions().for_each(|position| {
        let symbol: String = [
            PLACEHOLDER,
            DIACRITICS[usize::from(position.y - area.y)],
            DIACRITICS[usize::from(position.x - area.x)],
        ]
        .iter()
        .collect();
        if let Some(cell) = buf.cell_mut(position) {
            cell.set_symbol(&symbol)
                .set_fg(color)
                .set_diff_option(CellDiffOption::ForcedWidth(NonZeroU16::MIN));
        }
    });
}
