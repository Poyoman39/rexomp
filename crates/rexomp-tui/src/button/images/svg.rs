mod marker;
mod rough;

use ratatui::style::{Color, Modifier};

use crate::button::{
    ButtonStyle, Face, Look, MUTED, Size, State, WHITE, WHITE_RGB, darken, get_body, get_segment,
    key_color, label_style, lighten, mix,
};
use crate::text;

const ADVANCE: f32 = 0.6;
const SLATE: (u8, u8, u8) = (78, 80, 88);
const FOCUS: &str = "#56c4dc";
const BLOCK_COLUMNS: f32 = 3.0;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) enum Pose {
    Rest,
    Hover,
    Pressed,
    Selected,
    Disabled,
}

pub(crate) struct Canvas {
    pub cell: (u16, u16),
    pub scale: u16,
    pub cols: u16,
    pub size: Size,
}

#[derive(Clone, Copy)]
struct Frame<'a> {
    cw: f32,
    w: f32,
    top: f32,
    height: f32,
    px: f32,
    family: &'a str,
    size: Size,
}

impl Frame<'_> {
    fn center(&self) -> f32 {
        self.top + self.height / 2.0
    }

    fn has_label(&self) -> bool {
        self.size != Size::Icon
    }

    fn get_seam(&self) -> f32 {
        if self.has_label() {
            self.cw * BLOCK_COLUMNS
        } else {
            self.w
        }
    }

    fn get_columns(&self) -> f32 {
        self.w / self.cw
    }

    fn get_outline(&self, inset: f32) -> String {
        format!(
            r#"x="{inset:.2}" y="{y:.2}" width="{width:.2}" height="{height:.2}" rx="{radius:.2}""#,
            y = self.top,
            width = self.w - 2.0 * inset,
            height = self.height,
            radius = self.height * 0.3,
        )
    }
}

struct Label<'a> {
    text: &'a str,
    key: Option<&'a str>,
    column: f32,
    y: f32,
    weight: u16,
    fill: &'a str,
    key_fill: &'a str,
}

pub(crate) fn draw(
    style: ButtonStyle,
    face: &Face<'_>,
    look: Look,
    pose: Pose,
    canvas: &Canvas,
    family: &str,
) -> String {
    let px = f32::from(canvas.scale);
    let (cell_w, cell_h) = (f32::from(canvas.cell.0) * px, f32::from(canvas.cell.1) * px);
    let (top, height) = match canvas.size {
        Size::Full => (cell_h * 0.5, cell_h * 2.0),
        Size::Compact | Size::Icon => (px, cell_h - 2.0 * px),
    };
    let frame = Frame {
        cw: cell_w,
        w: f32::from(canvas.cols) * cell_w,
        top,
        height,
        px,
        family,
        size: canvas.size,
    };
    let state = get_state(pose);
    let body = match style {
        ButtonStyle::TwoTone => draw_block(face, look, pose, state, &frame),
        ButtonStyle::LeftBar => draw_soft(face, look, pose, state, &frame, true),
        ButtonStyle::Outline => draw_soft(face, look, pose, state, &frame, false),
        ButtonStyle::Marker => marker::draw(face, look, pose, state, &frame),
    };
    let ring = if pose == Pose::Selected {
        format!(
            r#"<rect {shape} fill="none" stroke="{FOCUS}" stroke-width="{px}"/>"#,
            shape = frame.get_outline(px * 0.5),
        )
    } else {
        String::new()
    };
    format!(
        r#"<svg xmlns="http://www.w3.org/2000/svg" width="{w:.0}" height="{h:.0}" viewBox="0 0 {w:.0} {h:.0}">{body}{ring}</svg>"#,
        w = frame.w,
        h = f32::from(canvas.size.rows()) * cell_h,
    )
}

fn get_state(pose: Pose) -> State {
    State {
        hover: matches!(pose, Pose::Hover | Pose::Pressed),
        selected: pose == Pose::Selected,
        pressed: pose == Pose::Pressed,
        disabled: pose == Pose::Disabled,
    }
}

fn draw_text(frame: &Frame<'_>, label: &Label<'_>) -> String {
    let cells = text::width(label.text) as f32;
    let key = label.key.map_or_else(String::new, |key| {
        format!(
            r#"<text x="{x:.1}" y="{y:.1}" text-anchor="middle" font-weight="700" fill="{fill}">{key}</text>"#,
            x = (label.column + cells + 1.5) * frame.cw,
            y = label.y,
            fill = label.key_fill,
            key = escape(key),
        )
    });
    format!(
        r#"<g font-family="'{family}'" font-size="{size:.2}" dominant-baseline="central"><text x="{x:.1}" y="{y:.1}" font-weight="{weight}" fill="{fill}" textLength="{length:.1}" lengthAdjust="spacingAndGlyphs">{text}</text>{key}</g>"#,
        family = frame.family,
        size = frame.cw / ADVANCE,
        x = label.column * frame.cw,
        y = label.y,
        weight = label.weight,
        fill = label.fill,
        length = cells * frame.cw,
        text = escape(label.text),
    )
}

fn draw_glyph(frame: &Frame<'_>, glyph: &str, (x, y): (f32, f32), fill: &str) -> String {
    format!(
        r#"<text x="{x:.1}" y="{y:.1}" text-anchor="middle" dominant-baseline="central" font-family="'Symbols Nerd Font', '{family}'" font-size="{size:.2}" font-weight="700" fill="{fill}">{glyph}</text>"#,
        family = frame.family,
        size = (frame.cw / ADVANCE).min(frame.height),
        glyph = escape(glyph),
    )
}

fn get_offset(pose: Pose, frame: &Frame<'_>) -> f32 {
    if pose == Pose::Pressed { frame.px } else { 0.0 }
}

fn draw_block(face: &Face<'_>, look: Look, pose: Pose, state: State, frame: &Frame<'_>) -> String {
    let segment = to_rgb(get_segment(face, state));
    let block = match pose {
        Pose::Disabled => get_dimmed(face.kind.rgb),
        Pose::Hover => lighten(segment, 0.12),
        Pose::Rest | Pose::Pressed | Pose::Selected => segment,
    };
    let ink = format_color(if state.disabled { MUTED } else { WHITE });
    let seam = frame.get_seam();
    let center = frame.center() + get_offset(pose, frame);
    let shape = frame.get_outline(frame.px * 0.5);
    let key = face.key();
    let cells = text::width(face.label) as f32;
    let group = cells + if look.icons { 2.0 } else { 0.0 };
    let column =
        BLOCK_COLUMNS + ((frame.get_columns() - BLOCK_COLUMNS - group).max(0.0) / 2.0).floor();
    let text = if frame.has_label() {
        draw_text(
            frame,
            &Label {
                text: face.label,
                key: look.icons.then_some(key.as_str()),
                column,
                y: center,
                weight: 700,
                fill: &ink,
                key_fill: &format_color(key_color(face, state)),
            },
        )
    } else {
        String::new()
    };
    format!(
        r##"<defs><clipPath id="shape"><rect {shape}/></clipPath></defs><g clip-path="url(#shape)"><rect x="0" y="0" width="{w:.1}" height="{h:.1}" fill="{body}"/><rect x="0" y="0" width="{seam:.1}" height="{h:.1}" fill="{block}"/></g><rect {shape} fill="none" stroke="#ffffff" stroke-opacity="0.1" stroke-width="{px}"/>{glyph}{text}"##,
        w = frame.w,
        h = frame.top * 2.0 + frame.height,
        px = frame.px,
        body = format_color(get_body(state)),
        block = format_hex(block),
        glyph = draw_glyph(frame, &face.glyph(look), (seam / 2.0, center), &ink),
    )
}

fn draw_soft(
    face: &Face<'_>,
    look: Look,
    pose: Pose,
    state: State,
    frame: &Frame<'_>,
    bar: bool,
) -> String {
    let rgb = if state.disabled {
        get_dimmed(face.kind.rgb)
    } else {
        face.kind.rgb
    };
    let shape = frame.get_outline(frame.px * 0.75);
    let (outline, width, fill) = match pose {
        Pose::Hover => (0.95, 1.5, 0.0),
        Pose::Pressed => (0.7, 1.5, 0.16),
        Pose::Rest | Pose::Selected | Pose::Disabled => (0.4, 1.0, 0.0),
    };
    let color = format_hex(lighten(rgb, 0.25));
    let glow = if pose == Pose::Hover {
        format!(
            r#"<defs><filter id="glow" x="-10%" y="-60%" width="120%" height="220%"><feGaussianBlur stdDeviation="{blur:.2}"/></filter></defs><rect {shape} fill="none" stroke="{glow_color}" stroke-opacity="0.7" stroke-width="{glow_width}" filter="url(#glow)"/>"#,
            blur = 2.0 * frame.px,
            glow_color = format_hex(lighten(rgb, 0.3)),
            glow_width = 3.0 * frame.px,
        )
    } else {
        String::new()
    };
    let stripe = if bar {
        format!(
            r#"<defs><clipPath id="bar"><rect {shape}/></clipPath></defs><rect x="0" y="{top:.1}" width="{width:.1}" height="{height:.1}" fill="{fill}" clip-path="url(#bar)"/>"#,
            top = frame.top,
            width = frame.cw * 0.5,
            height = frame.height,
            fill = format_hex(rgb),
        )
    } else {
        String::new()
    };
    let label = label_style(state);
    let ink = format_color(label.fg.unwrap_or(WHITE));
    let center = frame.center() + get_offset(pose, frame);
    let content = if frame.has_label() {
        let key = face.key();
        let cells = text::width(face.label) as f32;
        draw_text(
            frame,
            &Label {
                text: face.label,
                key: Some(&key),
                column: ((frame.get_columns() - cells - 2.0).max(0.0) / 2.0).floor(),
                y: center,
                weight: if label.add_modifier.contains(Modifier::BOLD) {
                    700
                } else {
                    400
                },
                fill: &ink,
                key_fill: &format_color(key_color(face, state)),
            },
        )
    } else {
        draw_glyph(frame, &face.glyph(look), (frame.w / 2.0, center), &ink)
    };
    format!(
        r#"{glow}<rect {shape} fill="{color}" fill-opacity="{fill}" stroke="{color}" stroke-opacity="{outline}" stroke-width="{stroke}"/>{stripe}{content}"#,
        stroke = width * frame.px,
    )
}

fn escape(text: &str) -> String {
    text.chars()
        .map(|c| match c {
            '&' => "&amp;".to_owned(),
            '<' => "&lt;".to_owned(),
            '>' => "&gt;".to_owned(),
            '"' => "&quot;".to_owned(),
            other => other.to_string(),
        })
        .collect()
}

fn to_rgb(color: Color) -> (u8, u8, u8) {
    match color {
        Color::Rgb(red, green, blue) => (red, green, blue),
        _ => WHITE_RGB,
    }
}

fn get_dimmed(rgb: (u8, u8, u8)) -> (u8, u8, u8) {
    darken(mix(rgb, SLATE, 0.7), 0.15)
}

fn format_color(color: Color) -> String {
    format_hex(to_rgb(color))
}

fn format_hex((red, green, blue): (u8, u8, u8)) -> String {
    format!("#{red:02x}{green:02x}{blue:02x}")
}
