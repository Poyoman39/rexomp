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

pub struct Pose {
    pub rows: &'static [&'static str],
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

    fn color(&self, column: i32, row: i32, glow: Color) -> Option<Color> {
        match pixel(self.rows, self.flip, column, row) {
            Some(b'o') => Some(EYE),
            Some(b'c') => Some(MOON),
            Some(_) => Some(self.body),
            None => (-1..=1)
                .any(|dc| {
                    (-1..=1).any(|dr| pixel(self.rows, self.flip, column + dc, row + dr).is_some())
                })
                .then_some(glow),
        }
    }

    pub fn draw(&self, buffer: &mut Buffer) {
        let glow = Color::Rgb(46, 44, 74);
        let area = buffer.area;
        let (width, height) = self.size();
        let top = self.y.div_euclid(2);
        (top - 1..=top + height / 2)
            .flat_map(|cell_y| (self.x - 1..=self.x + width).map(move |cell_x| (cell_x, cell_y)))
            .filter_map(|(cell_x, cell_y)| {
                let x = u16::try_from(cell_x).ok().filter(|x| *x < area.width)?;
                let y = u16::try_from(cell_y).ok().filter(|y| *y < area.height)?;
                let upper = self.color(cell_x - self.x, 2 * cell_y - self.y, glow);
                let lower = self.color(cell_x - self.x, 2 * cell_y + 1 - self.y, glow);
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
