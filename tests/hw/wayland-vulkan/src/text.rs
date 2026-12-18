//! A screen of characters, and the font they are drawn with.

/// A character's cell in dots: 12 wide, 20 high. `draw.cu` has the same numbers.
pub const CELL: (u32, u32) = (12, 20);

/// The colour of a cell's character.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[repr(u8)]
pub enum Tone {
    /// White.
    Plain = 0,
    /// Green, on a green ground.
    Up = 1,
    /// Red, on a red ground.
    Down = 2,
}

/// Rows of cells on a picture of a given size.
#[derive(Clone, Debug)]
pub struct Text {
    size: (u32, u32),
    columns: u32,
    rows: u32,
    /// How many pixels wide and high each dot is.
    zoom: u32,
    /// Where the cells begin.
    corner: (u32, u32),
    cells: Vec<u32>,
}

impl Text {
    /// Blank text over all of `width` by `height` pixels, each dot one of them.
    pub fn over(width: u32, height: u32) -> Self {
        Self::fitted((width, height), u32::MAX, u32::MAX)
    }

    /// Blank text of `columns` by `rows` in the middle of a picture of `size` pixels, its dots as
    /// many whole pixels as fit. What does not fit at one pixel to a dot is cut off.
    pub fn fitted((width, height): (u32, u32), columns: u32, rows: u32) -> Self {
        let dots = [(width, columns, CELL.0), (height, rows, CELL.1)];
        let zoom = dots.map(|(pixels, count, cell)| pixels / count.saturating_mul(cell));
        let zoom = zoom[0].min(zoom[1]).max(1);
        let columns = columns.min(width.div_ceil(CELL.0 * zoom));
        let rows = rows.min(height.div_ceil(CELL.1 * zoom));
        let corner = (
            width.saturating_sub(columns * CELL.0 * zoom) / 2,
            height.saturating_sub(rows * CELL.1 * zoom) / 2,
        );
        Self {
            size: (width, height),
            columns,
            rows,
            zoom,
            corner,
            cells: vec![u32::from(b' '); (columns * rows) as usize],
        }
    }

    /// The pixels it covers.
    pub fn size(&self) -> (u32, u32) {
        self.size
    }

    /// How many pixels wide and high each dot is.
    pub fn zoom(&self) -> u32 {
        self.zoom
    }

    /// Where the cells begin, from the left and from the top.
    pub fn corner(&self) -> (u32, u32) {
        self.corner
    }

    /// Cells in a row.
    pub fn columns(&self) -> u32 {
        self.columns
    }

    /// Rows of cells.
    pub fn rows(&self) -> u32 {
        self.rows
    }

    pub(crate) fn cells(&self) -> &[u32] {
        &self.cells
    }

    /// Blanks every cell.
    pub fn clear(&mut self) {
        self.cells.fill(u32::from(b' '));
    }

    /// Writes `what` from a cell on; what is past the edge is left out. `heat` is how bright the
    /// ground behind it is.
    pub fn put(&mut self, column: u32, row: u32, what: &str, tone: Tone, heat: u8) {
        if row >= self.rows {
            return;
        }
        let style = u32::from(tone as u8) << 8 | u32::from(heat) << 16;
        let columns = (column..self.columns).zip(what.bytes());
        for (column, byte) in columns {
            self.cells[(row * self.columns + column) as usize] = u32::from(byte & 127) | style;
        }
    }

    /// The pixel the kernel draws at `x`, `y`: the same sum on the processor, to check it by.
    pub fn pixel(&self, x: u32, y: u32) -> u32 {
        const GROUND: u32 = 0x0010_1418;
        let (left, top) = self.corner;
        let (Some(x), Some(y)) = (x.checked_sub(left), y.checked_sub(top)) else {
            return GROUND;
        };
        let (x, y) = (x / self.zoom, y / self.zoom);
        let (column, row) = (x / CELL.0, y / CELL.1);
        if column >= self.columns || row >= self.rows {
            return GROUND;
        }
        let cell = self.cells[(row * self.columns + column) as usize];
        let (dx, dy) = (
            (x % CELL.0).wrapping_sub(1) / 2,
            (y % CELL.1).wrapping_sub(3) / 2,
        );
        let glyph = FONT[(cell & 127) as usize];
        let dot = dx < 5 && dy < 7 && glyph[dy as usize] >> (4 - dx) & 1 == 1;
        let (tone, heat) = (cell >> 8 & 255, cell >> 16 & 255);
        match (dot, tone) {
            (true, 1) => 0x0080_ff80,
            (true, 2) => 0x00ff_9080,
            (true, _) => 0x00d0_d0d0,
            (false, 1) => GROUND + ((heat / 2) << 8),
            (false, 2) => GROUND + ((heat / 2) << 16),
            (false, _) => GROUND,
        }
    }
}

/// For each ASCII code seven rows of five dots, the leftmost the highest bit, and a row of none.
pub(crate) const FONT: [[u8; 8]; 128] = font();

const fn font() -> [[u8; 8]; 128] {
    let mut font = [[0; 8]; 128];
    let mut at = 0;
    while at < GLYPHS.len() {
        let (byte, rows) = GLYPHS[at];
        let mut row = 0;
        while row < 7 {
            font[byte as usize][row] = rows[row];
            row += 1;
        }
        at += 1;
    }
    font
}

const GLYPHS: [(u8, [u8; 7]); 42] = [
    (b'0', [14, 17, 19, 21, 25, 17, 14]),
    (b'1', [4, 12, 4, 4, 4, 4, 14]),
    (b'2', [14, 17, 1, 2, 4, 8, 31]),
    (b'3', [31, 2, 4, 2, 1, 17, 14]),
    (b'4', [2, 6, 10, 18, 31, 2, 2]),
    (b'5', [31, 16, 30, 1, 1, 17, 14]),
    (b'6', [6, 8, 16, 30, 17, 17, 14]),
    (b'7', [31, 1, 2, 4, 8, 8, 8]),
    (b'8', [14, 17, 17, 14, 17, 17, 14]),
    (b'9', [14, 17, 17, 15, 1, 2, 12]),
    (b'A', [14, 17, 17, 31, 17, 17, 17]),
    (b'B', [30, 17, 17, 30, 17, 17, 30]),
    (b'C', [14, 17, 16, 16, 16, 17, 14]),
    (b'D', [28, 18, 17, 17, 17, 18, 28]),
    (b'E', [31, 16, 16, 30, 16, 16, 31]),
    (b'F', [31, 16, 16, 30, 16, 16, 16]),
    (b'G', [14, 17, 16, 23, 17, 17, 15]),
    (b'H', [17, 17, 17, 31, 17, 17, 17]),
    (b'I', [14, 4, 4, 4, 4, 4, 14]),
    (b'J', [7, 2, 2, 2, 2, 18, 12]),
    (b'K', [17, 18, 20, 24, 20, 18, 17]),
    (b'L', [16, 16, 16, 16, 16, 16, 31]),
    (b'M', [17, 27, 21, 21, 17, 17, 17]),
    (b'N', [17, 17, 25, 21, 19, 17, 17]),
    (b'O', [14, 17, 17, 17, 17, 17, 14]),
    (b'P', [30, 17, 17, 30, 16, 16, 16]),
    (b'Q', [14, 17, 17, 17, 21, 18, 13]),
    (b'R', [30, 17, 17, 30, 20, 18, 17]),
    (b'S', [15, 16, 16, 14, 1, 1, 30]),
    (b'T', [31, 4, 4, 4, 4, 4, 4]),
    (b'U', [17, 17, 17, 17, 17, 17, 14]),
    (b'V', [17, 17, 17, 17, 17, 10, 4]),
    (b'W', [17, 17, 17, 21, 21, 21, 10]),
    (b'X', [17, 17, 10, 4, 10, 17, 17]),
    (b'Y', [17, 17, 17, 10, 4, 4, 4]),
    (b'Z', [31, 1, 2, 4, 8, 16, 31]),
    (b'.', [0, 0, 0, 0, 0, 12, 12]),
    (b',', [0, 0, 0, 0, 12, 4, 8]),
    (b':', [0, 12, 12, 0, 12, 12, 0]),
    (b'-', [0, 0, 0, 31, 0, 0, 0]),
    (b'+', [0, 4, 4, 31, 4, 4, 0]),
    (b'%', [24, 25, 2, 4, 8, 19, 3]),
];
