//! Synkopa's header above a plugin's own interface (FL Studio's wrapper bar): the window's name,
//! a gear that opens Synkopa's settings for the plugin, and a close button. The OS frame is
//! off; the header is the title bar (drag it to move the window).
//!
//! Drawn in software into a `0x00RRGGBB` pixel buffer, identical on every platform: Win32
//! blits it with `StretchDIBits`, X11 with `PutImage`. Text is Geist (the app's UI font,
//! SIL OFL, `fonts/`), rasterised by `fontdue`.

use std::sync::OnceLock;

/// Header height at 100 %, in pixels.
pub const HEIGHT: f32 = 30.0;
/// Width of each button at 100 %.
const BUTTON_W: f32 = 30.0;
/// Text size at 100 %.
const TEXT_PX: f32 = 12.0;
const PAD: f32 = 10.0;

// Synkopa's dark theme (ui/src/styles.css)
const BG: u32 = 0x171b21; // --bg5
const RULE: u32 = 0x0a0c0f; // --bg0
const FG: u32 = 0xd5dae2; // --fg
const FG_DIM: u32 = 0x7d8592; // --fg4
const ICON: u32 = 0x9aa2ad; // --fg3
const ICON_HI: u32 = 0xf2f4f7; // --fg-hi
const HOVER: u32 = 0x252b34; // --line
const CLOSE_HOVER: u32 = 0xe05263; // --red
const ACCENT: u32 = 0x4f8ef7; // --blue

/// A part of the header under the pointer.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Part {
    /// Moves the window.
    Drag,
    /// Opens Synkopa's settings for this plugin.
    Settings,
    /// Pins the window on top of the app's (a plugin the user tweaks while the
    /// arrangement plays stays in sight).
    Pin,
    /// Sends every key to the plugin instead of letting Synkopa answer its keys first
    /// (FL Studio's "Typing keyboard priority"; [`crate::keys`]). Lit while on.
    Keys,
    Close,
}

/// Whether headers carry the keyboard button: only where the backend routes keys
/// ([`crate::keys`]; Windows). Elsewhere it would be a button that does nothing.
pub const KEYS_BUTTON: bool = cfg!(windows);

/// What the header shows. `hover` / `pressed` are the button under the pointer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Header {
    pub title: String,
    pub subtitle: String,
    pub hover: Option<Part>,
    pub pressed: Option<Part>,
    /// Whether the window is pinned on top of the app's: the pin is lit.
    pub pinned: bool,
    /// The window's tag: the keyboard button is lit while [`crate::keys::keys_to_plugin`].
    pub tag: u64,
    /// Whether the keyboard button is drawn (and hit) at all ([`KEYS_BUTTON`]).
    pub keys_button: bool,
}

/// Header height in device pixels at `scale`.
pub fn height(scale: f32) -> u32 {
    (HEIGHT * scale.max(0.5)).round() as u32
}

/// The part of a `width`-pixel header at (`x`, `y`), device pixels; `keys_button`: the
/// header carries the keyboard button (left of the pin).
pub fn hit(width: u32, x: i32, y: i32, scale: f32, keys_button: bool) -> Option<Part> {
    let h = height(scale) as i32;
    if y < 0 || y >= h || x < 0 || x >= width as i32 {
        return None;
    }
    let bw = (BUTTON_W * scale).round() as i32;
    let right = width as i32;
    Some(if x >= right - bw {
        Part::Close
    } else if x >= right - 2 * bw {
        Part::Settings
    } else if x >= right - 3 * bw {
        Part::Pin
    } else if keys_button && x >= right - 4 * bw {
        Part::Keys
    } else {
        Part::Drag
    })
}

struct Fonts {
    main: fontdue::Font,
    ext: fontdue::Font,
}

fn fonts() -> &'static Fonts {
    static FONTS: OnceLock<Fonts> = OnceLock::new();
    FONTS.get_or_init(|| {
        let load =
            |bytes: &[u8]| fontdue::Font::from_bytes(bytes, fontdue::FontSettings::default()).expect("the bundled Geist font parses");
        Fonts { main: load(include_bytes!("../fonts/Geist-Medium.ttf")), ext: load(include_bytes!("../fonts/Geist-Medium-LatinExt.ttf")) }
    })
}

/// The font that has `c`, and the character to draw (`?` when neither has it).
fn font_for(c: char) -> (&'static fontdue::Font, char) {
    let f = fonts();
    if f.main.lookup_glyph_index(c) != 0 {
        (&f.main, c)
    } else if f.ext.lookup_glyph_index(c) != 0 {
        (&f.ext, c)
    } else {
        (&f.main, '?')
    }
}

fn advance(c: char, px: f32) -> f32 {
    let (font, c) = font_for(c);
    font.metrics(c, px).advance_width
}

fn text_width(s: &str, px: f32) -> f32 {
    s.chars().map(|c| advance(c, px)).sum()
}

/// `s` cut to `max` pixels with an ellipsis (empty when not even that fits).
pub fn fit(s: &str, px: f32, max: f32) -> String {
    if text_width(s, px) <= max {
        return s.to_owned();
    }
    let dots = advance('…', px);
    let mut out = String::new();
    let mut w = 0.0;
    for c in s.chars() {
        let a = advance(c, px);
        if w + a + dots > max {
            break;
        }
        w += a;
        out.push(c);
    }
    let trimmed = out.trim_end();
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}…")
    }
}

/// A `width` x `height` image to draw into.
pub struct Canvas<'a> {
    pub px: &'a mut [u32],
    pub width: u32,
    pub height: u32,
}

impl Canvas<'_> {
    fn blend(&mut self, x: i32, y: i32, color: u32, alpha: f32) {
        if alpha <= 0.0 || x < 0 || y < 0 || x >= self.width as i32 || y >= self.height as i32 {
            return;
        }
        let i = (y as u32 * self.width + x as u32) as usize;
        let a = alpha.min(1.0);
        let mix = |shift: u32| {
            let d = ((self.px[i] >> shift) & 0xff) as f32;
            let s = ((color >> shift) & 0xff) as f32;
            ((d + (s - d) * a).round() as u32) << shift
        };
        self.px[i] = mix(16) | mix(8) | mix(0);
    }

    fn fill(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u32) {
        for y in y0.max(0)..y1.min(self.height as i32) {
            for x in x0.max(0)..x1.min(self.width as i32) {
                self.px[(y as u32 * self.width + x as u32) as usize] = color;
            }
        }
    }

    /// Text with its baseline at `y`, from `x`.
    fn text(&mut self, s: &str, x: f32, baseline: f32, px: f32, color: u32) {
        let mut pen = x;
        for c in s.chars() {
            let (font, c) = font_for(c);
            let (m, bitmap) = font.rasterize(c, px);
            let gx = (pen + m.xmin as f32).round() as i32;
            let gy = (baseline - m.height as f32 - m.ymin as f32).round() as i32;
            for row in 0..m.height {
                for col in 0..m.width {
                    let a = bitmap[row * m.width + col] as f32 / 255.0;
                    self.blend(gx + col as i32, gy + row as i32, color, a);
                }
            }
            pen += m.advance_width;
        }
    }

    /// Coverage-sampled shape: `inside(x, y)` in pixel coordinates, 4x4 samples per pixel.
    fn shape(&mut self, x0: i32, y0: i32, x1: i32, y1: i32, color: u32, inside: impl Fn(f32, f32) -> bool) {
        for y in y0..y1 {
            for x in x0..x1 {
                let mut n = 0;
                for sy in 0..4 {
                    for sx in 0..4 {
                        if inside(x as f32 + (sx as f32 + 0.5) / 4.0, y as f32 + (sy as f32 + 0.5) / 4.0) {
                            n += 1;
                        }
                    }
                }
                self.blend(x, y, color, n as f32 / 16.0);
            }
        }
    }
}

fn gear(c: &mut Canvas, cx: f32, cy: f32, s: f32, color: u32) {
    let (outer, body, hole, teeth) = (6.6 * s, 4.9 * s, 2.0 * s, 8.0);
    let r = outer.ceil() as i32 + 1;
    c.shape(cx as i32 - r, cy as i32 - r, cx as i32 + r + 1, cy as i32 + r + 1, color, |x, y| {
        let (dx, dy) = (x - cx, y - cy);
        let d = (dx * dx + dy * dy).sqrt();
        if d < hole {
            return false;
        }
        if d <= body {
            return true;
        }
        if d > outer {
            return false;
        }
        // a tooth: within half a tooth's angular width of its centre line
        let a = dy.atan2(dx) * teeth / std::f32::consts::TAU;
        let frac = (a - a.round()).abs();
        frac < 0.22
    });
}

fn cross(c: &mut Canvas, cx: f32, cy: f32, s: f32, color: u32) {
    let (half, th) = (4.2 * s, 0.75 * s);
    let r = half.ceil() as i32 + 2;
    c.shape(cx as i32 - r, cy as i32 - r, cx as i32 + r + 1, cy as i32 + r + 1, color, |x, y| {
        let (dx, dy) = (x - cx, y - cy);
        if dx.abs() > half + th || dy.abs() > half + th {
            return false;
        }
        let d1 = (dx - dy).abs() / std::f32::consts::SQRT_2;
        let d2 = (dx + dy).abs() / std::f32::consts::SQRT_2;
        d1.min(d2) <= th
    });
}

/// A pushpin pointing down: head, collar, taper, needle (the pin button's glyph).
fn pin(c: &mut Canvas, cx: f32, cy: f32, s: f32, color: u32) {
    let (head, th) = (2.5 * s, 0.7 * s);
    let r = (5.0 * s).ceil() as i32 + 1;
    c.shape(cx as i32 - r, cy as i32 - r, cx as i32 + r + 1, cy as i32 + r + 1, color, |x, y| {
        let (dx, dy) = (x - cx, y - cy);
        // the head: a disc sitting above the centre line
        if dy <= -0.5 * s {
            return (dx * dx + (dy + 2.2 * s) * (dy + 2.2 * s)) <= head * head;
        }
        // the taper: from the collar's width down to the needle's
        if dy <= 3.1 * s {
            let t = (dy + 0.5 * s) / (3.6 * s);
            return dx.abs() <= 2.1 * s * (1.0 - t) + th * t;
        }
        // the needle
        dy <= 4.6 * s && dx.abs() <= 0.42 * s
    });
}

/// A computer keyboard: an outlined body, two rows of keys and a space bar (the keyboard
/// button's glyph).
fn keyboard(c: &mut Canvas, cx: f32, cy: f32, s: f32, color: u32) {
    let (hw, hh, th) = (6.5 * s, 4.3 * s, 0.9 * s);
    let r = (hw + 1.0).ceil() as i32 + 1;
    c.shape(cx as i32 - r, cy as i32 - r, cx as i32 + r + 1, cy as i32 + r + 1, color, |x, y| {
        let (dx, dy) = (x - cx, y - cy);
        if dx.abs() > hw || dy.abs() > hh {
            return false;
        }
        // the outline
        if dx.abs() > hw - th || dy.abs() > hh - th {
            return true;
        }
        // the space bar
        if (dy - 1.9 * s).abs() <= 0.5 * s {
            return dx.abs() <= 2.6 * s;
        }
        // two rows of keys above it, the lower one offset by half a key
        for (row_y, offset, last) in [(-1.6, 0.0, 4.4), (0.15, 0.5, 3.9)] {
            if (dy - row_y * s).abs() <= 0.55 * s {
                let k = (dx + hw) / (2.0 * hw) * 5.0 - offset;
                return (k - k.round()).abs() > 0.22 && k > 0.6 && k < last;
            }
        }
        false
    });
}

impl Header {
    /// Draw the header across the top `height(scale)` rows of `canvas`.
    pub fn render(&self, canvas: &mut Canvas, scale: f32) {
        let s = scale.max(0.5);
        let h = height(s) as i32;
        let w = canvas.width as i32;
        canvas.fill(0, 0, w, h, BG);
        canvas.fill(0, h - 1, w, h, RULE);
        let bw = (BUTTON_W * s).round() as i32;
        let state = |p: Part| (self.hover == Some(p), self.pressed == Some(p));
        // close
        let (hov, down) = state(Part::Close);
        if hov || down {
            canvas.fill(w - bw, 0, w, h - 1, CLOSE_HOVER);
        }
        cross(canvas, (w - bw) as f32 + bw as f32 / 2.0, (h - 1) as f32 / 2.0, s, if hov || down { ICON_HI } else { ICON });
        // settings
        let (hov, down) = state(Part::Settings);
        if hov || down {
            canvas.fill(w - 2 * bw, 0, w - bw, h - 1, if down { ACCENT } else { HOVER });
        }
        gear(canvas, (w - 2 * bw) as f32 + bw as f32 / 2.0, (h - 1) as f32 / 2.0, s, if hov || down { ICON_HI } else { ICON });
        // pin: lit while the window is pinned on top of the app's
        let (hov, down) = state(Part::Pin);
        if hov || down {
            canvas.fill(w - 3 * bw, 0, w - 2 * bw, h - 1, if down { ACCENT } else { HOVER });
        }
        let pin_color = if self.pinned {
            ACCENT
        } else if hov || down {
            ICON_HI
        } else {
            ICON
        };
        pin(canvas, (w - 3 * bw) as f32 + bw as f32 / 2.0, (h - 1) as f32 / 2.0, s, pin_color);
        // keyboard: lit while every key goes to the plugin
        let buttons = if self.keys_button {
            let (hov, down) = state(Part::Keys);
            if hov || down {
                canvas.fill(w - 4 * bw, 0, w - 3 * bw, h - 1, if down { ACCENT } else { HOVER });
            }
            let color = if crate::keys::keys_to_plugin(self.tag) {
                ACCENT
            } else if hov || down {
                ICON_HI
            } else {
                ICON
            };
            keyboard(canvas, (w - 4 * bw) as f32 + bw as f32 / 2.0, (h - 1) as f32 / 2.0, s, color);
            4
        } else {
            3
        };
        // title and subtitle
        let px = TEXT_PX * s;
        let baseline = ((h - 1) as f32 / 2.0 + px * 0.36).round();
        let room = (w - buttons * bw) as f32 - 2.0 * PAD * s;
        let title = fit(&self.title, px, room);
        let tw = text_width(&title, px);
        canvas.text(&title, PAD * s, baseline, px, FG);
        let gap = 8.0 * s;
        if !self.subtitle.is_empty() && title == self.title && room - tw - gap > 20.0 * s {
            let sub = fit(&self.subtitle, px, room - tw - gap);
            canvas.text(&sub, PAD * s + tw + gap, baseline, px, FG_DIM);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_header_is_split_into_drag_pin_settings_and_close() {
        assert_eq!(height(1.0), 30);
        assert_eq!(height(2.0), 60);
        assert_eq!(hit(400, 5, 5, 1.0, false), Some(Part::Drag));
        assert_eq!(hit(400, 399, 5, 1.0, false), Some(Part::Close));
        assert_eq!(hit(400, 370, 5, 1.0, false), Some(Part::Close));
        assert_eq!(hit(400, 369, 5, 1.0, false), Some(Part::Settings));
        assert_eq!(hit(400, 340, 29, 1.0, false), Some(Part::Settings));
        assert_eq!(hit(400, 339, 5, 1.0, false), Some(Part::Pin));
        assert_eq!(hit(400, 310, 5, 1.0, false), Some(Part::Pin));
        assert_eq!(hit(400, 309, 5, 1.0, false), Some(Part::Drag));
        assert_eq!(hit(400, 5, 30, 1.0, false), None, "below the header is the plugin");
        assert_eq!(hit(800, 739, 10, 2.0, false), Some(Part::Settings));
        assert_eq!(hit(800, 679, 10, 2.0, false), Some(Part::Pin));
    }

    #[test]
    fn the_keyboard_button_sits_left_of_the_pin_where_keys_are_routed() {
        assert_eq!(hit(400, 309, 5, 1.0, true), Some(Part::Keys));
        assert_eq!(hit(400, 280, 5, 1.0, true), Some(Part::Keys));
        assert_eq!(hit(400, 279, 5, 1.0, true), Some(Part::Drag));
        assert_eq!(hit(400, 310, 5, 1.0, true), Some(Part::Pin), "the other buttons do not move");
        assert_eq!(hit(800, 619, 10, 2.0, true), Some(Part::Keys));
    }

    #[test]
    fn the_keyboard_button_is_lit_while_keys_go_to_the_plugin() {
        let (w, s) = (360_u32, 1.0);
        let h = height(s);
        let tag = 0x5EED;
        let header = Header { title: "Kontakt".into(), tag, keys_button: true, ..Header::default() };
        let draw = || {
            let mut px = vec![BG; (w * h) as usize];
            header.render(&mut Canvas { px: &mut px, width: w, height: h }, s);
            px
        };
        let lit = |px: &[u32]| (0..h).flat_map(|y| (w - 120..w - 90).map(move |x| (y * w + x) as usize)).any(|i| px[i] == ACCENT);
        crate::keys::set_keys_to_plugin(tag, false);
        let off = draw();
        assert!((0..h).flat_map(|y| (w - 120..w - 90).map(move |x| (y * w + x) as usize)).any(|i| off[i] != BG), "the keyboard is drawn");
        assert!(!lit(&off), "off: not lit");
        crate::keys::set_keys_to_plugin(tag, true);
        assert!(lit(&draw()), "on: lit in the accent colour");
        crate::keys::set_keys_to_plugin(tag, false);
    }

    #[test]
    fn long_names_are_cut_with_an_ellipsis() {
        assert_eq!(fit("Kick", 12.0, 500.0), "Kick");
        let cut = fit("A very long plugin name that cannot fit in the header", 12.0, 80.0);
        assert!(cut.ends_with('…') && cut.len() < 30, "{cut}");
        assert!(text_width(&cut, 12.0) <= 80.0);
        assert_eq!(fit("Name", 12.0, 2.0), "");
        assert_eq!(fit("Zażółć gęślą", 12.0, 500.0), "Zażółć gęślą", "Polish letters come from the latin-ext subset");
    }

    #[test]
    fn rendering_draws_the_name_and_the_icons() {
        let (w, s) = (360_u32, 1.0);
        let h = height(s);
        let mut px = vec![0; (w * h) as usize];
        let mut header =
            Header { title: "Vitalium".into(), subtitle: "VST3".into(), hover: Some(Part::Settings), pinned: true, ..Header::default() };
        header.render(&mut Canvas { px: &mut px, width: w, height: h }, s);
        let region =
            |x0: u32, x1: u32| (0..h).flat_map(|y| (x0..x1).map(move |x| (x, y))).filter(|&(x, y)| px[(y * w + x) as usize] != BG).count();
        assert!(region(10, 80) > 40, "the title is drawn");
        assert!(region(w - 60, w - 30) > 100, "the hovered gear button is highlighted");
        assert!(region(w - 90, w - 60) > 10, "the pin is drawn");
        assert!(px.contains(&ACCENT), "the pinned pin is lit in the accent colour");
        assert!(region(w - 30, w) > 10, "the close cross is drawn");
        assert_eq!(px[((h - 1) * w + 5) as usize], RULE, "a rule under the header");
        assert!(px.iter().all(|p| p >> 24 == 0), "no alpha byte: Win32 and X11 read 0x00RRGGBB");
        // unpinned, nothing is lit
        let mut px2 = vec![BG; (w * h) as usize];
        header.pinned = false;
        header.hover = None;
        header.render(&mut Canvas { px: &mut px2, width: w, height: h }, s);
        assert!(!px2.contains(&ACCENT), "an unpinned window has no accent in its header");
    }
}
