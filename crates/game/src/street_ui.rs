// SPDX-License-Identifier: GPL-3.0-or-later
//! The street view in the front end: snapshot (`--png … --view street`), the window state, scrolling, clicks and
//! the switch to and from the City Plan (docs/systems/street_view.md).

use crate::gfx::{Art, Frame};
use crate::plan::{Selection, View, BLOCK};
use crate::session::Session;
use crate::street::{map_units, Item, ItemKind, Objects, StreetArt, StreetView, Thing};
use crate::street_draw::{draw, first_zoomed, one_x_of, Canvas, DrawOpts, StreetMap, ZoomMap};

fn view_canvas(w: i32, h: i32) -> Canvas {
    if i64::from(w) * i64::from(h) > 1024 * 768 { Canvas::new_sparse(w, h) } else { Canvas::new(w, h) }
}

fn copy_street_pixels(frame: &mut Frame, canvas: &Canvas, rgb: &[u32; 256], x: i32, y: i32) {
    let (x0, x1) = (x.max(0), (x + canvas.w).min(frame.w));
    let (y0, y1) = (y.max(0), (y + canvas.h).min(frame.h));
    if x0 >= x1 || y0 >= y1 { return; }
    let (fw, sw) = (frame.w as usize, canvas.w as usize);
    let (width, height) = ((x1 - x0) as usize, (y1 - y0) as usize);
    let (sx0, sy0) = ((x0 - x) as usize, (y0 - y) as usize);
    let convert = |first_row: usize, dst: &mut [u32]| {
        let nrows = dst.len() / fw;
        for row in 0..nrows {
            let src = &canvas.px[(sy0 + first_row + row) * sw + sx0..(sy0 + first_row + row) * sw + sx0 + width];
            let out = &mut dst[row * fw + x0 as usize..row * fw + x0 as usize + width];
            for (d, &p) in out.iter_mut().zip(src) {
                *d = rgb[usize::from(p)];
            }
        }
    };
    let threads = if width * height < 500_000 {
        1
    } else {
        std::thread::available_parallelism().map_or(4, |n| n.get()).clamp(1, 8)
    };
    let rows = height.div_ceil(threads.max(1));
    if threads <= 1 || height <= rows {
        convert(0, &mut frame.px[y0 as usize * fw..y1 as usize * fw]);
    } else {
        std::thread::scope(|scope| {
            let mut bands = frame.px[y0 as usize * fw..y1 as usize * fw].chunks_mut(rows * fw).enumerate();
            let first = bands.next();
            for (i, band) in bands {
                let convert = &convert;
                scope.spawn(move || convert(i * rows, band));
            }
            if let Some((i, band)) = first {
                convert(i * rows, band);
            }
        });
    }
}
use sim::world::ObjId;

/// The automatic scroll of the street view (0x707EB0): target scroll, step shift, turn the view at the end.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct AutoScroll {
    pub to: (i32, i32),
    pub shift: u32,
    pub flip: bool,
}

/// The street view of a session: art, static map tables, scroll position, the last frame's items.
pub struct Street {
    pub art: StreetArt,
    pub map: StreetMap,
    pub view: StreetView,
    pub canvas: Canvas,
    /// Cut-away on (game `+0x2534`, key B; the game object's ctor 0x650EE0 sets 1).
    pub cut: bool,
    /// Game `+0x984` (toolbar Remove Buildings 0x6D toggles it; the ctor sets 1): the cut only within the view's
    /// rectangle ([`crate::street_draw::CutRect`]); 0 cuts every block.
    pub rect: bool,
    /// `+0x2538` / `+0x253C`: 35 / 35 for a 640-pixel screen, else 45 / 10.
    pub pct: (i32, i32),
    /// Flip Screen pressed (window `+0x148`): the strip lights Flip, the client's cursor is 0x13 and the next press
    /// on the map picks the block to turn the view around ([`Street::flip_click`]).
    pub flip_pending: bool,
    /// The automatic scroll of 0x707EB0 (window `+0x144`): target `+0x120/+0x124`, step shift `+0x128`, flip at the
    /// end `+0x140`.
    pub auto: Option<AutoScroll>,
    /// The client's top-left on the screen (`+0xA8/+0xAC`; set by the front end, (4, 45) below the frame's title
    /// bar and icon strip): view pixel = screen point − `at`.
    pub at: (i32, i32),
    /// Run 58 c (owner play-test M3): the right button was pressed on the client and is held (window `+0x8C`): the
    /// last screen point of its drag scroll ([`Street::right_drag`]).
    pub rdrag: Option<(i32, i32)>,
    /// Run 81 a: the client's size on the screen (the view's size without the Fan street zoom).
    pub size: (i32, i32),
    /// The zoom in quarters (4 = 1x; 1..3 zoom out, 5..12 zoom in). The view is the truth the hit tests and the
    /// canvas are laid out from, also below 1x where no upscaler exists.
    zoom_q: i32,
    /// Where the last drawn picture lay ([`ZoomMap`]; the identity at 1x): the hit tests' client -> view map.
    view_map: ZoomMap,
    /// Run 81 a: the Fan street zoom's fine offset (zoomed pixels, [`ZoomMap::g0`] past the scroll's own place) that
    /// keeps the map point under the mouse in place when the wheel zooms (the scroll x is a multiple of 4), valid
    /// while the scroll and flip stay `fine_for`.
    fine: (i32, i32),
    fine_for: (i32, i32, bool),
    last: (Vec<Item>, Objects),
}

/// The street zoom levels in quarters: 0.25x, 0.5x, 0.75x, 1x, 1.25x, 1.5x, 1.75x, 2x, 2.5x, 3x. The original
/// and the Fan edition never go below 1x; the street-zoom mod may (owner request: see more of the city), by
/// drawing the street into a larger virtual frame and scaling it down to the window. A third (0.33x) is not a
/// step because the zoom is kept in quarters (exact integer arithmetic everywhere).
pub const ZOOM_STEPS: [i32; 10] = [1, 2, 3, 4, 5, 6, 7, 8, 10, 12];

/// The zoom level `n` steps (wheel notches, > 0 in) from `q` quarters, through every step of [`ZOOM_STEPS`]
/// (the street-zoom mod may go below 1x).
pub fn zoom_step(q: i32, n: i32) -> i32 {
    let i = ZOOM_STEPS.iter().position(|&s| s >= q).unwrap_or(ZOOM_STEPS.len() - 1) as i32;
    // a level between two steps: the first step in that direction
    let i = if n > 0 && ZOOM_STEPS[i as usize] > q { i - 1 } else { i };
    ZOOM_STEPS[(i + n).clamp(0, ZOOM_STEPS.len() as i32 - 1) as usize]
}

/// The Fan edition's zoom steps: 1x .. 3x only. The Fan build's own wheel / F9 never go below 1x (the
/// original has no zoom at all); only the street-zoom mod does, which is why the two step helpers differ.
pub fn zoom_step_fan(q: i32, n: i32) -> i32 {
    zoom_step(q, n).clamp(4, 12)
}

/// Smooth mode uses the edge-aware sprite scaler at fractional zooms; sharp mode repeats source pixels.
/// Integer zooms and the existing area-filtered zoom-out path are unaffected.
// The mod layer's street zoom asks it in a `mods` build, the tests always (so dead code outside them).
#[cfg_attr(not(test), allow(dead_code))]
pub fn sharp_fractional_zoom(q: i32, smooth: bool) -> bool {
    q > 4 && q % 4 != 0 && !smooth
}

/// The view (canvas) size that a `cw` x `ch` client needs at `q` quarters: the client / zoom plus room for the
/// scroll's rounding and the fine offset ([`Street::zoom_at`]). Below 1x (q < 4) the virtual frame is *bigger*
/// than the client (0.5x: twice as wide and high) and is scaled down to the client at the end of the drawing.
pub fn view_size(q: i32, (cw, ch): (i32, i32)) -> (i32, i32) {
    if q == 4 {
        (cw, ch)
    } else {
        ((4 * cw + q - 1) / q + 7, (4 * ch + q - 1) / q + 3)
    }
}

/// Map-world pixel at the centre of tile `(x, y)`; the camera applies its normal map-boundary clamp.
fn tile_centre(x: i32, y: i32) -> (i32, i32) {
    (x * 0x60 + 0x30, y * 0x60 + 0x30)
}

/// Map units per City Plan pixel (a 480-unit block is 32 plan pixels).
const PLAN_UNITS: i32 = 480 / BLOCK;

/// The cut-away percentages `+0x2538` / `+0x253C` for a street view client `w` pixels wide: 35 / 35 at 640 x 480
/// (client 632), else 45 / 10 (0x72BD40..: `cmp [0x7C0028], 0x280`; run 69 a: EmuMarker.java "street" at 640 x 480).
pub fn cut_pct(w: i32) -> (i32, i32) {
    if w <= 640 {
        (35, 35)
    } else {
        (45, 10)
    }
}

impl Street {
    /// Opens the view at the player's headquarters (`StreetView_ctor` 0x706E30 centres on gang `+0x2D0`
    /// (tile x, y) and `+0x2D4` (sub-tile)).
    pub fn new(g: &formats::GameDir, s: &Session, w: i32, h: i32) -> Result<Street, String> {
        let art = StreetArt::load(g)?;
        let map = StreetMap::new(&s.world);
        let mut st = Street {
            art,
            map,
            view: StreetView { sx: 0, sy: 0, w, h, flip: false },
            canvas: view_canvas(w, h),
            cut: true,
            rect: true,
            pct: cut_pct(w),
            flip_pending: false,
            auto: None,
            at: (0, 0),
            rdrag: None,
            size: (w, h),
            zoom_q: 4,
            view_map: ZoomMap { q: 4, g0: (0, 0), o: (0, 0) },
            fine: (0, 0),
            fine_for: (0, 0, false),
            last: Default::default(),
        };
        st.centre_on_hq(s);
        Ok(st)
    }

    /// The actor projection already built by the last draw. Reusing it for mod snapshots avoids
    /// a second full-city projection on every HUD frame; a not-yet-drawn view returns None.
    #[cfg(feature = "mods")]
    pub fn drawn_objects(&self) -> Option<&Objects> {
        (!self.last.0.is_empty()).then_some(&self.last.1)
    }

    /// A load / new city / restart replaced the world in place (main.rs `new_world_ui`): the map again from the new
    /// world, the last frame's item cache dropped, no automatic scroll, centred on the new headquarters.
    pub fn new_world(&mut self, s: &Session) {
        self.map = StreetMap::new(&s.world);
        self.last = Default::default();
        self.auto = None;
        self.flip_pending = false;
        self.centre_on_hq(s);
    }

    pub fn centre_on_hq(&mut self, s: &Session) {
        let p = &sim::week::gang_data(&s.world, s.player()).pos_2d0;
        let (x, y) = if p.x >= 0 { (map_units(p.x, p.f_4), map_units(p.y, p.f_5)) } else { (100 * 96, 80 * 96) };
        self.view.centre_on(x, y, &s.world);
    }

    /// Centre on tile (x, y), using the street camera's normal clamping path.
    pub fn centre_on_tile(&mut self, s: &Session, x: i32, y: i32) {
        let (x, y) = tile_centre(x, y);
        self.view.centre_on(x, y, &s.world);
    }

    /// Street view → City Plan (`StreetView_switch_view` 0x707B80, zone 0x66 / key Insert): the plan is centred on
    /// the map point at the street view's centre.
    pub fn to_plan(&self, plan: &mut View, s: &Session) {
        let (x, y) = self.view.centre();
        plan.centre(x / PLAN_UNITS, y / PLAN_UNITS, &s.world);
    }

    /// The press on the map while Flip Screen is pending (`StreetView_update` 0x709380 at 0x70A0CB, zone 9, mouse not
    /// captured): `+0x148` = 0; the map point under the mouse (0x7381B0), its tile (/ 0x60), the centre of that
    /// tile's 5 x 5 block ((t − t mod 5) · 0x60 + 0xF0); the scroll that centres it (0x737F20, x rounded down to
    /// a multiple of 4) is the automatic scroll's target (`+0x144` = 1, shift `+0x128` = 2, flip at the end
    /// `+0x140` = 1; the mouse is captured meanwhile). The press then goes on to the map click (0x708470).
    pub fn flip_click(&mut self, px: i32, py: i32) {
        self.flip_pending = false;
        let (x, y) = self.view.map_at(px, py);
        let (tx, ty) = (x / 0x60, y / 0x60);
        let (cx, cy) = ((tx - tx % 5) * 0x60 + 0xF0, (ty - ty % 5) * 0x60 + 0xF0);
        let (sx, sy) = StreetView::scroll_for(cx, cy, self.view.w, self.view.h, self.view.flip);
        self.auto = Some(AutoScroll { to: (sx & !3, sy), shift: 2, flip: true });
    }

    /// One step of the automatic scroll (0x707EB0, every frame while `+0x144`): x moves by |dx| >> shift + 1 (at
    /// least 4), y by |dy| >> shift + 1, x rounded down to a multiple of 4; at the target the scroll ends and, with
    /// `+0x140`, the view turns around its centre (0x738070: scroll ± (client w, client h + 0xC0)) and `+0x13C`
    /// toggles. Returns whether it still runs. The key that aborts it (`DAT_008FCC5C`, read only at 0x707EB1) is
    /// key table 0x8FCC10 + 0x4C = scan code 0x4C (numpad 5), only without an edit focus (`DAT_007B3B80` = 0): it
    /// clears `+0x144` / `+0x140` (no turn) and 0x7B3B7C. Not handled here (front-end gap).
    pub fn auto_step(&mut self) -> bool {
        let Some(a) = self.auto else { return false };
        let v = &mut self.view;
        let (tx, ty) = a.to;
        let dx = (((tx - v.sx).abs() >> a.shift) + 1).max(4);
        let dy = ((ty - v.sy).abs() >> a.shift) + 1;
        if v.sx < tx {
            v.sx += dx;
        }
        if tx < v.sx {
            v.sx -= dx;
        }
        if v.sy < ty {
            v.sy += dy;
        }
        if ty < v.sy {
            v.sy -= dy;
        }
        v.sx &= !3;
        if (v.sx, v.sy) != (tx, ty) {
            return true;
        }
        self.auto = None;
        if a.flip {
            let k = if v.flip { -1 } else { 1 };
            v.sx += k * v.w;
            v.sy += k * (v.h + 0xC0);
            v.flip = !v.flip;
        }
        false
    }

    /// Flip Screen (zone 0x6C, window `+0x13C`): turn the view by 180° around its centre.
    pub fn toggle_flip(&mut self, s: &Session) {
        let (x, y) = self.view.centre();
        self.view.flip = !self.view.flip;
        self.view.centre_on(x, y, &s.world);
    }

    /// Scroll by (dx, dy) world pixels, keeping the centre on the map (0x7079B0).
    pub fn scroll(&mut self, dx: i32, dy: i32, s: &Session) {
        let k = if self.view.flip { -1 } else { 1 };
        self.view.sx += dx * k;
        self.view.sy += dy * k;
        self.view.clamp(&s.world);
    }

    /// The right button at screen point (fx, fy) (`held`): `StreetView_drag_move` 0x7079B0 (slot 19, while the
    /// window's right drag `+0x8C` is on) scrolls by the mouse's move (both axes negated while flipped `+0x13C`;
    /// `DAT_00902C54` would invert y, not set here), x rounded down to a multiple of 4, the centre clamped. A drag
    /// starts on the client. Owner play-test M3 (run 58 c): the port had only the Rooftop view's drag.
    pub fn right_drag(&mut self, held: bool, fx: i32, fy: i32, s: &Session) {
        let q = self.q();
        let on = fx >= self.at.0 && fy >= self.at.1 && fx < self.at.0 + self.size.0 && fy < self.at.1 + self.size.1;
        match (held, self.rdrag) {
            (true, Some((px, py))) => {
                // run 79 e / 81 a: with the Fan street zoom the map follows the mouse (whole view pixels; the rest
                // of the move is kept for the next one)
                let (dx, dy) = ((4 * (fx - px)).div_euclid(q), (4 * (fy - py)).div_euclid(q));
                self.scroll(dx, dy, s);
                self.view.sx &= !3;
                self.rdrag = Some((px + (dx * q).div_euclid(4), py + (dy * q).div_euclid(4)));
            }
            (true, None) if on => self.rdrag = Some((fx, fy)),
            (true, None) => {}
            (false, _) => self.rdrag = None,
        }
    }

    pub fn opts(&self, s: &Session) -> DrawOpts {
        self.opts_for(s, &self.view, true)
    }

    /// The drawing settings for `view`: the street view itself (`main`) or a person popup's map (0x4A8D10 passes
    /// param 9 = 0 to `StreetDraw_region`, so its cut rectangle is the half in front of its centre).
    pub fn opts_for(&self, s: &Session, view: &crate::street::StreetView, main: bool) -> DrawOpts {
        let gang = sim::week::gang_data(&s.world, s.player()).gang_index;
        let rect = self.rect.then(|| crate::street_draw::CutRect::of(view, main, self.pct));
        DrawOpts { player_gang: gang, colours: s.world.values.g_214.to_le_bytes(), fan_colours: fan_colours(&s.world), cut: self.cut, rect }
    }

    /// Run 69 d: writes the marker counts the last drawing stepped (`Canvas::counters`) into the world, once.
    pub fn take_counters(&mut self, w: &mut sim::world::World) {
        let c = std::mem::take(&mut self.canvas.counters);
        crate::street_draw::apply_counters(w, &c);
    }

    /// Run 79 e / 81 a: the Fan street zoom, `q` quarters (4 = 1x .. 12 = 3x, [`ZOOM_STEPS`]; docs/fan_pixel_filter.md
    /// steps 2 and 3): the view shows the `cw`x`ch` client's area divided by the zoom, drawn that much bigger from
    /// upscaled sprites (palette `pal`); 4 = the plain view of the whole client. The map point at the client's centre
    /// stays there. Drawing only: the World never reads it (the view size never reaches the simulation,
    /// hires_tests.rs).
    pub fn set_zoom(&mut self, q: i32, pal: &[u32; 256], (cw, ch): (i32, i32), s: &Session) {
        if (q.clamp(1, 12), (cw, ch)) == (self.q(), self.size) {
            return;
        }
        self.zoom_at(q, pal, (cw, ch), (cw / 2, ch / 2), s);
    }

    /// Run 81 a: the Fan street zoom to `q` quarters (the mouse wheel) keeping the map point under client pixel
    /// (cx, cy) under it, as map programs do: exactly when zoomed (the fine offset [`Street::fine`]), to within the
    /// scroll's 4-pixel x step at 1x (the 1x view is the original's, no offset).
    pub fn zoom_at(&mut self, q: i32, pal: &[u32; 256], (cw, ch): (i32, i32), (cx, cy): (i32, i32), s: &Session) {
        let q = q.clamp(1, 12);
        let m = self.zoom_map();
        // the anchored point under the pointer's pixel centre, and the new screen origin that keeps it there
        let a = |g0: i32, c: i32| f64::from(4 * (g0 + c) + 2) / f64::from(m.q);
        let g = |a: f64, c: i32| ((a * f64::from(q) - 2.0) / 4.0).round() as i32 - c;
        let g0 = (g(a(m.g0.0, cx), cx), g(a(m.g0.1, cy), cy));
        // the scroll: the anchored 1x pixel at the client's left / top (x down to a multiple of 4). At every zoom
        // the client covers the whole canvas (below 1x each client pixel covers several frame pixels), so the
        // canvas's origin is the client's origin's map pixel.
        let (w, h) = view_size(q, (cw, ch));
        let o = (one_x_of(g0.0, q), one_x_of(g0.1, q));
        let flip = self.view.flip;
        (self.view.sx, self.view.sy) = if flip { (-o.0, -o.1) } else { o };
        if (w, h) != (self.canvas.w, self.canvas.h) {
            let zoom = self.canvas.zoom.take();
            self.canvas = view_canvas(w, h);
            self.canvas.zoom = zoom;
        }
        // Fan, more than four gangs (run 82 aa): the upscaler sees the street palette's gang colours
        let pal = crate::street::street_palette(pal, fan_colours(&s.world).is_some());
        self.canvas.set_zoom(q, (cw, ch), &pal);
        self.zoom_q = q;
        self.view.w = w;
        self.view.h = h;
        self.size = (cw, ch);
        // the original picks the cut-away percentages by the screen's width: the client's, whatever the zoom
        self.pct = cut_pct(cw);
        self.last = Default::default();
        self.fine = if q > 4 { (g0.0 - first_zoomed(o.0, q), g0.1 - first_zoomed(o.1, q)) } else { (0, 0) };
        self.fine_for = (self.view.sx, self.view.sy, flip);
        self.view.clamp(&s.world);
        let map = self.zoom_map();
        self.view_map = map;
        self.canvas.set_zoom_map(map.g0, map.o);
    }

    /// Run 81 a: the view the sounds are heard from (`StreetView::ear`): unzoomed the view's own; with the Fan street
    /// zoom the 1x view of the whole client at the map point under the client's centre, so the zoom never changes
    /// what is heard, nor the ambient scan's C-runtime draws.
    pub fn ear(&self) -> StreetView {
        if self.q() == 4 {
            return self.view.ear();
        }
        let m = self.zoom_map();
        let (x, y) = self.view.map_at(m.view_of(self.size.0 / 2, 0), m.view_of(self.size.1 / 2, 1));
        let (sx, sy) = StreetView::scroll_for(x, y, self.size.0, self.size.1, self.view.flip);
        StreetView { sx: sx & !3, sy, w: self.size.0, h: self.size.1, flip: self.view.flip }.ear()
    }

    /// The zoom in quarters (4: none; below 4 the view is scaled down).
    pub fn q(&self) -> i32 {
        self.zoom_q
    }

    /// Run 81 a: where the zoomed picture of the current scroll lies ([`ZoomMap`]; without a zoom the identity).
    pub fn zoom_map(&self) -> ZoomMap {
        let q = self.q();
        let v = &self.view;
        let o = if v.flip { (-v.sx, -v.sy) } else { (v.sx, v.sy) };
        let fine = if self.fine_for == (v.sx, v.sy, v.flip) { self.fine } else { (0, 0) };
        ZoomMap { q, g0: (first_zoomed(o.0, q) + fine.0, first_zoomed(o.1, q) + fine.1), o }
    }

    /// The map of the last drawn picture (what the hit tests on the canvas use): client pixel -> view pixel.
    /// It is kept for every zoom, also below 1x where the canvas has no upscaler ([`Street::render`] scales
    /// the larger virtual frame down instead).
    pub fn client_map(&self) -> ZoomMap {
        self.view_map
    }

    /// The screen point at the middle of view pixel (cx, cy) (the inverse of `street_balloons::client`).
    pub fn to_screen(&self, cx: i32, cy: i32) -> (i32, i32) {
        let m = self.client_map();
        let mid = |v: i32, axis: usize| (m.screen_of(v, axis) + m.screen_of(v + 1, axis)) / 2;
        (self.at.0 + mid(cx, 0), self.at.1 + mid(cy, 1))
    }

    /// The original street collector updates walkers before making their
    /// draw records. Hit tests and copies of an already drawn frame are pure.
    pub fn prepare_people(&self, s: &mut Session) {
        let ids = crate::street::periodic_people(&s.world, &self.map.tiles, &self.view);
        let tick = &mut s.tick;
        crate::crt::on_main(&mut s.world, |w| sim::tick::run::street_periodic(w, tick, &ids));
    }

    /// Draws the view into the frame at (x, y) (with the zoom: the zoomed picture, the client's size).
    pub fn render(&mut self, f: &mut Frame, art: &Art, s: &Session, x: i32, y: i32) {
        #[cfg(feature = "mods")]
        if !cfg!(test) {
            let sharp = crate::mods_glue::street_zoom_smooth().is_some_and(|smooth| sharp_fractional_zoom(self.q(), smooth));
            if let Some(zoom) = &mut self.canvas.zoom {
                zoom.sharp = sharp;
            }
        }
        let opts = self.opts(s);
        let map = self.zoom_map();
        // Every camera move (drag, scroll, follow) changes the picture's origin. Hit tests must map
        // through this *drawn* picture, not the previous zoom_at; otherwise a click after panning
        // targets the wrong tile, especially at the coarse below-1x steps.
        self.view_map = map;
        self.canvas.set_zoom_map(map.g0, map.o);
        let profile = crate::street_draw::timing_enabled();
        let draw_start = profile.then(std::time::Instant::now);
        self.last = draw(&mut self.canvas, &self.art, &s.world, &self.map, &self.view, &opts);
        let draw_ms = draw_start.map_or(0.0, |t| t.elapsed().as_secs_f64() * 1e3);
        let copy_start = profile.then(std::time::Instant::now);
        let c = &self.canvas;
        // Fan, more than four gangs (run 82 aa): the street palette with the colours of slots 4..7
        let pal = crate::street::street_palette(&art.rgb, opts.fan_colours.is_some());
        let rgb: &[u32; 256] = &pal;
        if let Some(z) = &c.zoom {
            let (zw, zh) = (z.w, z.h);
            let (x0, x1) = (x.max(0), (x + zw).min(f.w));
            for yy in y.max(0)..(y + zh).min(f.h) {
                let src = &z.px[((yy - y) * zw + x0 - x) as usize..((yy - y) * zw + x1 - x) as usize];
                let dst = &mut f.px[(yy * f.w + x0) as usize..(yy * f.w + x1) as usize];
                for (d, &p) in dst.iter_mut().zip(src) {
                    *d = rgb[usize::from(p)];
                }
            }
            if profile {
                eprintln!("street-frame {}x{} draw={:.3}ms copy={:.3}ms", self.view.w, self.view.h,
                    draw_ms, copy_start.unwrap().elapsed().as_secs_f64() * 1e3);
            }
            return;
        }
        if self.zoom_q < 4 {
            self.downscale(f, rgb, x, y);
            if profile {
                eprintln!("street-frame {}x{} draw={:.3}ms copy/downscale={:.3}ms", self.view.w, self.view.h,
                    draw_ms, copy_start.unwrap().elapsed().as_secs_f64() * 1e3);
            }
            return;
        }
        copy_street_pixels(f, c, rgb, x, y);
        if profile {
            eprintln!("street-frame {}x{} draw={:.3}ms palette-copy={:.3}ms", self.view.w, self.view.h,
                draw_ms, copy_start.unwrap().elapsed().as_secs_f64() * 1e3);
        }
    }

    /// Below 1x: the larger virtual frame, scaled down to the client with a box / area filter (each client pixel
    /// is the mean of the frame pixels it covers, through the same [`ZoomMap`] the hit tests use, so a click
    /// picks what is drawn under it). The x boundaries are shared by every row, and 2x2 / 4x4
    /// blocks use shift divisions; the red + blue totals share a 64-bit accumulator without carry.
    fn downscale(&self, f: &mut Frame, rgb: &[u32; 256], x: i32, y: i32) {
        let c = &self.canvas;
        let m = self.view_map;
        let (cw, ch) = self.size;
        let mut cols = Vec::with_capacity(cw.max(0) as usize);
        for cx in 0..cw {
            if !(0..f.w).contains(&(x + cx)) { continue; }
            let (a, b) = (one_x_of(m.g0.0 + cx, m.q) - m.o.0, one_x_of(m.g0.0 + cx + 1, m.q) - m.o.0);
            let (a, b) = (a.clamp(0, c.w), b.clamp(0, c.w));
            if a < b { cols.push((x + cx, a, b)); }
        }
        let (fw, fh) = (f.w as usize, f.h as usize);
        let draw_rows = |start_row: usize, frame_rows: &mut [u32]| {
            for (i, row) in frame_rows.chunks_exact_mut(fw).enumerate() {
                let fy = (start_row + i) as i32;
                let cy = fy - y;
                if cy < 0 || cy >= ch { continue; }
                // Exactly the same client -> view map as the hit tests, including partial edge blocks.
                let (a, b) = (one_x_of(m.g0.1 + cy, m.q) - m.o.1, one_x_of(m.g0.1 + cy + 1, m.q) - m.o.1);
                let (y0, y1) = (a.clamp(0, c.h), b.clamp(0, c.h));
                if y1 <= y0 { continue; }
                for &(fx, x0, x1) in &cols {
                    let (mut rb, mut green) = (0u64, 0u32);
                    for yy in y0..y1 {
                        let first = (yy * c.w + x0) as usize;
                        let last = (yy * c.w + x1) as usize;
                        for &index in &c.px[first..last] {
                            let p = rgb[index as usize];
                            // At most 25 * 255 per lane: the blue total cannot carry into red.
                            rb += u64::from(p & 0x00ff_00ff);
                            green += (p >> 8) & 0xff;
                        }
                    }
                    let n = ((x1 - x0) * (y1 - y0)) as u32;
                    let (red, green, blue) = match n {
                        16 => ((rb >> 20) as u32, green >> 4, ((rb & 0xffff) >> 4) as u32),
                        4 => ((rb >> 18) as u32, green >> 2, ((rb & 0xffff) >> 2) as u32),
                        _ => ((rb >> 16) as u32 / n, green / n, (rb & 0xffff) as u32 / n),
                    };
                    row[fx as usize] = (red << 16) | (green << 8) | blue;
                }
            }
        };
        // Two workers at the expensive 0.25x step, never more; each owns disjoint frame rows.
        // The virtual canvas is read-only and the result remains pixel-for-pixel identical.
        if m.q == 1 && fh >= 200 && std::thread::available_parallelism().is_ok_and(|n| n.get() > 1) {
            let mid = fh / 2;
            let (upper, lower) = f.px.split_at_mut(mid * fw);
            std::thread::scope(|scope| {
                let worker = scope.spawn(|| draw_rows(mid, lower));
                draw_rows(0, upper);
                worker.join().expect("zoom-out worker panicked");
            });
        } else {
            draw_rows(0, &mut f.px);
        }
    }

    /// What is under view pixel (px, py) in the last drawn frame: a person / vehicle, else the tile there.
    pub fn pick(&self, px: i32, py: i32) -> Option<Selection> {
        let c = &self.canvas;
        if px < 0 || py < 0 || px >= c.w || py >= c.h {
            return None;
        }
        let own = c.owner_at(&self.art, px, py);
        let (items, objs) = &self.last;
        let it = items.get(own.checked_sub(1)? as usize)?;
        let thing = if it.obj != u32::MAX { objs.all.get(it.obj as usize).map(|d| d.thing)? } else { it.thing };
        Some(match thing {
            Thing::Obj(id) | Thing::Bird(id, _) => Selection::Object(id),
            Thing::Tile(x, y) | Thing::Sub(x, y, _) => {
                let (x, y) = (i32::from(x), i32::from(y));
                Selection::Place { bx: x / 5, by: y / 5, tx: x, ty: y }
            }
        })
    }

    /// 0x709140: what the original's screen-cell table (game `+0x510`, 32 × 16 cells) holds under client point
    /// (cx, cy) of the last drawn frame. The table is the per-cell owner `+0x528` of `StreetDraw_region` 0x5C5400:
    /// items are drawn front to back; a tile's 32 × 16 block (0x5CBBA0 / 0x5CC060 / 0x5CC3F0) sets the owner of its
    /// cell when it is still 0, and every cell under the box of a person / vehicle sprite (0x5CC720: classes
    /// 0xC..0xE, or 0xF..0x24 with `+0x24 & 0x38000000` clear) gets −1 whatever it held — so a person standing in
    /// front of (or behind) a building hides the building's cell, and a road block drawn in front of a building
    /// owns the shared cell. The cells are aligned to the scroll: block k spans x ∈ [32k − (sx & 31), +32), row j
    /// y ∈ [16j − ((sy − 1) & 15), +16) (flipped: (−sx − 1) & 31, (1 − sy) & 15). 0x709140 picks the cell with
    /// ((sx + 96000) & 31, (sy + 95999) & 15) (flipped 31 − that, 16 − that), so with the view flipped and
    /// (sy − 1) % 16 = 0 it reads the row below (reproduced). Outside 0 ≤ cx ≤ w, 0 ≤ cy ≤ h: nothing.
    pub fn cell_at(&self, cx: i32, cy: i32) -> Cell {
        let v = &self.view;
        if cx < 0 || cy < 0 || cx > v.w || cy > v.h {
            return Cell::None;
        }
        let (ax, ay) = ((v.sx + 96000) & 0x1F, (v.sy + 95999) & 0xF);
        let (px, py, rx, ry) = if v.flip { (0x1F - ax, 0x10 - ay, (-v.sx - 1) & 0x1F, (1 - v.sy) & 0xF) } else { (ax, ay, v.sx & 0x1F, (v.sy - 1) & 0xF) };
        let (k, j) = ((cx + px) >> 5, (cy + py) >> 4);
        let (x0, y0) = (32 * k - rx, 16 * j - ry);
        let (x1, y1) = (x0 + 32, y0 + 16);
        let (items, objs) = &self.last;
        let mut tile: Option<(u32, i16, i16)> = None;
        for &(it, rx0, ry0, rx1, ry1) in &self.canvas.rects {
            if rx0 >= x1 || rx1 <= x0 || ry0 >= y1 || ry1 <= y0 {
                continue;
            }
            let Some(item) = items.get(it as usize - 1) else { continue };
            if picks_person(item, objs).is_some() {
                return Cell::Person;
            }
            if let (Thing::Tile(x, y), true) = (item.thing, owns_cells(item)) {
                // the rects are back to front: the last one is the front-most (the original's first)
                tile = Some((it, x, y));
            }
        }
        tile.map_or(Cell::None, |(_, x, y)| Cell::Tile(i32::from(x), i32::from(y)))
    }

    /// 0x5C6010: the person / vehicle whose sprite box (game `+0x25D4` list, filled front to back by 0x5CC720 for
    /// the classes of [`Street::cell_at`]) holds client point (cx, cy): the first, i.e. the front-most, box with
    /// x0 ≤ cx < x0 + w, y0 ≤ cy < y0 + h.
    pub fn person_at(&self, cx: i32, cy: i32) -> Option<ObjId> {
        let (items, objs) = &self.last;
        self.canvas
            .rects
            .iter()
            .rev()
            .filter(|r| r.1 <= cx && r.2 <= cy && cx < r.3 && cy < r.4)
            .find_map(|r| items.get(r.0 as usize - 1).and_then(|it| picks_person(it, objs)))
    }
}

/// What a screen cell of 0x709140 holds.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cell {
    /// 0: no owner.
    None,
    /// −1: a person or vehicle sprite covers the cell.
    Person,
    /// A map tile (its kind, virtual `+0x20`, decides whether it is a building).
    Tile(i32, i32),
}

/// The person / vehicle of a draw item that 0x5CC720 marks (classes 0xC..0xE, 0xF..0x24 with `+0x24 & 0x38000000`
/// clear), `None` otherwise.
fn picks_person(it: &Item, objs: &Objects) -> Option<ObjId> {
    if !matches!(it.kind, ItemKind::Object | ItemKind::Vehicle) || it.obj == u32::MAX {
        return None;
    }
    let d = objs.all.get(it.obj as usize)?;
    let Thing::Obj(id) = d.thing else { return None };
    match d.class {
        0xC..=0xE => Some(id),
        0xF..=0x24 if d.f24 as u32 & 0x3800_0000 == 0 => Some(id),
        _ => None,
    }
}

/// Tile items (street, building, overlay pieces) whose blocks set the cell owner: 0x5C7430 passes the tile object.
fn owns_cells(it: &Item) -> bool {
    !matches!(it.kind, ItemKind::Object | ItemKind::Vehicle | ItemKind::Shadow | ItemKind::Entity4)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn minimap_recentre_targets_the_clicked_tiles_centre() {
        assert_eq!(tile_centre(55, 63), (55 * 0x60 + 0x30, 63 * 0x60 + 0x30));
        assert_eq!(tile_centre(0, 0), (0x30, 0x30));
    }

    #[test]
    fn smooth_scale_option_only_changes_fractional_zoom_in_sampling() {
        for q in [5, 6, 7, 10] {
            assert!(!sharp_fractional_zoom(q, true), "smooth q={q}");
            assert!(sharp_fractional_zoom(q, false), "sharp q={q}");
        }
        for q in [1, 2, 3, 4, 8, 12] {
            assert!(!sharp_fractional_zoom(q, false), "integer or area-filtered q={q} is unchanged");
        }
    }

    #[test]
    fn fifty_zoom_cycles_follow_all_levels_and_reach_quarter_x() {
        let mut q = 4;
        for cycle in 0..50 {
            q = zoom_step(q, 1);
            assert_eq!(q, 5, "cycle {cycle}: one in-step from 1x");
            q = zoom_step(q, -1);
            assert_eq!(q, 4, "cycle {cycle}: one out-step returns to 1x");
        }
        for level in [3, 2, 1] {
            q = zoom_step(q, -1);
            assert_eq!(q, level, "zoom-out reaches below 1x");
        }
        assert_eq!(zoom_step(q, -1), 1, "0.25x is the supported minimum");
        assert_eq!(zoom_step(1, 1), 2, "zoom-in from 0.25x is still available");
    }

    /// A street zoom-out on top of a larger view shows *more* tiles, and the range stays the map's: the canvas a
    /// zoom needs is [`view_size`] (the client / zoom), so 0.5x at a 1920x1080 client is 3831x2065 view pixels = 126 x 69
    /// tile columns/rows against 1x's 66 x 37 - and the draw's `collect` only reads the map's tiles, so the range clamps
    /// to the city however far the scroll goes (a zoom-out at a big frame cannot ask for tiles outside it).
    #[test]
    fn hires_view_with_zoom_out_shows_more_tiles() {
        let tiles = |(w, h): (i32, i32)| ((w >> 5) + 7, (h >> 5) + 5);
        for &(cw, ch) in &[(792, 551), (1912, 1031), (2552, 1391)] {
            let one = view_size(4, (cw, ch));
            assert_eq!(one, (cw, ch), "1x is the client itself");
            let half = view_size(2, (cw, ch));
            assert!(half.0 > one.0 && half.1 > one.1, "0.5x needs a bigger canvas");
            let (t1, th) = (tiles(one), tiles(half));
            assert!(th.0 > t1.0 && th.1 > t1.1, "0.5x shows more tiles: {th:?} against {t1:?}");
            // a quarter of the size needs about four times the pixels (the clamp is the map's)
            let q = view_size(1, (cw, ch));
            assert!(q.0 > half.0 && q.1 > half.1);
            // 2x (zoomed in) needs less than the client
            let up = view_size(8, (cw, ch));
            assert!(up.0 < one.0 && up.1 < one.1);
        }
        assert_eq!(view_size(2, (1912, 1031)), (3831, 2065));
        assert_eq!(tiles(view_size(2, (1912, 1031))), (126, 69));
        assert_eq!(tiles(view_size(4, (1912, 1031))), (66, 37));
    }

    /// A larger street client costs proportionally more, not more than that: the per-frame drawing at the three
    /// client sizes of the hires prototype (`--view-size`, docs/design/hires-street.md). `cargo test --release
    /// -p game --bin game -- --ignored hires_street_draw_cost --nocapture` (a measuring aid; needs the install).
    #[test]
    #[ignore]
    fn hires_street_draw_cost() {
        let Ok(g) = formats::GameDir::locate(&["--game-dir".into(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../re/original").into()]) else { return };
        if !g.has_executable() {
            return;
        }
        let Ok(s) = Session::load(&g, "Week 10.012") else { return };
        let frames = 30;
        let art = crate::gfx::Art::load(&g).unwrap();
        for &(cw, ch) in &[(792, 551), (1912, 1031), (2552, 1391)] {
            let mut st = Street::new(&g, &s, cw, ch).unwrap();
            let mut f = crate::gfx::Frame::new(cw, ch);
            // a warm frame, then `frames` scrolled ones (every frame a new picture, as --bench-scroll)
            st.render(&mut f, &art, &s, 0, 0);
            let t = std::time::Instant::now();
            st.render(&mut f, &art, &s, 0, 0);
            let first = t.elapsed().as_secs_f64() * 1e3;
            let t = std::time::Instant::now();
            for _ in 0..frames {
                st.view.sx += 8;
                st.render(&mut f, &art, &s, 0, 0);
            }
            let ms = t.elapsed().as_secs_f64() * 1e3 / f64::from(frames);
            let (cols, rows) = ((cw >> 5) + 7, (ch >> 5) + 5);
            println!("client {cw}x{ch}: {cols} x {rows} tiles, first {first:.2} ms, {ms:.2} ms per scrolled frame");
        }
    }

    /// Flip Screen's two steps: the press on the map picks the 5 x 5 block, the automatic scroll (0x707EB0) brings
    /// its centre to the view's centre and the view turns around it.
    #[test]
    fn flip_picks_a_block_and_scrolls() {
        let Ok(g) = formats::GameDir::locate(&["--game-dir".into(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../re/original").into()]) else { return };
        if !g.has_executable() {
            return;
        }
        let Some(s) = crate::testdata::session(&g, "Week 25.011") else { return; };
        let mut st = Street::new(&g, &s, 792, 530).unwrap();
        st.flip_pending = true;
        let (x, y) = st.view.map_at(600, 120);
        st.flip_click(600, 120);
        assert!(!st.flip_pending && st.auto.is_some());
        let mut steps = 0;
        while st.auto_step() {
            steps += 1;
            assert!(steps < 1000, "the scroll ends");
        }
        assert!(steps > 1, "{steps}");
        assert!(st.view.flip);
        let block = |v: i32| (v / 0x60 - (v / 0x60) % 5) * 0x60 + 0xF0;
        let (cx, cy) = st.view.centre();
        assert!((cx - block(x)).abs() <= 4 && (cy - block(y)).abs() <= 4, "centre {cx},{cy} block {},{}", block(x), block(y));
    }

    /// Run 58 c (owner play-test M3): the right-button drag scrolls the street view by the mouse's move (0x7079B0),
    /// x to a multiple of 4, reversed while flipped; a drag that starts off the client does nothing.
    #[test]
    fn right_drag_scrolls() {
        let Ok(g) = formats::GameDir::locate(&["--game-dir".into(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../re/original").into()]) else { return };
        if !g.has_executable() {
            return;
        }
        let Some(s) = crate::testdata::session(&g, "Week 25.011") else { return; };
        let mut st = Street::new(&g, &s, 792, 530).unwrap();
        st.at = (4, 45);
        let (sx, sy) = (st.view.sx, st.view.sy);
        st.right_drag(true, 300, 200, &s);
        st.right_drag(true, 341, 230, &s);
        assert_eq!((st.view.sx, st.view.sy), ((sx + 41) & !3, sy + 30));
        st.right_drag(false, 341, 230, &s);
        st.right_drag(true, 1, 1, &s);
        st.right_drag(true, 100, 100, &s);
        assert_eq!((st.view.sx, st.view.sy), ((sx + 41) & !3, sy + 30), "off the client");
        st.right_drag(false, 0, 0, &s);
        st.view.flip = true;
        let (sx, sy) = (st.view.sx, st.view.sy);
        st.right_drag(true, 300, 200, &s);
        st.right_drag(true, 280, 190, &s);
        assert_eq!((st.view.sx, st.view.sy), ((sx + 20) & !3, sy + 10));
    }

    /// Run 81 a: the zoom arithmetic. Each zoomed pixel shows one 1x pixel, the 1x pixels' zoomed spans tile the line
    /// without gaps or overlaps and are q / 4 wide on average; the wheel's steps; the view a client needs.
    #[test]
    fn zoom_map_arithmetic() {
        use crate::street_draw::{first_zoomed, one_x_of};
        for q in ZOOM_STEPS {
            for a in -50..50 {
                let (g0, g1) = (first_zoomed(a, q), first_zoomed(a + 1, q));
                assert!(g1 > g0 || q < 4, "q {q}: 1x pixel {a} shown");
                for g in g0..g1 {
                    assert_eq!(one_x_of(g, q), a, "q {q}: zoomed {g}");
                }
            }
            // 4 1x pixels are q zoomed pixels
            assert_eq!(first_zoomed(40, q) - first_zoomed(0, q), 10 * q, "q {q}");
            let m = ZoomMap { q, g0: (first_zoomed(-123, q) + 3, first_zoomed(77, q) + 1), o: (-123, 77) };
            // Below 1x one client pixel covers several view pixels (`view_of` is the block's first), so the
            // round trip is a window of ceil(4 / q) view pixels instead of one.
            let span = (4 + q - 1) / q;
            for v in -5..40 {
                for axis in [0, 1] {
                    let x = m.screen_of(v, axis);
                    let back = m.view_of(x, axis);
                    if q >= 4 {
                        assert_eq!(back, v, "q {q} axis {axis} view {v}");
                        assert!(m.view_of(x - 1, axis) < v);
                    } else {
                        // a coarse map: the round trip lands within one block of the view pixel asked for
                        assert!((back - v).abs() <= span, "q {q} axis {axis} view {v} -> {back}");
                        assert!(m.view_of(x + 1, axis) > back, "q {q} axis {axis}: monotone");
                    }
                }
            }
        }
        assert_eq!(zoom_step(4, 1), 5);
        assert_eq!(zoom_step(4, -1), 3, "the mod's steps go below 1x");
        assert_eq!(zoom_step(1, -1), 1, "0.25x is the lowest step");
        assert_eq!(zoom_step_fan(4, -1), 4, "the Fan edition stays at 1x or above");
        assert_eq!(zoom_step_fan(5, -1), 4);
        assert_eq!(zoom_step_fan(12, 1), 12);
        assert_eq!(zoom_step(8, 1), 10);
        assert_eq!(zoom_step(10, -2), 7);
        assert_eq!(zoom_step(12, 3), 12);
        assert_eq!(zoom_step(9, 1), 10, "between steps: the next one");
        assert_eq!(zoom_step(9, -1), 8);
        assert_eq!(view_size(4, (1904, 951)), (1904, 951));
        assert_eq!(view_size(8, (1904, 951)), (959, 479));
        assert_eq!(view_size(5, (2552, 1391)), (2049, 1116));
    }

    /// Below 1x: the picture the player sees is the bigger virtual canvas scaled down through the same map the
    /// hit tests use (each client pixel is the mean of the canvas pixels its block covers), so a click picks
    /// what is drawn under it and the view shows more of the city than at 1x.
    #[test]
    fn below_one_x_the_picture_is_the_canvas_through_the_hit_test_map() {
        use crate::street_draw::one_x_of;
        let Some((_g, art, s, mut st)) = week25(792, 551) else { return };
        let size = (792, 551);
        let mut f = Frame::new(800, 600);
        let (x, y) = (4, 45);
        let mut seen_area = Vec::new();
        for q in [3, 2, 1] {
            st.zoom_at(q, &art.rgb, size, (300, 200), &s);
            st.render(&mut f, &art, &s, x, y);
            let m = st.client_map();
            assert_eq!(m.q, q, "the hit tests' map knows the zoom");
            let (vw, vh) = (st.canvas.w, st.canvas.h);
            assert!(vw >= 4 * size.0 / q, "q {q}: the virtual frame is {vw} wide for a {} client", size.0);
            seen_area.push((vw, vh));
            let pal = crate::street::street_palette(&art.rgb, false);
            let mut checked = 0;
            for (cx, cy) in [(0, 0), (100, 80), (396, 275), (700, 500), (791, 550)] {
                let (bx0, bx1) = (one_x_of(m.g0.0 + cx, q) - m.o.0, one_x_of(m.g0.0 + cx + 1, q) - m.o.0);
                let (by0, by1) = (one_x_of(m.g0.1 + cy, q) - m.o.1, one_x_of(m.g0.1 + cy + 1, q) - m.o.1);
                let (bx0, bx1) = (bx0.max(0).min(vw), bx1.max(0).min(vw));
                let (by0, by1) = (by0.max(0).min(vh), by1.max(0).min(vh));
                if bx1 <= bx0 || by1 <= by0 {
                    continue; // a pixel of the letterbox (the frame is 792x551 in an 800x600 picture)
                }
                let (mut r, mut g, mut b, mut n) = (0u32, 0u32, 0u32, 0u32);
                for yy in by0..by1 {
                    for xx in bx0..bx1 {
                        let p = pal[usize::from(st.canvas.px[(yy * vw + xx) as usize])];
                        r += (p >> 16) & 0xFF;
                        g += (p >> 8) & 0xFF;
                        b += p & 0xFF;
                        n += 1;
                    }
                }
                let want = (r / n) << 16 | (g / n) << 8 | (b / n);
                let got = f.px[((y + cy) * f.w + x + cx) as usize];
                assert_eq!(got, want, "q {q} client {cx},{cy}");
                checked += 1;
            }
            assert!(checked >= 4, "q {q}: pixels checked {checked}");
        }
        assert!(seen_area[2].0 > seen_area[0].0, "0.25x draws a bigger frame than 0.75x: {seen_area:?}");
    }

    fn week25(w: i32, h: i32) -> Option<(formats::GameDir, Art, Session, Street)> {
        let g = formats::GameDir::locate(&["--game-dir".into(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../re/original").into()]).ok()?;
        if !g.has_executable() {
            return None;
        }
        let art = Art::load(&g).ok()?;
        let s = crate::testdata::session(&g, "Week 25.011")?;
        let st = Street::new(&g, &s, w, h).ok()?;
        Some((g, art, s, st))
    }

    /// Run 81 a: with the sprites enlarged by repeating their pixels, every zoomed pixel at every zoom is exactly the
    /// 1x pixel `street_balloons::client` maps its screen point to (so the picture has no seams or gaps, lies where
    /// the hit tests look, and a click picks what is drawn under it), flipped or not, after zooming about a corner
    /// (the fine offset) and after a scroll. With the pixel-art art every drawn 1x pixel is drawn zoomed too.
    #[test]
    fn zoomed_picture_samples_the_1x_drawing() {
        let Some((_g, art, s, mut st)) = week25(800, 575) else { return };
        let size = (800, 575);
        let mut f = Frame::new(800, 600);
        let check = |st: &Street, sharp: bool, what: &str| {
            let (c, z, m) = (&st.canvas, st.canvas.zoom.as_ref().unwrap(), st.client_map());
            let mut bad = 0;
            for y in 0..size.1 {
                let cy = m.view_of(y, 1);
                assert!((0..c.h).contains(&cy), "{what}: row {y} -> {cy} of {}", c.h);
                for x in 0..size.0 {
                    let cx = m.view_of(x, 0);
                    assert!((0..c.w).contains(&cx), "{what}: column {x} -> {cx} of {}", c.w);
                    let (one, big) = (c.px[(cy * c.w + cx) as usize], z.px[(y * size.0 + x) as usize]);
                    if if sharp { one != big } else { one != 0 && big == 0 } {
                        bad += 1;
                    }
                }
            }
            assert_eq!(bad, 0, "{what}: pixels not the 1x drawing's");
        };
        for sharp in [true, false] {
            // a new zoom (its upscaled sprites made the new way)
            st.zoom_at(4, &art.rgb, size, (400, 287), &s);
            for flip in [false, true] {
                if st.view.flip != flip {
                    st.toggle_flip(&s);
                }
                for q in [5, 6, 7, 8, 10, 12, 6] {
                    for anchor in [(400, 287), (13, 7), (791, 570)] {
                        st.zoom_at(q, &art.rgb, size, anchor, &s);
                        st.canvas.zoom.as_mut().unwrap().sharp = sharp;
                        st.render(&mut f, &art, &s, 0, 0);
                        check(&st, sharp, &format!("sharp {sharp} flip {flip} q {q} anchor {anchor:?}"));
                    }
                    st.scroll(36, -21, &s);
                    st.render(&mut f, &art, &s, 0, 0);
                    check(&st, sharp, &format!("sharp {sharp} flip {flip} q {q} scrolled"));
                }
            }
        }
    }

    /// Run 81 a: a scroll moves the zoomed picture by whole screen pixels without resampling it (no shimmer): the
    /// pixels both pictures show are equal, at a fractional zoom and with the pixel-art art.
    #[test]
    fn zoomed_scroll_does_not_shimmer() {
        let Some((_g, art, s, mut st)) = week25(800, 575) else { return };
        let size = (800, 575);
        let mut f = Frame::new(800, 600);
        // no cut-away: its rectangle follows the view
        (st.cut, st.rect) = (false, false);
        for q in [5, 7, 10] {
            st.zoom_at(q, &art.rgb, size, (400, 287), &s);
            st.render(&mut f, &art, &s, 0, 0);
            for (dx, dy) in [(4, 0), (8, 3), (-12, -5), (0, 1)] {
                let (a, ga) = (st.canvas.zoom.as_ref().unwrap().px.clone(), st.client_map().g0);
                st.scroll(dx, dy, &s);
                st.render(&mut f, &art, &s, 0, 0);
                let (b, gb) = (&st.canvas.zoom.as_ref().unwrap().px, st.client_map().g0);
                let (ox, oy) = (gb.0 - ga.0, gb.1 - ga.1);
                assert!(ox != 0 || oy != 0 || (dx, dy) == (0, 0), "q {q}: moved");
                let mut diff = 0;
                let mut n = 0;
                // away from the edges (objects standing across the old view's border are drawn in both)
                for y in 40..size.1 - 40 {
                    for x in 40..size.0 - 40 {
                        let (px, py) = (x + ox, y + oy);
                        if (40..size.0 - 40).contains(&px) && (40..size.1 - 40).contains(&py) {
                            n += 1;
                            diff += usize::from(a[(py * size.0 + px) as usize] != b[(y * size.0 + x) as usize]);
                        }
                    }
                }
                assert!(n > 100_000 && diff == 0, "q {q} scroll {dx},{dy}: {diff} of {n} pixels differ");
            }
        }
    }

    /// Run 81 a: the wheel's zoom keeps the map point under the mouse under it (to the scroll's 4-pixel x step at 1x),
    /// whatever the zoom before; the view stays big enough for the client.
    #[test]
    fn wheel_zoom_keeps_the_point_under_the_mouse() {
        let Some((_g, art, s, mut st)) = week25(1896, 951) else { return };
        let size = (1896, 951);
        let mut f = Frame::new(1904, 1000);
        st.at = (4, 45);
        let mut q = 4;
        for (i, &n) in [1, 1, 1, 1, 1, 1, -2, 3, -6, 2, -1, 1, 1, 1, -3].iter().enumerate() {
            let p = [(300, 200), (1500, 800), (948, 475), (10, 940), (1890, 5)][i % 5];
            let (cx, cy) = crate::street_balloons::client(&st, st.at.0 + p.0, st.at.1 + p.1);
            let before = st.view.map_at(cx, cy);
            q = zoom_step(q, n);
            st.zoom_at(q, &art.rgb, size, p, &s);
            st.render(&mut f, &art, &s, st.at.0, st.at.1);
            assert_eq!(st.q(), q);
            let (cx, cy) = crate::street_balloons::client(&st, st.at.0 + p.0, st.at.1 + p.1);
            let after = st.view.map_at(cx, cy);
            // map units: one view pixel is about two of them; at 1x the x scroll is a multiple of 4
            let tol = if q == 4 { 8 } else { 3 };
            assert!((before.0 - after.0).abs() <= tol && (before.1 - after.1).abs() <= tol, "step {i} to q {q} at {p:?}: {before:?} -> {after:?}");
            assert_eq!((st.view.w, st.view.h), view_size(q, size));
        }
    }

    /// The zoom state machine the mod wheel and the Fan wheel both step through (`zoom_step` + `zoom_at`), as the
    /// owner's report asks: in -> out -> in -> in -> out must move the view one step each time, in both
    /// directions, with the view's own quarter count asserted after every step.
    #[test]
    fn the_zoom_steps_in_out_in_in_out() {
        let Some((_g, art, s, mut st)) = week25(792, 551) else { return };
        let size = (792, 551);
        let mut step = |st: &mut Street, dir: i32| -> i32 {
            // the app's own (Fan) steps: 1x .. 3x; the mod's steps below 1x are checked separately
            let q = zoom_step_fan(st.q(), dir);
            st.zoom_at(q, &art.rgb, size, (300, 220), &s);
            st.q()
        };
        assert_eq!(st.q(), 4, "the view starts unzoomed");
        assert_eq!(step(&mut st, 1), 5);
        assert_eq!(step(&mut st, -1), 4);
        assert_eq!(step(&mut st, 1), 5, "the step after a return to 1x still zooms in");
        assert_eq!(step(&mut st, 1), 6);
        assert_eq!(step(&mut st, -1), 5);
        assert_eq!(step(&mut st, -1), 4);
        assert_eq!(step(&mut st, -1), 4, "1x is the lowest step today");
        // The map point under the pointer stays put through the whole sequence (the zoom is a view change only).
        let before = st.view.map_at(300, 220);
        for q in [5, 4, 5, 6, 5, 4] {
            st.zoom_at(q, &art.rgb, size, (300, 220), &s);
        }
        let after = st.view.map_at(300, 220);
        assert!((before.0 - after.0).abs() <= 8 && (before.1 - after.1).abs() <= 8, "{before:?} -> {after:?}");
    }

    /// Run 81 a: the sounds are heard from the unzoomed client's view at the same centre whatever the zoom (the ear
    /// and the ambient scan's draws do not follow the zoom); unzoomed the view's own ear as before.
    #[test]
    fn zoom_does_not_move_the_ear() {
        for size in [(1896, 951), (792, 551)] {
            let Some((_g, art, s, mut st)) = week25(size.0, size.1) else { return };
            let one = st.ear();
            assert_eq!(one, st.view.ear());
            for q in [5, 6, 7, 8, 10, 12, 4] {
                st.set_zoom(q, &art.rgb, size, &s);
                let e = st.ear();
                assert_eq!((e.w, e.h, e.flip), (one.w, one.h, one.flip), "{size:?} q {q}");
                assert!((e.sx - one.sx).abs() <= 8 && (e.sy - one.sy).abs() <= 4, "{size:?} q {q}: {e:?} / {one:?}");
            }
        }
    }
}

/// Fan, more than four gangs (run 82 aa): the colour of every gang number (game `+0x214 + g`, 8 wide) for the
/// street markers; `None` in a game of up to four gangs (the original's four-byte lookups).
pub fn fan_colours(w: &sim::world::World) -> Option<[u8; 8]> {
    (w.gang_count() > sim::gang_slots::ORIGINAL_GANGS).then(|| std::array::from_fn(|g| w.values.g_214[g]))
}
