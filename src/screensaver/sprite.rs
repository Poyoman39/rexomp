use ratatui::buffer::Buffer;
use ratatui::style::{Color, Modifier};

pub type Sprite = [&'static str; 16];

pub const WIDTH: i32 = 17;

pub const WALK: [Sprite; 2] = [
    [
        ".........######..",
        "........#########",
        "........###o#####",
        "........#######.#",
        "........#####....",
        "........######.#.",
        "........########.",
        ".........#####...",
        "....############.",
        "..##############.",
        ".######...###.#..",
        "##..###...###..#.",
        "#....##....##....",
        ".....##....###...",
        ".....##.....###..",
        "....###......##..",
    ],
    [
        ".........######..",
        "........#########",
        "........###o#####",
        "........#######.#",
        "........#####....",
        "........######.#.",
        "........########.",
        ".........#####...",
        "....############.",
        "..##############.",
        ".######...###.#..",
        "##..###...###..#.",
        "#.....##..##.....",
        "......##..##.....",
        ".....##....##....",
        "....###....###...",
    ],
];

pub const CHOMP: Sprite = [
    ".........######..",
    "........#########",
    "........###o#####",
    "........#######..",
    "........####.....",
    "........###......",
    "........####.#.#.",
    ".........#######.",
    "....############.",
    "..##############.",
    ".######...###.#..",
    "##..###...###..#.",
    "#....##....##....",
    ".....##....###...",
    ".....##.....###..",
    "....###......##..",
];

pub const SLEEP: Sprite = [
    ".................",
    ".................",
    ".................",
    ".................",
    ".................",
    ".................",
    ".................",
    ".................",
    ".................",
    ".................",
    "...........#####.",
    "....######.##o###",
    "..###########.###",
    ".###############.",
    "##.#############.",
    "#..##..##...####.",
];

pub type Mini = [&'static str; 8];

pub const MINI_STAND: Mini = [
    ".....####",
    ".....#o##",
    ".....####",
    "...###.#.",
    ".######..",
    "##.####..",
    "....#.#..",
    "...##.##.",
];

pub const MINI_CHOMP: Mini = [
    ".....####",
    ".....#o##",
    ".....##..",
    "...######",
    ".######..",
    "##.####..",
    "....#.#..",
    "...##.##.",
];

pub const MINI_SLEEP: Mini = [
    ".........",
    ".........",
    ".........",
    ".........",
    "......###",
    "..####o##",
    ".########",
    "##.##.##.",
];

const EYE: Color = Color::Rgb(26, 24, 46);
const MOON: Color = Color::Rgb(240, 198, 116);

pub const ECLIPS: [Sprite; 2] = [
    [
        "............#...#",
        "............##.##",
        "............#####",
        "..##........##c##",
        ".#..........###o#",
        ".#..........#####",
        "..#..........###.",
        "...#........####.",
        "....###########..",
        "....###########..",
        "....##########...",
        "....#.#.....#.#..",
        "....#.#.....#.#..",
        "....#.#.....#.#..",
        "....#.#.....#.#..",
        "...##.##...##.##.",
    ],
    [
        "............#...#",
        "............##.##",
        "............#####",
        "..##........##c##",
        ".#..........###o#",
        ".#..........#####",
        "..#..........###.",
        "...#........####.",
        "....###########..",
        "....###########..",
        "....##########...",
        "....#.#.....#.#..",
        "...#...#...#...#.",
        "...#...#...#...#.",
        "..#.....#.#.....#",
        ".##.....##.....##",
    ],
];

pub const CRESCENT: [&str; 6] = [
    "##......................##",
    ".###..................###.",
    "..#####............#####..",
    "...####################...",
    ".....################.....",
    "........##########........",
];

pub fn pixel(rows: &[&str], flip: bool, column: i32, row: i32) -> Option<u8> {
    let width = rows.first().map_or(0, |first| first.len());
    let column = usize::try_from(if flip {
        i32::try_from(width).unwrap_or(0) - 1 - column
    } else {
        column
    })
    .ok()?;
    let row = usize::try_from(row).ok()?;
    match rows.get(row)?.as_bytes().get(column)? {
        b'.' => None,
        byte => Some(*byte),
    }
}

pub type Rows = &'static [&'static str];

const HAT_SHIFT: i32 = 2;
const GROUND_SHIFT: i32 = 3;

pub const SANTA_HAT: [&str; 4] = ["......rrww.", "....rrrrrww", "...rrrrrr..", "..wwwwwww.."];

pub const WITCH_HAT: [&str; 5] = [
    "......pp...",
    ".....ppp...",
    "....ppppp..",
    "...nnnnnnn.",
    "ppppppppppp",
];

pub const BUNNY_EARS: [&str; 5] = [
    "...ww.ww..",
    "...wk.wk..",
    "...wk.wk..",
    "...wk.wk..",
    "...ww.ww..",
];

pub const PARTY_HAT: [&str; 5] = [
    ".....n...",
    ".....k...",
    "....yyy..",
    "....kkk..",
    "...yyyyy.",
];

pub const MINI_SANTA_HAT: [&str; 2] = ["...rrw", "..wwww"];

pub const MINI_WITCH_HAT: [&str; 2] = ["...pp..", ".pppppp"];

pub const MINI_BUNNY_EARS: [&str; 2] = ["..w..w", "..k..k"];

pub const MINI_PARTY_HAT: [&str; 2] = ["....n.", "...yk."];

pub const PUMPKIN: [&str; 3] = [
    "..................nnnn.",
    "..................nono.",
    "..................nnnn.",
];

pub const EGGS: [&str; 2] = [".b..k.............y..g.", ".bb.kk............yy.gg"];

fn to_i32(length: usize) -> i32 {
    i32::try_from(length).unwrap_or(0)
}

pub struct Pose {
    pub rows: Rows,
    pub hat: Rows,
    pub ground: Rows,
    pub flip: bool,
    pub x: i32,
    pub y: i32,
    pub body: Color,
}

impl Pose {
    fn size(&self) -> (i32, i32) {
        let width = self.rows.first().map_or(0, |first| first.len());
        (
            i32::try_from(width).unwrap_or(0),
            i32::try_from(self.rows.len()).unwrap_or(0),
        )
    }

    pub fn covered(&self) -> Vec<(i32, i32)> {
        let (width, height) = self.size();
        let top = self.y.div_euclid(2);
        (top..=top + height / 2)
            .flat_map(|cell_y| (self.x..self.x + width).map(move |cell_x| (cell_x, cell_y)))
            .filter(|&(cell_x, cell_y)| {
                let (column, row) = (cell_x - self.x, 2 * cell_y - self.y);
                pixel(self.rows, self.flip, column, row).is_some()
                    || pixel(self.rows, self.flip, column, row + 1).is_some()
            })
            .collect()
    }

    fn get_anchor(&self) -> (i32, i32) {
        self.rows
            .iter()
            .zip(0..)
            .find_map(|(line, row)| line.find('#').map(|column| (to_i32(column), row)))
            .unwrap_or((0, 0))
    }

    fn get_pixel(&self, anchor: (i32, i32), column: i32, row: i32) -> Option<u8> {
        let (width, height) = self.size();
        let unflipped = if self.flip {
            width - 1 - column
        } else {
            column
        };
        pixel(
            self.hat,
            false,
            unflipped - anchor.0 + HAT_SHIFT,
            row - anchor.1 + to_i32(self.hat.len()),
        )
        .or_else(|| {
            pixel(
                self.ground,
                false,
                unflipped + GROUND_SHIFT,
                row - height + to_i32(self.ground.len()),
            )
        })
        .or_else(|| pixel(self.rows, self.flip, column, row))
    }

    fn color(&self, anchor: (i32, i32), column: i32, row: i32, glow: Color) -> Option<Color> {
        match self.get_pixel(anchor, column, row) {
            Some(b'o') => Some(EYE),
            Some(b'c') => Some(MOON),
            Some(b'r') => Some(Color::Rgb(214, 72, 72)),
            Some(b'w') => Some(Color::Rgb(240, 240, 240)),
            Some(b'p') => Some(Color::Rgb(140, 90, 200)),
            Some(b'n') => Some(Color::Rgb(240, 150, 60)),
            Some(b'k') => Some(Color::Rgb(230, 120, 190)),
            Some(b'y') => Some(Color::Rgb(240, 210, 90)),
            Some(b'b') => Some(Color::Rgb(90, 170, 240)),
            Some(b'g') => Some(Color::Rgb(90, 200, 150)),
            Some(_) => Some(self.body),
            None => (-1..=1)
                .any(|dc| {
                    (-1..=1).any(|dr| self.get_pixel(anchor, column + dc, row + dr).is_some())
                })
                .then_some(glow),
        }
    }

    pub fn draw(&self, buffer: &mut Buffer) {
        let glow = Color::Rgb(46, 44, 74);
        let area = buffer.area;
        let (width, height) = self.size();
        let anchor = self.get_anchor();
        let hat_width = to_i32(self.hat.first().map_or(0, |first| first.len()));
        let ground_width = to_i32(self.ground.first().map_or(0, |first| first.len()));
        let margin = [
            0,
            HAT_SHIFT - anchor.0,
            anchor.0 - HAT_SHIFT + hat_width - width,
            if self.ground.is_empty() {
                0
            } else {
                GROUND_SHIFT
            },
            ground_width - GROUND_SHIFT - width,
        ]
        .into_iter()
        .max()
        .unwrap_or(0)
            + 1;
        let top = self
            .y
            .div_euclid(2)
            .min((self.y + anchor.1 - to_i32(self.hat.len())).div_euclid(2));
        (top - 1..=self.y.div_euclid(2) + height / 2)
            .flat_map(|cell_y| {
                (self.x - margin..=self.x + width - 1 + margin).map(move |cell_x| (cell_x, cell_y))
            })
            .filter_map(|(cell_x, cell_y)| {
                let x = u16::try_from(cell_x).ok().filter(|x| *x < area.width)?;
                let y = u16::try_from(cell_y).ok().filter(|y| *y < area.height)?;
                let upper = self.color(anchor, cell_x - self.x, 2 * cell_y - self.y, glow);
                let lower = self.color(anchor, cell_x - self.x, 2 * cell_y + 1 - self.y, glow);
                (upper.is_some() || lower.is_some()).then_some((x, y, upper, lower))
            })
            .for_each(|(x, y, upper, lower)| {
                let cell = &mut buffer[(x, y)];
                let under = cell.bg;
                cell.modifier = Modifier::empty();
                match (upper, lower) {
                    (Some(upper), Some(lower)) if upper == lower => {
                        cell.set_char('█').set_fg(upper).set_bg(under);
                    }
                    (Some(upper), lower) => {
                        cell.set_char('▀')
                            .set_fg(upper)
                            .set_bg(lower.unwrap_or(under));
                    }
                    (None, Some(lower)) => {
                        cell.set_char('▄').set_fg(lower).set_bg(under);
                    }
                    (None, None) => {}
                }
            });
    }
}
