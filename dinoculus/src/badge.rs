use gpui::{Div, FontWeight, IntoElement, ParentElement, Styled, div, prelude::*, px, rgb};

pub const BADGE_TEXT: u32 = 0xffffff;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Tag {
    pub name: &'static str,
    pub color: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Badge {
    pub label: Tag,
    pub decoration: Option<Tag>,
}

pub const LABELS: [Tag; 8] = [
    Tag {
        name: "praise",
        color: 0x28a745,
    },
    Tag {
        name: "nitpick",
        color: 0xf59e0b,
    },
    Tag {
        name: "suggestion",
        color: 0x3b82f6,
    },
    Tag {
        name: "todo",
        color: 0xe879f9,
    },
    Tag {
        name: "issue",
        color: 0xef4444,
    },
    Tag {
        name: "question",
        color: 0x8b5cf6,
    },
    Tag {
        name: "thought",
        color: 0x6b7280,
    },
    Tag {
        name: "chore",
        color: 0xf97316,
    },
];

pub const DECORATIONS: [Tag; 3] = [
    Tag {
        name: "non-blocking",
        color: 0x9ca3af,
    },
    Tag {
        name: "blocking",
        color: 0x374151,
    },
    Tag {
        name: "if-minor",
        color: 0x14b8a6,
    },
];

pub fn parse_badge(body: &str) -> Option<(Badge, &str)> {
    let after_open = body.trim_start().strip_prefix("[![")?;
    let label = find_tag(&LABELS, after_open)?;
    let after_label = &after_open[label.name.len()..];
    let (decoration, after_alt) = match after_label.strip_prefix('(') {
        Some(inner) => {
            let decoration = find_tag(&DECORATIONS, inner)?;
            (
                Some(decoration),
                inner[decoration.name.len()..].strip_prefix(')')?,
            )
        }
        None => (None, after_label),
    };
    let (shields, after_shields) = strip_scheme(after_alt.strip_prefix("](")?)?
        .strip_prefix("img.shields.io/badge/")?
        .split_once(')')
        .filter(|(shields, _)| !shields.contains('\n'))?;
    let (_, rest) = strip_scheme(after_shields.strip_prefix("](")?)?
        .strip_prefix("pullpo.io/cc?")?
        .split_once(')')
        .filter(|(link, _)| !link.contains('\n'))?;
    let (path, query) = shields.split_once('?').unwrap_or((shields, ""));
    let path_color = path
        .rsplit_once('-')
        .and_then(|(_, color)| parse_hex_color(color));
    let query_color = query
        .split('&')
        .find_map(|pair| pair.strip_prefix("labelColor="))
        .and_then(parse_hex_color);
    let label_color = decoration
        .map_or(path_color, |_| query_color)
        .unwrap_or(label.color);
    let badge = Badge {
        label: Tag {
            color: label_color,
            ..label
        },
        decoration: decoration.map(|tag| Tag {
            color: path_color.unwrap_or(tag.color),
            ..tag
        }),
    };
    Some((badge, rest.trim_start()))
}

pub fn build_badge_markdown(badge: Badge) -> String {
    let label = badge.label;
    match badge.decoration {
        Some(decoration) => format!(
            "[![{}({})](https://img.shields.io/badge/{}-{}-{:06X}?labelColor={:06X})](https://pullpo.io/cc?l={}&d={}) ",
            label.name,
            decoration.name,
            escape_shields_text(label.name),
            escape_shields_text(decoration.name),
            decoration.color,
            label.color,
            label.name,
            decoration.name,
        ),
        None => format!(
            "[![{}](https://img.shields.io/badge/{}-{:06X})](https://pullpo.io/cc?l={}) ",
            label.name,
            escape_shields_text(label.name),
            label.color,
            label.name,
        ),
    }
}

pub fn render_comment_body(body: &str, container: Div) -> Div {
    match parse_badge(body) {
        Some((badge, rest)) => container
            .flex()
            .items_start()
            .gap_1p5()
            .child(render_badge(badge))
            .child(div().flex_1().min_w_0().child(rest.to_string())),
        None => container.child(body.to_string()),
    }
}

fn render_badge(badge: Badge) -> impl IntoElement {
    div()
        .flex_none()
        .flex()
        .text_size(px(10.))
        .line_height(px(16.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(rgb(BADGE_TEXT))
        .child(render_badge_segment(badge.label).map(|segment| {
            if badge.decoration.is_some() {
                segment.rounded_l_full()
            } else {
                segment.rounded_full()
            }
        }))
        .children(
            badge
                .decoration
                .map(|decoration| render_badge_segment(decoration).rounded_r_full()),
        )
}

fn render_badge_segment(tag: Tag) -> Div {
    div().px_1p5().bg(rgb(tag.color)).child(tag.name)
}

fn find_tag(tags: &[Tag], text: &str) -> Option<Tag> {
    tags.iter().find(|tag| text.starts_with(tag.name)).copied()
}

fn strip_scheme(url: &str) -> Option<&str> {
    url.strip_prefix("https://")
        .or_else(|| url.strip_prefix("http://"))
}

fn parse_hex_color(text: &str) -> Option<u32> {
    Some(text)
        .filter(|color| color.len() == 6 && color.bytes().all(|byte| byte.is_ascii_hexdigit()))
        .and_then(|color| u32::from_str_radix(color, 16).ok())
}

fn escape_shields_text(text: &str) -> String {
    text.replace('-', "--").replace('_', "__")
}

#[cfg(test)]
mod tests {
    use super::*;

    const DECORATED: &str = "[![suggestion(non-blocking)](https://img.shields.io/badge/suggestion-non--blocking-9CA3AF?labelColor=3B82F6)](https://pullpo.io/cc?l=suggestion&d=non-blocking) ";
    const PLAIN: &str =
        "[![praise](https://img.shields.io/badge/praise-28A745)](https://pullpo.io/cc?l=praise) ";

    #[test]
    fn builds_pullpo_markdown() {
        let suggestion = Badge {
            label: LABELS[2],
            decoration: Some(DECORATIONS[0]),
        };
        let praise = Badge {
            label: LABELS[0],
            decoration: None,
        };
        assert_eq!(build_badge_markdown(suggestion), DECORATED);
        assert_eq!(build_badge_markdown(praise), PLAIN);
    }

    #[test]
    fn parses_badge_colors_and_rest() {
        let custom = "  [![issue(blocking)](http://img.shields.io/badge/issue-blocking-123456?labelColor=ABCDEF)](https://pullpo.io/cc?l=issue&d=blocking)  fix this";
        assert_eq!(
            parse_badge(custom),
            Some((
                Badge {
                    label: Tag {
                        name: "issue",
                        color: 0xabcdef,
                    },
                    decoration: Some(Tag {
                        name: "blocking",
                        color: 0x123456,
                    }),
                },
                "fix this",
            ))
        );
        let fallback = "[![praise](https://img.shields.io/badge/praise-green)](https://pullpo.io/cc?l=praise) nice";
        assert_eq!(
            parse_badge(fallback),
            Some((
                Badge {
                    label: LABELS[0],
                    decoration: None,
                },
                "nice",
            ))
        );
        assert_eq!(
            parse_badge(&format!("{DECORATED}ok")).map(|(_, rest)| rest),
            Some("ok")
        );
        assert_eq!(
            parse_badge(
                "[![unknown](https://img.shields.io/badge/unknown-000000)](https://pullpo.io/cc?l=unknown) hi"
            ),
            None
        );
        assert_eq!(
            parse_badge(
                "text [![praise](https://img.shields.io/badge/praise-28A745)](https://pullpo.io/cc?l=praise)"
            ),
            None
        );
    }
}
