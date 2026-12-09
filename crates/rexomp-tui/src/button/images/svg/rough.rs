use fastrand::Rng;

#[derive(Clone, Copy)]
pub(super) struct Bounds {
    pub(super) left: f32,
    pub(super) top: f32,
    pub(super) right: f32,
    pub(super) bottom: f32,
}

impl Bounds {
    pub(super) fn inset(self, amount: f32) -> Bounds {
        Bounds {
            left: self.left + amount,
            top: self.top + amount,
            right: self.right - amount,
            bottom: self.bottom - amount,
        }
    }
}

pub(super) fn draw_outline(rng: &mut Rng, bounds: Bounds, roughness: f32) -> String {
    let Bounds {
        left,
        top,
        right,
        bottom,
    } = bounds;
    let over = roughness * 1.5;
    [
        ((left - over, top), (right + over, top)),
        ((right, top - over), (right, bottom + over)),
        ((right + over, bottom), (left - over, bottom)),
        ((left, bottom + over), (left, top - over)),
    ]
    .into_iter()
    .map(|(from, to)| draw_stroke(rng, from, to, roughness))
    .collect()
}

pub(super) fn draw_scribble(rng: &mut Rng, bounds: Bounds, gap: f32, roughness: f32) -> String {
    let slant = (bounds.bottom - bounds.top) * 0.3;
    let count = ((bounds.right - bounds.left) / gap * 2.0).ceil() as usize;
    (0..=count)
        .map(|index| {
            let x = bounds.left + index as f32 * gap / 2.0;
            if index % 2 == 0 {
                (x - slant, bounds.bottom)
            } else {
                (x + slant, bounds.top)
            }
        })
        .map(|(x, y)| {
            (
                (x + get_jitter(rng, roughness)).clamp(bounds.left, bounds.right),
                y + get_jitter(rng, roughness),
            )
        })
        .enumerate()
        .map(|(index, (x, y))| format!("{}{x:.1} {y:.1}", if index == 0 { "M" } else { "L" }))
        .collect()
}

fn draw_stroke(
    rng: &mut Rng,
    (x1, y1): (f32, f32),
    (x2, y2): (f32, f32),
    roughness: f32,
) -> String {
    let length = (x2 - x1).hypot(y2 - y1).max(1.0);
    let normal = ((y1 - y2) / length, (x2 - x1) / length);
    let bow = get_jitter(rng, roughness * 1.5);
    let start = (
        x1 + get_jitter(rng, roughness * 0.5),
        y1 + get_jitter(rng, roughness * 0.5),
    );
    let end = (
        x2 + get_jitter(rng, roughness * 0.5),
        y2 + get_jitter(rng, roughness * 0.5),
    );
    let bends = (
        bow + get_jitter(rng, roughness * 0.4),
        bow + get_jitter(rng, roughness * 0.4),
    );
    let first = get_control(rng, (start, end), normal, 0.3, bends.0);
    let second = get_control(rng, (start, end), normal, 0.7, bends.1);
    format!(
        "M{:.1} {:.1}C{:.1} {:.1} {:.1} {:.1} {:.1} {:.1}",
        start.0, start.1, first.0, first.1, second.0, second.1, end.0, end.1
    )
}

fn get_control(
    rng: &mut Rng,
    (start, end): ((f32, f32), (f32, f32)),
    normal: (f32, f32),
    along: f32,
    bend: f32,
) -> (f32, f32) {
    let t = along + get_jitter(rng, 0.05);
    (
        start.0 + (end.0 - start.0) * t + normal.0 * bend,
        start.1 + (end.1 - start.1) * t + normal.1 * bend,
    )
}

fn get_jitter(rng: &mut Rng, amount: f32) -> f32 {
    (rng.f32() * 2.0 - 1.0) * amount
}
