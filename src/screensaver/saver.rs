use super::holiday::{self, Holiday};
use super::sprite::{CHOMP, CRESCENT, ECLIPS, Pose, SLEEP, WALK, WIDTH};
use ratatui::buffer::Buffer;
use ratatui::style::{Color, Style};

const TEXT: (u8, u8, u8) = (216, 216, 216);
const NIGHT: f32 = 0.3;

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Letter,
    Float,
}

struct Particle {
    x: f32,
    y: f32,
    vx: f32,
    vy: f32,
    gravity: f32,
    symbol: String,
    color: Color,
    ttl: u16,
    kind: Kind,
}

impl Particle {
    fn advanced(self) -> Particle {
        let vy = self.vy + self.gravity;
        Particle {
            x: self.x + self.vx,
            y: self.y + vy,
            vy,
            ttl: self.ttl.saturating_sub(1),
            ..self
        }
    }
}

#[derive(Clone, Copy)]
enum Phase {
    Dusk(u16),
    Feast(u16),
    Tired,
    Asleep(u16),
    Nibble(u8),
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Walk,
    Chomp,
    Sleep,
}

#[derive(Clone, Copy, PartialEq)]
pub enum Scene {
    Chase,
    Duel,
    Nap,
    Moon,
}

struct Rival {
    x: i32,
    y: i32,
    right: bool,
    frame: usize,
    speech: Option<&'static str>,
}

pub struct Saver {
    width: u16,
    height: u16,
    tick: u32,
    eaten: Vec<bool>,
    particles: Vec<Particle>,
    pile: Vec<Vec<(String, Color)>>,
    seed: u32,
    x: i32,
    y: i32,
    dx: i32,
    dy: i32,
    right: bool,
    look: Look,
    phase: Phase,
    dim: f32,
    snores: u32,
    speech: Option<(&'static str, u16)>,
    eclips: Option<i32>,
    holiday: Option<Holiday>,
    scene: Option<Scene>,
    rival: Option<Rival>,
}

const CREAM: Color = Color::Rgb(255, 246, 220);

fn draw_speech(buffer: &mut Buffer, text: &str, x: i32, y: i32) {
    let (width, height) = (buffer.area.width, buffer.area.height);
    let characters = text.chars().collect::<Vec<_>>();
    let lines = characters
        .chunks(usize::from(width).max(1))
        .map(|chunk| chunk.iter().collect::<String>())
        .collect::<Vec<_>>();
    let top = (y / 2 - i32::try_from(lines.len()).unwrap_or(0)).max(0);
    lines.iter().enumerate().for_each(|(row, line)| {
        let length = i32::try_from(line.chars().count()).unwrap_or(0);
        let column = (x + WIDTH / 2).min(i32::from(width) - length).max(0);
        let row = i32::try_from(row).map(|row| top + row);
        if let (Ok(x), Ok(Ok(y))) = (u16::try_from(column), row.map(u16::try_from))
            && x < width
            && y < height
        {
            buffer.set_string(
                x,
                y,
                line,
                Style::new().fg(Color::Rgb(181, 189, 104)).bold(),
            );
        }
    });
}

fn rgb(color: Color) -> (u8, u8, u8) {
    match color {
        Color::Rgb(red, green, blue) => (red, green, blue),
        Color::Yellow | Color::LightYellow => (240, 198, 116),
        Color::Green | Color::LightGreen => (181, 189, 104),
        Color::Red | Color::LightRed => (204, 102, 102),
        Color::Cyan | Color::LightCyan => (138, 190, 183),
        Color::Magenta | Color::LightMagenta => (178, 148, 187),
        Color::DarkGray => (120, 124, 134),
        _ => TEXT,
    }
}

fn scaled(color: Color, factor: f32) -> Color {
    let (red, green, blue) = rgb(color);
    let scale = |channel: u8| (f32::from(channel) * factor) as u8;
    Color::Rgb(scale(red), scale(green), scale(blue))
}

fn is_word(character: char) -> bool {
    character.is_alphanumeric() || "()[]{}-+_.,:;'/#@!?=<>".contains(character)
}

fn is_staged(scene: Option<Scene>) -> bool {
    matches!(scene, Some(Scene::Chase | Scene::Duel | Scene::Nap))
}

fn to_f32(value: i32) -> f32 {
    f32::from(i16::try_from(value).unwrap_or(0))
}

fn eclips_pose(x: i32, y: i32, right: bool, frame: usize) -> Pose {
    Pose {
        rows: &ECLIPS[frame],
        flip: !right,
        x,
        y,
        hat: &[],
        ground: &[],
        body: Color::Rgb(176, 190, 214),
    }
}

fn mound(width: u16) -> Vec<Vec<(String, Color)>> {
    let center = i32::from(width) / 2;
    let letters = "pistachejavamooncat".chars().collect::<Vec<_>>();
    let colors = [
        Color::Rgb(TEXT.0, TEXT.1, TEXT.2),
        Color::Rgb(240, 198, 116),
        Color::Rgb(138, 190, 183),
    ];
    (0..i32::from(width))
        .map(|column| {
            (0..4 - (column - center).abs() / 3)
                .map(|level| {
                    let index = usize::try_from(column * 7 + level * 3).unwrap_or(0);
                    (
                        letters[index % letters.len()].to_string(),
                        colors[index % colors.len()],
                    )
                })
                .collect()
        })
        .collect()
}

impl Saver {
    pub fn new(width: u16, height: u16, seed: u32, scene: Option<Scene>) -> Saver {
        Saver {
            width,
            height,
            tick: 0,
            eaten: vec![false; usize::from(width) * usize::from(height)],
            particles: Vec::new(),
            pile: if scene == Some(Scene::Nap) {
                mound(width)
            } else {
                vec![Vec::new(); usize::from(width)]
            },
            seed: seed | 1,
            x: -WIDTH,
            y: 2,
            dx: 1,
            dy: 1,
            right: true,
            look: Look::Walk,
            phase: Phase::Dusk(40),
            dim: if is_staged(scene) { NIGHT } else { 1.0 },
            snores: 0,
            speech: None,
            eclips: None,
            holiday: holiday::get_today(),
            scene,
            rival: None,
        }
    }

    pub fn fits(&self, buffer: &Buffer) -> bool {
        (buffer.area.width, buffer.area.height) == (self.width, self.height)
    }

    fn staged(&self) -> bool {
        is_staged(self.scene)
    }

    fn frame(&self) -> usize {
        usize::try_from(self.tick / 2 % 2).unwrap_or(0)
    }

    fn moment(&self, period: i32) -> i32 {
        i32::try_from(self.tick).map_or(0, |tick| tick % period.max(1))
    }

    fn bottom(&self) -> i32 {
        (2 * i32::from(self.height) - 16).max(2)
    }

    fn random(&mut self, below: u32) -> u32 {
        self.seed ^= self.seed << 13;
        self.seed ^= self.seed >> 17;
        self.seed ^= self.seed << 5;
        self.seed % below.max(1)
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.random(1000) as f32 / 1000.0
    }

    fn index(&self, x: i32, y: i32) -> Option<usize> {
        let (width, height) = (i32::from(self.width), i32::from(self.height));
        ((0..width).contains(&x) && (0..height).contains(&y))
            .then(|| usize::try_from(y * width + x).ok())
            .flatten()
    }

    fn pose(&self) -> Pose {
        Pose {
            rows: match self.look {
                Look::Walk => &WALK[self.frame()],
                Look::Chomp => &CHOMP,
                Look::Sleep => &SLEEP,
            },
            flip: !self.right,
            x: self.x,
            y: self.y,
            hat: self.holiday.map_or(&[], Holiday::to_hat),
            ground: self.holiday.map_or(&[], Holiday::to_ground),
            body: CREAM,
        }
    }

    fn solid(&self, screen: &Buffer, x: i32, y: i32) -> bool {
        y >= 1
            && self.index(x, y).is_some_and(|index| !self.eaten[index])
            && u16::try_from(x)
                .ok()
                .zip(u16::try_from(y).ok())
                .is_some_and(|position| screen[position].symbol().chars().any(is_word))
    }

    fn sprinkle(&mut self) {
        let (symbol, colors, drift): (&str, &[Color], f32) = match self.holiday {
            Some(Holiday::Christmas) => ("*", &[Color::Rgb(160, 164, 172)], 0.0),
            Some(Holiday::NewYear) => (
                "▪",
                &[
                    Color::Rgb(230, 120, 190),
                    Color::Rgb(240, 210, 90),
                    Color::Rgb(90, 170, 240),
                    Color::Rgb(90, 200, 150),
                    Color::Rgb(214, 72, 72),
                ],
                0.08,
            ),
            _ => return,
        };
        if self.random(6) != 0 {
            return;
        }
        let x = self.between(0.0, f32::from(self.width));
        let vx = self.between(-drift, drift);
        let vy = self.between(0.12, 0.25);
        let pick = self.random(u32::try_from(colors.len()).unwrap_or(1));
        let color = usize::try_from(pick)
            .ok()
            .and_then(|index| colors.get(index).copied())
            .unwrap_or(Color::White);
        self.particles.push(Particle {
            x,
            y: 0.0,
            vx,
            vy,
            gravity: 0.0,
            symbol: symbol.to_owned(),
            color,
            ttl: u16::MAX,
            kind: Kind::Float,
        });
    }

    fn float(&mut self, x: f32, y: f32, symbol: &str, color: Color, ttl: u16) {
        self.particles.push(Particle {
            x,
            y,
            vx: -0.12,
            vy: -0.16,
            gravity: 0.0,
            symbol: symbol.to_owned(),
            color,
            ttl,
            kind: Kind::Float,
        });
    }

    fn fall(&mut self, x: i32, y: i32, symbol: String, color: Color, velocity: (f32, f32)) {
        self.particles.push(Particle {
            x: x as f32,
            y: y as f32,
            vx: velocity.0,
            vy: velocity.1,
            gravity: 0.22,
            symbol,
            color,
            ttl: u16::MAX,
            kind: Kind::Letter,
        });
    }

    fn settle_particles(&mut self) {
        let (width, height) = (f32::from(self.width), f32::from(self.height));
        let moved: Vec<Particle> = self
            .particles
            .drain(..)
            .map(Particle::advanced)
            .map(|particle| {
                if particle.kind == Kind::Letter && !(0.0..=width - 1.0).contains(&particle.x) {
                    Particle {
                        x: particle.x.clamp(0.0, width - 1.0),
                        vx: -particle.vx * 0.5,
                        ..particle
                    }
                } else {
                    particle
                }
            })
            .collect();
        let (landed, flying): (Vec<Particle>, Vec<Particle>) =
            moved.into_iter().partition(|particle| {
                particle.kind == Kind::Letter
                    && particle.vy > 0.0
                    && self
                        .pile
                        .get(particle.x.round() as usize)
                        .is_some_and(|column| particle.y >= height - 1.0 - column.len() as f32)
            });
        self.particles = flying
            .into_iter()
            .filter(|particle| {
                particle.kind == Kind::Letter
                    || (particle.ttl > 0 && particle.y > -1.0 && particle.y < height)
            })
            .collect();
        let limit = usize::from(self.height).saturating_sub(2);
        landed.into_iter().for_each(|particle| {
            if let Some(column) = self.pile.get_mut(particle.x.round() as usize)
                && column.len() < limit
            {
                column.push((particle.symbol, particle.color));
            }
        });
    }

    pub fn step(&mut self, screen: &Buffer) {
        self.tick += 1;
        self.speech = self
            .speech
            .and_then(|(text, left)| left.checked_sub(1).map(|left| (text, left)));
        self.eclips = self.eclips.map(|x| x - 1).filter(|&x| x > -WIDTH);
        self.settle_particles();
        self.sprinkle();
        if !self.staged() {
            self.phase = match self.phase {
                Phase::Dusk(left) => self.dusk(left),
                Phase::Feast(left) => self.feast(screen, left),
                Phase::Tired => self.tired(),
                Phase::Asleep(left) => self.asleep(left),
                Phase::Nibble(left) => self.nibble(left),
            };
        }
        self.rival = self.scene.map(|scene| match scene {
            Scene::Chase => self.chase(),
            Scene::Duel => self.duel(),
            Scene::Nap => self.nap(),
            Scene::Moon => self.moon(),
        });
    }

    fn dusk(&mut self, left: u16) -> Phase {
        self.dim = (self.dim - (1.0 - NIGHT) / 40.0).max(NIGHT);
        if left == 0 {
            self.x = -WIDTH;
            self.speech = Some(("Pistaaache!", 40));
            self.eclips =
                (self.random(10) == 0 && self.scene.is_none()).then_some(i32::from(self.width));
            Phase::Feast(360)
        } else {
            Phase::Dusk(left - 1)
        }
    }

    fn feast(&mut self, screen: &Buffer, left: u16) -> Phase {
        let (width, height) = (i32::from(self.width), i32::from(self.height));
        self.look = Look::Walk;
        self.x += self.dx;
        self.y += self.dy;
        if self.x + WIDTH > width || (self.x < 0 && self.dx < 0) {
            self.dx = -self.dx;
            self.x = self.x.clamp(-WIDTH, (width - WIDTH).max(0));
        }
        if self.y + 16 > 2 * height || self.y < 2 {
            self.dy = -self.dy;
            self.y = self.y.clamp(2, (2 * height - 16).max(2));
        }
        self.right = self.dx > 0;
        let covered = self.pose().covered();
        (self.x.max(0)..(self.x + WIDTH).min(width)).for_each(|column| {
            let lowest = covered
                .iter()
                .filter(|cell| cell.0 == column)
                .map(|cell| cell.1)
                .max();
            let index = usize::try_from(column).unwrap_or(0);
            let stack = self.pile[index].len() as i32;
            if lowest.is_some_and(|lowest| stack > 0 && lowest >= height - stack)
                && let Some((symbol, color)) = self.pile[index].pop()
            {
                let velocity = (self.between(-1.0, 1.0), self.between(-2.0, -1.2));
                self.fall(column, height - stack, symbol, color, velocity);
            }
        });
        let loose: Vec<(i32, i32)> = covered
            .into_iter()
            .filter(|&(x, y)| self.solid(screen, x, y))
            .collect();
        if !loose.is_empty() && self.speech.is_none() && self.random(30) == 0 {
            self.speech = Some(("Croc-croc!", 20));
        }
        loose.into_iter().for_each(|(x, y)| {
            if let Some(index) = self.index(x, y) {
                self.eaten[index] = true;
            }
            let cell = &screen[(x as u16, y as u16)];
            let color = if cell.fg == Color::Reset {
                Color::Rgb(TEXT.0, TEXT.1, TEXT.2)
            } else {
                cell.fg
            };
            let symbol = cell.symbol().to_owned();
            let drift = self.between(-0.25, 0.25);
            self.fall(x, y, symbol, color, (drift, 0.0));
        });
        if left == 0 {
            Phase::Tired
        } else {
            Phase::Feast(left - 1)
        }
    }

    fn stack(&self, x: i32) -> (usize, usize) {
        let heights = (x..x + WIDTH)
            .filter_map(|column| self.pile.get(usize::try_from(column).ok()?))
            .map(Vec::len);
        (heights.clone().sum(), heights.max().unwrap_or(0))
    }

    fn bed(&self) -> (i32, i32) {
        let (width, height) = (i32::from(self.width), i32::from(self.height));
        let x = (0..=(width - WIDTH).max(0))
            .max_by_key(|&x| self.stack(x).0)
            .unwrap_or(0);
        let top = i32::try_from(self.stack(x).1).unwrap_or(0);
        (x, (2 * (height - top) - 16).max(2))
    }

    fn tired(&mut self) -> Phase {
        let (x, y) = self.bed();
        if (self.x, self.y) == (x, y)
            && self
                .particles
                .iter()
                .all(|particle| particle.kind != Kind::Letter)
        {
            self.right = true;
            return Phase::Asleep(90);
        }
        self.look = Look::Walk;
        if x != self.x {
            self.right = x > self.x;
            self.x += (x - self.x).signum();
        }
        self.y += (y - self.y).clamp(-2, 2);
        Phase::Tired
    }

    fn asleep(&mut self, left: u16) -> Phase {
        self.look = Look::Sleep;
        self.snore();
        if left == 0 {
            Phase::Nibble(8)
        } else {
            Phase::Asleep(left - 1)
        }
    }

    fn snore(&mut self) {
        if self.tick.is_multiple_of(9) {
            self.snores += 1;
            let symbol = if self.snores.is_multiple_of(3) {
                "Z"
            } else {
                "z"
            };
            let (x, y) = ((self.x + 15) as f32, (self.y / 2 + 4) as f32);
            self.float(x, y, symbol, Color::Rgb(170, 160, 235), 26);
        }
    }

    fn nibble(&mut self, left: u8) -> Phase {
        self.look = if left % 4 < 2 {
            Look::Chomp
        } else {
            Look::Walk
        };
        if left > 0 {
            return Phase::Nibble(left - 1);
        }
        let mouth = self.x + 16;
        let nearest = (0..self.pile.len())
            .filter(|&column| !self.pile[column].is_empty())
            .min_by_key(|&column| (column as i32 - mouth).abs());
        if let Some(column) = nearest
            && let Some((_, color)) = self.pile[column].pop()
        {
            let y = f32::from(self.height) - 1.0 - self.pile[column].len() as f32;
            self.float(column as f32, y, "·", color, 12);
        }
        let rest = 60 + u16::try_from(self.random(60)).unwrap_or(0);
        self.right = true;
        Phase::Asleep(rest)
    }

    fn chase(&mut self) -> Rival {
        let stop = i32::from(self.width) - WIDTH - 2;
        let gap = WIDTH + 8;
        let run = (stop + WIDTH) / 2;
        let roar = run + 36;
        let flee = roar + (stop - gap + WIDTH) / 3 + 1;
        let moment = self.moment(flee + 12);
        let roaring = (run..roar).contains(&moment);
        self.x = (2 * moment - WIDTH).min(stop);
        self.y = self.bottom();
        self.right = moment < run;
        self.look = if roaring { Look::Chomp } else { Look::Walk };
        self.speech = roaring.then_some(("Piii-RAWR!", 0));
        Rival {
            x: if moment < roar {
                self.x - gap
            } else {
                stop - gap - 3 * (moment - roar)
            },
            y: self.y,
            right: moment < roar,
            frame: if roaring { 0 } else { self.frame() },
            speech: None,
        }
    }

    fn duel(&mut self) -> Rival {
        let center = i32::from(self.width) / 2;
        let pistache_turn = self.tick / 30 % 2 == 1;
        self.x = center - WIDTH - 3 + i32::from(pistache_turn);
        self.y = self.bottom();
        self.right = true;
        self.look = if pistache_turn && (self.tick / 3).is_multiple_of(2) {
            Look::Chomp
        } else {
            Look::Walk
        };
        self.speech = pistache_turn.then_some(("Grrr-ommit!", 0));
        Rival {
            x: center + 3 - i32::from(!pistache_turn),
            y: self.y,
            right: false,
            frame: self.frame(),
            speech: (!pistache_turn).then_some("Java is better!"),
        }
    }

    fn nap(&mut self) -> Rival {
        let width = i32::from(self.width);
        let target = width / 2 + 11;
        let steal = 2 * (width - target) + 8;
        let flee = (width - target) / 2 + WIDTH / 2 + 2;
        let moment = self.moment(steal + flee + 10);
        if moment == 0 {
            self.pile = mound(self.width);
        }
        (self.x, self.y) = self.bed();
        self.right = true;
        self.look = if moment < steal {
            Look::Sleep
        } else {
            Look::Walk
        };
        if moment < steal {
            self.snore();
        }
        if moment == steal {
            self.steal(target, flee);
        }
        self.speech = (steal..steal + 40)
            .contains(&moment)
            .then_some(("Hey! My letter!", 0));
        Rival {
            x: if moment < steal {
                (width - moment / 2).max(target)
            } else {
                target + 2 * (moment - steal)
            },
            y: self.bottom(),
            right: moment >= steal,
            frame: if moment < steal {
                usize::try_from(self.tick / 4 % 2).unwrap_or(0)
            } else {
                self.frame()
            },
            speech: None,
        }
    }

    fn steal(&mut self, target: i32, flee: i32) {
        let column = usize::try_from(target - 1).unwrap_or(0);
        if let Some((symbol, color)) = self.pile.get_mut(column).and_then(Vec::pop) {
            self.particles.push(Particle {
                x: to_f32(target + 16),
                y: to_f32((self.bottom() + 6) / 2),
                vx: 2.0,
                vy: 0.0,
                gravity: 0.0,
                symbol,
                color,
                ttl: u16::try_from(flee).unwrap_or(0),
                kind: Kind::Float,
            });
        }
    }

    fn moon(&self) -> Rival {
        let lines = ["Java is better!", "Hmph. Show-off.", "Save me a letter!"];
        Rival {
            x: (i32::from(self.width) - WIDTH - 8).max(4),
            y: 4,
            right: false,
            frame: 0,
            speech: usize::try_from(self.tick / 100 % 3)
                .ok()
                .and_then(|index| lines.get(index).copied())
                .filter(|_| self.tick / 50 % 2 == 1),
        }
    }

    pub fn draw(&self, buffer: &mut Buffer) {
        let (width, height) = (self.width, self.height);
        (0..height)
            .flat_map(|y| (0..width).map(move |x| (x, y)))
            .for_each(|(x, y)| {
                let eaten = self.eaten[usize::from(y) * usize::from(width) + usize::from(x)];
                let cell = &mut buffer[(x, y)];
                if eaten {
                    cell.reset();
                } else {
                    cell.fg = scaled(cell.fg, self.dim);
                    if cell.bg != Color::Reset {
                        cell.bg = scaled(cell.bg, self.dim);
                    }
                }
            });
        self.pile.iter().enumerate().for_each(|(x, column)| {
            column
                .iter()
                .enumerate()
                .for_each(|(level, (symbol, color))| {
                    if let (Ok(x), Ok(level)) = (u16::try_from(x), u16::try_from(level))
                        && level < height
                    {
                        let cell = &mut buffer[(x, height - 1 - level)];
                        cell.reset();
                        cell.set_symbol(symbol)
                            .set_fg(scaled(*color, self.dim.max(0.6)));
                    }
                });
        });
        self.particles.iter().for_each(|particle| {
            let (x, y) = (particle.x.round() as i32, particle.y.round() as i32);
            if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y))
                && x < width
                && y < height
            {
                let cell = &mut buffer[(x, y)];
                cell.reset();
                cell.set_symbol(&particle.symbol).set_fg(particle.color);
            }
        });
        if self.staged() || !matches!(self.phase, Phase::Dusk(_)) {
            self.pose().draw(buffer);
        }
        if let Some(x) = self.eclips {
            let bottom = self.bottom();
            eclips_pose(x, bottom, false, self.frame()).draw(buffer);
            draw_speech(buffer, "Java is better!", x, bottom);
        }
        if let Some(rival) = &self.rival {
            if self.scene == Some(Scene::Moon) {
                Pose {
                    rows: &CRESCENT,
                    flip: false,
                    x: rival.x - 4,
                    y: rival.y + 15,
                    hat: &[],
                    ground: &[],
                    body: Color::Rgb(240, 198, 116),
                }
                .draw(buffer);
            }
            eclips_pose(rival.x, rival.y, rival.right, rival.frame).draw(buffer);
            if let Some(text) = rival.speech {
                draw_speech(buffer, text, rival.x, rival.y);
            }
        }
        if let Some((text, _)) = self.speech {
            draw_speech(buffer, text, self.x, self.y);
        }
    }
}
