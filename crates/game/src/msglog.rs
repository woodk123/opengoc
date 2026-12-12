// SPDX-License-Identifier: GPL-3.0-or-later
//! The message log window (window type 0x15, ctor 0x69A8E0, vtable 0x781030; docs/systems/message_log.md
//! "Window"). One window shows one message of one of the local player's four lists (0 Combat Messages, 1 Gangsters
//! and Police, 2 Failed Orders, 3 Waiting/Priority); `MessageLog_open` 0x482770(i) (F5..F8, the views' message
//! buttons 0x198..0x19B) opens it, or switches the open one to list i (0x69BF60(i, −1): no toggle; its close box
//! closes it).
//!
//! - **Open** (0x482770): `Window_open(+0xD0, +0xD4, 0xF0, 0x73)` at the local log's window place (game `+0x24D0`;
//!   the log ctor 0x47FF60 sets it to (screen w − 300, 0x46); the drag end slot 14 0x69CBD0 stores the frame x / y
//!   there through 0x482E30, so the next window opens where the last one was left). Ctor: draggable (`+0x2C` = 1),
//!   not resizable, corner style 2, strip `+0x40` = 0x52 (`WindowIcons.spr` frame 0x51, 256 x 24, clipped at the
//!   client's right edge). Open 0x69AB50 / 0x69AB90: the content (client below the strip, slot 0x6C) is 240 x 91;
//!   the text surface is 240 x 91 (min height `+0x1C4` = 91), then the client becomes 240 x (text h + height of
//!   `MessageButtons.spr` frame 0) + the strip (0x738520).
//! - **Layout** 0x69AE90 (content coordinates, `MessageButtons.spr` frames): the button bar at y = content h −
//!   height(1); Earliest (frame 4 size) at x 0, Previous (5), Next (6), Most Recent (7) side by side; the counter
//!   from there to W − width(0); View Event (2) at W − width(0), Clear (3) after it.
//! - **Draw** 0x69B070: frame, title, strip; `WindowIcons.spr` frame 8 tiled along the bar row; the counter surface
//!   (filled 0x66, "%d / %d" = index / count in colour 3, centred, 0x69C450); the text surface (filled 0xFB, the
//!   message flowed in the window font, colour 0, wrap width W, 0x69C5A0); strip buttons 0x737990: frame 0x31 + k
//!   in slot k for list k whose filter `+0x8C + k` is **off**, frame 0x52 + j in slot 4 + j for gang filter
//!   `+0x92 + j` **on**; then `MessageButtons.spr` frame 1 (the four arrows) and 0 (eye, bin), and per button state
//!   1 its pressed frame (4..7, 2, 3) or state 2 its disabled frame (10..13, 8, 9).
//! - **Title** (0x69C5A0): the message's category title (its `+4`, 0x47FE00) in colour 3, centred; " " while the
//!   list is empty.
//! - **Hit test** 0x69BC30: the base 0x735820 with the strip (zones 100..0x6D request tooltip zone − 0xB while the
//!   previous frame's zone `+0x94` < 0x68, else zone + 0x1B4, at the base's strip position); on the client (zone 9)
//!   the bar row (bar y ≤ y < bar y + height(4)): Earliest 0x198 (tooltip 0x47), Previous 0x199 (0x49), Next 0x19A
//!   (0x4A, placed at Previous's x: `+0x134`), Most Recent 0x19B (0x48), View Event 0x19C (0x4B), Clear 0x19D
//!   (0x4C), tooltip y = client y + bar y + height(4) + 0xF. Help ids 0x69BE50.
//! - **Update** 0x69B4B0: when the list's new-message flag `+0x88 + i` is set it is cleared and the window copies
//!   the list again (0x69C0F0), keeping the shown message by its number (0x69C370; none found: the first; an empty
//!   window looks for number 0). Presses (first frame of a press per zone): close box 400 closes; strip 100..0x67
//!   toggles list k's filter (0x482B80: `+0x8C + k`, the message buttons' state `+0xA0 + k` = 2 while on), 0x68..0x6D
//!   gang filter j (`+0x92 + j`: Red, Green, Blue, Orange, Police, FBI); buttons 0x198..0x19D become pressed
//!   (state 1) unless disabled (2) and act on the release over the same zone: Earliest / Previous / Next / Most
//!   Recent move the shown message (the arrows are disabled at the ends), View Event centres the main view (the
//!   front window's slot 29, mode 1) on the message's place (x · 0x60 + sub-x, y · 0x60 + sub-y; enabled when
//!   0 ≤ x ≤ game `+0x2D0`, 0 ≤ y ≤ `+0x2D4`, the map size in tiles: `Map_tile_at` 0x664D50 tests x < `+0x2D0`), Clear 0x69CB20
//!   deletes it from the log (0x482D00, which sets the list's new-message flag, so the next update copies the list
//!   again and shows the next message, or the previous one when it was the last).
//! - The filters: `+0x8C + k` = a tooltip saying the type no longer slows accelerated time: `MessageLog_add`
//!   0x481C20 beeps (0x6ABA50) and resets the clock speed (0x74E470) only for an unfiltered list of an unmuted log
//!   (sim::message_log applies it when the message arrives). `+0x92 + j` is the makers' gate (sim
//!   `MessageLogs::wanted`: Red..Orange by the colour of the person's gang, Police / FBI for the raid makers).
//! - Saved (run 32 H): 0x482BC0 writes the filters as one dword into chunk 9 and 0x482C50 reads it back on the
//!   local log (`sim::message_log::option_flags`, `World::values.option_flags`); [`LogUi::load_flags`] /
//!   [`LogUi::store_flags`] keep the window's copy and the World's in step. The override `+0xA4` is not saved.
//!
//! Fan "up to 8 gangs" (run 82 am, docs/fan_eight_gangs.md): in a game of more than four gangs the strip has no
//! room for filters of colour slots 4..7, so the window gets a second row under the strip ([`LogWin::row`], the
//! strip's height) with one button per colour slot 4..7 in play: the Red filter's art (strip slot 4, off; frame
//! 0x52, on) drawn in the slot's colour (`gang_colour::palette`). Zones [`FAN_ZONE`] + c - 4, no tooltip; the
//! filters are `World::fan_log_filters` (a Fan save record). A game of up to four gangs has no row (unchanged).
//!
//! Not ported: 0x482B40 (the shown message's number per list, `+0xC0 + 4 i`; nothing found reading it). The text
//! is made from the sim's message when drawn (the original copies the text made when the message was logged).

use crate::gfx::{Art, Frame};
use crate::session::Session;
use crate::windrag::{self, Borders, Geom};
use crate::{names, winframe};
use formats::spr::Sprite;
use sim::message_log::{LogMessage, TITLES};
use sim::news::Ctx;
use std::sync::OnceLock;

/// The strip `+0x40` (ctor 0x69A8E0).
pub const STRIP: usize = 0x52;
/// Corner style `+0x44`.
const STYLE: i32 = 2;
/// `Window_open`'s client size in 0x482770.
const OPEN_SIZE: (i32, i32) = (0xF0, 0x73);
/// Fills and colours (palette indices).
const TEXT_FILL: usize = 0xFB;
const COUNT_FILL: usize = 0x66;
const COUNT_INK: usize = 3;
const TITLE_INK: usize = 3;
const TEXT_INK: usize = 0;
/// The button zones.
pub const FIRST: u32 = 0x198;
pub const PREV: u32 = 0x199;
pub const NEXT: u32 = 0x19A;
pub const LAST: u32 = 0x19B;
pub const VIEW: u32 = 0x19C;
pub const CLEAR: u32 = 0x19D;
/// Fan (run 82 am): the zones of the colour slot 4..7 filter buttons (`FAN_ZONE + c - 4`).
pub const FAN_ZONE: u32 = 0x6E;

static BUTTONS: OnceLock<Vec<Sprite>> = OnceLock::new();

/// Loads `Graphics\MessageButtons.spr` (0x69AB90 loads it per window; here once).
pub fn init(g: &formats::GameDir) {
    BUTTONS.get_or_init(|| g.read("Graphics/MessageButtons.spr").ok().and_then(|d| formats::spr::parse(&d).ok()).unwrap_or_default());
}

fn buttons() -> &'static [Sprite] {
    BUTTONS.get().map_or(&[], |v| v.as_slice())
}

fn bw(i: usize) -> i32 {
    buttons().get(i).map_or(
        match i {
            0 => 48,
            1 => 96,
            _ => 24,
        },
        |s| i32::from(s.w),
    )
}

fn bh(i: usize) -> i32 {
    buttons().get(i).map_or(24, |s| i32::from(s.h))
}

/// Size of the strip sprite (`WindowIcons.spr` frame 0x51).
fn strip_size(art: &Art) -> (i32, i32) {
    art.icons.get(STRIP - 1).map_or((256, 24), |s| (i32::from(s.w), i32::from(s.h)))
}

/// The help id of a zone (0x69BE50).
pub fn help(zone: u32) -> i32 {
    match zone {
        100 => 0x59,
        9 | 0x192 => 0x215,
        0xB => 0x20B,
        0x65..=0x67 => 0x5A + (zone as i32 - 0x65),
        0x68..=0x6D => 0x21C + (zone as i32 - 0x68),
        FIRST => 0x5D,
        PREV => 0x5F,
        NEXT => 0x60,
        LAST => 0x5E,
        VIEW => 0x61,
        CLEAR => 0x62,
        _ => 0,
    }
}

/// The bar layout of 0x69AE90 in content coordinates: bar y, the x of Earliest / Previous / Next / Most Recent,
/// the end of Most Recent (`+0x15C`), View Event (`+0x164`), Clear (`+0x174`) and Clear's end (`+0x17C`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Bar {
    pub y: i32,
    pub x: [i32; 4],
    pub arrows_end: i32,
    pub view: i32,
    pub clear: i32,
    pub end: i32,
}

impl Bar {
    fn of(w: i32, content_h: i32) -> Bar {
        let x1 = bw(4);
        let x2 = x1 + bw(5);
        let x3 = x2 + bw(6);
        let view = w - bw(0);
        let clear = view + bw(2);
        Bar { y: content_h - bh(1), x: [0, x1, x2, x3], arrows_end: x3 + bw(7), view, clear, end: clear + bw(3) }
    }
}

/// The local player's log list `i` (game `+0x24D0`).
fn list(s: &Session, i: usize) -> &[LogMessage] {
    s.world.message_log.logs.get(usize::from(s.world.values.g_505)).map_or(&[], |l| l.lists[i].as_slice())
}

/// The open window.
pub struct LogWin {
    /// `+0x1B0`: the list shown.
    pub list: usize,
    /// The window's copy of the list (0x69C0F0), oldest first.
    msgs: Vec<LogMessage>,
    /// `+0x1AC` / `+0x190` − 1: the shown message.
    cur: usize,
    /// Button states by zone 0x198..0x19D (`+0x196`, `+0x195`, `+0x194`, `+0x197`, `+0x198`, `+0x199`): 0 up,
    /// 1 pressed, 2 disabled.
    pub state: [u8; 6],
    /// The button pressed (`+0x19C`, `DAT_008FCBFC`) or the strip zone held (0x736FA0 lights it).
    pressed: Option<u32>,
    /// `+0x1B8` / `+0x1C4`: text surface height and the height it opened with.
    pub text_h: i32,
    min_h: i32,
    /// Frame top-left, client size (strip included) and drag limits.
    pub geom: Geom,
    /// `+0x94`: the zone of the last hit test.
    last_zone: u32,
    /// Fan (run 82 am): the height of the colour slot 4..7 filter row under the strip (0: none, every game of up
    /// to four gangs) and the colour slots it shows, left to right.
    pub row: i32,
    pub fan_cols: Vec<usize>,
}

/// Fan (run 82 am): the colour slots 4..7 the gangs of a game of more than four gangs have (sorted; empty with up to
/// four gangs).
pub fn fan_colours(w: &sim::world::World) -> Vec<usize> {
    if w.gang_bytes() <= sim::gang_slots::ORIGINAL_GANGS {
        return Vec::new();
    }
    let mut v: Vec<usize> = (0..w.gang_count()).map(|g| crate::gang_colour::slot(w, g)).filter(|c| (4..8).contains(c)).collect();
    v.sort_unstable();
    v.dedup();
    v
}

impl LogWin {
    fn new(art: &Art, at: (i32, i32), screen: (i32, i32), fan_cols: Vec<usize>) -> LogWin {
        let mut geom = Geom::new(at.0, at.1, OPEN_SIZE.0, OPEN_SIZE.1, screen);
        let sh = strip_size(art).1;
        let row = if fan_cols.is_empty() { 0 } else { sh };
        // 0x69AB50: the content size (slot 0x6C: client h − strip h), then 0x738520(w, height(0) + h)
        let h = geom.h - sh;
        geom.h = sh + row + bh(0) + h;
        geom.moved();
        LogWin { list: 0, msgs: Vec::new(), cur: 0, state: [2; 6], pressed: None, text_h: h, min_h: h, geom, last_zone: 0, row, fan_cols }
    }

    /// The content height (client below the strip).
    fn content_h(&self) -> i32 {
        self.text_h + bh(0)
    }

    pub fn bar(&self) -> Bar {
        Bar::of(self.geom.w, self.content_h())
    }

    /// The content's top-left on the screen (`+0xB8/+0xBC`).
    pub fn content(&self, art: &Art) -> (i32, i32) {
        let b = Borders::of(art);
        (self.geom.x + b.left, self.geom.y + b.title + strip_size(art).1 + self.row)
    }

    /// Fan (run 82 am): the colour slot 4..7 filter row's button rectangles (screen x, y, w, h) with their colour
    /// slots, left to right from the client's left edge (24 pixels each, as the strip's buttons).
    pub fn fan_buttons(&self, art: &Art) -> Vec<((i32, i32, i32, i32), usize)> {
        let (cx, cy) = self.content(art);
        self.fan_cols.iter().enumerate().map(|(k, &c)| ((cx + 24 * k as i32, cy - self.row, 24, self.row), c)).collect()
    }

    /// 0x69C0F0: the window's copy of the list.
    fn reload(&mut self, s: &Session) {
        self.msgs = list(s, self.list).to_vec();
    }

    /// 0x69C370: the message with number `id`, else the first.
    fn select_id(&mut self, id: u32) {
        self.cur = self.msgs.iter().position(|m| m.id == id).unwrap_or(0);
    }

    /// 0x69C3F0: the arrows disabled at the ends (all of them for an empty list).
    fn arrow_states(&mut self) {
        let n = self.msgs.len();
        let at_first = n == 0 || self.cur == 0;
        let at_last = n == 0 || self.cur + 1 >= n;
        self.state[0] = if at_first { 2 } else { 0 };
        self.state[1] = self.state[0];
        self.state[2] = if at_last { 2 } else { 0 };
        self.state[3] = self.state[2];
    }

    /// 0x69C5A0: View Event / Clear (both disabled for an empty list; View Event also off the map) and the text
    /// surface height: the text's height when it is higher than the surface, or lower while the surface is above
    /// its opening height (so a short message after a long one can leave it below that height, as the original).
    fn render_text(&mut self, art: &Art, s: &Session) {
        self.state[4] = 2;
        self.state[5] = 2;
        let Some(m) = self.msgs.get(self.cur) else { return };
        let (x, y) = (i32::from(m.pos.x), i32::from(m.pos.y));
        let need = self.text_lines(art, s).len() as i32 * crate::msgbox::line_height(&art.font);
        if self.text_h < need || (need < self.text_h && self.min_h < self.text_h) {
            // 0x69AB90 again: the surface and the client (0x738520)
            self.text_h = need;
            self.geom.h = strip_size(art).1 + self.row + bh(0) + need;
        }
        let city = &s.world.game.city;
        let (tw, th) = (city.blocks_w as i32 * 5, city.blocks_h as i32 * 5);
        if x >= 0 && y >= 0 && x <= tw && y <= th {
            self.state[4] = 0;
        }
        self.state[5] = 0;
    }

    /// The shown message flowed in the window font at the content width (0x6A32A0(0, w), 0x6A3380).
    fn text_lines(&self, art: &Art, s: &Session) -> Vec<String> {
        let Some(m) = self.msgs.get(self.cur) else { return Vec::new() };
        let c = Ctx::new(&s.world, names::all());
        crate::gfx::flow_lines(art, &m.text(&c), self.geom.w)
    }

    /// 0x69BF60(i, −1): list `i`, its newest message.
    fn set_list(&mut self, art: &Art, s: &Session, i: usize) {
        self.list = i;
        self.reload(s);
        self.cur = self.msgs.len().saturating_sub(1);
        self.arrow_states();
        self.render_text(art, s);
    }

    /// "%d / %d" of 0x69C450 (index 0 for an empty list).
    pub fn counter(&self) -> String {
        let n = self.msgs.len();
        format!("{} / {}", if n == 0 { 0 } else { self.cur + 1 }, n)
    }

    /// The zone at (mx, my) (0x69BC30), None off the window.
    pub fn zone(&self, art: &Art, mx: i32, my: i32) -> Option<u32> {
        let g = &self.geom;
        let z = windrag::hit_test_strip((g.x, g.y, g.w, g.h), Borders::of(art), STYLE, strip_size(art), mx, my);
        if z == 0 {
            return None;
        }
        if z != 9 {
            return Some(z);
        }
        for ((x, y, w, h), c) in self.fan_buttons(art) {
            if (x..x + w).contains(&mx) && (y..y + h).contains(&my) {
                return Some(FAN_ZONE + (c - 4) as u32);
            }
        }
        let (cx, cy) = self.content(art);
        let (lx, ly) = (mx - cx, my - cy);
        let b = self.bar();
        if (b.y..b.y + bh(4)).contains(&ly) {
            if lx < b.arrows_end {
                if let Some(k) = b.x.iter().rposition(|&x| x <= lx) {
                    return Some(FIRST + k as u32);
                }
            } else if lx < b.end {
                if b.clear <= lx {
                    return Some(CLEAR);
                }
                if b.view <= lx {
                    return Some(VIEW);
                }
            }
        }
        Some(9)
    }

    /// The tooltip 0x69BC30 requests at (mx, my) (id, position), None for none; remembers the zone as `+0x94`.
    pub fn tooltip(&mut self, art: &Art, mx: i32, my: i32) -> Option<(u16, (i32, i32))> {
        let z = self.zone(art, mx, my)?;
        let prev = std::mem::replace(&mut self.last_zone, z);
        let (cx, cy) = self.content(art);
        let b = self.bar();
        let y = cy + b.y + bh(4) + 0xF;
        let tip = |id: u16, x: i32| Some((id, (cx + x, y)));
        match z {
            100..=0x6D => {
                let id = if prev < 0x68 { z - 0xB } else { z + 0x1B4 };
                Some((id as u16, windrag::strip_tip_pos(self.geom.x, self.geom.y, Borders::of(art), strip_size(art).1, z)))
            }
            FIRST => tip(0x47, b.x[0]),
            PREV => tip(0x49, b.x[1]),
            // `+0x104` = `+0x134` (Previous's x) for Next
            NEXT => tip(0x4A, b.x[1]),
            LAST => tip(0x48, b.x[3]),
            VIEW => tip(0x4B, b.view),
            CLEAR => tip(0x4C, b.clear),
            _ => None,
        }
    }

    /// Draws the window (0x69B070).
    fn draw(&self, f: &mut Frame, art: &Art, s: &Session, filter: &[bool; 4], gang_filter: &[bool; 6], fan_filter: &[bool; 4]) {
        let g = &self.geom;
        let (fx, fy, cw) = (g.x, g.y, g.w);
        let (cx, cy) = self.content(art);
        let ch = self.content_h();
        let b = self.bar();
        let saved = f.clip;
        if art.sprites.len() > 0x12 {
            winframe::draw(f, &art.rgb, &art.sprites, fx, fy, cw, g.h, STYLE);
        }
        let title = if self.msgs.is_empty() { " " } else { TITLES[self.list] };
        winframe::draw_title(f, art, fx, fy, cw, STYLE, title, TITLE_INK, 0);
        let held = self.pressed.filter(|z| (100..0x68).contains(z));
        winframe::draw_strip(f, &art.rgb, &art.icons, STRIP, fx, fy, cw, held);
        let lh = crate::msgbox::line_height(&art.font);
        let ink = art.ink.get();
        f.set_clip(cx, cy, cx + cw, cy + ch);
        // the bar row: WindowIcons frame 8 tiled
        if let Some(t) = art.icons.get(8) {
            let tw = i32::from(t.w).max(1);
            let mut x = 0;
            while x < cw + tw {
                f.sprite(&art.rgb, t, cx + x, cy + b.y);
                x += tw;
            }
        }
        // the counter surface (0x69C450)
        let (kx, kw, kh) = (cx + b.arrows_end, b.view - b.arrows_end, bh(0));
        f.set_clip(kx.max(cx), cy + b.y, (kx + kw).min(cx + cw), (cy + b.y + kh).min(cy + ch));
        f.fill(kx, cy + b.y, kw, kh, art.rgb[COUNT_FILL]);
        let t = self.counter();
        art.ink.set(Some(art.rgb[COUNT_INK]));
        f.text(art, kx + ((kw - Frame::text_width(art, &t)) >> 1), cy + b.y + ((bh(4) - lh) >> 1), &t);
        // the text surface (0x69C5A0)
        f.set_clip(cx, cy, cx + cw, cy + self.text_h.min(ch));
        f.fill(cx, cy, cw, self.text_h, art.rgb[TEXT_FILL]);
        art.ink.set(Some(art.rgb[TEXT_INK]));
        for (i, l) in self.text_lines(art, s).iter().enumerate() {
            f.text(art, cx, cy + lh * i as i32, l);
        }
        art.ink.set(ink);
        // strip buttons (0x737990, clipped at the client's right edge)
        f.clip = (saved.0, saved.1, saved.2.min(cx + cw), saved.3);
        let lit = (0..4).filter(|&k| !filter[k]).map(|k| 0x65 + k as u32).chain((0..6).filter(|&j| gang_filter[j]).map(|j| 0x75 + j as u32));
        for p in lit {
            if let Some((fr, slot)) = winframe::strip_button(STRIP, p) {
                if let Some(sp) = art.icons.get(fr) {
                    f.sprite(&art.rgb, sp, fx + winframe::LEFT + 24 * slot, fy + winframe::TOP);
                }
            }
        }
        // Fan (run 82 am): the colour slot 4..7 filter row (the bar tile, then the Red filter's art in each colour)
        if self.row > 0 {
            let ry = cy - self.row;
            f.clip = (saved.0.max(cx), saved.1.max(ry), saved.2.min(cx + cw), saved.3.min(cy));
            if let Some(t) = art.icons.get(8) {
                let tw = i32::from(t.w).max(1);
                let mut x = 0;
                while x < cw {
                    f.sprite(&art.rgb, t, cx + x, ry);
                    x += tw;
                }
            }
            let row_clip = f.clip;
            for ((x, y, w, h), c) in self.fan_buttons(art) {
                let pal = crate::gang_colour::palette(&art.rgb, c);
                f.clip = (row_clip.0.max(x), row_clip.1.max(y), row_clip.2.min(x + w), row_clip.3.min(y + h));
                if fan_filter[c - 4] {
                    if let Some(sp) = art.icons.get(0x52) {
                        f.sprite(&pal, sp, x, y);
                    }
                } else if let Some(sp) = art.icons.get(STRIP - 1) {
                    // the strip's slot 4 (the Red filter, off)
                    f.sprite(&pal, sp, x - 4 * 24, y);
                }
            }
        }
        // the buttons
        f.set_clip(cx, cy, cx + cw, cy + ch);
        let mb = buttons();
        let mut put = |fr: usize, x: i32| {
            if let Some(sp) = mb.get(fr) {
                f.sprite(&art.rgb, sp, cx + x, cy + b.y);
            }
        };
        put(1, b.x[0]);
        put(0, b.view);
        let xs = [b.x[0], b.x[1], b.x[2], b.x[3], b.view, b.clear];
        let frames = [4, 5, 6, 7, 2, 3];
        for k in 0..6 {
            match self.state[k] {
                0 => {}
                2 => put(frames[k] + 6, xs[k]),
                _ => put(frames[k], xs[k]),
            }
        }
        f.clip = saved;
    }
}

/// The message log window and the local log's settings it edits.
#[derive(Default)]
pub struct LogUi {
    pub win: Option<LogWin>,
    /// `+0xD0/+0xD4` of the local log: where the next window opens (None: (screen w − 300, 0x46), 0x47FF60).
    pub at: Option<(i32, i32)>,
    /// `+0x8C + k`: list k does not slow accelerated time (no beep, no clock reset).
    pub filter: [bool; 4],
    /// `+0x92 + j`: gang filters Red, Green, Blue, Orange, Police, FBI.
    pub gang_filter: [bool; 6],
    /// Fan (run 82 am): the filters of colour slots 4..7 (`World::fan_log_filters`; the row under the strip).
    pub fan_filter: [bool; 4],
    /// `+0xA4`: the message override button (0x482930; it also sets the log's muted flag `+0x90`).
    pub override_on: bool,
    /// `+0xAC + 4 i`: the message button i blinks until this front-end time (ms), 5 s after a new message.
    pub blink_until: [u64; 4],
    /// The local log's `added` counters already seen.
    pub added_seen: [u32; 4],
}

impl LogUi {
    /// `MessageLog_open` 0x482770(i).
    pub fn open(&mut self, s: &Session, art: &Art, i: usize, screen: (i32, i32)) {
        if i >= 4 {
            return;
        }
        let at = *self.at.get_or_insert((screen.0 - 300, 0x46));
        let w = self.win.get_or_insert_with(|| LogWin::new(art, at, screen, fan_colours(&s.world)));
        w.set_list(art, s, i);
    }

    /// The update's copy step (0x69B4B0): a new message in the shown list clears its flag and copies the list
    /// again, keeping the shown message by its number.
    pub fn update(&mut self, s: &mut Session, art: &Art) {
        let Some(w) = &mut self.win else { return };
        let g = usize::from(s.world.values.g_505);
        let Some(log) = s.world.message_log.logs.get_mut(g) else { return };
        if !std::mem::take(&mut log.alert[w.list]) {
            return;
        }
        let keep = w.msgs.get(w.cur).map_or(0, |m| m.id);
        w.reload(s);
        w.select_id(keep);
        w.arrow_states();
        w.render_text(art, s);
    }

    pub fn draw(&self, f: &mut Frame, art: &Art, s: &Session) {
        if let Some(w) = &self.win {
            w.draw(f, art, s, &self.filter, &self.gang_filter, &self.fan_filter);
        }
    }

    pub fn zone(&self, art: &Art, mx: i32, my: i32) -> Option<u32> {
        self.win.as_ref()?.zone(art, mx, my)
    }

    pub fn tooltip(&mut self, art: &Art, mx: i32, my: i32) -> Option<(u16, (i32, i32))> {
        self.win.as_mut()?.tooltip(art, mx, my)
    }

    pub fn geom(&self) -> Option<Geom> {
        self.win.as_ref().map(|w| w.geom)
    }

    pub fn set_geom(&mut self, g: Geom) {
        if let Some(w) = &mut self.win {
            w.geom = g;
        }
    }

    /// Slot 14 0x69CBD0: the base drag end, then 0x482E30 stores the frame's x / y for the next window.
    pub fn drag_end(&mut self) {
        if let Some(w) = &self.win {
            self.at = Some((w.geom.x, w.geom.y));
        }
    }

    /// A left press at (mx, my) (the update's held branch, first frame): the close box, the strip's filters, a
    /// button pressed. Returns whether the window took it.
    pub fn press(&mut self, art: &Art, mx: i32, my: i32) -> bool {
        let Some(w) = &mut self.win else { return false };
        let Some(z) = w.zone(art, mx, my) else { return false };
        match z {
            400 => self.win = None,
            100..=0x67 => {
                let k = (z - 100) as usize;
                self.filter[k] = !self.filter[k];
                w.pressed = Some(z);
            }
            0x68..=0x6D => {
                let j = (z - 0x68) as usize;
                self.gang_filter[j] = !self.gang_filter[j];
            }
            z @ FAN_ZONE..=0x71 => {
                let c = (z - FAN_ZONE) as usize;
                self.fan_filter[c] = !self.fan_filter[c];
            }
            FIRST..=CLEAR => {
                let k = (z - FIRST) as usize;
                if w.state[k] != 2 {
                    w.state[k] = 1;
                    w.pressed = Some(z);
                }
            }
            _ => {}
        }
        true
    }

    /// The left button's release at (mx, my): a pressed button acts when the mouse is still on it. Returns the map
    /// point (sub-units) View Event centres the main view on.
    pub fn release(&mut self, s: &mut Session, art: &Art, mx: i32, my: i32) -> Option<(i32, i32)> {
        let w = self.win.as_mut()?;
        let z = w.pressed.take()?;
        if !(FIRST..=CLEAR).contains(&z) {
            return None;
        }
        let k = (z - FIRST) as usize;
        let mut centre = None;
        if w.state[k] == 1 && w.zone(art, mx, my) == Some(z) {
            let n = w.msgs.len();
            match z {
                FIRST => w.cur = 0,
                PREV => w.cur = w.cur.saturating_sub(1),
                NEXT => w.cur = (w.cur + 1).min(n.saturating_sub(1)),
                LAST => w.cur = n.saturating_sub(1),
                VIEW => centre = w.msgs.get(w.cur).map(|m| place(m)),
                _ => {
                    // 0x69CB20: 0x482D00 deletes the message (and flags the list), then the copy's number becomes
                    // the next message's (the previous one's when it was the last) for the next update
                    if let Some(id) = w.msgs.get(w.cur).map(|m| m.id) {
                        let g = usize::from(s.world.values.g_505);
                        if let Some(log) = s.world.message_log.logs.get_mut(g) {
                            let before = log.lists[w.list].len();
                            log.lists[w.list].retain(|m| m.id != id);
                            if log.lists[w.list].len() != before {
                                log.alert[w.list] = true;
                            }
                        }
                        let next = if w.cur + 1 < n { Some(w.cur + 1) } else if n > 1 { Some(w.cur - 1) } else { None };
                        if let Some(j) = next {
                            w.msgs[w.cur].id = w.msgs[j].id;
                        }
                    }
                }
            }
            if matches!(z, FIRST | PREV | NEXT | LAST) {
                w.arrow_states();
                w.render_text(art, s);
            }
        }
        if w.state[k] != 2 {
            w.state[k] = 0;
        }
        centre
    }

    /// 0x481C20's `+0xAC + 4 i` = GetTickCount() + 5000 for every message added to the local log (`now` = the
    /// front end's ms clock).
    pub fn note_added(&mut self, s: &Session, now: u64) {
        let Some(log) = s.world.message_log.logs.get(usize::from(s.world.values.g_505)) else { return };
        for k in 0..4 {
            if log.added[k] != self.added_seen[k] {
                self.added_seen[k] = log.added[k];
                self.blink_until[k] = now + 5000;
            }
        }
    }

    /// 0x482800: the buttons inside their 5-s window.
    pub fn blinking(&self, now: u64) -> [bool; 4] {
        std::array::from_fn(|k| now < self.blink_until[k])
    }

    /// 0x482C50 (the loader, chunk 9): the filters from the World's option flags.
    pub fn load_flags(&mut self, w: &sim::world::World) {
        use sim::message_log::option_flags as of;
        let v = w.values.option_flags.unwrap_or(0);
        self.filter = std::array::from_fn(|k| of::list_filter(v, k));
        self.gang_filter = std::array::from_fn(|j| of::gang_filter(v, j));
        self.fan_filter = std::array::from_fn(|c| sim::message_log::fan_filter(w, c + 4));
    }

    pub fn suppress_slowdowns(&mut self, w: &mut sim::world::World) {
        self.filter = [true; 4];
        self.store_flags(w);
    }

    /// A loaded game has new lists and its own 0x482C50 filter settings.
    pub fn new_world(&mut self, w: &sim::world::World) {
        *self = Self::default();
        self.load_flags(w);
    }

    /// 0x482450 clears +0xA4 together with the local log's mute flag.
    pub fn week_clear(&mut self) {
        self.override_on = false;
    }

    /// The window's filters into the World's option flags (what 0x482BC0 saves; the sim's gate reads them).
    pub fn store_flags(&self, w: &mut sim::world::World) {
        use sim::message_log::option_flags as of;
        let mut v = w.values.option_flags.unwrap_or(0);
        for k in 0..4 {
            v = of::set_list_filter(v, k, self.filter[k]);
        }
        for j in 0..6 {
            v = of::set_gang_filter(v, j, self.gang_filter[j]);
        }
        w.values.option_flags = Some(v);
        for c in 0..4 {
            sim::message_log::set_fan_filter(w, c + 4, self.fan_filter[c]);
        }
    }

    /// Message override (`MessageLog_override` 0x482930, the views' button 0x19C): toggles `+0xA4` and the log's
    /// muted flag `+0x90`.
    pub fn toggle_override(&mut self, s: &mut Session) {
        self.override_on = !self.override_on;
        let g = usize::from(s.world.values.g_505);
        if let Some(log) = s.world.message_log.logs.get_mut(g) {
            log.muted = self.override_on;
        }
    }
}

/// A message's map point in sub-units (x · 0x60 + sub-x, y · 0x60 + sub-y).
fn place(m: &LogMessage) -> (i32, i32) {
    (i32::from(m.pos.x) * 0x60 + i32::from(m.pos.sx), i32::from(m.pos.y) * 0x60 + i32::from(m.pos.sy))
}

/// The local log's new-message flags `+0x88 + list`.
#[cfg(test)]
pub fn local_alerts(s: &Session) -> [bool; 4] {
    s.world.message_log.logs.get(usize::from(s.world.values.g_505)).map(|l| l.alert).unwrap_or_default()
}

/// Ctrl+F5..F8 (0x482960): the map point of list `i`'s newest message, None when it is empty.
pub fn newest_place(s: &Session, i: usize) -> Option<(i32, i32)> {
    list(s, i).last().map(place)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    #[ignore = "needs the installed scenario and tables"]
    fn perf_filters_reach_the_live_message_log() {
        let dir = formats::GameDir::locate(&[]).unwrap();
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut w = sim::world::World::from_save(save, tables);
        let mut ui = LogUi::default();
        w.values.option_flags = Some(1 << 6);
        ui.load_flags(&w);
        ui.suppress_slowdowns(&mut w);
        let mut loaded = LogUi::default();
        loaded.load_flags(&w);
        assert_eq!(loaded.filter, [true; 4]);
        assert!(loaded.gang_filter[5]);
    }

    #[test]
    #[ignore = "needs the installed scenario and tables"]
    fn replacing_a_game_restores_the_new_world_filters() {
        let dir = formats::GameDir::locate(&[]).unwrap();
        let tables = formats::tables::Tables::load(&dir).unwrap();
        let save = formats::save::parse(&dir.read("Scenarios/Scene1.dat").unwrap()).unwrap();
        let mut w = sim::world::World::from_save(save, tables);
        w.values.option_flags = Some((1 << 8) | (1 << 6));
        let mut ui = LogUi { filter: [true; 4], override_on: true, added_seen: [3; 4], ..Default::default() };
        ui.new_world(&w);
        assert_eq!(ui.filter, [false, true, false, false]);
        assert!(ui.gang_filter[5]);
        assert_eq!(ui.added_seen, [0; 4]);
        assert!(!ui.override_on);
    }

    #[test]
    fn weekly_clear_resets_override_but_retains_filters() {
        let mut ui = LogUi { override_on: true, filter: [true; 4], ..Default::default() };
        ui.week_clear();
        assert!(!ui.override_on);
        assert_eq!(ui.filter, [true; 4]);
    }

    #[test]
    fn strip_frames_and_help() {
        assert_eq!(winframe::strip_button(STRIP, 0x65), Some((0x31, 0)));
        assert_eq!(winframe::strip_button(STRIP, 0x68), Some((0x34, 3)));
        assert_eq!(winframe::strip_button(STRIP, 0x75), Some((0x52, 4)));
        assert_eq!(winframe::strip_button(STRIP, 0x7A), Some((0x57, 9)));
        assert_eq!(winframe::held_button(STRIP, 100), Some(0x31));
        assert_eq!(winframe::held_button(STRIP, 0x68), None);
        assert_eq!((help(100), help(0x67), help(0x6D), help(LAST), help(CLEAR)), (0x59, 0x5C, 0x221, 0x5E, 0x62));
        // the bar of a 240-wide window over a 91-high text surface (MessageButtons.spr sizes)
        let b = Bar::of(240, 91 + 24);
        assert_eq!((b.y, b.x, b.arrows_end, b.view, b.clear, b.end), (91, [0, 24, 48, 72], 96, 192, 216, 240));
    }

    /// Week 25.011 with two messages (the `--demo-msg` ones) in list 0: the window opens at (800 − 300, 0x46) on the
    /// newest, the arrows move and disable at the ends, the strip toggles the filters, Clear deletes the shown
    /// message (the update then shows the remaining one), the close box closes and the next window opens where a
    /// drag end left the last; writes `message_log.png` to the temp dir.
    #[test]
    fn window_open_navigate_clear() {
        let Ok(g) = formats::GameDir::locate(&["--game-dir".into(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../re/original").into()]) else { return };
        if !g.has_executable() {
            return;
        }
        init(&g);
        let art = Art::load(&g).unwrap();
        let Some(mut s) = crate::testdata::session(&g, "Week 25.011") else { return; };
        let boss = s.world.gangs[usize::from(s.world.values.g_505)].boss;
        let p = sim::message_log::pos_of(&s.world, boss).unwrap();
        let f = s.world.obj(boss).data.hood_base().map_or(0, |h| h.flags);
        sim::message_log::under_attack(&mut s.world, boss, f, p);
        sim::message_log::fight(&mut s.world, boss, f, p);
        let mut ui = LogUi::default();
        ui.open(&s, &art, 0, (800, 600));
        ui.update(&mut s, &art);
        assert!(!local_alerts(&s)[0]);
        let w = ui.win.as_ref().unwrap();
        assert_eq!((w.geom.x, w.geom.y, w.geom.w), (500, 0x46, 240));
        assert_eq!((w.counter(), w.state), ("2 / 2".to_string(), [0, 0, 2, 2, 0, 0]));
        let (cx, cy) = w.content(&art);
        let b = w.bar();
        let at = |x: i32| (cx + x + 2, cy + b.y + 2);
        assert_eq!(w.zone(&art, at(b.x[0]).0, at(0).1), Some(FIRST));
        assert_eq!(w.zone(&art, at(b.clear).0, at(0).1), Some(CLEAR));
        // Earliest: 1 / 2, the left arrows disabled
        assert!(ui.press(&art, at(b.x[0]).0, at(0).1));
        assert_eq!(ui.win.as_ref().unwrap().state[0], 1);
        assert_eq!(ui.release(&mut s, &art, at(b.x[0]).0, at(0).1), None);
        let w = ui.win.as_ref().unwrap();
        assert_eq!((w.counter(), w.state[..4].to_vec()), ("1 / 2".to_string(), vec![2, 2, 0, 0]));
        // a press released elsewhere does nothing
        ui.press(&art, at(b.x[2]).0, at(0).1);
        ui.release(&mut s, &art, 5, 5);
        assert_eq!(ui.win.as_ref().unwrap().counter(), "1 / 2");
        // View Event gives the message's map point
        ui.press(&art, at(b.view).0, at(0).1);
        let c = ui.release(&mut s, &art, at(b.view).0, at(0).1);
        assert_eq!(c, Some((i32::from(p.x) * 0x60 + i32::from(p.sx), i32::from(p.y) * 0x60 + i32::from(p.sy))));
        // the strip: list filter 0 and the Red gang filter
        let (fx, fy) = (500 + 4, 0x46 + 21 + 5);
        ui.press(&art, fx + 2, fy);
        ui.press(&art, fx + 4 * 24 + 2, fy);
        assert!(ui.filter[0] && ui.gang_filter[0]);
        // Clear: the first message goes, the next update shows the other one
        ui.press(&art, at(b.clear).0, at(0).1);
        ui.release(&mut s, &art, at(b.clear).0, at(0).1);
        assert_eq!(list(&s, 0).len(), 1);
        ui.update(&mut s, &art);
        assert_eq!(ui.win.as_ref().unwrap().counter(), "1 / 1");
        let mut fr = Frame::new(800, 600);
        ui.draw(&mut fr, &art, &s);
        let _ = std::fs::write(std::env::temp_dir().join("message_log.png"), platform::png::encode(&fr.px, 800, 600));
        // a drag end stores the place; the close box closes; the next window opens there
        let mut g2 = ui.geom().unwrap();
        (g2.x, g2.y) = (100, 200);
        ui.set_geom(g2);
        ui.drag_end();
        assert!(ui.press(&art, 100 + 4 + 5, 200 + 10));
        assert!(ui.win.is_none());
        ui.open(&s, &art, 1, (800, 600));
        let w = ui.win.as_ref().unwrap();
        assert_eq!((w.geom.x, w.geom.y, w.counter()), (100, 200, "0 / 0".to_string()));
    }

    /// Run 32 H: the filters go into the chunk-9 option flags (0x482BC0 layout) and back (0x482C50); the gang filter
    /// of the gang's colour (`+0x92 + colour`) stops the makers on the local log; a new message starts the 5-s blink.
    #[test]
    fn filters_saved_gate_and_blink() {
        let Ok(g) = formats::GameDir::locate(&["--game-dir".into(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../re/original").into()]) else { return };
        if !g.has_executable() {
            return;
        }
        let Some(mut s) = crate::testdata::session(&g, "Week 25.011") else { return; };
        s.world.values.option_flags = Some(0);
        let gang = usize::from(s.world.values.g_505);
        let colour = usize::from(s.world.values.g_214[gang]);
        let mut ui = LogUi::default();
        ui.filter[2] = true;
        ui.gang_filter[colour] = true;
        ui.gang_filter[5] = true;
        ui.store_flags(&mut s.world);
        assert_eq!(s.world.values.option_flags, Some((1 << 16) | (1 << (1 + colour)) | (1 << 6)));
        let mut back = LogUi::default();
        back.load_flags(&s.world);
        assert_eq!((back.filter, back.gang_filter), (ui.filter, ui.gang_filter));
        let boss = s.world.gangs[gang].boss;
        let p = sim::message_log::pos_of(&s.world, boss).unwrap();
        let f = s.world.obj(boss).data.hood_base().map_or(0, |h| h.flags);
        sim::message_log::under_attack(&mut s.world, boss, f, p);
        assert!(list(&s, 0).is_empty());
        // the filter off: the message comes, the button blinks for 5 s
        ui.gang_filter[colour] = false;
        ui.store_flags(&mut s.world);
        sim::message_log::under_attack(&mut s.world, boss, f, p);
        assert_eq!(list(&s, 0).len(), 1);
        ui.note_added(&s, 1000);
        assert_eq!(ui.blinking(5999), [true, false, false, false]);
        assert_eq!(ui.blinking(6000), [false; 4]);
    }
}
