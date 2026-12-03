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
    fade: Option<u16>,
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
    Throw(u8),
    Center,
}

#[derive(Clone, Copy, PartialEq)]
enum Look {
    Walk,
    Chomp,
    Sleep,
}

const PISTACHE_LINES: [&str; 7] = [
    "Hey! My letter!",
    "Piii-RAWR!",
    "Grrr-ommit!",
    "Go back to your moon!",
    "Java? Ew.",
    "Thief! Merge conflict!",
    "I saw that, moon cat!",
];

const ECLIPS_LINES: [&str; 5] = [
    "Java is better!",
    "Hmph. Show-off.",
    "Save me a letter!",
    "Mine now. Like a Java bean.",
    "Shhh...",
];

struct Rival {
    x: i32,
    y: i32,
    right: bool,
    frame: usize,
}

struct Trip {
    reach: i32,
    steal: i32,
    arrive: i32,
    end: i32,
}

pub struct Saver {
    width: u16,
    height: u16,
    tick: u32,
    eaten: Vec<bool>,
    particles: Vec<Particle>,
    pile: Vec<Vec<(String, Color)>>,
    seed: u32,
    crumbs: u32,
    linked: bool,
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
    holiday: Option<Holiday>,
    lullaby: Option<u32>,
    rival: Option<Rival>,
    taunt: Option<(&'static str, u16)>,
    loot: Option<(String, Color)>,
    pistache_line: usize,
    eclips_line: usize,
    stomach: Vec<(String, Color)>,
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

fn travel(from: i32, to: i32, elapsed: i32) -> i32 {
    from + (to - from).signum() * elapsed.clamp(0, (to - from).abs())
}

fn put(buffer: &mut Buffer, x: i32, y: i32, symbol: &str, color: Color) {
    if let (Ok(x), Ok(y)) = (u16::try_from(x), u16::try_from(y))
        && x < buffer.area.width
        && y < buffer.area.height
    {
        let cell = &mut buffer[(x, y)];
        cell.reset();
        cell.set_symbol(symbol).set_fg(color);
    }
}

fn roll(state: &mut u32, below: u32) -> u32 {
    *state ^= *state << 13;
    *state ^= *state >> 17;
    *state ^= *state << 5;
    *state % below.max(1)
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

const MOUND_LETTERS: &str = "pistachejavamooncat";

const MOUND_COLORS: [Color; 3] = [
    Color::Rgb(TEXT.0, TEXT.1, TEXT.2),
    Color::Rgb(240, 198, 116),
    Color::Rgb(138, 190, 183),
];

fn to_mound_letter(index: usize) -> (String, Color) {
    let letters = MOUND_LETTERS.as_bytes();
    (
        char::from(letters[index % letters.len()]).to_string(),
        MOUND_COLORS[index % MOUND_COLORS.len()],
    )
}

fn mound(width: u16) -> Vec<Vec<(String, Color)>> {
    let center = i32::from(width) / 2;
    (0..i32::from(width))
        .map(|column| {
            (0..4 - (column - center).abs() / 3)
                .map(|level| to_mound_letter(usize::try_from(column * 7 + level * 3).unwrap_or(0)))
                .collect()
        })
        .collect()
}

impl Saver {
    pub fn new(width: u16, height: u16, seed: u32) -> Saver {
        Saver {
            width,
            height,
            tick: 0,
            eaten: vec![false; usize::from(width) * usize::from(height)],
            particles: Vec::new(),
            pile: vec![Vec::new(); usize::from(width)],
            seed: seed | 1,
            crumbs: seed.rotate_left(16) | 1,
            linked: false,
            x: -WIDTH,
            y: 2,
            dx: 1,
            dy: 1,
            right: true,
            look: Look::Walk,
            phase: Phase::Dusk(40),
            dim: 1.0,
            snores: 0,
            speech: None,
            holiday: holiday::get_today(),
            lullaby: None,
            rival: None,
            taunt: None,
            loot: None,
            pistache_line: 0,
            eclips_line: 0,
            stomach: Vec::new(),
        }
    }

    pub fn linked(self) -> Saver {
        Saver {
            linked: true,
            ..self
        }
    }

    pub fn get_tick(&self) -> u32 {
        self.tick
    }

    pub fn fits(&self, buffer: &Buffer) -> bool {
        (buffer.area.width, buffer.area.height) == (self.width, self.height)
    }

    fn frame(&self) -> usize {
        usize::try_from(self.tick / 2 % 2).unwrap_or(0)
    }

    fn moment(&self, start: u32, period: i32) -> i32 {
        i32::try_from(self.tick - start).map_or(0, |elapsed| elapsed % period.max(1))
    }

    fn bottom(&self) -> i32 {
        (2 * i32::from(self.height) - 16).max(2)
    }

    fn home(&self) -> (i32, i32) {
        (i32::from(self.width) / 2 + 10, 4)
    }

    fn prize(&self) -> i32 {
        i32::from(self.width) / 2 + 9
    }

    fn home_rival(&self) -> Rival {
        let (x, y) = self.home();
        Rival {
            x,
            y,
            right: false,
            frame: 0,
        }
    }

    fn reset(&mut self) {
        self.pile = mound(self.width);
        self.loot = None;
    }

    fn pistache_says(&mut self) {
        self.speech = Some((
            PISTACHE_LINES[self.pistache_line % PISTACHE_LINES.len()],
            30,
        ));
        self.pistache_line += 1;
    }

    fn eclips_says(&mut self) {
        self.taunt = Some((ECLIPS_LINES[self.eclips_line % ECLIPS_LINES.len()], 30));
        self.eclips_line += 1;
    }

    fn random(&mut self, below: u32) -> u32 {
        roll(&mut self.seed, below)
    }

    fn between(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.random(1000) as f32 / 1000.0
    }

    fn roll_screen(&mut self, below: u32) -> u32 {
        if self.linked {
            roll(&mut self.crumbs, below)
        } else {
            self.random(below)
        }
    }

    fn between_screen(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.roll_screen(1000) as f32 / 1000.0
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
            fade: None,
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
            fade: None,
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
            fade: None,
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
        self.taunt = self
            .taunt
            .and_then(|(text, left)| left.checked_sub(1).map(|left| (text, left)));
        self.settle_particles();
        self.sprinkle();
        if self.lullaby.is_none() {
            self.phase = match self.phase {
                Phase::Dusk(left) => self.dusk(left),
                Phase::Feast(left) => self.feast(screen, left),
                Phase::Tired => self.tired(),
                Phase::Asleep(left) => self.asleep(left),
                Phase::Nibble(left) => self.nibble(left),
                Phase::Throw(left) => self.throw(left),
                Phase::Center => self.center(),
            };
        }
        self.rival = self.lullaby.map(|start| self.serenade(start));
    }

    fn dusk(&mut self, left: u16) -> Phase {
        self.dim = (self.dim - (1.0 - NIGHT) / 40.0).max(NIGHT);
        if left == 0 {
            self.x = -WIDTH;
            self.speech = Some(("Pistaaache!", 40));
            if self.random(10) == 0 {
                self.lullaby = Some(self.tick);
                self.pile = mound(self.width);
            }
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
        if !loose.is_empty() && self.speech.is_none() && self.roll_screen(30) == 0 {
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
            if self.linked {
                self.stomach.push((symbol.clone(), color));
                self.burst(x, y, symbol, color);
            } else {
                let drift = self.between(-0.25, 0.25);
                self.fall(x, y, symbol, color, (drift, 0.0));
            }
        });
        if left == 0 && self.linked {
            Phase::Center
        } else if left == 0 {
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
        self.walk_to((x, y));
        Phase::Tired
    }

    fn walk_to(&mut self, (x, y): (i32, i32)) {
        self.look = Look::Walk;
        if x != self.x {
            self.right = x > self.x;
            self.x += (x - self.x).signum();
        }
        self.y += (y - self.y).clamp(-2, 2);
    }

    fn center(&mut self) -> Phase {
        let target = (i32::from(self.width) / 2 - WIDTH / 2, self.bottom());
        if (self.x, self.y) == target {
            Phase::Throw(49)
        } else {
            self.walk_to(target);
            Phase::Center
        }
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

    fn throw(&mut self, left: u8) -> Phase {
        self.look = if left % 4 < 2 {
            Look::Chomp
        } else {
            Look::Walk
        };
        let mouth = self.x + WIDTH / 2;
        (0..2).for_each(|turn| {
            let velocity = (self.between(-1.0, 1.0), self.between(-2.0, -1.2));
            let index = usize::from(left) * 2 + turn;
            let (symbol, color) = self
                .stomach
                .get(index % self.stomach.len().max(1))
                .cloned()
                .unwrap_or_else(|| to_mound_letter(index));
            self.fall(mouth, self.y / 2 + 2, symbol, color, velocity);
        });
        left.checked_sub(1).map_or(Phase::Tired, Phase::Throw)
    }

    fn burst(&mut self, x: i32, y: i32, symbol: String, color: Color) {
        let angle = self.between_screen(0.0, std::f32::consts::TAU);
        let speed = self.between_screen(0.4, 1.2);
        let ttl = 12 + u16::try_from(self.roll_screen(7)).unwrap_or(0);
        self.particles.push(Particle {
            x: to_f32(x),
            y: to_f32(y),
            vx: 2.0 * speed * angle.cos(),
            vy: speed * angle.sin() - 0.4,
            gravity: 0.08,
            symbol,
            color,
            ttl,
            fade: Some(ttl),
            kind: Kind::Float,
        });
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

    fn trip(&self, column: i32) -> Trip {
        let (home_x, home_y) = self.home();
        let reach = (column + 1 - home_x)
            .abs()
            .max((self.bottom() - home_y).abs());
        let steal = 2 * reach + 8;
        let arrive = steal + reach;
        Trip {
            reach,
            steal,
            arrive,
            end: arrive + 70,
        }
    }

    fn theft(&mut self, moment: i32, column: i32) -> Rival {
        let trip = self.trip(column);
        let (home_x, home_y) = self.home();
        let bottom = self.bottom();
        if moment == trip.steal {
            self.loot = self
                .pile
                .get_mut(usize::try_from(column).unwrap_or(0))
                .and_then(Vec::pop);
            self.pistache_says();
        }
        if moment == trip.arrive {
            self.eclips_says();
        }
        let awake = (trip.steal..trip.arrive + 30).contains(&moment);
        (self.x, self.y) = self.bed();
        self.right = home_x >= self.x;
        self.look = if awake { Look::Walk } else { Look::Sleep };
        if !awake {
            self.snore();
        }
        let faces_left = column + 1 + WIDTH <= i32::from(self.width);
        let ground = if faces_left {
            column + 1
        } else {
            column - WIDTH
        };
        let climb = moment - trip.steal;
        let (x, y) = if climb < 0 {
            (
                travel(home_x, ground, moment / 2),
                travel(home_y, bottom, moment / 2),
            )
        } else {
            (travel(ground, home_x, climb), travel(bottom, home_y, climb))
        };
        Rival {
            x,
            y,
            right: if climb < 0 {
                !faces_left
            } else {
                climb < trip.reach && home_x > ground
            },
            frame: if (0..2 * trip.reach).contains(&moment) {
                usize::try_from(self.tick / 4 % 2).unwrap_or(0)
            } else if (0..trip.reach).contains(&climb) {
                self.frame()
            } else {
                0
            },
        }
    }

    fn serenade(&mut self, start: u32) -> Rival {
        let column = self.prize();
        let moment = self.moment(start, 130 + self.trip(column).end);
        if moment == 0 {
            self.reset();
        }
        if moment < 130 {
            self.lull(moment);
            self.home_rival()
        } else {
            self.theft(moment - 130, column)
        }
    }

    fn lull(&mut self, moment: i32) {
        (self.x, self.y) = self.bed();
        self.right = true;
        self.look = if moment < 90 { Look::Walk } else { Look::Sleep };
        if moment >= 90 {
            self.snore();
        }
        if moment < 120 && moment % 30 == 0 {
            self.taunt = Some(("Shhh...", 30));
        }
        if moment < 120 && moment % 6 == 0 {
            self.note();
        }
    }

    fn note(&mut self) {
        let (x, y) = self.home();
        let symbol = if self.tick.is_multiple_of(12) {
            "♫"
        } else {
            "♪"
        };
        self.particles.push(Particle {
            x: to_f32(x),
            y: to_f32(y / 2 + 3),
            vx: -0.35,
            vy: 0.12,
            gravity: 0.0,
            symbol: symbol.to_owned(),
            color: Color::Rgb(170, 160, 235),
            ttl: 40,
            fade: None,
            kind: Kind::Float,
        });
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
                let color = particle.fade.map_or(particle.color, |life| {
                    scaled(particle.color, f32::from(particle.ttl) / f32::from(life))
                });
                cell.set_symbol(&particle.symbol).set_fg(color);
            }
        });
        if self.lullaby.is_some() || !matches!(self.phase, Phase::Dusk(_)) {
            self.pose().draw(buffer);
        }
        if let Some(rival) = &self.rival {
            let (home_x, home_y) = self.home();
            Pose {
                rows: &CRESCENT,
                flip: false,
                x: home_x - 4,
                y: home_y + 15,
                hat: &[],
                ground: &[],
                body: Color::Rgb(240, 198, 116),
            }
            .draw(buffer);
            eclips_pose(rival.x, rival.y, rival.right, rival.frame).draw(buffer);
            if let Some((symbol, color)) = &self.loot {
                let x = rival.x + if rival.right { WIDTH } else { -1 };
                put(buffer, x, (rival.y + 6) / 2, symbol, *color);
            }
            if let Some((text, _)) = self.taunt {
                draw_speech(buffer, text, rival.x, rival.y);
            }
        }
        if let Some((text, _)) = self.speech {
            draw_speech(buffer, text, self.x, self.y);
        }
    }
}
