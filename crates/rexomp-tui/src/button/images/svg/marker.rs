use super::rough::{self, Bounds};
use super::{
    BLOCK_COLUMNS, Frame, Label, Pose, draw_glyph, draw_text, format_color, format_hex, get_dimmed,
};
use crate::button::{Face, Look, MUTED, State, WHITE, get_rng, lighten};
use crate::text;

const FONT: &str = "Marker Felt";

pub(super) fn draw(
    face: &Face<'_>,
    look: Look,
    pose: Pose,
    state: State,
    frame: &Frame<'_>,
) -> String {
    let frame = Frame {
        family: FONT,
        ..*frame
    };
    let px = frame.px;
    let mut rng = get_rng(face, pose);
    let rgb = if state.disabled {
        get_dimmed(face.kind.rgb)
    } else {
        face.kind.rgb
    };
    let sink = if pose == Pose::Pressed { px * 1.5 } else { 0.0 };
    let bounds = Bounds {
        left: px * 3.0,
        top: frame.top + sink,
        right: frame.w - px * 3.0,
        bottom: frame.top + frame.height + sink,
    };
    let (passes, density) = match pose {
        Pose::Hover => (2, 1.2),
        Pose::Pressed => (3, 0.8),
        Pose::Rest | Pose::Selected | Pose::Disabled => (1, 1.6),
    };
    let nib = frame.height * 0.2;
    let color = format_hex(rgb);
    let fill: String = (0..passes)
        .map(|_| rough::draw_scribble(&mut rng, bounds.inset(nib * 0.5), nib * density, px))
        .map(|scribble| {
            format!(
                r#"<path d="{scribble}" fill="none" stroke="{color}" stroke-opacity="0.5" stroke-width="{nib:.1}" stroke-linecap="round" stroke-linejoin="round"/>"#
            )
        })
        .collect();
    let edge = format_hex(lighten(rgb, 0.3));
    let outline: String = (0..2)
        .map(|_| rough::draw_outline(&mut rng, bounds, px * 1.2))
        .map(|stroke| {
            format!(
                r#"<path d="{stroke}" fill="none" stroke="{edge}" stroke-opacity="0.85" stroke-width="{width:.1}" stroke-linecap="round"/>"#,
                width = px * 2.0,
            )
        })
        .collect();
    let (ink, key_fill) = if state.disabled {
        (format_color(MUTED), format_color(MUTED))
    } else {
        (format_color(WHITE), format_hex(lighten(rgb, 0.6)))
    };
    let center = frame.center() + sink;
    let key = face.key();
    let cells = text::width(face.label) as f32;
    let group = cells + if look.icons { 2.0 } else { 0.0 };
    let label = if frame.has_label() {
        draw_text(
            &frame,
            &Label {
                text: face.label,
                key: look.icons.then_some(key.as_str()),
                column: BLOCK_COLUMNS
                    + ((frame.get_columns() - BLOCK_COLUMNS - group).max(0.0) / 2.0).floor(),
                y: center,
                weight: 700,
                fill: &ink,
                key_fill: &key_fill,
            },
        )
    } else {
        String::new()
    };
    format!(
        "{fill}{outline}{glyph}{label}",
        glyph = draw_glyph(
            &frame,
            &face.glyph(look),
            (frame.get_seam() / 2.0, center),
            &ink
        ),
    )
}
