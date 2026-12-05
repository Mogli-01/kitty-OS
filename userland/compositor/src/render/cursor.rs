//! Original kittyOS pointer, fixed compositor-owned pixels and hotspot.
use super::*;

const SIDE: u32 = 16;
// '.' is transparent, '#' is the dark outline, 'w' is warm white.
// The upper-left outline pixel is the hotspot. No application supplies this.
const ROWS: [[u8; 16]; 16] = [
    *b"#...............",
    *b"##..............",
    *b"#w#.............",
    *b"#ww#............",
    *b"#www#...........",
    *b"#wwww#..........",
    *b"#wwwww#.........",
    *b"#wwwwww#........",
    *b"#wwwwwww#.......",
    *b"#wwwwwwww#......",
    *b"#wwwww#####.....",
    *b"#ww#ww#.........",
    *b"#w#.#ww#........",
    *b"##..#ww#........",
    *b"#....#ww#.......",
    *b".....####.......",
];

const PIXELS: [u8; 16 * 16 * 4] = pixels();
const fn pixels() -> [u8; 16 * 16 * 4] {
    let mut pixels = [0; 16 * 16 * 4];
    let mut y = 0;
    while y < 16 {
        let mut x = 0;
        while x < 16 {
            let color = match ROWS[y][x] {
                b'#' => [0x27, 0x1b, 0x16, 255],
                b'w' => [0xe7, 0xed, 0xf4, 255],
                _ => [0; 4],
            };
            let mut channel = 0;
            while channel < 4 {
                pixels[(y * 16 + x) * 4 + channel] = color[channel];
                channel += 1;
            }
            x += 1;
        }
        y += 1;
    }
    pixels
}

pub(super) fn new() -> Result<Cursor<'static>, kitty_gfx::Error> {
    Cursor::new(
        Surface::new(&PIXELS, SIDE, SIDE, SIDE as usize * 4)?,
        Point { x: 0, y: 0 },
    )
}
