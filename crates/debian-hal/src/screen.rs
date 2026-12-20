//! What the box's screen shows of its Wi-Fi: a QR code that joins it, and "Scan to join" with its
//! name under it, drawn into a PNG that the screen's theme shows beside its message (see "The
//! screen" in `docs/development/image.md`). The HAL draws it, since the name is the owner's text
//! and the image has no font for it: the name in Inter SemiBold, as the rest of the screen,
//! subset to Latin, Greek and Cyrillic (`screen/Inter-SemiBold.otf`, under the SIL Open Font
//! License, `screen/OFL.txt`; `assets/render-boot-screen` makes it). A character it hasn't is a
//! box.
//!
//! [`join_code`] is the text of the code and [`picture`] the PNG, both pure; [`show`] writes the PNG
//! where the screen finds it, or takes it away.

use std::{fs, io::Write, os::unix::fs::OpenOptionsExt, path::Path};

use ab_glyph::{Font, FontRef, PxScale, ScaleFont, point};
use qrcode::{Color, EcLevel, QrCode};

/// Where the screen finds the picture: `wrenway-screen` tells the theme when it changes, and the
/// theme's `wifi.png` links to it. Only root reads it: its code holds the household's password.
pub const PICTURE: &str = "/run/wrenway-hal/screen-wifi.png";

const FONT: &[u8] = include_bytes!("screen/Inter-SemiBold.otf");

/// The picture's width, in the pixels of a 1920 by 1080 screen, as the theme's other images are
/// drawn: the theme scales it with the screen.
const WIDTH: u32 = 480;
/// How wide the white tile with the code is at most, and the square it is in the middle of: its
/// quiet zone and its modules, a whole number of pixels each.
const TILE: u32 = 320;
/// The space between the tile and the caption, and between the caption's lines.
const GAP: u32 = 28;
const LINE_GAP: u32 = 6;
/// "Scan to join", at the size and the white of the message's second line.
const INVITE_PX: f32 = 28.8;
const INVITE_ALPHA: f32 = 0.85;
/// The name, larger and white, made smaller where it is wider than the picture less a margin.
const NAME_PX: f32 = 40.0;
const NAME_WIDTH: f32 = (WIDTH - 16) as f32;

/// The text of a QR code that joins a Wi-Fi, in the WIFI: format phones' cameras read: an open
/// network without a password (`WIFI:T:nopass;S:name;;`), one with WPA2's otherwise
/// (`WIFI:T:WPA;S:name;P:password;;`). `\`, `;`, `,`, `:` and `"` are escaped by a backslash, as
/// the web UI's Wi-Fi sheet does.
pub fn join_code(name: &str, password: Option<&str>) -> String {
    let escape = |value: &str| {
        value.chars().fold(String::new(), |mut out, c| {
            if matches!(c, '\\' | ';' | ',' | ':' | '"') {
                out.push('\\');
            }
            out.push(c);
            out
        })
    };
    match password {
        Some(password) => format!("WIFI:T:WPA;S:{};P:{};;", escape(name), escape(password)),
        None => format!("WIFI:T:nopass;S:{};;", escape(name)),
    }
}

/// The picture of the Wi-Fi `name` and its `code` ([`join_code`]), as a PNG: the QR code, black on a
/// white tile with rounded corners, and under it "Scan to join" and the name, white on nothing, each
/// centred. The code goes in as UTF-8 bytes, as phones read it.
pub fn picture(name: &str, code: &str) -> Vec<u8> {
    let qr = QrCode::with_error_correction_level(code.as_bytes(), EcLevel::M)
        .expect("a Wi-Fi's name and password fit a QR code");
    let modules = qr.width() as u32;
    // Four modules of quiet zone each side, inside the tile.
    let module = (TILE / (modules + 8)).max(1);
    let tile = (modules + 8) * module;
    let font = FontRef::try_from_slice(FONT).expect("the screen's font reads");
    let invite = Line::new(&font, "Scan to join", INVITE_PX);
    let mut named = Line::new(&font, name, NAME_PX);
    if named.width > NAME_WIDTH {
        named = Line::new(&font, name, NAME_PX * NAME_WIDTH / named.width);
    }
    // The same size whatever the code and the name: the tile in the middle of its square, the
    // name's line as high as at its full size.
    let invite_top = TILE + GAP;
    let name_top = invite_top + invite.height + LINE_GAP;
    let height = name_top + Line::new(&font, "", NAME_PX).height;
    let mut canvas = Canvas { width: WIDTH, height, pixels: vec![0; (WIDTH * height * 4) as usize] };

    let (left, top) = ((WIDTH - tile) / 2, (TILE - tile) / 2);
    let radius = 2 * module;
    for y in 0..tile {
        for x in 0..tile {
            if rounded(x, y, tile, radius) {
                canvas.set(left + x, top + y, [255, 255, 255, 255]);
            }
        }
    }
    let colors = qr.to_colors();
    for (i, color) in colors.iter().enumerate() {
        if *color == Color::Dark {
            let (column, row) = (i as u32 % modules, i as u32 / modules);
            let (x, y) = (left + (column + 4) * module, top + (row + 4) * module);
            for dy in 0..module {
                for dx in 0..module {
                    canvas.set(x + dx, y + dy, [0, 0, 0, 255]);
                }
            }
        }
    }
    invite.draw(&mut canvas, invite_top, INVITE_ALPHA);
    named.draw(&mut canvas, name_top, 1.0);
    canvas.png()
}

/// Whether the pixel at `x`, `y` of a square tile `size` wide is inside it, with its corners
/// rounded by `radius`.
fn rounded(x: u32, y: u32, size: u32, radius: u32) -> bool {
    let corner = |v: u32| match v {
        v if v < radius => Some(radius - v),
        v if v >= size - radius => Some(v + 1 + radius - size),
        _ => None,
    };
    match (corner(x), corner(y)) {
        (Some(dx), Some(dy)) => {
            let (dx, dy) = (dx as f32 - 0.5, dy as f32 - 0.5);
            dx * dx + dy * dy <= (radius * radius) as f32
        }
        _ => true,
    }
}

/// RGBA pixels, transparent where nothing is drawn.
struct Canvas {
    width: u32,
    height: u32,
    pixels: Vec<u8>,
}

impl Canvas {
    fn set(&mut self, x: u32, y: u32, rgba: [u8; 4]) {
        if x < self.width && y < self.height {
            let at = ((y * self.width + x) * 4) as usize;
            self.pixels[at..at + 4].copy_from_slice(&rgba);
        }
    }

    /// White at `alpha`, over what is there already only where it is more.
    fn white(&mut self, x: u32, y: u32, alpha: f32) {
        if x < self.width && y < self.height {
            let at = ((y * self.width + x) * 4) as usize;
            let alpha = (alpha.clamp(0.0, 1.0) * 255.0).round() as u8;
            if alpha > self.pixels[at + 3] {
                self.pixels[at..at + 4].copy_from_slice(&[255, 255, 255, alpha]);
            }
        }
    }

    fn png(&self) -> Vec<u8> {
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, self.width, self.height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header().expect("a PNG header writes to memory");
        writer.write_image_data(&self.pixels).expect("a PNG writes to memory");
        writer.finish().expect("a PNG writes to memory");
        out
    }
}

/// One line of text, laid out glyph by glyph, with no shaping: a Wi-Fi's name is a word or two.
struct Line<'a> {
    font: &'a FontRef<'a>,
    text: String,
    scale: PxScale,
    width: f32,
    height: u32,
}

impl<'a> Line<'a> {
    fn new(font: &'a FontRef<'a>, text: &str, px: f32) -> Line<'a> {
        let scale = PxScale::from(px);
        let scaled = font.as_scaled(scale);
        let width = text.chars().map(|c| scaled.h_advance(scaled.glyph_id(c))).sum();
        let height = (scaled.ascent() - scaled.descent()).ceil() as u32;
        Line { font, text: text.to_string(), scale, width, height }
    }

    /// Draws the line centred across the canvas, its top at `top`.
    fn draw(&self, canvas: &mut Canvas, top: u32, alpha: f32) {
        let scaled = self.font.as_scaled(self.scale);
        let mut x = (canvas.width as f32 - self.width) / 2.0;
        let baseline = top as f32 + scaled.ascent();
        for c in self.text.chars() {
            let id = scaled.glyph_id(c);
            let glyph = id.with_scale_and_position(self.scale, point(x, baseline));
            if let Some(outline) = self.font.outline_glyph(glyph) {
                let bounds = outline.px_bounds();
                outline.draw(|gx, gy, coverage| {
                    let (px, py) = (bounds.min.x as i64 + gx as i64, bounds.min.y as i64 + gy as i64);
                    if px >= 0 && py >= 0 {
                        canvas.white(px as u32, py as u32, coverage * alpha);
                    }
                });
            }
            x += scaled.h_advance(id);
        }
    }
}

/// Shows the Wi-Fi `name` with its `code` on the box's screen ([`picture`]), or, with none, takes it
/// away: writes the picture to `path` (in place, so the screen never reads half of one), or removes
/// it. Unchanged, it is left as it is. The screen follows within seconds.
pub fn show(path: &Path, wifi: Option<(&str, &str)>) -> std::io::Result<()> {
    let Some((name, code)) = wifi else {
        return match fs::remove_file(path) {
            Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e),
            _ => Ok(()),
        };
    };
    let picture = picture(name, code);
    if fs::read(path).ok().as_ref() == Some(&picture) {
        return Ok(());
    }
    let new = path.with_extension("png.new");
    let mut file = fs::OpenOptions::new().create(true).truncate(true).write(true).mode(0o600).open(&new)?;
    file.write_all(&picture)?;
    fs::rename(&new, path)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The picture's pixels, in grey.
    fn grey(png: &[u8]) -> (usize, usize, Vec<u8>) {
        let mut reader = png::Decoder::new(std::io::Cursor::new(png)).read_info().unwrap();
        let mut pixels = vec![0; reader.output_buffer_size().unwrap()];
        let info = reader.next_frame(&mut pixels).unwrap();
        assert_eq!(info.color_type, png::ColorType::Rgba);
        // Over the screen's dark purple, as the theme shows it.
        let grey = pixels
            .chunks(4)
            .map(|p| {
                let a = p[3] as u32;
                ((p[0] as u32 * a + 40 * (255 - a)) / 255) as u8
            })
            .collect();
        (info.width as usize, info.height as usize, grey)
    }

    /// What a QR decoder reads from the picture.
    fn read(png: &[u8]) -> Vec<String> {
        let (width, height, grey) = grey(png);
        let mut image = rqrr::PreparedImage::prepare_from_greyscale(width, height, |x, y| grey[y * width + x]);
        image.detect_grids().iter().map(|grid| grid.decode().unwrap().1).collect()
    }

    #[test]
    fn the_code_joins_an_open_network_or_one_with_its_password_with_the_special_characters_escaped() {
        assert_eq!(join_code("wrenway-0a1b2c", None), "WIFI:T:nopass;S:wrenway-0a1b2c;;");
        assert_eq!(
            join_code("Copper Den", Some("otter-maple-canyon-ember-4172")),
            "WIFI:T:WPA;S:Copper Den;P:otter-maple-canyon-ember-4172;;"
        );
        assert_eq!(join_code(r#"a;b,c:d"e\f"#, Some("p;w:")), r#"WIFI:T:WPA;S:a\;b\,c\:d\"e\\f;P:p\;w\:;;"#);
    }

    #[test]
    fn a_qr_decoder_reads_the_wifi_from_the_picture() {
        for (name, password) in [
            ("Copper Den", Some("otter-maple-canyon-ember-4172")),
            ("wrenway-0a1b2c", None),
            ("Café Ünïcode ✓ 32 bytes long!", Some("a password of sixty-three characters, the most WPA2 takes..")),
        ] {
            let code = join_code(name, password);
            assert_eq!(read(&picture(name, &code)), vec![code.clone()], "{name}");
        }
    }

    #[test]
    fn the_picture_is_the_size_the_theme_places_it_at_whatever_the_code_and_the_name() {
        let sizes: Vec<_> = [
            ("Den", None),
            (
                "a name that is thirty-two bytes!",
                Some("sixty-three characters long, the most a WPA2 passphrase takes.."),
            ),
        ]
        .into_iter()
        .map(|(name, password)| {
            let (width, height, _) = grey(&picture(name, &join_code(name, password)));
            (width, height)
        })
        .collect();
        assert_eq!(sizes[0], sizes[1]);
        assert_eq!(sizes[0].0, WIDTH as usize);
    }

    #[test]
    fn a_name_wider_than_the_picture_is_made_smaller() {
        let font = FontRef::try_from_slice(FONT).unwrap();
        let wide = "WWWWWWWWWWWWWWWWWWWWWWWWWWWWWWWW";
        assert!(Line::new(&font, wide, NAME_PX).width > WIDTH as f32);
        let png = picture(wide, &join_code(wide, None));
        let (width, _, grey) = grey(&png);
        let edges = |row: &[u8]| row[..4].iter().chain(&row[width - 4..]).all(|&p| p == 40);
        assert!(grey.chunks(width).all(edges), "nothing at the edges");
    }

    #[test]
    fn the_picture_is_written_only_for_root_and_taken_away() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("screen-wifi.png");
        let code = join_code("Copper Den", Some("otter-maple-canyon-ember-4172"));

        show(&path, Some(("Copper Den", &code))).unwrap();
        assert_eq!(read(&fs::read(&path).unwrap()), vec![code.clone()]);
        assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o777, 0o600);

        show(&path, None).unwrap();
        assert!(!path.exists());
        show(&path, None).unwrap();
    }
}
