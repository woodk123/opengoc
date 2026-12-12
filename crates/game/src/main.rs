#![cfg_attr(windows, windows_subsystem = "windows")]
// SPDX-License-Identifier: GPL-3.0-or-later

//! game: the playable front end (docs/systems/frontend.md).
//!
//!     cargo run --release -p game -- [--game-dir <path>] [--save "Week 25.011" | --new Scene1.dat|"FAT CHANCE"] [--res 640|800|1024]
//!         [--edition fan|legacy [--res WxH|desktop] [--ui-scale auto|1|2|3|4]] [--original-bugs | --keep-bug ID] [--fix-bugs | --fix-bug ID[,ID…]] [--display fit|integer|stretch] [--smooth|--linear|--sharp] [--display-filter pixel-art|smooth|linear|sharp] [--fullscreen|--windowed]
//!         [--building X,Y] [--overlay land|territory|security|hostility|crime|lieutenant|controlled|types|events] [--biz-type N] [--biz-mode 0|1|2] [--lieutenant N] [--mute] [--png out.png [--weeks N] [--ticks N] [--at X,Y] [--click X,Y[;X,Y…]] [--week-box] [--shown WxH] [--bench-frames N [--bench-cursor]] [--organiser lieutenants|recruit|accountant|lawyer|resources|gangs|newspaper|graphs|maps|options]]
//!
//! The city plan of a loaded save with the simulation running: the clock ticks every 30 ms, the weekly turn runs
//! when the week ends. Keys: arrows (or the mouse at the window edge) scroll, H centres on the player's
//! headquarters, P pause, +/- speed, E skip to the end of the week, Enter closes the week-end box, D the front end's people dots on/off (off as in the original; `--people`),
//! T / L territory / land value overlay, O organiser (opens after the week-end box; the streets button closes it),
//! left click shows the info panel, right click / Esc closes it, Esc again (or Ctrl+Q, the close box) opens the quit
//! box. F11 / Alt+Enter fullscreen, Ctrl+F11 the display scaling (fit / integer / stretch), Shift+F11 sharp / smooth / linear scaling (Fan: also the pixel-art filter, docs/fan_pixel_filter.md); F9 in the street view (Fan) the street zoom 1x / 2x, F9 in the organiser (Fan) its size original / 1.25x / fill
//! (docs/systems/frontend.md "Display scaling"; `--display`, `--fullscreen`). The clock panel (clock.rs) sets the speed (also [ ] + -); the views have the
//! original frame and toolbar (toolbar.rs) with tooltips (tooltip.rs).
//! The window starts in the street view (street_ui.rs; `--png … --view street` for a snapshot); Insert switches
//! from it to the City Plan (the plan's own keys 0x4EC770 have no Insert: its Street View button / PgUp pick). In the street view a click on a hood of the player's gang selects him (Ctrl adds
//! more) and opens the order buttons Kill / Assault / Tail / Go to / Flee / Cancel (street_orders.rs); Kill /
//! Assault / Tail then take a click on the target person, Go to a click on the ground.

/// The window title name.
pub const APP_NAME: &str = "OpenGOC";

const BUILD_ID: &str = match option_env!("GX_BUILD_ID") {
    Some(id) => id,
    None => "unknown",
};

/// OpenGOC-owned per-user settings. No settings are read from or written to the original game's registry key.
const DISPLAY_KEY: &str = "SOFTWARE\\OpenGOC";

mod ambient;
mod slab_alloc;

/// Run 78 d: blocks made one after the other lie one after the other ([`slab_alloc`]).
#[global_allocator]
static ALLOC: slab_alloc::Slab = slab_alloc::Slab::new();

mod audio;
mod building_win;
mod cheats;
mod clock;
mod crt;
mod cursor;
mod edition;
mod fixes;
mod diagnostics;
#[cfg(test)]
mod hires_tests;
#[cfg(test)]
mod scenario_planes_tests;
#[cfg(test)]
mod robustness_tests;
#[cfg(test)]
mod launch_tests;
#[cfg(test)]
mod monkey_soak;
#[cfg(test)]
mod stress_tests;
#[cfg(test)]
mod screen_audit_tests;
#[cfg(test)]
mod shell_tests;
#[cfg(all(test, feature = "mods"))]
mod mods_shell_tests;
mod gameover;
mod help_win;
mod hires;
mod uiscale;
#[cfg(test)]
mod uiscale_tests;
mod hof;
mod setup;
#[cfg(test)]
mod testdata;
mod gang_colour;
mod gfx;
mod info;
mod legend;
mod names;
mod org_art;
mod org_rec;
mod mainmenu;
mod msglog;
mod msgbox;
mod organiser;
mod overlays;
mod person_popup;
mod plan;
mod playscript;
mod popups;
mod portrait;
mod prefs;
mod quitbox;
mod merger_ui;
#[cfg(feature = "mods")]
mod mods_glue;
#[cfg(all(test, feature = "mods"))]
mod mods_soak_tests;
mod rooftop;
mod save_out;
mod session;
mod session_city;
mod session_launch;
mod street;
#[cfg(test)]
mod street_audit;
#[cfg(test)]
mod reload_check;
mod street_balloons;
mod street_draw;
mod street_orders;
mod street_ui;
mod tagged;
mod toolbar;
mod tooltip;
mod video;
mod view_keys;
mod weekproc;
mod windrag;
mod winframe;

use formats::GameDir;
use gfx::{Art, Frame};
use plan::{Marker, Selection, View};
use platform::window::{Event, Window};
use session::Session;
use std::time::{Duration, Instant};

/// The front end's old status strip along the bottom: gone (run 25). The views fill the screen under their
/// window frame and toolbar (toolbar.rs); the clock is the original panel (clock.rs).
const STRIP: i32 = 0;
const PANEL_W: i32 = 250;
const BG: u32 = 0xB8A070;
const PANEL: u32 = 0xD0BC8C;
const EDGE_C: u32 = 0x604020;

/// How long a front-end notice stays in the title bar (ms of the frame clock `Ui::ms`).
const NOTICE_MS: u64 = 4000;

impl Ui {
    /// Notes when the notice and the pause state last changed (once per drawn frame).
    fn stamp(&mut self) {
        if self.message != self.notice.0 {
            self.notice = (self.message.clone(), self.ms);
        }
        if self.paused != self.pause_seen.0 {
            self.pause_seen = (self.paused, self.ms);
        }
    }

    /// The title bar text: the notice for [`NOTICE_MS`] after it was set, "Paused" while paused when there is no
    /// fresh notice or the pause came later (run 33: an old notice used to stay for good and hide "Paused").
    fn title(&self) -> String {
        title_text(&self.message, &self.notice, self.paused, self.pause_seen, self.ms)
    }
}

/// The street view's caption: `StreetView_draw` 0x7074E0 turns the scroll position and the client size (the window's
/// `+0x110 / +0x114`, flip `+0x13C`) into a map point with 0x7381B0 (the same iso formula as `StreetView::map_at`
/// but at the client's bottom-right pixel (width, height); code-read, not run), divides each coordinate by 0x60 (C
/// division) and passes the tile to `Loc_describe` 0x70A8A0 (`sim::news::location`, verified there); a text goes to
/// `Window_set_title`(text, colour 0xFF, align 0 = centred). The text format is the exe's own (street names of the
/// save). TODO(verify): when 0x70A8A0 gives no text the bar keeps the last title (here: empty); the cache at
/// `+0x194 / +0x198` is never written in the draw routine, so the text is found again every frame.
fn street_title(s: &session::Session, st: &street_ui::Street) -> String {
    let (w, h) = st.size;
    let (x, y) = st.view.map_at(w, h);
    let kinds: Vec<u32> = s.world.game.city.blocks.iter().map(|b| b.v_64).collect();
    let loc = sim::news::LocInput::of(&s.world, &kinds);
    sim::news::location(&loc, x / 0x60, y / 0x60).unwrap_or_default()
}

/// [`Ui::title`] from the notice (as stamped), the pause state (and when it changed) and the frame time.
fn title_text(message: &str, notice: &(String, u64), paused: bool, pause_seen: (bool, u64), ms: u64) -> String {
    let fresh = !message.is_empty() && message == notice.0 && ms.saturating_sub(notice.1) < NOTICE_MS;
    if paused && (!fresh || pause_seen.1 >= notice.1) {
        "Paused".to_string()
    } else if fresh {
        message.to_string()
    } else {
        String::new()
    }
}

#[cfg(test)]
mod title_tests {
    use super::*;

    /// Run 33 play-test: the street view's title kept the last notice ("Hood selected (Ctrl adds more)") for good
    /// and never showed "Paused". Now a notice lasts NOTICE_MS and the newer of notice / pause wins.
    #[test]
    fn notice_expires_and_pause_shows() {
        let n = |m: &str, at: u64| (m.to_string(), at);
        let m = "Hood selected (Ctrl adds more)";
        // a fresh notice, not paused
        assert_eq!(title_text(m, &n(m, 1000), false, (false, 0), 1500), m);
        // it expires
        assert_eq!(title_text(m, &n(m, 1000), false, (false, 0), 1000 + NOTICE_MS), "");
        // paused after the notice: "Paused" at once
        assert_eq!(title_text(m, &n(m, 1000), true, (true, 1200), 1300), "Paused");
        // a notice while paused shows, then "Paused" comes back
        assert_eq!(title_text(m, &n(m, 2000), true, (true, 1200), 2100), m);
        assert_eq!(title_text(m, &n(m, 2000), true, (true, 1200), 2000 + NOTICE_MS), "Paused");
        // a notice not stamped yet is not shown
        assert_eq!(title_text(m, &n("", 0), false, (false, 0), 10), "");
        assert_eq!(title_text("", &n("", 0), false, (false, 0), 10), "");
    }
}

struct Ui {
    pub(crate) view: View,
    /// `--debug-info`: the front end's Block / Tile / owner panel after a map click (not in the original)
    debug_info: bool,
    sel: Option<Selection>,
    people: bool,
    /// The views' overlay flags (a bit set as the original's `+0x1C8` / `+0x200`, plan.rs `Overlays`).
    overlay: plan::Overlays,
    paused: bool,
    /// The front end's notice in the title bar (not in the original), shown [`NOTICE_MS`] from when it was set.
    message: String,
    /// The notice last seen by [`Ui::stamp`] with the frame time it appeared, and the pause state with the time it
    /// last changed: the newer of the two is the title ("Paused" no longer hidden by an old notice).
    notice: (String, u64),
    pause_seen: (bool, u64),
    /// The organiser is open (the clock waits).
    pub(crate) organiser: Option<organiser::Organiser>,
    /// The left button is down (the organiser's Increase / Decrease Pay step every frame while held, 0x5E7990).
    left_held: bool,
    /// Ctrl was held at the last left press (adds to the street view's hood selection).
    ctrl: bool,
    /// The street view's map press (0x708470) at this frame point is held and the mouse has not moved since
    /// (`DAT_0080C3BC`): it runs again every frame ([`street_balloons::map_hold`]).
    street_hold: Option<(i32, i32)>,
    /// The organiser waits while the City Plan picks an order target (the job card's "Map" button, prompts of
    /// 0x5B6DA0 / 0x5B6E90 / 0x5B6FB0); a click on the plan hands the target back, Esc / right click cancels.
    picking: Option<Picking>,
    /// The clock panel (clock.rs), the quit box (type 0x11, quitbox.rs), the toolbar zone held down (toolbar.rs)
    /// and the tooltips (tooltip.rs).
    clock: clock::ClockPanel,
    /// The optional HUD docks the real clock; restore its previous dragged place when disabled.
    #[cfg(feature = "mods")]
    hud_clock_saved: Option<(i32, i32)>,
    /// A view-only camera target, never a new sim order and never saved in a game.
    #[cfg(feature = "mods")]
    hud_follow: Option<sim::world::ObjId>,
    /// The original person popup's live street view, reused inside the HUD without opening a window.
    #[cfg(feature = "mods")]
    hud_portrait: Option<person_popup::HudPortrait>,
    quit: Option<quitbox::QuitBox>,
    /// Fan "Gang merger" (run 82 ah): the dialog of an offer to the player (merger_ui.rs).
    merger: Option<merger_ui::MergerBox>,
    /// The week-processing box (type 0x16, weekproc.rs) while the week's turns run after the organiser closed.
    week_proc: Option<weekproc::WeekProc>,
    /// Run 35 J: a layer switch to show (the window loop): `UI_enter_organiser` 0x738AA0 (true) / the streets button
    /// leave state 7 of 0x5E4500 (false): `Palette_fade_out(10)` and the loading bitmap (video.rs `layer_switch`).
    layer_switch: Option<bool>,
    /// Run 36 G: the organiser's way back to the front end, done by the window loop after this frame: Quit Game
    /// (`None`; leave state 7 of 0x5E4500 with the quit flag `+0x45F8`) and the objective's new city (`Some`;
    /// 0x7045F0) both fade the screen first (`Palette_fade_out(5)`), then state 11 shows the loading bitmap and fades
    /// it (run 36 G2, video::leave_game).
    leave: Option<Option<gameover::GameOver>>,
    tb_pressed: Option<u32>,
    tips: Option<tooltip::Tooltips>,
    /// The message buttons' blink phase (0x482800: 1 s on, 1 s off).
    blink: bool,
    /// Front-end clock (ms since start) of this frame, for the message buttons' 5-s blink (msglog.rs).
    ms: u64,
    /// The map legend (window type 0xC / 0x17, legend.rs) of the Controlled Businesses / Building Types overlays,
    /// and the `--biz-type` row it selects when it first opens.
    legend: Option<legend::Legend>,
    legend_pick: Option<i32>,
    /// The lieutenant list window of Lieutenant's Area (type 3, organiser/mapwins.rs; the toolbar's 0x6D →
    /// 0x754960(8) / 0x4EBF00(8)); `lt_list_front`: it lies over the legend (opened after it).
    lt_list: Option<organiser::LtList>,
    lt_list_front: bool,
    /// The street view (street_ui.rs) and whether it is shown instead of the City Plan (Insert switches).
    pub(crate) street: Option<street_ui::Street>,
    pub(crate) in_street: bool,
    /// The building window of the selected tile (building_win.rs).
    /// The building windows (type 10, up to 10 as `Popups_add_location` 0x752BD0 keeps them), the front one last.
    buildings: Vec<building_win::BuildingWin>,
    /// The message log window (type 0x15, msglog.rs; F5..F8, the message buttons).
    log: msglog::LogUi,
    /// Lieutenant's Area drag (plan view `+0x188/+0x18C` anchor block, `+0x178..+0x184` rectangle, 0x4ED310):
    /// anchor block and the block under the cursor, painted (0x4ED4F0) on the button's release.
    area_drag: Option<(i32, i32, i32, i32)>,
    /// The City Plan's block label (`+0x1E0..+0x1F8`, 0x4EC3D0): made each frame the button is held on the map.
    plan_label: Option<rooftop::Label>,
    /// The City Plan's "pick where to open the Rooftop / street view" mode (`+0x128`, plan.rs `Pick`).
    plan_pick: Option<plan::Pick>,
    /// The Rooftop view (window type 1, rooftop.rs), shown instead of the City Plan while set (never with
    /// `in_street`).
    pub(crate) roof: Option<rooftop::Roof>,
    /// The week-end box's OK button is held (zone 0x198 pressed; `WeekEndDialog_update` 0x43DE20 closes on release).
    box_pressed: bool,
    /// The street view's hood selection and order-button column (street_orders.rs, zones 0x19D..0x1A2).
    pub(crate) orders: street_orders::Orders,
    /// The person popups (window type 6, person_popup.rs).
    persons: person_popup::Popups,
    /// The Tagged Characters window (type 8, tagged.rs).
    tagged: Option<tagged::Tagged>,
    /// The streets button writes the weekly autosave (`Organiser_autosave` 0x7041E0); off in `--png` snapshots
    /// unless `--autosave` is given, so test renders write no files.
    autosave: bool,
    /// `--png` (a headless run): leaving for the front end ends the script's game (`Session::game_over`) instead of
    /// starting the front end's process.
    headless: bool,
    /// The last cursor id (cursor.rs; `DAT_0080C9D8`, kept while the mouse is captured).
    cursor: i32,
    /// Help mode `DAT_007C0BD8` and the help text window (type 0xB; help_win.rs).
    help: bool,
    help_win: Option<help_win::HelpWin>,
    /// The window being dragged by its title bar or resized by an edge (windrag.rs; base slots 12..17).
    win_drag: Option<(windrag::Target, windrag::Drag)>,
    /// Where a drag put the week-end box (it opens at the screen's top-left again each week).
    week_at: Option<windrag::Geom>,
    /// Run 58 c (owner play-test M3): the City Plan's right-button drag scroll (slot 19 0x4EB4E0): the last frame
    /// point while the button is held after a press on the plan.
    plan_drag: Option<(i32, i32)>,
}

/// The organiser parked during a target pick, with the order kind and the prompt shown.
struct Picking {
    org: organiser::Organiser,
    prompt: &'static str,
    /// The main view under the organiser when the pick started (street view: `Ui::in_street`, the Rooftop view
    /// `Ui::roof`), back when the pick ends. Run 58 g (owner play-test M4 / M3): the original picks on the organiser's
    /// own map windows and leaves the main view alone, so the week starts in the view the game was in; the port's
    /// pick left the main view on the City Plan, where the week then ran without the street view's hood selection,
    /// order column and person popup.
    back: (bool, Option<rooftop::Roof>),
}

/// Leaves pick mode: the organiser comes back (with the picked target when a click gave one).
fn end_pick(s: &Session, ui: &mut Ui, hit: Option<((i32, i32), Option<sim::world::ObjId>)>) {
    if let Some(Picking { mut org, back, .. }) = ui.picking.take() {
        (ui.in_street, ui.roof) = (back.0 && ui.street.is_some(), back.1);
        if let Some((tile, person)) = hit {
            org.picked(s, tile, person);
        }
        ui.message.clear();
        ui.organiser = Some(org);
    }
}

/// The PNG of a headless snapshot: the frame, or with `--shown WxH` the picture a window with that client size
/// shows: the Fan organiser's view (`view`, edition::organiser_view) and the display settings (scale mode, sharp /
/// smooth / the Fan pixel-art filter; platform::display::shown), with the presenter's time per frame printed
/// (run 79 b).
fn snapshot_png(args: &[String], px: &[u32], w: usize, h: usize, view: Option<(i32, i32, i32, i32)>) -> Vec<u8> {
    let Some((cw, ch)) = arg(args, "--shown").and_then(|v| v.split_once(['x', 'X'])).and_then(|(a, b)| Some((a.trim().parse::<usize>().ok()?, b.trim().parse::<usize>().ok()?))) else {
        return platform::png::encode(px, w, h);
    };
    // the view's pixels, as Window::present crops them
    let view = platform::display::clamp_view(view, w as i32, h as i32);
    let cropped = view.is_some();
    let (px, w, h) = match view {
        Some((vx, vy, vw, vh)) => {
            let rows = (vy..vy + vh).flat_map(|y| &px[y as usize * w + vx as usize..y as usize * w + (vx + vw) as usize]);
            (std::borrow::Cow::Owned(rows.copied().collect::<Vec<u32>>()), vw as usize, vh as usize)
        }
        None => (std::borrow::Cow::Borrowed(px), w, h),
    };
    // run 80 b: `GX_DUMP_VIEW=<file>` writes the presented frame (u32 w, u32 h, w*h u32 pixels) for the platform
    // benches (pixel_filter.rs `bench_dumped_frame`, GX_FRAME)
    if let Ok(path) = std::env::var("GX_DUMP_VIEW") {
        let mut b = Vec::with_capacity(8 + 4 * px.len());
        b.extend_from_slice(&(w as u32).to_le_bytes());
        b.extend_from_slice(&(h as u32).to_le_bytes());
        px[..w * h].iter().for_each(|p| b.extend_from_slice(&p.to_le_bytes()));
        let _ = std::fs::write(path, b);
    }
    let s = platform::win32::display_settings();
    let pic = platform::display::shown(&px, w, h, cw, ch, &s, cropped);
    let l = if cropped { platform::display::view_layout(cw as i32, ch as i32, w as i32, h as i32, s.mode) } else { platform::display::layout(cw as i32, ch as i32, w as i32, h as i32, s.mode) };
    // the time per frame: every row new (the frame and the frame scrolled by a pixel in turn, as a scrolling
    // street), and the same frame again (a still organiser page)
    let mut out = Vec::new();
    let mut p = platform::display::Presenter::default();
    let moved: Vec<u32> = px.chunks_exact(w).flat_map(|r| r[1..].iter().chain(&r[..1])).copied().collect();
    p.run(&moved, w, h, l.w as usize, l.h as usize, s.sampling(), &mut out);
    let t = std::time::Instant::now();
    for i in 0..10 {
        p.run(if i % 2 == 0 { &px } else { &moved }, w, h, l.w as usize, l.h as usize, s.sampling(), &mut out);
    }
    let new = t.elapsed().as_secs_f64() * 100.0;
    let t = std::time::Instant::now();
    for _ in 0..10 {
        p.run(&px, w, h, l.w as usize, l.h as usize, s.sampling(), &mut out);
    }
    let same = t.elapsed().as_secs_f64() * 100.0;
    println!("shown {cw}x{ch} ({w}x{h}{} at {}x{}, {}): {new:.2} ms per new frame, {same:.2} ms per unchanged frame", if cropped { " view" } else { "" }, l.w, l.h, s.sampling().name());
    platform::png::encode(&pic, cw, ch)
}

/// `--bench-frames N`: the draw time, the changed rows and the presenter's time over N frames (run 79 l); run 79 o:
/// also the window loop's work between them ("loop"), the presenter only for frames that differ from the one shown
/// (as `Window::present_px`), `--bench-cursor` a moving mouse pointer; the first frame's draw time is printed first.
#[allow(clippy::too_many_arguments)]
fn bench_frames(args: &[String], frame: &mut Frame, art: &Art, s: &mut Session, ui: &mut Ui, marks: &[Marker], n: u32, view: Option<(i32, i32, i32, i32)>, edition: edition::Edition) {
    // run 80 b: `--bench-switch PAGE`: after the N frames the organiser goes to PAGE (as its tab) and N more frames
    // are drawn; the switch frame and the worst frame (draw + loop + present) are printed
    let switch = arg(args, "--bench-switch").map(organiser::Page::from_name);
    let total = if switch.is_some() { 2 * n } else { n };
    let (mut worst, mut first, mut at_switch) = (0f64, None, None);
    let (w, h) = (frame.w as usize, frame.h as usize);
    let shown = arg(args, "--shown").and_then(|v| v.split_once(['x', 'X'])).and_then(|(a, b)| Some((a.trim().parse::<usize>().ok()?, b.trim().parse::<usize>().ok()?)));
    let vr = platform::display::clamp_view(view, w as i32, h as i32);
    let mut kept: Vec<u32> = Vec::new();
    let st = platform::win32::display_settings();
    let mut p = platform::display::Presenter::default();
    let (mut draw, mut pres, mut changed_rows, mut changed_frames, mut glue) = (Duration::ZERO, Duration::ZERO, 0usize, 0u32, Duration::ZERO);
    let mut prev = frame.px.clone();
    let cursor_moves = args.iter().any(|a| a == "--bench-cursor");
    // run 81 a: `--bench-scroll`: the street view scrolls 8 x 4 pixels a frame (back and forth every 60 frames), so
    // every frame is a new picture and new parts of the city come into view (zoom: `--street-zoom Z`)
    let scrolls = args.iter().any(|a| a == "--bench-scroll");
    for i in 0..total {
        if let (Some(pg), true) = (switch, i == n) {
            if let Some(o) = ui.organiser.as_mut() {
                o.bench_switch(s, pg);
            }
        }
        if let (true, Some(st)) = (scrolls && ui.in_street, &mut ui.street) {
            let d = if (i / 60) % 2 == 0 { 1 } else { -1 };
            st.scroll(8 * d, 4 * d, s);
        }
        let s = &*s;
        street_balloons::advance(15);
        ui.ms += 15;
        let t0 = Instant::now();
        let mut fpres = Duration::ZERO;
        let t = Instant::now();
        render(frame, art, s, ui, marks);
        // Measure and capture the *complete* modded frame, not just the game's render beneath
        // the HUD. A selected person adds both a live preview and snapshot/text work.
        #[cfg(feature = "mods")]
        mods_glue::draw(frame, art, s, ui, (0, 0));
        let fdraw = t.elapsed();
        draw += fdraw;
        // `--bench-cursor`: the mouse moves 4 pixels a frame over the shown area (the drawn cursor changes rows)
        if cursor_moves {
            let (vx, vy, vw, vh) = vr.unwrap_or((0, 0, w as i32, h as i32));
            let step = (i as i32 * 4) % (vw / 2).max(1);
            let (cx, cy) = (vx + vw / 4 + step, vy + vh / 3 + step / 3);
            let id = cursor_at(s, ui, art, w as i32, h as i32, cx, cy);
            cursor::draw(frame, art, id, cx, cy);
        }
        // the window loop's own work between the draw and the presenter: the organiser view test and the frame copy
        let t = Instant::now();
        let v = edition::organiser_view(edition, &frame.px, w as i32, h as i32, ui.organiser.as_ref().and_then(|o| o.view_rect()), edition::organiser_size_now());
        // as `Window::present_px`: the view's rows compared with the kept frame, copied when they differ
        let (vx, vy, vw, vh) = platform::display::clamp_view(v, w as i32, h as i32).unwrap_or((0, 0, w as i32, h as i32));
        let rows = || (vy..vy + vh).map(|y| &frame.px[y as usize * w + vx as usize..y as usize * w + (vx + vw) as usize]);
        let new = kept.len() != (vw * vh) as usize || !kept.chunks_exact(vw as usize).zip(rows()).all(|(a, b)| a == b);
        if new {
            kept.clear();
            rows().for_each(|r| kept.extend_from_slice(r));
        }
        glue += t.elapsed();
        let rows = (0..h).filter(|&y| frame.px[y * w..(y + 1) * w] != prev[y * w..(y + 1) * w]).count();
        changed_rows += rows;
        changed_frames += u32::from(rows > 0);
        prev.copy_from_slice(&frame.px);
        if let (Some((cw, ch)), true) = (shown, new) {
            // the window's presenter on the kept (cropped) frame, its picture blitted as it is (win32 `paint`)
            let (px, fw, fh) = (&kept, vw as usize, vh as usize);
            let l = if (fw, fh) != (w, h) { platform::display::view_layout(cw as i32, ch as i32, fw as i32, fh as i32, st.mode) } else { platform::display::layout(cw as i32, ch as i32, fw as i32, fh as i32, st.mode) };
            let t = Instant::now();
            std::hint::black_box(p.present(px, fw, fh, l.w as usize, l.h as usize, st.sampling()));
            fpres = t.elapsed();
            pres += fpres;
        }
        let ms = |d: Duration| d.as_secs_f64() * 1e3;
        let all = ms(t0.elapsed());
        worst = worst.max(all);
        let line = format!("{:.2} ms (draw {:.2}, present {:.2})", all, ms(fdraw), ms(fpres));
        if i == 0 {
            first = Some(line);
        } else if i == n {
            at_switch = Some(line);
        }
    }
    println!("bench frame 0: {}; worst frame {worst:.2} ms", first.unwrap_or_default());
    if let Some(l) = at_switch {
        println!("bench switch frame: {l}");
    }
    let n = total;
    let k = f64::from(n.max(1));
    println!(
        "bench-frames {n}: draw {:.2} ms per frame, loop {:.2} ms, {changed_frames} frames changed ({:.1} rows each on average), present {:.2} ms per frame",
        draw.as_secs_f64() * 1e3 / k,
        glue.as_secs_f64() * 1e3 / k,
        changed_rows as f64 / f64::from(changed_frames.max(1)),
        pres.as_secs_f64() * 1e3 / k
    );
}

fn arg<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.windows(2).find(|w| w[0] == name).map(|w| w[1].as_str())
}

fn pair(s: &str) -> Option<(i32, i32)> {
    let (a, b) = s.split_once(',')?;
    Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
}

fn hq_centre(s: &Session, ui: &mut Ui) {
    let g = sim::week::gang_data(&s.world, s.player());
    let p = &g.pos_2d0;
    let (x, y) = if p.x >= 0 { (plan::plan_px(p.x, 48), plan::plan_px(p.y, 48)) } else { (640, 512) };
    ui.view.centre(x, y, &s.world);
}

/// The main view (the front window's slot 29, mode 1) centred on map point (x, y) in sub-units (0x60 per tile):
/// the street view, the Rooftop view (its centre_on, mode 1) or the City Plan.
fn centre_main(s: &Session, ui: &mut Ui, x: i32, y: i32) {
    centre_main_mode(s, ui, x, y, 1);
}

/// [`centre_main`] with the slot's mode (1 / 2 flash the Rooftop view's street rectangle, 0 does not).
fn centre_main_mode(s: &Session, ui: &mut Ui, x: i32, y: i32, mode: u8) {
    match (&mut ui.street, ui.in_street) {
        (Some(st), true) => st.view.centre_on(x, y, &s.world),
        _ => match &mut ui.roof {
            Some(r) => r.centre_on(x, y, mode, street_balloons::now_ms()),
            None => ui.view.centre(x * plan::BLOCK / 480, y * plan::BLOCK / 480, &s.world),
        },
    }
}

#[cfg(feature = "mods")]
fn dock_hud_clock(ui: &mut Ui, (w, h): (i32, i32)) {
    if mods_glue::hud_active() && ui.organiser.is_none() {
        ui.hud_clock_saved.get_or_insert((ui.clock.x, ui.clock.y));
        ui.clock.x = w - ui.clock.w - 12;
        ui.clock.y = h - ui.clock.h - 10;
    } else if let Some((x, y)) = ui.hud_clock_saved.take() {
        ui.clock.x = x;
        ui.clock.y = y;
    }
    if !mods_glue::hud_active() { ui.hud_follow = None; }
}

/// A target's actual position in the live world, not a mark or an old screen coordinate.
#[cfg(feature = "mods")]
fn hud_target_position(w: &sim::world::World, id: sim::world::ObjId, selected: bool) -> Option<(i32, i32)> {
    let o = w.objects.get(id.index()).filter(|_| selected)?;
    if o.data.life_state() != Some(0) { return None; }
    let e = o.data.entity().filter(|e| matches!(e.kind, 0x1C | 0x1D | 0x1F) && e.pos.x >= 0 && e.pos.y >= 0)?;
    Some((street::map_units(e.pos.x, e.pos.f_4), street::map_units(e.pos.y, e.pos.f_5)))
}

#[cfg(all(test, feature = "mods"))]
mod hud_follow_tests {
    use super::*;

    #[test]
    fn follow_reads_live_position_and_refuses_unselected_targets() {
        let Ok(g) = formats::GameDir::locate(&[]) else { return };
        let Ok(mut s) = Session::load(&g, "Week 10.012") else { return };
        let Some(id) = s.world.id_search_order().into_iter().find(|&id| hud_target_position(&s.world, id, true).is_some()) else { return };
        let before = hud_target_position(&s.world, id, true).unwrap();
        assert_eq!(hud_target_position(&s.world, id, false), None);
        let Some(mut person) = sim::tick::people::Person::load(&s.world, id) else { return };
        person.body.pos.x += 1;
        person.body.pos.y += 1;
        person.store(&mut s.world);
        let after = hud_target_position(&s.world, id, true).unwrap();
        assert_eq!(after, (before.0 + 96, before.1 + 96), "follow uses the moving character, not a cached click point");
        assert_eq!(hud_target_position(&s.world, sim::world::ObjId(u32::MAX), true), None, "gone target stops");
        let mut camera = street::StreetView { sx: 0, sy: 0, w: 792, h: 551, flip: false };
        camera.centre_on(before.0, before.1, &s.world);
        let start = camera;
        follow_street(&mut camera, &s.world, after, 4);
        assert!((camera.sx - start.sx).abs() <= 8 && (camera.sy - start.sy).abs() <= 8, "no jump on a tile move");
        for _ in 0..120 { follow_street(&mut camera, &s.world, after, 4); }
        let mut target = camera;
        target.centre_on(after.0, after.1, &s.world);
        assert!((camera.sx - target.sx).abs() <= 24 && (camera.sy - target.sy).abs() <= 24);
        let stable = camera;
        for _ in 0..20 { follow_street(&mut camera, &s.world, (after.0 + 1, after.1), 4); }
        assert_eq!(camera, stable, "sub-tile movement within the dead zone must not shake the view");
    }

    #[test]
    fn keyboard_zoom_uses_the_cursor_when_inside_and_the_view_centre_outside() {
        assert_eq!(mod_zoom_anchor((104, 90), (4, 45), (792, 551)), (100, 45));
        assert_eq!(mod_zoom_anchor((1, 1), (4, 45), (792, 551)), (396, 275));
        assert_eq!(mod_zoom_anchor((900, 700), (4, 45), (792, 551)), (396, 275));
    }

    #[test]
    fn follow_has_a_stable_dead_zone_and_a_speed_bound() {
        assert_eq!(follow_step(23, 24, 8), 0);
        assert_eq!(follow_step(-24, 24, 8), 0);
        assert_eq!(follow_step(28, 24, 8), 1);
        assert_eq!(follow_step(-100, 24, 8), -8);
        assert_eq!(follow_step(200, 96, 32), 26); // 0.25x uses world-pixel equivalents
    }
}

/// A small dead zone means a walking sprite can move naturally instead of dragging the whole
/// city one jittery pixel for every sub-tile update. Beyond it, ease toward the new position,
/// with a per-frame speed bound so a sudden movement never produces a full-screen snap.
#[cfg(feature = "mods")]
fn follow_step(error: i32, margin: i32, limit: i32) -> i32 {
    if error.abs() <= margin { return 0; }
    error.signum() * ((error.abs() - margin + 3) / 4).clamp(1, limit)
}

#[cfg(feature = "mods")]
fn follow_street(view: &mut street::StreetView, world: &sim::world::World, pos: (i32, i32), q: i32) {
    let mut target = *view;
    target.centre_on(pos.0, pos.1, world); // preserve the original bounds and flip rules
    let (margin, limit) = (24 * 4 / q.max(1), 8 * 4 / q.max(1));
    let dx = follow_step(target.sx - view.sx, margin, limit);
    // The original street scroll is quantised to four world pixels. A 1..3 px step
    // would round back to the same position forever; cross one quantum only when outside
    // the dead zone, so it cannot oscillate while the actor walks inside it.
    if dx != 0 { view.sx = (view.sx + dx.signum() * dx.abs().max(4)) & !3; }
    view.sy += follow_step(target.sy - view.sy, margin, limit);
}

/// A mod-only view control: the camera follows the selected living hood's current tile/subtile after
/// simulation ticks; no order, sim field, clock or save is changed. Invalid/dead/deselected targets stop.
#[cfg(feature = "mods")]
fn follow_hud_target(s: &Session, ui: &mut Ui) {
    if !mods_glue::hud_active() || ui.organiser.is_some() { return; }
    let Some(id) = ui.hud_follow else { return };
    let gang = sim::week::gang_data(&s.world, s.player()).gang_index;
    let selected = if street_orders::is_own_hood(&s.world, id, gang) {
        ui.orders.sel.contains(&id) && (ui.sel.is_none() || ui.sel == Some(Selection::Object(id)))
    } else {
        ui.sel == Some(Selection::Object(id))
    };
    let Some((x, y)) = hud_target_position(&s.world, id, selected) else { ui.hud_follow = None; return };
    if ui.in_street {
        if let Some(st) = &mut ui.street {
            let q = st.q();
            follow_street(&mut st.view, &s.world, (x, y), q);
        }
    } else if ui.roof.is_none() {
        let mut target = ui.view;
        target.centre(x * plan::BLOCK / 480, y * plan::BLOCK / 480, &s.world);
        ui.view.sx += follow_step(target.sx - ui.view.sx, 12, 4);
        ui.view.sy += follow_step(target.sy - ui.view.sy, 12, 4);
    }
}

fn render(f: &mut Frame, art: &Art, s: &Session, ui: &mut Ui, marks: &[Marker]) {
    #[cfg(feature = "mods")]
    {
        dock_hud_clock(ui, (f.w, f.h));
        follow_hud_target(s, ui);
    }
    // Fan "Gang merger" (run 82 ah): the offer's dialog, drawn last (merger_ui.rs)
    merger_ui::sync(&mut ui.merger, art, s, (f.w, f.h));
    if ui.organiser.is_some() {
        draw_layer(f, art, s, ui, marks, draw_organiser);
        return;
    }
    // the map legend opens / closes with its overlay and hands its selection to the overlays (legend.rs)
    let had_legend = ui.legend.is_some();
    legend::sync(&mut ui.legend, art, s, ui.overlay, !ui.in_street, ui.clock.screen, &mut ui.legend_pick);
    if !had_legend && ui.legend.is_some() {
        ui.lt_list_front = false;
    }
    // the lieutenant list closes with its flag (Clear, the key) and in the street view (it is the map views')
    if !ui.overlay.has(plan::Overlay::LieutenantArea) || ui.in_street {
        ui.lt_list = None;
    }
    f.fill(0, 0, f.w, f.h, BG);
    match &mut ui.street {
        Some(st) if ui.in_street => {
            st.render(f, art, s, st.at.0, st.at.1);
            ui.orders.balloons.draw(f, art, s, st, street_balloons::now_ms());
        }
        _ if ui.roof.is_some() => {
            if let Some(r) = &mut ui.roof {
                let now = street_balloons::now_ms();
                r.tick(now);
                r.draw(f, art, s, ui.overlay, now);
            }
        }
        _ => {
            plan::draw(f, art, &s.world, &ui.view, ui.overlay, ui.people.then_some(marks), ui.sel);
            if let Some(l) = ui.plan_label.as_ref().filter(|l| street_balloons::now_ms() <= l.until) {
                let v = &ui.view;
                f.set_clip(v.x, v.y, v.x + v.w, v.y + v.h);
                rooftop::draw_label(f, art, v.x + l.x - v.sx, v.y + l.y - v.sy, l);
                f.reset_clip();
            }
            // the pick mode's rectangle (`+0x12C..+0x138`)
            if let Some(p) = &ui.plan_pick {
                p.draw(f, art, &ui.view);
            }
        }
    }
    // The Lieutenant's Area drag rectangle: `CityPlan_area_drag` 0x4ED310 keeps the client rectangle `+0x178..+0x184`
    // of whole 32-pixel blocks (both corners inclusive, x1 = x0 + 0x1F for one block), `+0x190` = 1; 0x4EE5B0 then
    // outlines it with 0x5D0430(rect, palette 0xFF, 1 pixel, clipped to the client `+0xA8`).
    if let (Some((ax, ay, cx, cy)), false) = (ui.area_drag, ui.in_street) {
        let v = &ui.view;
        let (x0, y0) = (v.x + ax.min(cx) * plan::BLOCK - v.sx, v.y + ay.min(cy) * plan::BLOCK - v.sy);
        let (bw, bh) = (((ax - cx).abs() + 1) * plan::BLOCK, ((ay - cy).abs() + 1) * plan::BLOCK);
        f.set_clip(v.x, v.y, v.x + v.w, v.y + v.h);
        f.rect(x0, y0, bw, bh, art.rgb[0xFF]);
        f.reset_clip();
    }
    draw_layer(f, art, s, ui, marks, draw_ui);

}

/// Draw one UI pass (`draw_organiser` / `draw_ui`) into the frame, through the UI layer when the hi-res UI scale is
/// on ([`uiscale`]): the pass runs on a frame of `frame / k` and its pixels are blitted back `k` times bigger, so
/// every control and the organiser keep their layout and get twice as large. At 1x the pass draws into the frame
/// itself, exactly as before (no layer, no copy).
fn draw_layer(f: &mut Frame, art: &Art, s: &Session, ui: &mut Ui, marks: &[Marker], pass: fn(&mut Frame, &Art, &Session, &mut Ui, &[Marker])) {
    let k = uiscale::runtime_scale();
    if k <= 1 {
        pass(f, art, s, ui, marks);
        return;
    }
    // the layer is reused between frames (its allocation was most of the 2x frame cost; `--bench-frames`)
    uiscale::with_ui_layer(
        f.w / k,
        f.h / k,
        f,
        |layer| pass(layer, art, s, ui, marks),
        |f, layer| f.blit_scaled(layer, k, uiscale::smooth()),
    );
}

/// The UI layer of a frame: the toolbar, every window, the clock, the tips and the mods' HUD, drawn into a frame
/// whose size is the UI's own (the frame at 1x, the frame divided by the UI scale otherwise, [`uiscale`]).
fn draw_ui(f: &mut Frame, art: &Art, s: &Session, ui: &mut Ui, marks: &[Marker]) {
    if ui.in_street {
        ui.orders.col.refresh();
        ui.orders.col.draw(f, art);
    }
    // the view's window frame and toolbar (toolbar.rs) in place of the old status strip; the front end's notices
    // (and "Paused") go in the title bar
    let (kind, l) = toolbar_layout(art, ui, f.w, f.h);
    let mut lit = Vec::new();
    match (&ui.street, ui.in_street) {
        (Some(st), true) => {
            // 0x7074E0: Flip lit while `+0x148` (pressed, the block not picked yet), Remove Buildings while game
            // +0x984 == 0 (every block cut)
            lit.extend(st.flip_pending.then_some(0x6C));
            lit.extend((!st.rect).then_some(0x6D));
            // Pause (100) while paused (0x7074E0: 0x46B570 `+0x1FC`)
            lit.extend(ui.paused.then_some(100));
        }
        _ if ui.roof.is_some() => {
            // 0x756FE0 / 0x759B90: the overlay's button, Street View (0x68) in the pick mode, Pause (100) while paused
            lit.extend(overlay_zones(ui.overlay));
            lit.extend(ui.roof.as_ref().and_then(|r| r.pick).map(|_| 0x68));
            lit.extend(ui.paused.then_some(100));
        }
        _ => {
            lit.extend(overlay_zones(ui.overlay));
            // the pick mode's button (0x4EE5B0: 0x737990(0x67 / 0x68) while `+0x128`)
            lit.extend(ui.plan_pick.map(|p| if p.rooftop { 0x67 } else { 0x68 }));
            // Pause (100) while paused (0x4EE5B0: 0x46B570 `+0x1FC`)
            lit.extend(ui.paused.then_some(100));
        }
    }
    // Help (0x65) while help mode is on (0x4EE5B0 / 0x7074E0 -> 0x737990(0x65))
    lit.extend(ui.help.then_some(0x65));
    let held = ui.tb_pressed.filter(|z| (0x198..0x19C).contains(z)).map(|z| (z - 0x198) as usize);
    let msgs = toolbar::Messages { blink: ui.log.blinking(ui.ms), held, filtered: ui.log.filter, blink_on: ui.blink, override_on: ui.log.override_on };
    ui.stamp();
    let mut title = ui.title();
    // The street view's own title (`StreetView_draw` 0x7074E0): the location text 0x70A8A0 of the tile at the view's
    // bottom-right client corner; a front-end notice / "Paused" (not in the original) takes the bar first.
    if let (true, true, Some(st)) = (title.is_empty(), ui.in_street, &ui.street) {
        title = street_title(s, st);
    }
    toolbar::draw(f, art, kind, &l, &title, &lit, ui.tb_pressed, &toolbar::greyed(&s.world, kind), &msgs);
    // info panel (front end debug aid, `--debug-info` only), below the toolbar
    if let (Some(sel), true) = (ui.sel, ui.debug_info) {
        let lines = info::lines(s, sel, marks);
        let h = 10 + 14 * lines.len() as i32;
        let pw = (lines.iter().map(|l| Frame::text_width(art, l)).max().unwrap_or(0) + 14).clamp(PANEL_W, f.w * 3 / 4);
        let (x, top) = (f.w - pw - 8, l.client().1 + 4);
        f.fill(x, top, pw, h, PANEL);
        f.rect(x, top, pw, h, EDGE_C);
        f.set_clip(x + 1, top + 1, x + pw - 1, top + h - 1);
        for (i, l) in lines.iter().enumerate() {
            f.text(art, x + 6, top + 5 + 14 * i as i32, l);
        }
        f.reset_clip();
    }
    if let Some(p) = &ui.picking {
        // the pick prompt (0x5B6DA0 .. 0x5B6FB0 write it into the map window's header)
        let text = format!("{}  (click the City Plan, Esc cancels)", p.prompt);
        let tw = Frame::text_width(art, &text) + 20;
        f.fill((f.w - tw) / 2, 6, tw, 22, PANEL);
        f.rect((f.w - tw) / 2, 6, tw, 22, EDGE_C);
        f.text(art, (f.w - tw) / 2 + 10, 11, &text);
    }
    // the map legend (type 0xC / 0x17) and its edit box / list children, and the lieutenant list (type 3) in the
    // order they opened (a later window lies in front, `Window_open` puts it at the head of the z list)
    if let (Some(l), false) = (&mut ui.lt_list, ui.lt_list_front) {
        l.draw(f, art, &s.world);
    }
    if let Some(lg) = &ui.legend {
        lg.draw(f, art, street_balloons::now_ms());
    }
    if let (Some(l), true) = (&mut ui.lt_list, ui.lt_list_front) {
        l.draw(f, art, &s.world);
    }
    // building window (type 10) of the selected tile
    if ui.sel.is_none() {
        ui.buildings.clear();
    }
    if s.week_box.is_none() {
        for b in &mut ui.buildings {
            b.draw(f, art, s);
        }
    }
    if let (Some(st), true) = (&ui.street, ui.in_street || ui.roof.is_some()) {
        ui.persons.draw(f, art, s, st);
    }
    // the Tagged Characters window (0x68EB00: the week's end closes it; rebuilt when its people change)
    if s.week_box.is_some() {
        ui.tagged = None;
    }
    if let (Some(t), Some(st)) = (&mut ui.tagged, &ui.street) {
        t.update(art, s, &st.map.map);
        t.draw(f, art);
    }
    // the message log window (type 0x15, msglog.rs)
    ui.log.draw(f, art, s);
    // week-end box (type 0x12, msgbox.rs)
    if s.week_box.is_none() {
        ui.week_at = None;
    }
    if let Some(mut m) = week_box(art, s, ui.week_at, ui.clock.screen) {
        m.pressed = ui.box_pressed.then_some(0);
        m.draw(f, art);
    }
    // the week-processing box (type 0x16, weekproc.rs)
    if let Some(m) = ui.week_proc.as_ref().and_then(|wp| wp.msgbox(art, s, (f.w, f.h))) {
        m.draw(f, art);
    }
    if let Some(h) = &mut ui.help_win {
        h.draw(f, art);
    }
    if let Some(q) = &mut ui.quit {
        q.draw(f, art);
    }
    if let Some(m) = &mut ui.merger {
        m.draw(f, art);
    }
    // Only an enabled HUD paints over the bottom strip; the real clock is then drawn inside it,
    // still with its own hands, weekly time and faster/slower buttons. No such work in vanilla.
    #[cfg(feature = "mods")]
    if mods_glue::hud_active() && ui.organiser.is_none() {
        let top = f.h - mods::HUD_HEIGHT;
        // Match the game's existing warm menu panels; the HUD text uses explicit black ink.
        f.fill(0, top, f.w, mods::HUD_HEIGHT, PANEL);
        // One edge *above* the HUD separates it from the map; no divider crosses its content.
        f.fill(0, top, f.w, 2, EDGE_C);
        if ui.in_street { ui.orders.col.draw_docked(f, art); }
        // Compact, live street projection; the full tagged window remains available on request.
        let id = match ui.sel {
            Some(Selection::Object(id)) => Some(id),
            None => ui.orders.sel.first().copied(),
            Some(Selection::Place { .. }) => None,
        };
        if let (Some(id), Some(st)) = (id, ui.street.as_ref()) {
            if s.world.objects.get(id.index()).is_some_and(|o| o.class.type_id().is_some_and(|k| k > 0x0e)) {
                let (x, y) = mods::hud_portrait_origin(f.w, f.h);
                f.fill(x - 2, y - 2, 76, 80, EDGE_C);
                let preview = ui.hud_portrait.get_or_insert_with(|| person_popup::HudPortrait::new(id));
                preview.draw(f, art, s, st, id, x, y);
            }
        } else {
            ui.hud_portrait = None;
        }
    }
    // the clock panel (drawn by App_draw_frame 0x729CB0 over the windows) and the tooltip
    ui.clock.draw(f, &art.rgb, s);
    if let Some(t) = &ui.tips {
        t.draw(f, &art.rgb);
    }
}

/// The organiser (and the windows over it) drawn into the UI layer.
fn draw_organiser(f: &mut Frame, art: &Art, s: &Session, ui: &mut Ui, _marks: &[Marker]) {
    if let Some(o) = &mut ui.organiser {
        o.draw(f, art, s);
        if let Some(h) = &mut ui.help_win {
            h.draw(f, art);
        }
        // the organiser's tooltips (the page records, organiser/accountant.rs)
        if let Some(t) = &ui.tips {
            t.draw(f, &art.rgb);
        }
        if let Some(m) = &mut ui.merger {
            m.draw(f, art);
        }
    }
}

/// The toolbar of the view shown (street view or City Plan) and its layout.
fn toolbar_layout(art: &Art, ui: &Ui, w: i32, h: i32) -> (toolbar::Kind, toolbar::Layout) {
    let kind = if ui.in_street && ui.street.is_some() {
        toolbar::Kind::Street
    } else if ui.roof.is_some() {
        toolbar::Kind::Rooftop
    } else {
        toolbar::Kind::Plan
    };
    (kind, toolbar::Layout::new(art, kind, w, h))
}

/// The City Plan's overlay buttons 0x6C..0x75 in tooltip order (toolbar.rs).
const OVERLAYS: [plan::Overlay; 9] = [
    plan::Overlay::Territory,
    plan::Overlay::LieutenantArea,
    plan::Overlay::ControlledBusinesses,
    plan::Overlay::LandValue,
    plan::Overlay::Security,
    plan::Overlay::Hostility,
    plan::Overlay::BuildingTypes,
    plan::Overlay::Crime,
    plan::Overlay::RecentEvents,
];

/// The lit overlay buttons: the button of every set flag (0x4F01D0 / 0x759B90 press the buttons of the flags).
fn overlay_zones(o: plan::Overlays) -> Vec<u32> {
    OVERLAYS.iter().enumerate().filter(|(_, &v)| o.has(v)).map(|(i, _)| 0x6C + i as u32).collect()
}

/// The toolbar's Lieutenant's Area (zone 0x6D, 0x754960(8) / 0x4EBF00(8)): set, the flag goes off (0x800000 / 8, the
/// list window `+0x204` closes); else, while the gang has lieutenants (`+0x108`), the lieutenant list window (type 3)
/// opens at (400, 0x46) 0x60 × 0x60 and message 0x31 sets the flag, the window and the overlay's lieutenant (the
/// list's row 0, 0x700B30).
pub(crate) fn lt_area_toggle(s: &Session, ui: &mut Ui, art: &Art, screen: (i32, i32)) {
    if ui.overlay.has(plan::Overlay::LieutenantArea) {
        ui.overlay.clear(plan::Overlay::LieutenantArea);
        ui.lt_list = None;
        return;
    }
    let w = &s.world;
    if overlays::lieutenants(w, usize::from(w.values.g_505).min(w.gangs.len().saturating_sub(1))).is_empty() {
        return;
    }
    overlays::set_lieutenant(0);
    ui.lt_list = Some(organiser::LtList::open(art, s, screen));
    ui.lt_list_front = true;
    ui.overlay.set(plan::Overlay::LieutenantArea);
}

/// A press on the lieutenant list window: true when it took it (its close box also takes Lieutenant's Area off).
fn lt_list_press(ui: &mut Ui, art: &Art, fx: i32, fy: i32) -> bool {
    let Some(l) = &mut ui.lt_list else { return false };
    match l.press(art, fx, fy) {
        (true, true) => {
            ui.lt_list = None;
            ui.overlay.clear(plan::Overlay::LieutenantArea);
            true
        }
        (taken, _) => taken,
    }
}

/// A right press on a view's message button (zones 0x198..0x19B; `StreetView_update` 0x709380, `CityPlanView_update`
/// 0x4EC770, the Rooftop view 0x754E30): the view centres (mode 1) on that list's newest message (0x482960), as
/// Ctrl+F5..F8. True when (fx, fy) is on a message button. Not drawn: the button's pressed look (state 3) while the
/// right button is held. (Run 73 j.)
fn right_log_button(s: &Session, ui: &mut Ui, art: &Art, fx: i32, fy: i32) -> bool {
    let (_, l) = toolbar_layout(art, ui, ui.clock.screen.0, ui.clock.screen.1);
    let zone = toolbar::hit(&l, art.sprites.get(7).map_or(4, |sp| i32::from(sp.h)), fx, fy);
    if !(0x198..=0x19B).contains(&zone) {
        return false;
    }
    if let Some((x, y)) = msglog::newest_place(s, (zone - 0x198) as usize) {
        centre_main(s, ui, x, y);
    }
    true
}

/// A toolbar zone pressed (`StreetView_update` 0x709380 acts on the press).
fn toolbar_act(s: &mut Session, ui: &mut Ui, kind: toolbar::Kind, zone: u32, art: &Art, screen: (i32, i32)) {
    use toolbar::Action as A;
    match toolbar::action(kind, zone) {
        A::None => {}
        A::Pause => ui.paused = !ui.paused,
        // zone 0x65 toggles help mode (help_win.rs)
        A::Help => ui.help = !ui.help,
        // the City Plan's Rooftop / Street View buttons start or end its pick mode (0x4EB620, plan.rs `Pick`)
        A::Rooftop if kind == toolbar::Kind::Plan => ui.plan_pick = plan::Pick::toggle(ui.plan_pick, true, &ui.view),
        A::StreetView if kind == toolbar::Kind::Plan => ui.plan_pick = plan::Pick::toggle(ui.plan_pick, false, &ui.view),
        // the street view's Rooftop View button (0x707B80 zone 0x67): the Rooftop view at its centre (mode 1)
        A::Rooftop => open_rooftop_from_street(s, ui, art),
        // the Rooftop view's Street View button toggles its pick mode (0x753DD0)
        A::StreetView if kind == toolbar::Kind::Rooftop => {
            if let Some(r) = &mut ui.roof {
                r.toggle_pick();
            }
        }
        A::CityPlan if kind == toolbar::Kind::Rooftop => rooftop_to_plan(s, ui),
        A::Headquarters if kind == toolbar::Kind::Rooftop => {
            // 0x754E30 zone 0x69: gang +0x2D0 tile · 0x60 + 0x30, mode 1 (the flash)
            let p = &sim::week::gang_data(&s.world, s.player()).pos_2d0;
            if let (Some(r), true) = (&mut ui.roof, p.x >= 0) {
                r.centre_on(i32::from(p.x) * 0x60 + 0x30, i32::from(p.y) * 0x60 + 0x30, 1, street_balloons::now_ms());
            }
        }
        // zone 0x6A: the Tagged Characters window opens (needs a lieutenant) or closes (tagged.rs)
        A::Tagged => {
            ui.tagged = match (ui.tagged.take(), &ui.street) {
                (None, Some(st)) => tagged::Tagged::open(art, s, &st.map.map),
                _ => None,
            }
        }
        // zone 0x19C: `MessageLog_override` 0x482930 (msglog.rs)
        A::MessageOverride => ui.log.toggle_override(s),
        A::CityPlan | A::StreetView => switch_view(s, ui),
        A::Headquarters => match (&mut ui.street, ui.in_street) {
            (Some(st), true) => st.centre_on_hq(s),
            _ => hq_centre(s, ui),
        },
        A::ClearTagged => ui.persons.close_all(&mut s.world),
        // zone 0x6C toggles `+0x148`: the next press on the map picks the block to turn around (street_ui.rs)
        A::Flip => {
            if let Some(st) = &mut ui.street {
                st.flip_pending = !st.flip_pending;
            }
        }
        // zone 0x6D toggles game +0x984 (StreetView_update 0x709380): the cut-away of every block / of the rectangle
        A::RemoveBuildings => {
            if let Some(st) = &mut ui.street {
                st.rect = !st.rect;
            }
        }
        // 0x4EBF00 / 0x754960: a set flag off, else on (the exclusions of `plan::Overlays::set`); 0x75 clears all
        // 0x754960(8) / 0x4EBF00(8): Lieutenant's Area opens the lieutenant list window (city layer too)
        A::Overlay(1) => lt_area_toggle(s, ui, art, screen),
        A::Overlay(i) => ui.overlay.toggle(OVERLAYS.get(usize::from(i)).copied().unwrap_or(plan::Overlay::None)),
        A::Log(i) => ui.log.open(s, art, usize::from(i), screen),
        A::Quit => ui.quit = Some(quitbox::QuitBox::open(art, screen.0, screen.1)),
    }
}

/// The cursor id at (mx, my) (cursor.rs, `UI_frame` 0x62D850 step 7): the hovered window's `Cursor(zone)`, the
/// clock panel's zone first, the last id while the mouse is captured, none in the city at game speed > 4 unless
/// paused.
fn cursor_at(s: &Session, ui: &mut Ui, art: &Art, w: i32, h: i32, mx: i32, my: i32) -> i32 {
    use cursor::{base, ARROW, MOVE, NOT};
    let id = if captured(ui) {
        ui.cursor
    } else if let Some(q) = &ui.quit {
        // a message box: `+0x2C` = 1, so its title bar shows the move cursor (`Window_cursor` 0x735F80)
        q.mb.zone(art, mx, my).map_or(NOT, |z| cursor::window(z, true, false))
    } else if let Some(o) = &ui.organiser {
        // help mode: the "?" (0x5FF080); the help window over the organiser takes its own zones
        match ui.help_win.as_ref().and_then(|h| h.zone(mx, my)) {
            Some(_) if ui.help => cursor::HELP,
            Some(z) => base(z),
            // run 78 e: help mode's "?" only over a window that takes the mouse; elsewhere no window is hovered
            None if ui.help => {
                if o.takes_mouse(art, s, mx, my) {
                    cursor::HELP
                } else {
                    NOT
                }
            }
            // a window over the organiser (legend, lieutenant list, building window; organiser/mapwins.rs)
            None if o.modal_blocks(mx, my) => NOT,
            None if o.wins_at(art, mx, my) => base(9),
            None => o.cursor(mx, my),
        }
    } else {
        match ui.clock.hit(s, mx, my) {
            clock::BODY => MOVE,
            // help mode: every window's cursor is the "?" (`Window_cursor` 0x735F80 tests it first)
            0 if ui.help => cursor::HELP,
            0 => {
                // the windows' `Window_cursor` 0x735F80 with their `+0x2C` (drag) / `+0x30` (resize)
                match window_at(s, ui, art, mx, my) {
                    Some((_, z, drag, resize)) => cursor::window(z, drag, resize),
                    None => {
                        let (_, l) = toolbar_layout(art, ui, w, h);
                        match toolbar::hit(&l, art.sprites.get(7).map_or(4, |sp| i32::from(sp.h)), mx, my) {
                            0 if !(0..w).contains(&mx) || !(0..h).contains(&my) => NOT,
                            // the order column's buttons (zones 0x19D..0x1A2, a disabled one 0xB); the view's client
                            // (zone 9) with the street view's order modes 0..3 (0x707860)
                            0 if ui.in_street && ui.orders.col.hit(mx, my).is_some() => ui.orders.col.hit(mx, my).map_or(NOT, |z| base(z as u32)),
                            // (0x707860: the client's cross is 0x13 while Flip Screen waits for its block, `+0x148`)
                            0 if ui.in_street => {
                                let flip = ui.street.as_ref().is_some_and(|st| st.flip_pending);
                                ui.orders.col.mode.filter(|&m| (m as i32) < 4).map_or(if flip { cursor::FLIP } else { base(9) }, |m| cursor::ORDER + m as i32)
                            }
                            // the City Plan's pick mode: no cursor over its client (0x4EE570), the rectangle instead
                            0 if ui.plan_pick.is_some() => cursor::NONE,
                            // the Rooftop view's pick mode: none on its client (0x756FA0)
                            0 if ui.roof.as_ref().is_some_and(|r| r.pick.is_some() && r.on_client(mx, my)) => cursor::NONE,
                            0 => base(9),
                            z => base(z),
                        }
                    }
                }
            }
            _ => ARROW,
        }
    };
    ui.cursor = id;
    if ui.organiser.is_none() && s.world.game.city.g_16d8 > 4 && !ui.paused {
        return cursor::NONE;
    }
    id
}

/// `DAT_007B3B7C`, the mouse-capture flag: set while the clock panel or a window is dragged (0x74E4D0,
/// `Window_drag_begin` 0x7360C0), during the Lieutenant's Area drag (0x4ECFAD) and the organiser map's Employ
/// Police drag (the same `CityPlan_area_drag` 0x4ED310), the street view's automatic scroll to a target (0x708110 /
/// 0x70A170, cursor hidden) and the screen switches (`UI_enter_organiser` / `UI_enter_city`). While it is set the
/// hit tests of the strips (0x70BC00, 0x4EE380) and of the organiser (0x58F02E) request no tooltip, so the current
/// one stays, and the Tagged list (0x4F2B80) neither scrolls nor moves its hover row. Window drags and the
/// auto-scroll are not in this front end.
fn captured(ui: &Ui) -> bool {
    ui.clock.dragging()
        || ui.win_drag.is_some()
        || ui.area_drag.is_some()
        || (ui.left_held && ui.organiser.as_ref().is_some_and(|o| o.map_dragging()))
        || (ui.in_street && ui.street.as_ref().is_some_and(|st| st.auto.is_some()))
}

/// The week-end box of `WeekEndDialog_open` 0x43DDB0 for the session's week-ended text, with the week number (the front end's
/// own suffix in brackets, the stub count, stays out of the box).
/// The tooltip of what is under the mouse at (mx, my) at time `ms` (0x42B4C0 / 0x42B600): the toolbar zone, the
/// Tagged Characters buttons (0x68E860) or the street view's order buttons (0x70BC00).
fn tips_at(s: &Session, ui: &mut Ui, art: &Art, w: i32, h: i32, mx: i32, my: i32, ms: u64) {
    let captured = captured(ui);
    let week_box = s.week_box.is_some();
    // the rows under the mouse: the clipboard's (state 1) and the Tagged list's (hover surface, tagged.rs; 0x4F2B80
    // updates the hover row only while the mouse is not captured)
    if let Some(o) = &mut ui.organiser {
        o.clip_hover(mx, my);
        // Set up business's panels and select mode 6's hover rectangle (organiser/bizcard.rs)
        let covered = o.wins_at(art, mx, my);
        o.biz_hover(mx, my, covered);
        // the hover rows of the lists of the windows over the organiser (organiser/mapwins.rs)
        o.wins_hover(art, mx, my);
    }
    if let (Some(t), false) = (&mut ui.tagged, captured) {
        t.hover(art, mx, my);
    }
    if let Some(lg) = &mut ui.legend {
        lg.hover(art, mx, my);
    }
    if let Some(l) = &mut ui.lt_list {
        l.hover(art, mx, my);
    }
    let (kind, l) = toolbar_layout(art, ui, w, h);
    // (the week-processing box is modal too: `UI_frame` hit-tests only it, and it has no tooltip)
    let modal = ui.organiser.is_some() || ui.quit.is_some() || ui.week_proc.is_some();
    // the organiser's record buttons (0x58EFD0: the id `+0x13BC` of the hit test at `+0x104/+0x108`; no request
    // while the mouse is captured, 0x58F02E)
    // the windows over the organiser first (their own hit tests: the legend's strip, the building window; mapwins.rs)
    let wins_tip = if ui.quit.is_none() && !captured { ui.organiser.as_ref().and_then(|o| o.wins_tooltip(art, s, mx, my)) } else { None };
    let org = if ui.quit.is_none() && !captured && wins_tip.is_none() { ui.organiser.as_ref().and_then(|o| o.org_tooltip(mx, my)) } else { None };
    let buildings = &ui.buildings;
    let Some(t) = &mut ui.tips else { return };
    // the message log window in front of the view (0x69BC30; its zone `+0x94` is kept for the next frame)
    let on_log = !modal && ui.log.zone(art, mx, my).is_some();
    let zone = if modal || on_log { 0 } else { toolbar::hit(&l, 4, mx, my) };
    let x = if zone >= 0x198 { l.messages_x() + 24 * (zone as i32 - 0x198) } else { crate::winframe::LEFT + 24 * (zone as i32 - 100) };
    let other = if let Some(wt) = wins_tip {
        wt
    } else if org.is_some() {
        None
    } else if on_log {
        if captured {
            None
        } else {
            ui.log.tooltip(art, mx, my)
        }
    } else if modal || zone != 0 {
        None
    } else {
        ui.tagged
            .as_ref()
            .and_then(|tg| tg.tooltip(mx, my))
            // the map legend's strip (0x544570; no request while captured)
            .or_else(|| ui.legend.as_ref().filter(|_| !captured).and_then(|lg| lg.tooltip(art, mx, my)))
            // the person popups' strip (0x4A90F0; no request while captured)
            .or_else(|| ((ui.in_street || ui.roof.is_some()) && !captured).then(|| ui.persons.tooltip(art, mx, my)).flatten())
            // the building window (0x6B0CF0; no request while the mouse is captured)
            .or_else(|| front_of(buildings, mx, my).filter(|_| !captured && !week_box).and_then(|i| buildings[i].tooltip(mx, my)))
            .or_else(|| {
                #[cfg(feature = "mods")]
                if ui.in_street && !captured && mods_glue::hud_active() {
                    return ui.orders.col.docked_tooltip(mx, my, ui.clock.screen.0, ui.clock.screen.1);
                }
                (ui.in_street && !captured).then(|| ui.orders.col.tooltip(mx, my)).flatten()
            })
    };
    match (org, other) {
        // a lieutenant tab of a filled slot: the text request 0x42B510
        (Some((_, Some(text), pos)), _) => t.request_text(text, pos),
        (Some((id, None, pos)), _) | (None, Some((id, pos))) => t.request(id, pos),
        (None, None) if captured => {}
        (None, None) => t.request(toolbar::tooltip(kind, zone), (x, l.client().1 + 15)),
    }
    t.update(ms);
}

/// `--select-lieutenant N` (headless): lieutenant key N (1..8, `street_balloons::lt_key`: the street view
/// centres on his next gangster), then a left click on an own hood of his as a player would make it (selection +
/// order column, 0x708470). The hood clicked is the first one with a sprite on the street: the key's person, else
/// his gangsters `+0x1C0` and his squads `+0x114` / `+0x1A0` / `+0x1E0` in turn (hoods inside a building have no
/// sprite). Returns the hood and the click point.
fn select_lieutenant(f: &mut Frame, s: &mut Session, ui: &mut Ui, art: &Art, marks: &[Marker], n: usize) -> Option<(sim::world::ObjId, (i32, i32))> {
    let k = n.checked_sub(1).filter(|&k| k < 8)?;
    let gang = sim::week::gang_data(&s.world, s.player()).gang_index;
    let lt = *s.world.gang(s.player()).child_list("t1f_a").get(k)?;
    let mut cands = Vec::new();
    if let Some(st) = ui.street.as_mut() {
        cands.extend(street_balloons::lt_key(&mut ui.orders, s, st, art, k, street_balloons::now_ms()));
    }
    let o = s.world.obj(lt);
    cands.extend(["type1c", "hoods", "hoods_a", "hoods_b"].iter().flat_map(|l| o.child_list(l).to_vec()));
    cands.retain(|&id| street_orders::is_own_hood(&s.world, id, gang));
    for id in cands {
        let Some(p) = s.world.obj(id).data.entity().map(|e| e.pos.clone()).filter(|p| p.x >= 0 && p.y >= 0) else { continue };
        let (mx, my) = (street::map_units(p.x, p.f_4), street::map_units(p.y, p.f_5));
        ui.street.as_mut()?.view.centre_on(mx, my, &s.world);
        // his sprite box exists only after a frame is drawn (0x5C6010's list)
        render(f, art, s, ui, marks);
        let st = ui.street.as_ref()?;
        let (fx, fy) = street_balloons::to_view(st, mx, my);
        let Some(at) = (0..64).flat_map(|dy| (-16..=16).map(move |dx| (fx + dx, fy - dy))).find(|&(x, y)| st.person_at(x, y) == Some(id)) else { continue };
        let at = st.to_screen(at.0, at.1);
        street_balloons::advance(ui.orders.dbl.time + 1);
        click(s, ui, art, marks, at.0, at.1);
        release(s, ui, art, at.0, at.1);
        return Some((id, at));
    }
    None
}

/// `--target-hood`: the hood `t` (an object id, or `near` = the living hood of another gang on the street nearest
/// to the first selected hood), the street view centred on him; returns his id and a point of his sprite.
fn target_hood(f: &mut Frame, s: &mut Session, ui: &mut Ui, art: &Art, marks: &[Marker], t: &str) -> Option<(sim::world::ObjId, (i32, i32))> {
    let gang = sim::week::gang_data(&s.world, s.player()).gang_index;
    let w = &s.world;
    let pos = |id: sim::world::ObjId| w.obj(id).data.entity().map(|e| e.pos.clone()).filter(|p| p.x >= 0 && p.y >= 0);
    let id = match t.parse::<u32>() {
        Ok(n) => sim::world::ObjId(n),
        Err(_) => {
            let from = ui.orders.sel.first().and_then(|&id| pos(id)).map_or((0, 0), |p| (i32::from(p.x), i32::from(p.y)));
            marks
                .iter()
                .map(|m| m.id)
                .filter(|&id| (0x1A..=0x1F).contains(&street_orders::kind(w, id)) && street_orders::alive(w, id))
                .filter(|&id| (street_orders::f84(w, id) & 0x1F) as u8 != gang && street_orders::f84(w, id) & 0x80 == 0)
                .filter_map(|id| pos(id).map(|p| (id, (i32::from(p.x) - from.0).pow(2) + (i32::from(p.y) - from.1).pow(2))))
                .min_by_key(|&(_, d)| d)?
                .0
        }
    };
    let p = pos(id)?;
    let (mx, my) = (street::map_units(p.x, p.f_4), street::map_units(p.y, p.f_5));
    ui.street.as_mut()?.view.centre_on(mx, my, &s.world);
    render(f, art, s, ui, marks);
    let st = ui.street.as_ref()?;
    let (fx, fy) = street_balloons::to_view(st, mx, my);
    let at = (0..64).flat_map(|dy| (-16..=16).map(move |dx| (fx + dx, fy - dy))).find(|&(x, y)| st.person_at(x, y) == Some(id))?;
    Some((id, st.to_screen(at.0, at.1)))
}

/// The street view (window type 2) in its client below the frame's title bar and icon strip (toolbar.rs: (4, 45),
/// (w − 8) x (h − 49); `+0xA8..+0xB4`): the canvas, the scroll centre and every view pixel are the client's.
fn initial_street_zoom(fallback: i32) -> i32 {
    #[cfg(feature = "mods")]
    if let Some(q) = mods_glue::stored_street_zoom() {
        return q;
    }
    fallback
}

fn street_view(g: &GameDir, art: &Art, s: &Session, w: i32, h: i32) -> Option<street_ui::Street> {
    // the UI layout is the logical one; the street keeps its own tile scale, so its client is the physical frame's
    // (k times the logical layout, [`uiscale`]) - the same rectangle the scaled UI layer's toolbar leaves
    let k = uiscale::runtime_scale();
    let (cx, cy, cw, ch) = toolbar::Layout::new(art, toolbar::Kind::Street, w / k, h / k).client();
    let mut st = street_ui::Street::new(g, s, cw * k, ch * k).map_err(|e| eprintln!("no street view: {e}")).ok()?;
    st.at = (cx * k, cy * k);
    // run 79 e: the Fan street zoom; the enabled mod profile's last zoom takes precedence when saved.
    st.set_zoom(initial_street_zoom(edition::street_zoom_now()), &art.rgb, (cw * k, ch * k), s);
    Some(st)
}

/// Run 79 e: F9 in the street view (Fan edition): the street zoom 1x <-> 2x, kept in the port's registry key. Run
/// 81 a: 1x <-> the last zoom above 1x (the wheel's; 2x at first), about the client's centre.
fn toggle_street_zoom(s: &Session, ui: &mut Ui, art: &Art, (w, h): (i32, i32)) {
    let q = if edition::street_zoom_now() > 4 { 4 } else { edition::street_zoom_f9() };
    set_street_zoom_at(s, ui, art, (w, h), q, None);
}

/// Run 81 a: the mouse wheel in the street view (Fan edition): `notches` steps in (> 0) or out through
/// `street_ui::ZOOM_STEPS`, the map point under frame point (fx, fy) kept under it.
fn wheel_street_zoom(s: &Session, ui: &mut Ui, art: &Art, (w, h): (i32, i32), (fx, fy): (i32, i32), notches: i32) {
    // the Fan edition's own path: 1x .. 3x, never the mod's steps below 1x
    let q = street_ui::zoom_step_fan(edition::street_zoom_now(), notches);
    if q != edition::street_zoom_now() {
        set_street_zoom_at(s, ui, art, (w, h), q, Some((fx, fy)));
    }
}

/// The mod layer's requests, run through the existing command path (see `mods_glue`): fit view / zoom in /
/// zoom out use the street zoom's own code (anchored at the cursor; the mod profile stores the chosen level,
/// without changing the game's global display setting); open orders opens the street view's own order column; Begin
/// Week is the organiser's streets button; confirm / cancel are the app's Enter / Esc. A request the
/// current view cannot take does nothing.
#[cfg(feature = "mods")]
fn dispatch_mod_requests(s: &mut Session, ui: &mut Ui, art: &Art, (w, h): (i32, i32), mouse: (i32, i32)) {
    for r in mods_glue::take_requests() {
        match r {
            // the street-camera mod: a pure camera move through the view's own scroll path (its clamp keeps the
            // camera's centre on the map and rounds x to a multiple of 4)
            mods::Request::PanCamera { dx, dy } => {
                if ui.in_street && ui.organiser.is_none() {
                    if let Some(st) = &mut ui.street {
                        st.scroll(dx, dy, s);
                    }
                }
            }
            mods::Request::FitView => mod_street_zoom(s, ui, art, (w, h), mouse, 4),
            mods::Request::ZoomIn => {
                let q = street_ui::zoom_step(mod_street_zoom_now(ui), 1);
                mod_street_zoom(s, ui, art, (w, h), mouse, q);
            }
            mods::Request::ZoomOut => {
                let q = street_ui::zoom_step(mod_street_zoom_now(ui), -1);
                mod_street_zoom(s, ui, art, (w, h), mouse, q);
            }
            mods::Request::OpenOrders => mod_open_orders(ui, mouse),
            mods::Request::BeginWeek => {
                if ui.organiser.is_some() {
                    org_result(s, ui, organiser::Click::HitTheStreets);
                }
            }
            mods::Request::Confirm => enter_key(s, ui),
            mods::Request::Cancel => esc(s, ui),
            // the minimap's click: the street view's own camera path, centred on that map tile (a pure view
            // change: no order, no selection, nothing in the world)
            mods::Request::Recentre { x, y } => {
                if ui.in_street && ui.organiser.is_none() {
                    if let Some(st) = &mut ui.street {
                        st.centre_on_tile(s, x, y);
                        ui.message = format!("Street view centred on tile {x},{y}");
                    }
                }
            }
            mods::Request::ToggleFollow if mods_glue::hud_active() && ui.organiser.is_none() => {
                if ui.hud_follow.take().is_some() {
                    ui.message = "Stopped following".into();
                } else {
                    let target = match ui.sel {
                        Some(Selection::Object(id)) => Some(id),
                        _ => ui.orders.sel.first().copied(),
                    };
                    ui.hud_follow = target.filter(|&id| hud_target_position(&s.world, id, true).is_some());
                    if ui.hud_follow.is_some() { ui.message = "Following character (Stop following in HUD)".into(); }
                }
            }
            mods::Request::OrderButton(i) if mods_glue::hud_active() && ui.in_street && ui.organiser.is_none()
                && ui.orders.col.visible() && i < 6 && ui.orders.col.state[i as usize] != 2 => {
                let act = street_orders::press_column(&mut ui.orders, s, street_orders::ZONE_KILL + i32::from(i));
                if matches!(i, 4 | 5) { ui.sel = None; ui.hud_follow = None; }
                if let Some(msg) = street_orders::describe(&act) {
                    ui.message = msg;
                    ui.notice.0.clear();
                }
            }
            mods::Request::PersonControl(i) if mods_glue::hud_active() && ui.organiser.is_none() && i < 3 => {
                let id = match ui.sel {
                    Some(Selection::Object(id)) => Some(id),
                    None => ui.orders.sel.first().copied(),
                    Some(Selection::Place { .. }) => None,
                };
                if let Some(id) = id {
                    if person_popup::press_hud_control(s, id, i) {
                        ui.message = ["Order cancelled", "Wait / Continue", "Left vehicle"][i as usize].into();
                        ui.notice.0.clear();
                    }
                }
            }
            mods::Request::OpenDetails if mods_glue::hud_active() && ui.organiser.is_none() => {
                match ui.sel {
                    Some(Selection::Place { .. }) => open_building(s, ui),
                    Some(Selection::Object(id)) => {
                        let others: Vec<popups::Place> = ui.buildings.iter().rev().map(|b| b.place()).collect();
                        ui.persons.open(art, s, id, &others, ui.clock.screen);
                    }
                    None => {
                        if let Some(&id) = ui.orders.sel.first() {
                            let others: Vec<popups::Place> = ui.buildings.iter().rev().map(|b| b.place()).collect();
                            ui.persons.open(art, s, id, &others, ui.clock.screen);
                        }
                    }
                }
            }
            // not offered by this slice's palette (no existing command path for them yet)
            mods::Request::ToggleFollow | mods::Request::OrderButton(_) | mods::Request::PersonControl(_) | mods::Request::OpenDetails | mods::Request::OpenGang | mods::Request::Back | mods::Request::BackupPreviousSave { .. } => {}
        }
    }
}

/// The zoom a mod's step starts from: the street view's own zoom when it is shown (the view is the truth a
/// player sees), else the global the Fan F9 / wheel keep. Keeping the two in step here means a request can
/// never step from a zoom the view is not at (which once left the wheel zoom doing nothing).
#[cfg(feature = "mods")]
fn mod_street_zoom_now(ui: &Ui) -> i32 {
    if ui.in_street {
        if let Some(st) = &ui.street {
            return st.q();
        }
    }
    edition::street_zoom_now()
}

/// Use the cursor when it is over the street client; keyboard zoom falls back to the client centre when the
/// pointer is elsewhere.
#[cfg(feature = "mods")]
fn mod_zoom_anchor((fx, fy): (i32, i32), (sx, sy): (i32, i32), (w, h): (i32, i32)) -> (i32, i32) {
    let p = (fx - sx, fy - sy);
    if (0..w).contains(&p.0) && (0..h).contains(&p.1) { p } else { (w / 2, h / 2) }
}

/// A mod's zoom request: the existing street-zoom path at `q` quarters, about the cursor (or client centre
/// when a keyboard command is used with the cursor outside the view). The mod persists its zoom per profile,
/// never in the game's global display registry.
#[cfg(feature = "mods")]
fn mod_street_zoom(s: &Session, ui: &mut Ui, art: &Art, (w, h): (i32, i32), (fx, fy): (i32, i32), q: i32) {
    if !ui.in_street || ui.organiser.is_some() {
        return;
    }
    let (_, _, cw, ch) = toolbar::Layout::new(art, toolbar::Kind::Street, w, h).client();
    let q = q.clamp(1, 12);
    let Some(st) = ui.street.as_mut() else { return };
    if std::env::var_os("OPEN_GOC_MODS_DEBUG").is_some() {
        eprintln!("mods: zoom request q={q} view_q={} ({}) at ({fx},{fy})", st.q(), edition::street_zoom_name(st.q()));
    }
    if q == st.q() {
        return;
    }
    mods_glue::remember_street_zoom(q);
    let at = mod_zoom_anchor((fx, fy), st.at, (cw, ch));
    st.zoom_at(q, &art.rgb, (cw, ch), at, s);
    ui.message = if q != 4 {
        format!("Street zoom {} (wheel, + / - , Home resets)", edition::street_zoom_name(q))
    } else {
        "Street zoom off".into()
    };
}

/// `--mod-keys VK[,VK…]` (headless `--png` runs): send virtual-key codes to the mod layer as key events
/// (`0x10000` taken as the Ctrl bit, as the loop's key bits are) and run the requests they make through the
/// ordinary command path. A test aid for the owner's headless frame checks; nothing happens without the
/// `mods` feature or without a mod that takes the key.
#[cfg(feature = "mods")]
fn mod_keys(args: &[String], f: &mut Frame, marks: &mut Vec<Marker>, s: &mut Session, ui: &mut Ui, art: &Art, screen: (i32, i32), mouse: (i32, i32)) {
    // the mods draw first, as the window loop draws them every frame: a mod that acts only in the street
    // view (`Mod::draw` sees the view) must know where it is before the keys arrive
    render(f, art, s, ui, marks);
    mods_glue::draw(f, art, s, ui, mouse);
    let keys: Vec<u32> = arg(args, "--mod-keys")
        .unwrap_or("")
        .split(',')
        .filter_map(|v| v.strip_prefix("0x").map_or_else(|| v.parse().ok(), |h| u32::from_str_radix(h, 16).ok()))
        .collect();
    for k in keys {
        mods_glue::key(k);
        dispatch_mod_requests(s, ui, art, screen, mouse);
    }
}

/// A mod's "open orders" request: the street view's own column for the current selection, at the pointer
/// (the same placement its hood click uses). Nothing happens without a selection.
#[cfg(feature = "mods")]
fn mod_open_orders(ui: &mut Ui, (fx, fy): (i32, i32)) {
    if !ui.in_street || ui.organiser.is_some() || ui.orders.sel.is_empty() {
        return;
    }
    place_street_orders(ui, fx, fy);
    ui.orders.col.refresh();
    ui.message = format!("Orders: {} selected", ui.orders.sel.len());
}

/// Complete 0x70DA90's column placement with the live clock panel.
fn place_street_orders(ui: &mut Ui, fx: i32, fy: i32) {
    if let Some(st) = &ui.street {
        let (ox, oy) = st.at;
        let view = ui.orders.col.open_on_street(fx, fy, (ox, oy, ox + st.size.0, oy + st.size.1), uiscale::runtime_scale());
        ui.orders.col.avoid_clock((ui.clock.x, ui.clock.y, ui.clock.w, ui.clock.h), ui.clock.screen.0, view);
    }
}

/// Run 81 a: the Fan street zoom to `q` quarters about frame point `at` (None: the client's centre); stored in the
/// port's registry key (`RS_STREET_ZOOM` the zoom in percent, `RS_STREET_ZOOM_F9` the one F9 goes back to).
fn set_street_zoom_at(s: &Session, ui: &mut Ui, art: &Art, (w, h): (i32, i32), q: i32, at: Option<(i32, i32)>) {
    edition::set_street_zoom(q);
    let pct = |q: i32| (q * 25) as u32;
    if !platform::registry::write_dwords(DISPLAY_KEY, &[(edition::VALUE_STREET_ZOOM, pct(q)), (edition::VALUE_STREET_ZOOM_F9, pct(edition::street_zoom_f9()))]) {
        eprintln!("settings: could not write HKEY_CURRENT_USER\\{DISPLAY_KEY}");
    }
    if let Some(st) = &mut ui.street {
        let (_, _, cw, ch) = toolbar::Layout::new(art, toolbar::Kind::Street, w, h).client();
        let p = at.map_or((cw / 2, ch / 2), |(x, y)| (x - st.at.0, y - st.at.1));
        st.zoom_at(q, &art.rgb, (cw, ch), p, s);
    }
    ui.message = if q > 4 { format!("Street zoom {} (smooth art)", edition::street_zoom_name(q)) } else { "Street zoom off".into() };
}

/// Run 81 a: whether a wheel turn at frame point (mx, my) is over the street view's map (what `cursor_at` calls the
/// client, zone 9): the street view shown, no organiser, box or capture, no window, clock, strip or order button
/// there.
fn wheel_on_street(s: &Session, ui: &Ui, art: &Art, w: i32, h: i32, mx: i32, my: i32) -> bool {
    let Some(st) = ui.street.as_ref().filter(|_| ui.in_street) else { return false };
    let on = mx >= st.at.0 && my >= st.at.1 && mx < st.at.0 + st.size.0 && my < st.at.1 + st.size.1;
    // The map's bounds are physical; controls above it are drawn and hit in the UI layer.
    let (mx, my) = uiscale::to_logical((mx, my));
    let (w, h) = uiscale::to_logical((w, h));
    on && ui.organiser.is_none()
        && ui.quit.is_none()
        && ui.week_proc.is_none()
        && ui.roof.is_none()
        && !captured(ui)
        && ui.clock.hit(s, mx, my) == 0
        && window_at(s, ui, art, mx, my).is_none()
        && toolbar::hit(&toolbar_layout(art, ui, w, h).1, art.sprites.get(7).map_or(4, |sp| i32::from(sp.h)), mx, my) == 0
        && ui.orders.col.hit(mx, my).is_none()
}

/// The week-end box: centred on the screen (`screen` = the frame size) as `Week_end` 0x65FA00 does right after
/// `Window_open`(0, 0x12, 0, 0, 200, 60) (it calls `Window_center` 0x4A6010 on the new window; the box has its
/// text by then, `WeekEndDialog_open` runs inside `Window_open`); where the player dragged it, there.
fn week_box(art: &Art, s: &Session, at: Option<windrag::Geom>, screen: (i32, i32)) -> Option<msgbox::MsgBox> {
    let text = s.week_box.as_deref()?;
    let body = text.split(" (").next().unwrap_or(text);
    let mut m = msgbox::MsgBox::week_end(art, body);
    (m.x, m.y) = ((screen.0 - m.w) >> 1, (screen.1 - m.h) >> 1);
    if let Some(g) = at {
        (m.x, m.y) = (g.x, g.y);
    }
    Some(m)
}

/// The window under (mx, my), front to back as `UI_frame` 0x62D850's hit test and [`cursor_at`]: the quit box
/// (modal: nothing else while it is up), the help window, the week-end box, the Tagged Characters window (drag slot
/// 0x68E980, not resizable), the person popups (street view), the building window (not while the week-end box is
/// up). Returns the target, the zone of its hit test and whether it can be dragged (`+0x2C`) / resized (`+0x30`).
fn window_at(s: &Session, ui: &Ui, art: &Art, mx: i32, my: i32) -> Option<(Option<windrag::Target>, u32, bool, bool)> {
    use windrag::Target;
    if let Some(q) = &ui.quit {
        return q.mb.zone(art, mx, my).map(|z| (Some(Target::Quit), z, true, false));
    }
    if let Some(z) = ui.help_win.as_ref().and_then(|h| h.zone(mx, my)) {
        return Some((Some(Target::Help), z, true, false));
    }
    if let Some(z) = week_box(art, s, ui.week_at, ui.clock.screen).and_then(|m| m.zone(art, mx, my)) {
        return Some((Some(Target::WeekBox), z, true, false));
    }
    // the message log window (type 0x15: draggable, not resizable)
    if let Some(z) = ui.log.zone(art, mx, my) {
        return Some((Some(Target::Log), z, true, false));
    }
    // the lieutenant list in front of the legend (draggable, not resizable: ctor 0x700590 `+0x2C` 1, `+0x30` 0)
    let lt_list = |ui: &Ui| ui.lt_list.as_ref().and_then(|l| l.zone(art, mx, my)).map(|z| (Some(Target::LtList), if z >= 0x1000 { 9 } else { z }, true, false));
    if ui.lt_list_front {
        if let Some(r) = lt_list(ui) {
            return Some(r);
        }
    }
    // the map legend (draggable `+0x2C`, not resizable; its children move with it, slot 13 0x544E90)
    if let Some(z) = ui.legend.as_ref().and_then(|lg| lg.zone(art, mx, my)) {
        return Some((Some(Target::Legend), if z >= 0x1000 { 9 } else { z }, true, false));
    }
    if let Some(r) = lt_list(ui) {
        return Some(r);
    }
    if let Some(z) = ui.tagged.as_ref().and_then(|t| t.zone(art, mx, my)) {
        return Some((Some(Target::Tagged), z, true, false));
    }
    if let Some((i, z)) = (ui.in_street || ui.roof.is_some()).then(|| ui.persons.zone(art, mx, my)).flatten() {
        return Some((Some(Target::Popup(i)), z, true, true));
    }
    let i = front_building(ui, mx, my).filter(|_| s.week_box.is_none())?;
    let z = ui.buildings[i].zone(mx, my)?;
    Some((Some(Target::Building(i)), z, true, true))
}

/// A left press on a window's title bar (zone 0x192, `Window_drag_begin` 0x7360C0) or edge (zones 1..8 of a
/// resizable one, `Window_resize_begin` 0x7361E0): the drag starts and captures the mouse. While the week-end box
/// is up only it and the help window can be dragged (the front end's box takes the other presses).
fn begin_win_drag(s: &Session, ui: &mut Ui, art: &Art, mx: i32, my: i32) -> bool {
    let Some((Some(t), z, drag, resize)) = window_at(s, ui, art, mx, my) else { return false };
    if s.week_box.is_some() && !matches!(t, windrag::Target::Help | windrag::Target::WeekBox | windrag::Target::Quit) {
        return false;
    }
    let Some(d) = windrag::Drag::begin(z, drag, resize, mx, my) else { return false };
    ui.cursor = cursor::window(z, drag, resize);
    ui.win_drag = Some((t, d));
    true
}

/// The geometry of a draggable window (windrag.rs), None when it is gone.
fn win_geom(s: &Session, ui: &Ui, art: &Art, t: windrag::Target) -> Option<windrag::Geom> {
    use windrag::Target;
    match t {
        Target::Help => ui.help_win.as_ref()?.geom,
        Target::WeekBox => {
            let m = week_box(art, s, ui.week_at, ui.clock.screen)?;
            let (_, _, w, h) = msgbox::WEEK_END_OPEN;
            Some(ui.week_at.unwrap_or(windrag::Geom { x: m.x, y: m.y, w: m.w, h: m.h, lim: windrag::Limits::new(w, h, ui.clock.screen) }))
        }
        Target::Popup(i) => ui.persons.list.get(i).map(|p| p.geom()),
        Target::Building(i) => ui.buildings.get(i)?.geom,
        Target::Tagged => ui.tagged.as_ref().map(|t| t.geom(ui.clock.screen)),
        // `Window_open(0x11, 0, 0, 0, 0)`: the ctor's size clamps to 0x20 for the limits (0x736DA0)
        Target::Quit => ui.quit.as_ref().map(|q| windrag::Geom { x: q.mb.x, y: q.mb.y, w: q.mb.w, h: q.mb.h, lim: windrag::Limits::new(0, 0, ui.clock.screen) }),
        Target::Log => ui.log.geom(),
        Target::Legend => ui.legend.as_ref().map(|lg| lg.geom),
        Target::LtList => ui.lt_list.as_ref().map(|l| l.geom),
    }
}

fn set_win_geom(ui: &mut Ui, t: windrag::Target, g: windrag::Geom, resize: bool) {
    use windrag::Target;
    match t {
        Target::Help => {
            if let Some(h) = &mut ui.help_win {
                h.geom = Some(g);
            }
        }
        Target::WeekBox => ui.week_at = Some(g),
        Target::Popup(i) => {
            if let Some(p) = ui.persons.list.get_mut(i) {
                p.set_geom(g);
            }
        }
        Target::Building(i) => {
            if let Some(b) = ui.buildings.get_mut(i) {
                b.geom = Some(g);
                b.resized |= resize;
            }
        }
        Target::Tagged => {
            if let Some(t) = &mut ui.tagged {
                t.set_geom(g);
            }
        }
        Target::Quit => {
            if let Some(q) = &mut ui.quit {
                (q.mb.x, q.mb.y) = (g.x, g.y);
            }
        }
        Target::Log => ui.log.set_geom(g),
        Target::Legend => {
            if let Some(lg) = &mut ui.legend {
                lg.geom = g;
            }
        }
        Target::LtList => {
            if let Some(l) = &mut ui.lt_list {
                l.geom = g;
            }
        }
    }
}

/// One frame of the window drag / resize with the mouse at (mx, my) (`Window_update` 0x7368C0: slot 13 / 16), then,
/// when the button is up, its end (slot 14 / 17). The cursor keeps the drag's zone (`DAT_0080CA10`; a resize's
/// corner promotion changes it). Returns where the original puts the mouse (`SetCursorPos`; not done in the
/// window here).
fn win_drag_step(s: &Session, ui: &mut Ui, art: &Art, mx: i32, my: i32, held: bool) -> Option<(i32, i32)> {
    let (t, mut d) = ui.win_drag?;
    let Some(mut g) = win_geom(s, ui, art, t) else {
        ui.win_drag = None;
        return None;
    };
    let warp = d.step(&mut g, windrag::Borders::of(art), ui.clock.screen, mx, my);
    set_win_geom(ui, t, g, matches!(d.kind, windrag::Kind::Resize(_)));
    ui.cursor = cursor::window(d.zone(), true, true);
    if held {
        ui.win_drag = Some((t, d));
        warp
    } else {
        ui.win_drag = None;
        // the message log's slot 14 0x69CBD0 also stores where the next log window opens
        if t == windrag::Target::Log {
            ui.log.drag_end();
        }
        d.end().or(warp)
    }
}

/// `UI_frame` 0x62D850's speed reset: the left (`DAT_007B3B70`) and the right (`DAT_007B3B74`) button flags both set
/// (`buttons` bit 0 / bit 1) while the speed byte is 5 or more (the clock's 8 and 10).
fn chord_resets_speed(buttons: u8, speed: u8) -> bool {
    buttons & 3 == 3 && speed >= 5
}

#[cfg(test)]
mod chord_tests {
    use super::*;

    /// Run 82 l: the original's `UI_frame` resets the clock only for the left and the right button together, at
    /// speed 8 / 10 (the clock table {1, 2, 4, 8, 10}); one button alone (a click, a double click) leaves it.
    #[test]
    fn both_buttons_reset_fast_speed() {
        assert!(chord_resets_speed(3, 10) && chord_resets_speed(3, 8));
        assert!(!chord_resets_speed(3, 4) && !chord_resets_speed(3, 1));
        assert!(!chord_resets_speed(1, 10) && !chord_resets_speed(2, 10) && !chord_resets_speed(0, 10));
    }
}

/// OK on the week-end box: the organiser opens (`UI_enter_organiser` 0x738AA0).
fn close_box(s: &mut Session, ui: &mut Ui) {
    if s.week_box.is_some() {
        s.close_week_box();
        ui.message.clear();
        // `UI_enter_organiser` 0x738AA0 closes the popups and the Tagged / message windows
        ui.log.win = None;
        ui.layer_switch = Some(true);
        let mut o = organiser::Organiser::open();
        // 0x750750 from `Organiser_open` 0x5FD740: the "DIPLOMACY" box (stance changes towards the player)
        o.diplomacy_box(s);
        ui.organiser = Some(o);
        for b in &mut ui.buildings {
            b.refresh(s);
        }
    }
}

/// The O key (a port aid: the original has no organiser key, it reads no DIK_O state `DAT_008FCC28`) may toggle the
/// organiser only between weeks. Run 58 j (owner bugs P4 / P8, owner decision 2026-11-10: as the original): the
/// original opens the organiser only from the week-end box (`UI_enter_organiser` 0x738AA0 has its only callers in
/// `WeekEndDialog_update` 0x43DE20) and at a game's start (`App_start_game` 0x72BA90). Mid-week the lieutenants'
/// one-week plans are already in their week copies (`Lieutenant_start_week` 0x48FF60 moved `+0x200` -> `+0x258` at
/// the streets button), so an organiser opened then listed only the weekly repeats with a full time badge (P8), and
/// an order given there ran `start_week` again, which emptied the list (P4). So during the week (no week processing
/// due) the key does nothing and plays nothing, as an unread key in the original; over the week-end box, the
/// week-processing box and a parked target pick it does nothing either. Between weeks it may still close the
/// organiser (the week processing then runs, as after the streets button).
fn o_key_toggles(organiser_open: bool, picking: bool, week_box: bool, week_proc: bool, processing_due: bool) -> bool {
    if week_box || picking || week_proc {
        return false;
    }
    organiser_open || processing_due
}

/// [`o_key_toggles`] for the window state.
pub(crate) fn o_key(s: &Session, ui: &mut Ui) {
    if o_key_toggles(ui.organiser.is_some(), ui.picking.is_some(), s.week_box.is_some(), ui.week_proc.is_some(), s.processing_due) {
        ui.organiser = if ui.organiser.is_some() { None } else { Some(organiser::Organiser::new()) };
    }
}

#[cfg(test)]
mod o_key_tests {
    use super::*;

    /// Run 58 j (P4 / P8): the O key opens no organiser during the week, over the boxes or a pick; between weeks it
    /// toggles it. With the kept save "Week 25.011" (skipped without the game folder) through a week: before "Hit the
    /// streets!" (processing due) it may, after it not, at the week-end box not, after OK (the organiser opens from
    /// the box) again.
    #[test]
    fn o_key_only_between_weeks() {
        // (organiser open, picking, week box, week processing box, processing due)
        assert!(!o_key_toggles(false, false, false, false, false), "mid-week: no organiser");
        assert!(o_key_toggles(true, false, false, false, false), "an open organiser may close");
        assert!(o_key_toggles(false, false, false, false, true), "between weeks");
        assert!(!o_key_toggles(false, false, true, false, true), "over the week-end box");
        assert!(!o_key_toggles(false, false, false, true, true), "over the week-processing box");
        assert!(!o_key_toggles(false, true, false, false, true), "during a parked pick");
        assert!(!o_key_toggles(true, true, false, false, true));

        let Ok(g) = GameDir::locate(&[]) else { return };
        let Some(mut s) = crate::testdata::session(&g, "Week 25.011") else { return };
        let gate = |s: &Session| o_key_toggles(false, false, s.week_box.is_some(), false, s.processing_due);
        assert!(gate(&s), "a loaded game starts between weeks");
        assert!(s.hit_the_streets());
        assert!(!gate(&s), "the week runs: O does nothing");
        for _ in 0..200 {
            s.tick();
        }
        assert!(!gate(&s));
        s.skip_to_week_end();
        while !s.tick() {}
        assert!(s.week_box.is_some() && !gate(&s), "the week-end box: its OK opens the organiser, not O");
        s.close_week_box();
        assert!(gate(&s), "between weeks again");
    }
}

/// Esc in the game screens. The original reads it (scan code 1, `DAT_008FCC11`) only in `StreetView_update`
/// 0x709380, which empties the selection (gang `+0x2DC`, the members' `+0x84` bits 12–16) and hides the order
/// column (0x70DA90(0)), and in the quit box (0x5A8D40). It never opens the quit box (Ctrl+Q and the views' close
/// box, zone 400, do: 0x709380 / 0x4EC770 / 0x754E30) and does not close the message log window (run 33 G, Ghidra
/// copy 17). Front end: it also ends a pick and closes the info panel. The organiser does not read Esc (no reader
/// in its update 0x5E4500 / key handlers): it stays open; closing it here ran the week processing and started the
/// week (owner report 2026-11-10 P1).
fn esc(s: &mut Session, ui: &mut Ui) {
    if ui.picking.is_some() {
        end_pick(s, ui, None);
    } else if ui.organiser.is_none() {
        ui.sel = None;
        if ui.in_street {
            ui.orders.clear(&mut s.world);
            ui.orders.col.close();
        }
    }
}

/// `UI_open_help` 0x738F00: the help text `id` in the open help window, or a new one (help_win.rs).
fn open_help(ui: &mut Ui, id: i32) {
    let Some(g) = org_art::game_dir() else { return };
    let text = help_win::text(g, id);
    match &mut ui.help_win {
        Some(h) => h.set_text(text),
        None => ui.help_win = Some(help_win::HelpWin::new(text)),
    }
}

/// The help id of the city layer's window under (fx, fy) (slot 30 of the window `UI_frame` 0x62D850 found, front
/// to back as in [`cursor_at`]): the help window, week-end box and Tagged window 0 (0x738EF0), a person popup
/// 0x4A9780, the building window 0x6B0FA0, else the view: its strip zone or the client (9) through 0x709220 /
/// 0x4EBDA0, the street view's order column 0x19D..0x1A2.
fn help_at(s: &Session, ui: &Ui, art: &Art, fx: i32, fy: i32) -> i32 {
    if ui.help_win.as_ref().and_then(|h| h.zone(fx, fy)).is_some() || week_box(art, s, ui.week_at, ui.clock.screen).and_then(|m| m.zone(art, fx, fy)).is_some() {
        return 0;
    }
    // the message log window 0x69BE50
    if let Some(z) = ui.log.zone(art, fx, fy) {
        return msglog::help(z);
    }
    if ui.tagged.as_ref().and_then(|t| t.zone(art, fx, fy)).is_some() {
        return 0;
    }
    // the lieutenant list 0x700AA0 (in front of the legend when opened after it)
    if let (Some(z), true) = (ui.lt_list.as_ref().and_then(|l| l.zone(art, fx, fy)), ui.lt_list_front) {
        return organiser::LtList::help(z);
    }
    // the map legend 0x544650, its list 0x6FF430 and edit box 0x5FAA30
    if let Some(z) = ui.legend.as_ref().and_then(|lg| lg.zone(art, fx, fy)) {
        return legend::Legend::help(z);
    }
    if let Some(z) = ui.lt_list.as_ref().and_then(|l| l.zone(art, fx, fy)) {
        return organiser::LtList::help(z);
    }
    if let Some((_, z)) = (ui.in_street || ui.roof.is_some()).then(|| ui.persons.zone(art, fx, fy)).flatten() {
        return help_win::person_help(z);
    }
    if let Some(id) = front_building(ui, fx, fy).filter(|_| s.week_box.is_none()).and_then(|i| ui.buildings[i].help(fx, fy)) {
        return id;
    }
    let (kind, l) = toolbar_layout(art, ui, ui.clock.screen.0, ui.clock.screen.1);
    let zone = match toolbar::hit(&l, art.sprites.get(7).map_or(4, |sp| i32::from(sp.h)), fx, fy) {
        0 if ui.in_street => ui.orders.col.hit(fx, fy).map_or(9, |z| z as u32),
        0 => 9,
        z => z,
    };
    match kind {
        toolbar::Kind::Street => help_win::street_help(zone),
        toolbar::Kind::Plan => help_win::plan_help(zone),
        toolbar::Kind::Rooftop => rooftop::help(zone),
    }
}

/// What an organiser press, release or key decided (the organiser's states +0x4298 4..7 and game +0x16D0).
pub(crate) fn org_result(s: &mut Session, ui: &mut Ui, c: organiser::Click) {
    match c {
        // Organiser_update state 6 (organiser/confirm.rs): `Organiser_autosave` 0x7041E0 (Saved Games\Week
        // <n>.011 / .012); the organiser closes the saving box or opens the error box of 0x7044B0
        organiser::Click::Autosave => {
            let ok = autosave_message(s, ui).is_empty();
            if let Some(o) = &mut ui.organiser {
                o.autosave_done(ok);
            }
        }
        organiser::Click::HitTheStreets => {
            // Organiser_update state 7: `Palette_fade_out(10)`, the loading bitmap (0x62F890), the close (run 35 J:
            // the window loop shows the first two, `video::layer_switch`)
            ui.layer_switch = Some(false);
            ui.organiser = None;
            // Organiser_close 0x5FDDB0 (0x602E80: hot spots, trouble counters and the report's entries cleared),
            // then the week-processing box (type 0x16, weekproc.rs): the human / AI turns of a loaded game or a new
            // week, one step a frame from the next frame on
            open_week_proc(s, ui);
        }
        // Yes on the quit confirmation (0x704530): the quit flag `+0x45F8`, the same leave states with the
        // autosave, then (state 7) game +0x16D0 = 1 -> program state 11 -> the main menu (gameover.rs)
        organiser::Click::Quit => leave_for_front_end(s, ui, None),
        // the options page's "new city" with an objective text (0x7045F0): +0x16D0 = 1, +0x16D1 = 6 (a tutorial) / 1
        organiser::Click::FrontEnd(page) => leave_for_front_end(s, ui, Some(gameover::GameOver { code: 1, page, rank: None })),
        organiser::Click::PickTarget(prompt) => {
            if let Some(org) = ui.organiser.take() {
                // run 35 N6: the original picks by tile; the people dots stay as the player set them (key D, a
                // front-end aid: with them on, a click on a person's dot picks that person)
                let back = (std::mem::replace(&mut ui.in_street, false), ui.roof.take());
                ui.picking = Some(Picking { org, prompt, back });
                ui.sel = None;
                ui.buildings.clear();
            }
        }
        organiser::Click::Help => ui.help = !ui.help,
        organiser::Click::None => {}
    }
}

/// Game `+0x16D0` = 1 from the organiser: the front end again (gameover.rs); a headless run records it in
/// `Session::game_over` (code 0, page 0 = the Main Menu for the quit) and closes the organiser.
fn leave_for_front_end(s: &mut Session, ui: &mut Ui, over: Option<gameover::GameOver>) {
    if ui.headless {
        s.game_over = Some(over.unwrap_or(gameover::GameOver { code: 0, page: 0, rank: None }));
        ui.organiser = None;
        return;
    }
    ui.leave = Some(over);
}

/// `Organiser_autosave` 0x7041E0 when the front end autosaves (not in `--png` snapshots); the error text of 0x7044B0.
fn autosave_message(s: &mut Session, ui: &Ui) -> String {
    match ui.autosave.then(|| organiser::autosave(s)).unwrap_or(Ok(Default::default())) {
        Ok(_) => String::new(),
        Err(e) => {
            eprintln!("autosave: {e}");
            crate::org_art::exe_text_at(0x7B_DBD8, 128).unwrap_or("Save failed.").into()
        }
    }
}

/// Enter (`DAT_008FCC2C`): the organiser's open message box takes it (its first button, 0x4A6060), else the
/// week-end box closes.
pub(crate) fn enter_key(s: &mut Session, ui: &mut Ui) {
    // an edit box with the focus (the Save panel's name, the legend's search, the clipboard's search: one focus,
    // `DAT_007B3B80`) takes the Enter character first: `EditBox_update` 0x5FAAF0 drops the focus in the frame of the
    // press. The boxes' `MessageBox_update` 0x4A6060 answer on the release of an Enter that was held (DirectInput key
    // state `DAT_008FCC2C`) in a frame without the focus, so the same press then answers the box (only a press
    // shorter than one frame would not)
    if let Some(o) = ui.organiser.as_mut() {
        if o.wins_focus() {
            o.wins_key(s, 0x0D);
        }
        o.clip_drop_focus();
        o.biz_drop_focus();
    }
    if let Some(o) = ui.organiser.as_mut().filter(|o| o.box_open()) {
        let c = o.box_enter(s);
        org_result(s, ui, c);
        return;
    }
    close_box(s, ui);
}

/// One organiser update (`Organiser_update` 0x5E4500 / `OrgOptions_update` 0x5EC440, organiser/confirm.rs): the
/// leave and work states step once a frame. True when a load / new city / restart replaced the world (the caller
/// then rebuilds its markers; [`new_world_ui`] has run).
pub(crate) fn org_frame(s: &mut Session, ui: &mut Ui) -> bool {
    // the week-processing box's step of this frame (`WeekProcess_update` 0x7669D0); it waits behind a quit box
    let mut ran = false;
    if let (Some(wp), None) = (&mut ui.week_proc, &ui.quit) {
        let (r, closed) = wp.update(s);
        ran = r;
        if closed {
            ui.week_proc = None;
            // step 9, `UI_enter_city` 0x738C50: the front view (street, Rooftop or City Plan) is centred on the
            // player's headquarters (slot +0x74 with gang `+0x2D0` / `+0x2D2` · 0x60 + `+0x2D4` / `+0x2D5`, mode 0:
            // no flash). Owner play-test 3 P8, run 66 c.
            let p = &sim::week::gang_data(&s.world, s.player()).pos_2d0;
            if p.x >= 0 {
                let (x, y) = (street::map_units(p.x, p.f_4), street::map_units(p.y, p.f_5));
                centre_main_mode(s, ui, x, y, 0);
            }
        }
    }
    if let Some(o) = &mut ui.organiser {
        let c = o.update(s);
        org_result(s, ui, c);
    }
    let replaced = ui.organiser.as_mut().is_some_and(|o| o.take_world_replaced());
    if replaced {
        new_world_ui(s, ui);
    }
    replaced || ran
}

/// `Organiser_close` 0x5FDDB0 opens the week-processing box (weekproc.rs) when the organiser closes, here when the
/// week's processing is due (a loaded or new game, a new week; `Session::processing_due`).
pub(crate) fn open_week_proc(s: &Session, ui: &mut Ui) {
    if s.processing_due && ui.week_proc.is_none() {
        ui.week_proc = Some(weekproc::WeekProc::open());
    }
}

/// The organiser's Load / New City / Restart replaced the world in place (run 35 A): the window state that names
/// objects or caches the map of the old world starts afresh. The street view rebuilds its map (a new city has other
/// buildings; the original's street view reads the map every frame), and the selection, order column, popups,
/// building window, Tagged window, lieutenant list, picks and the Rooftop view close (the object ids of a loaded
/// game are not the old ones). The original closes none on this path: `Organiser_load_game` 0x703BC0,
/// `Game_load_saved` 0x657D90 and `Game_clear` 0x653560 with its 101 directly reached callees (CalleeClosure, run
/// 50 f2) call no window function; Game_clear only frees game data (map cells, lists, name pool, markers, message
/// logs, the last-week report) and deletes the police / FBI / mayor objects (game `+0x29C..+0x2A4`). Windows left
/// open behind the organiser would keep pointers into the freed world, so closing them here is a port choice.
fn new_world_ui(s: &Session, ui: &mut Ui) {
    if let Some(st) = &mut ui.street {
        st.new_world(s);
    }
    ui.sel = None;
    #[cfg(feature = "mods")]
    { ui.hud_follow = None; ui.hud_portrait = None; }
    ui.picking = None;
    ui.plan_pick = None;
    ui.area_drag = None;
    ui.buildings.clear();
    ui.persons = Default::default();
    ui.tagged = None;
    ui.lt_list = None;
    ui.roof = None;
    ui.orders.sel.clear();
    ui.orders.col.close();
    ui.orders.balloons = Default::default();
    ui.orders.lt_keys = [0; 8];
    ui.view.clamp(&s.world);
}

/// Organiser updates until its states rest (at most 32, with the week-processing box): a headless `--click` stands
/// for a second of frames.
pub(crate) fn org_settle(s: &mut Session, ui: &mut Ui) {
    for _ in 0..32 {
        // (and the week-processing box's ten steps after the streets button, weekproc.rs)
        if !ui.organiser.as_ref().is_some_and(|o| o.busy()) && ui.week_proc.is_none() {
            break;
        }
        org_frame(s, ui);
    }
}

/// A left press. Returns whether a window / control took it (the original's window system fires `Sound_click`
/// 0x6ABA10 on a button press, 0x74DF90): the map views' presses return `false` (no button).
fn click(s: &mut Session, ui: &mut Ui, art: &Art, marks: &[Marker], fx: i32, fy: i32) -> bool {
    // `fx, fy` come in as frame pixels (the mouse, the scripted clicks); the organser, the windows and the toolbar
    // are drawn on the UI layer ([`uiscale`]), so the UI part below works in its points and the map part at the
    // bottom goes back to frame pixels.
    let (fx, fy) = uiscale::to_logical((fx, fy));
    // every left press goes through the double-click latch (0x765550)
    let double = ui.orders.dbl.press(street_balloons::now_ms());
    // the gang-merger dialog is modal (merger_ui.rs)
    if let Some(m) = &mut ui.merger {
        m.press(art, fx, fy);
        return true;
    }
    if let Some(o) = &mut ui.organiser {
        // a modal organiser box (`DAT_007B3B84`, confirm.rs `mouse_hit`): a press off it reaches no window
        if o.modal_blocks(fx, fy) {
            return true;
        }
        // help mode: the press ends it and opens the help of the record under the mouse (0x5E4500 -> 0x738F00 with
        // the organiser's `+0x13BE`, 0x5FDEF0), of a window over the organiser or of a map window's client (their
        // slot 30); the help window above the organiser takes its own presses
        let on_help = ui.help_win.as_ref().and_then(|h| h.zone(fx, fy));
        if ui.help {
            // run 78 e: a press that no window takes (organiser hit test 0) reaches none: help mode stays on
            if on_help.is_none() && !o.takes_mouse(art, s, fx, fy) {
                return true;
            }
            ui.help = false;
            let id = if on_help.is_some() { 0 } else { o.help_at(art, s, fx, fy) };
            open_help(ui, id);
            return true;
        }
        if let Some(z) = on_help {
            if z == 400 {
                ui.help_win = None;
            } else if let Some(d) = windrag::Drag::begin(z, true, false, fx, fy) {
                ui.cursor = cursor::MOVE;
                ui.win_drag = Some((windrag::Target::Help, d));
            }
            return true;
        }
        // the windows the organiser's map windows opened (legend, lieutenant list, building window; organiser/
        // mapwins.rs) lie over its pages, the organiser's message box (opened last) over them
        if !o.box_at(fx, fy) && o.wins_press(art, s, fx, fy) {
            return true;
        }
        // the Rooftop window's label / location popup reads the double-click latch (0x754420, `DAT_007B3B78`)
        o.set_double(double);
        let c = o.click(s, fx, fy);
        org_result(s, ui, c);
        return true;
    }
    // the quit box is modal (its title bar drags it, `Window_drag_begin` 0x7360C0); the clock panel comes before
    // the windows in the city layer (UI_frame 0x62D850)
    if ui.quit.is_some() {
        if !begin_win_drag(s, ui, art, fx, fy) {
            if let Some(q) = &mut ui.quit {
                q.press(art, fx, fy);
            }
        }
        return true;
    }

    #[cfg(feature = "mods")]
    if mods_glue::hud_active() && ui.clock.hit(s, fx, fy) == clock::BODY {
        return true; // docked clock's hands stay interactive, but its body cannot be dragged out of the HUD
    }
    if ui.clock.press(s, fx, fy) {
        return true;
    }
    // help mode: the press on a window ends it and opens the help of its zone (`Window_update` 0x7368C0 ->
    // 0x738F00 with the window's slot 30)
    if ui.help && ui.picking.is_none() {
        ui.help = false;
        let id = help_at(s, ui, art, fx, fy);
        open_help(ui, id);
        return true;
    }
    // a window's title bar / edge: its drag or resize (windrag.rs)
    if begin_win_drag(s, ui, art, fx, fy) {
        return true;
    }
    // the help window: its close box (zone 400, 0x58A160 on the press) closes it; other presses stay on it
    if let Some(z) = ui.help_win.as_ref().and_then(|h| h.zone(fx, fy)) {
        if z == 400 {
            ui.help_win = None;
        }
        return true;
    }
    if ui.picking.is_some() {
        // pick mode: the click on the City Plan is the target (a map click: frame pixels, even though this block
        // runs before the map views' boundary below)
        let (px_, py_) = uiscale::to_physical((fx, fy));
        if let Some((px, py)) = ui.view.to_plan(px_, py_) {
            let tile = (px * 480 / plan::BLOCK / 96, py * 480 / plan::BLOCK / 96);
            let person = ui.people.then(|| plan::pick(marks, px, py, 4)).flatten().filter(|&id| marks.iter().any(|m| m.id == id && m.kind == plan::MarkerKind::Person));
            end_pick(s, ui, Some((tile, person)));
        }
        return false;
    }
    if s.week_box.is_some() {
        // only the OK button (zone 0x198) reacts; it closes the box on the release
        ui.box_pressed = week_box(art, s, ui.week_at, ui.clock.screen).and_then(|m| m.hit(art, fx, fy)).is_some();
        return false;
    }
    // the message log window in front of the view (msglog.rs)
    if ui.log.press(art, fx, fy) {
        ui.log.store_flags(&mut s.world);
        return false;
    }
    // the lieutenant list (type 3) in front of the legend: a row is the overlay's lieutenant, the close box takes
    // the flag off (message 1 → 0x755CE0 / 0x4F03E0)
    if ui.lt_list_front && lt_list_press(ui, art, fx, fy) {
        return false;
    }
    // the map legend and its children (legend.rs; a press elsewhere collapses its list); its title bar drags it
    if let Some(lg) = &mut ui.legend {
        match lg.press(art, &s.world, fx, fy, street_balloons::now_ms()) {
            legend::Press::Taken => return true,
            // event 1 to the plan (0x4F03E0 off): the legend's overlay flag goes with it
            legend::Press::Closed => {
                let o = if lg.variant == legend::Variant::Controlled { plan::Overlay::ControlledBusinesses } else { plan::Overlay::BuildingTypes };
                ui.legend = None;
                ui.overlay.clear(o);
                return false;
            }
            legend::Press::Miss => {}
        }
    }
    // the lieutenant list behind the legend
    if !ui.lt_list_front && lt_list_press(ui, art, fx, fy) {
        return false;
    }
    // the view's toolbar, close box and message buttons (toolbar.rs)
    let (kind, l) = toolbar_layout(art, ui, ui.clock.screen.0, ui.clock.screen.1);
    let zone = toolbar::hit(&l, art.sprites.get(7).map_or(4, |sp| i32::from(sp.h)), fx, fy);
    if zone != 0 {
        ui.tb_pressed = Some(zone);
        toolbar_act(s, ui, kind, zone, art, (l.sw, l.sh));
        return false;
    }
    if let (Some(t), Some(st)) = (&mut ui.tagged, &ui.street) {
        match t.click(art, s, &st.map.map, fx, fy) {
            tagged::Hit::Miss => {}
            tagged::Hit::Closed => {
                ui.tagged = None;
                return true;
            }
            tagged::Hit::Person(id) => {
                let others: Vec<popups::Place> = ui.buildings.iter().rev().map(|b| b.place()).collect();
                ui.persons.open(art, s, id, &others, ui.clock.screen);
                return false;
            }
            _ => return true,
        }
    }
    // the person popups are windows of the city layer: over the Rooftop view too (its toolbar has Tagged
    // Characters 0x6A and Clear Tagged Windows 0x6B, 0x754E30); their map stays a street view (`+0x14C`, the rooftop
    // mode, is toggled only by the unreachable strip zone 0x65). Owner play-test 3 P4, run 66 c.
    if let (Some(st), true) = (&mut ui.street, ui.in_street || ui.roof.is_some()) {
        match ui.persons.click(art, s, fx, fy) {
            person_popup::Hit::Miss => {}
            // a double click on the client: slot +0x74 of the front view (the Rooftop view's centring there)
            person_popup::Hit::Centre(x, y) => match &mut ui.roof {
                Some(r) => r.centre_on(x, y, 1, street_balloons::now_ms()),
                None => {
                    st.view.centre_on(x, y, &s.world);
                    return false;
                }
            },
            _ => return true,
        }
    }
    // the front building window under the press comes to the front (`Window_update` brings the pressed window up)
    if let Some(i) = front_building(ui, fx, fy) {
        let b = ui.buildings.remove(i);
        ui.buildings.push(b);
        let Some(b) = ui.buildings.last_mut() else { return false };
        if b.click(s, fx, fy) {
            if b.closed {
                ui.buildings.pop();
            }
            return true;
        }
    }
    // the map views: from here on the point is in frame pixels (the street's own tile scale, not the UI layer's);
    // every window and control above took UI-layer points
    let (fx, fy) = uiscale::to_physical((fx, fy));
    if let (Some(st), true) = (&mut ui.street, ui.in_street) {
        // the automatic scroll captures the mouse (no press reaches the map, 0x70A0BE)
        if st.auto.is_some() {
            return false;
        }
        // Flip Screen pending: the press picks the block to turn around (0x70A0CB), then goes on to the map click
        if st.flip_pending && ui.orders.col.hit_frame(fx, fy, uiscale::runtime_scale()).is_none() {
            let (cx, cy) = street_balloons::client(st, fx, fy);
            st.flip_click(cx, cy);
        }
    }
    if let (Some(st), true) = (&ui.street, ui.in_street) {
        // 0x708470: single click = name balloon / building label, double click or a click on them = popup / window
        let r = street_balloons::map_click(&mut ui.orders, s, st, art, fx, fy, ui.ctrl, double, street_balloons::now_ms());
        ui.street_hold = Some((fx, fy));
        street_click_done(s, ui, art, r, fx, fy);
        return false;
    }
    if let Some(r) = &mut ui.roof {
        // the Rooftop view's client: the pick press opens the street view (0x753FD0), else the label / location
        // popup of the tile (0x754420)
        if !r.on_client(fx, fy) {
            return false;
        }
        // Lieutenant's Area mode (`+0x1B0`): the press anchors the drag rectangle (0x755DA0); the label still runs
        if ui.overlay.has(plan::Overlay::LieutenantArea) && overlays::selected_lieutenant(&s.world).is_some() && r.pick.is_none() {
            r.area_drag(fx, fy);
        }
        match r.click(s, art, fx, fy, double, street_balloons::now_ms()) {
            rooftop::Click::Street(x, y) => rooftop_to_street(s, ui, x, y),
            rooftop::Click::Building(x, y) => {
                ui.sel = Some(Selection::Place { bx: x / 5, by: y / 5, tx: x, ty: y });
                open_building(s, ui);
            }
            rooftop::Click::None => {}
        }
        return false;
    }
    if let Some((px, py)) = ui.view.to_plan(fx, fy) {
        // the pick mode: the press opens the view at the rectangle's centre (0x4EB730) and goes no further
        if let Some(p) = ui.plan_pick {
            open_view_at(s, ui, art, p, fx, fy);
        return false;
        }
        ui.sel = ui.people.then(|| plan::pick(marks, px, py, 4)).flatten().map(Selection::Object).or_else(|| plan::place_at(&s.world, px, py));
        // Lieutenant's Area on: the press starts the drag rectangle at this block (0x4ED310); the release paints
        // it (0x4ED4F0, `release`). `CityPlanView_update` 0x4EC770 makes the block label first in that frame (no drag
        // has the mouse yet, `DAT_007B3B7C` = 0); from the next frame on the drag has it and the label stays put
        // (run 77 b, as the organiser's windows since run 76 a).
        if let (true, Some(Selection::Place { bx, by, .. })) = (ui.overlay.has(plan::Overlay::LieutenantArea), ui.sel) {
            plan_label_at(s, ui, art, fx, fy);
            ui.area_drag = Some((bx, by, bx, by));
            return false;
        }
        // `CityPlanView_update` 0x4EC770: a plain press (no pick mode, no area drag) opens no window; while the
        // button is held on the map the block's type label follows the mouse (0x4EC3D0, every frame), shown 4 s
        plan_label_at(s, ui, art, fx, fy);
    }
    false
}
/// The cursor while the left button is held: the drag rectangle follows the block under it (0x4ED310, only while
/// the cursor is over the map; the last rectangle stays otherwise).
fn drag_to(s: &Session, ui: &mut Ui, fx: i32, fy: i32) {
    // the Rooftop view's Lieutenant's Area rectangle follows the held mouse on its client (0x755DA0)
    if let Some(r) = ui.roof.as_mut().filter(|r| r.area.is_some() && r.on_client(fx, fy)) {
        r.area_drag(fx, fy);
    }
    if let (Some(d), Some((px, py))) = (&mut ui.area_drag, ui.view.to_plan(fx, fy)) {
        let (bw, bh) = (s.world.game.city.blocks_w as i32, s.world.game.city.blocks_h as i32);
        (d.2, d.3) = (px.div_euclid(plan::BLOCK).clamp(0, bw - 1), py.div_euclid(plan::BLOCK).clamp(0, bh - 1));
    }
}

/// The left button's release: a Lieutenant's Area drag toggles the blocks of its rectangle (0x4ED4F0) for the
/// selected lieutenant (the overlay's drop-down entry).
/// What the street view's map press did (0x708470, [`street_balloons::map_click`] / `map_hold`): the strip message,
/// the person popup or building window it opens, the front end's info panel.
fn street_click_done(s: &mut Session, ui: &mut Ui, art: &Art, r: street_balloons::Click, fx: i32, fy: i32) {
    if let Some(m) = r.message() {
        ui.message = m;
        // the same notice again (e.g. a second hood selected) shows it for another NOTICE_MS
        ui.notice.0.clear();
    }
    match r {
        street_balloons::Click::Act(street_orders::Act::Button(_)) => return,
        street_balloons::Click::Act(street_orders::Act::Order(_)) => {
            #[cfg(feature = "mods")]
            if mods_glue::hud_active() { ui.sel = None; ui.hud_follow = None; }
            return;
        }
        // the selection only reaches the HUD (mods feature)
        #[cfg_attr(not(feature = "mods"), allow(unused_variables))]
        street_balloons::Click::Act(street_orders::Act::Select(id, selected)) => {
            place_street_orders(ui, fx, fy);
            #[cfg(feature = "mods")]
            if mods_glue::hud_active() {
                ui.sel = if selected { Some(Selection::Object(id)) } else { ui.orders.sel.first().copied().map(Selection::Object) };
            }
        }
        street_balloons::Click::Person(id) => {
            #[cfg(feature = "mods")]
            if mods_glue::hud_active() {
                ui.sel = Some(Selection::Object(id));
                return; // show the character in the HUD; its full window opens from Details
            }
            let others: Vec<popups::Place> = ui.buildings.iter().rev().map(|b| b.place()).collect();
            ui.persons.open(art, s, id, &others, ui.clock.screen);
        }
        street_balloons::Click::Building(x, y) => {
            let (x, y) = (i32::from(x), i32::from(y));
            ui.sel = Some(Selection::Place { bx: x / 5, by: y / 5, tx: x, ty: y });
            #[cfg(feature = "mods")]
            if mods_glue::hud_active() {
                return; // do not spawn an automatic popup; Details keeps every original action available
            }
            return open_building(s, ui);
        }
        _ => {}
    }
    // the front end's info panel shows what was clicked
    if let Some(st) = &ui.street {
        let (cx, cy) = street_balloons::client(st, fx, fy);
        ui.sel = st.pick(cx, cy);
    }
}

/// One frame of a held street-view map press (`StreetView_update` 0x709380 calls 0x708470 every frame while the
/// left button is down over zone 9 and the mouse has not moved): stops for good once the mouse moves, the street
/// view is left or a window (a person popup the press opened) is now under the point.
fn street_hold_frame(s: &mut Session, ui: &mut Ui, art: &Art, mouse: Option<(i32, i32)>) {
    let Some(p) = ui.street_hold else { return };
    let covered = ui.persons.covers(art, p.0, p.1) || front_building(ui, p.0, p.1).is_some();
    if !ui.left_held || mouse != Some(p) || !ui.in_street || covered {
        ui.street_hold = None;
        return;
    }
    let Some(st) = &ui.street else { return };
    let r = street_balloons::map_hold(&mut ui.orders, s, st, art, p.0, p.1, ui.ctrl, street_balloons::now_ms());
    street_click_done(s, ui, art, r, p.0, p.1);
}

fn release(s: &mut Session, ui: &mut Ui, art: &Art, fx: i32, fy: i32) {
    // frame pixels in, UI-layer points out (every window it releases is drawn on the UI layer; [`uiscale`])
    let (fx, fy) = uiscale::to_logical((fx, fy));
    ui.orders.dbl.release(street_balloons::now_ms());
    if let Some(m) = &mut ui.merger {
        let a = m.release(art, fx, fy);
        merger_ui::answer(s, &mut ui.merger, a);
        return;
    }
    ui.street_hold = None;
    street_balloons::button_up(&mut ui.orders);
    ui.tb_pressed = None;
    // a window drag / resize: the move of this frame, then its end (slots 13 / 16, 14 / 17)
    if ui.win_drag.is_some() {
        win_drag_step(s, ui, art, fx, fy, false);
        return;
    }
    if let Some(lg) = &mut ui.legend {
        lg.held(art, fx, fy);
        lg.release();
    }
    if let Some(l) = &mut ui.lt_list {
        l.held(art, fy);
        l.release();
    }
    // the message log's buttons act on the release (0x69B4B0); View Event centres the main view (slot 29, mode 1)
    if let Some((x, y)) = ui.log.release(s, art, fx, fy) {
        centre_main(s, ui, x, y);
    }
    // the Tagged list's scroll bar: the held mouse at the release point (a headless `A>B` drag), then released
    if let Some(t) = &mut ui.tagged {
        t.drag(art, fx, fy);
        t.release();
    }
    if let Some(q) = &mut ui.quit {
        match q.release(art, fx, fy) {
            quitbox::Answer::Quit => std::process::exit(0),
            quitbox::Answer::Close => ui.quit = None,
            quitbox::Answer::None => {}
        }
        return;
    }
    if ui.clock.release(s, fx, fy) {
        return;
    }
    if std::mem::take(&mut ui.box_pressed) && week_box(art, s, ui.week_at, ui.clock.screen).and_then(|m| m.hit(art, fx, fy)).is_some() {
        close_box(s, ui);
        return;
    }
    // Promote Hood / Send to Other Team act on the release (0x5E7990, `+0x3B70`).
    // the building windows' buttons that act on the release (Return to Base / Yes / No, 0x6B3DE0; run 78 e)
    if let Some(b) = ui.buildings.last_mut() {
        b.release_at(s, fx, fy);
    }
    if let Some(o) = &mut ui.organiser {
        o.wins_release(s, fx, fy);
        let c = o.release(s, fx, fy);
        org_result(s, ui, c);
    }
    drag_to(s, ui, fx, fy);
    // the Rooftop view's paint on the release (0x755FF0, flag 8)
    if let Some((bx0, by0, bx1, by1)) = ui.roof.as_mut().and_then(|r| r.area_release()) {
        if let (true, Some(lt)) = (ui.overlay.has(plan::Overlay::LieutenantArea), overlays::selected_lieutenant(&s.world)) {
            let n = overlays::paint_area(&mut s.world, lt, bx0, by0, bx1, by1);
            ui.message = format!("Lieutenant's Area: {n} block(s) toggled");
        }
    }
    if let Some((ax, ay, cx, cy)) = ui.area_drag.take() {
        if ui.overlay.has(plan::Overlay::LieutenantArea) {
            if let Some(lt) = overlays::selected_lieutenant(&s.world) {
                let n = overlays::paint_area(&mut s.world, lt, ax.min(cx), ay.min(cy), ax.max(cx), ay.max(cy));
                ui.message = format!("Lieutenant's Area: {n} block(s) toggled");
            }
        }
    }
}

/// Select a live map tile for the headless screen-walk building frames: the first building with a controller,
/// or the first map tile with no building. No map coordinates or assets are baked into the runner.
fn screen_walk_building_tile(w: &sim::world::World, controlled: bool) -> Option<(i32, i32)> {
    let city = &w.game.city;
    let (width, height, blocks_w) = (city.blocks_w as i32 * 5, city.blocks_h as i32 * 5, city.blocks_w as usize);
    for y in 0..height {
        for x in 0..width {
            let has_building = sim::buildings::building_at(w, x as i16, y as i16).is_some();
            if controlled {
                if !has_building {
                    continue;
                }
                let block = (y as usize / 5) * blocks_w + x as usize / 5;
                let tile = (y as usize % 5) * 5 + x as usize % 5;
                let (controller, _, _, _) = sim::week::tile_controller(w, block, tile);
                if controller != sim::business_week::Controller::None {
                    return Some((x, y));
                }
            } else if !has_building && w.tile_exists(x as i16, y as i16) {
                return Some((x, y));
            }
        }
    }
    None
}

/// Opens the building window (location popup) for a clicked map tile: the street view's double click / balloon
/// click (0x708470) and the Rooftop view's second press on a labelled place (0x754420); the City Plan opens none
/// (0x4EC770, its press shows the block label).
///
/// Run 35 N6: as `Popups_add_location` 0x752BD0 the windows stay open side by side (up to 10): a tile that already
/// has a window gets none, a new one is placed among the open building windows and person popups
/// ([`popups::place`], at its first draw), with 10 windows the oldest one is reused (it keeps its place). A plain
/// tile (no building, front-end text) only replaces the windows when none shows a building (front end).
fn open_building(s: &mut Session, ui: &mut Ui) {
    let Some(Selection::Place { tx, ty, .. }) = ui.sel else { return };
    let Some(mut b) = building_win::BuildingWin::open(s, tx as i16, ty as i16) else { return };
    if ui.buildings.iter().any(|o| o.tile() == b.tile()) {
        return;
    }
    let building = sim::buildings::building_at(&s.world, b.tile().0, b.tile().1).is_some();
    if !building {
        if ui.buildings.iter().any(|o| sim::buildings::building_at(&s.world, o.tile().0, o.tile().1).is_some()) {
            return;
        }
        ui.buildings.clear();
    }
    if ui.buildings.len() >= 10 {
        let old = ui.buildings.remove(0);
        b.geom = old.geom;
    } else {
        // the own kind's windows first, then the person popups (0x752BD0's walk)
        b.opened_over = ui.buildings.iter().map(|o| o.place()).chain(ui.persons.list.iter().map(|p| p.place)).collect();
    }
    ui.buildings.push(b);
}

/// The City Plan's block label (0x4EC3D0, from `CityPlanView_update` 0x4EC770 every frame the left button is held on
/// the map client, zone 9, without an area drag): the text of the block's type (`block +0x64`, [`plan::block_label`])
/// in a box of text width + 6 by font height + 6, centred over the mouse and 5 pixels above it, kept inside the
/// client as the Rooftop label (0x754570), until 4 s (`+0x1F8`) after the last frame; drawn by 0x4EE5B0 after the
/// overlays (fill 0xFD, 2-pixel border 0xD5, ink 0x86 at (3, 3)).
fn plan_label_at(s: &Session, ui: &mut Ui, art: &Art, fx: i32, fy: i32) {
    let Some((px, py)) = ui.view.to_plan(fx, fy) else { return };
    if let Some(l) = plan_label_make(&s.world, art, &ui.view, px, py) {
        ui.plan_label = Some(l);
    }
}

/// The block label of [`plan_label_at`] for plan point (px, py) of view `v` (also the organiser's City Plan windows,
/// organiser/ltmap.rs `plan_label_draw`, run 76 a).
fn plan_label_make(w: &sim::world::World, art: &Art, v: &plan::View, px: i32, py: i32) -> Option<rooftop::Label> {
    let (bw, bh) = (w.game.city.blocks_w as i32, w.game.city.blocks_h as i32);
    let (bx, by) = (px.div_euclid(plan::BLOCK), py.div_euclid(plan::BLOCK));
    if !(0..bw).contains(&bx) || !(0..bh).contains(&by) {
        return None;
    }
    let t = w.game.city.blocks[(by * bw + bx) as usize].v_64;
    // other types: the original hands 0x6A31E0 a null text (an access violation); the city code does not make them
    let text = plan::block_label(t as i64)?;
    let lw = Frame::text_width(art, text) + 6;
    let lh = msgbox::line_height(&art.font) + 6;
    let mut x = px - (lw >> 1);
    let mut y = py - lh - 5;
    if x - v.sx + lw > v.w {
        x = v.w - lw + v.sx;
    }
    if y - v.sy + lh > v.h {
        y = v.h - lh + v.sy;
    }
    if x - v.sx < 0 {
        x = v.sx + 4;
    }
    if y - v.sy < 0 {
        y = v.sy;
    }
    let until = street_balloons::now_ms() + 4000;
    Some(rooftop::Label { tile: (bx, by), text: text.to_string(), x, y, w: lw, h: lh, until })
}

/// The front-most building window at frame point (x, y).
fn front_building(ui: &Ui, x: i32, y: i32) -> Option<usize> {
    front_of(&ui.buildings, x, y)
}

fn front_of(list: &[building_win::BuildingWin], x: i32, y: i32) -> Option<usize> {
    list.iter().rposition(|b| b.contains(x, y))
}

/// Street view <-> City Plan at the same map point (`StreetView_switch_view` 0x707B80; Insert or the strip button).
/// `CityPlan_open_view_at` 0x4EB730 for a press at (fx, fy) in the pick mode: the plan closes (a new one starts
/// with the mode off) and the street view opens centred on the rectangle's centre (`StreetView_centre_on` 0x7090C0).
/// The Rooftop pick opens the Rooftop view (type 1) centred there (its slot 29 mode 4, no flash; rooftop.rs).
fn open_view_at(s: &Session, ui: &mut Ui, art: &Art, p: plan::Pick, fx: i32, fy: i32) {
    ui.plan_pick = None;
    let (x, y) = p.target(&ui.view, fx, fy);
    if p.rooftop {
        return open_rooftop(s, ui, art, x, y, 4);
    }
    if let Some(st) = &mut ui.street {
        st.view.centre_on(x, y, &s.world);
        ui.in_street = true;
        ui.orders.col.close();
        ui.orders.balloons.clear();
    }
}

/// The pick mode's rectangle for the mouse at (mx, my) (0x4EB9C0, every frame): only while the City Plan's zone
/// there is its client 9 (no window, clock panel or strip above it).
fn pick_hover(s: &Session, ui: &mut Ui, art: &Art, mx: i32, my: i32) {
    // the Rooftop view's pick (0x754E30): its zone 9 there (no window, clock panel or strip above it)
    if ui.roof.as_ref().is_some_and(|r| r.pick.is_some()) {
        let on = ui.organiser.is_none()
            && ui.roof.as_ref().is_some_and(|r| r.on_client(mx, my))
            && ui.clock.hit(s, mx, my) == 0
            && window_at(s, ui, art, mx, my).is_none();
        if let Some(r) = &mut ui.roof {
            r.hover(on, mx, my);
        }
        return;
    }
    let Some(mut p) = ui.plan_pick else { return };
    let on = !ui.in_street
        && ui.organiser.is_none()
        && ui.view.to_plan(mx, my).is_some()
        && ui.clock.hit(s, mx, my) == 0
        && window_at(s, ui, art, mx, my).is_none()
        && {
            let (_, l) = toolbar_layout(art, ui, ui.clock.screen.0, ui.clock.screen.1);
            toolbar::hit(&l, art.sprites.get(7).map_or(4, |sp| i32::from(sp.h)), mx, my) == 0
        };
    p.hover(on, mx, my);
    ui.plan_pick = Some(p);
}

/// Opens the Rooftop view full screen (`Window_open(1, 0, 0, w − 8, h − 0x19)`, ctor 0x7534F0) centred on map point
/// (x, y) with slot 29's `mode` (1 / 2 flash the street view's rectangle); the City Plan / street view closes.
fn open_rooftop(s: &Session, ui: &mut Ui, art: &Art, x: i32, y: i32, mode: u8) {
    let l = toolbar::Layout::new(art, toolbar::Kind::Rooftop, ui.clock.screen.0, ui.clock.screen.1);
    let mut r = rooftop::Roof::new(&s.world, l.client());
    r.centre_on(x, y, mode, street_balloons::now_ms());
    ui.roof = Some(r);
    ui.plan_pick = None;
    ui.in_street = false;
    ui.sel = None;
    ui.buildings.clear();
    ui.orders.col.close();
    ui.orders.balloons.clear();
}

/// The street view's Rooftop View button / Home (`StreetView_switch_view` 0x707B80 zone 0x67): the Rooftop view at
/// the street view's centre, mode 1.
fn open_rooftop_from_street(s: &Session, ui: &mut Ui, art: &Art) {
    let Some((x, y)) = ui.street.as_ref().map(|st| st.view.centre()) else { return };
    open_rooftop(s, ui, art, x, y, 1);
}

/// The Rooftop view's City Plan button / Insert (0x753DD0 zone 0x66): the plan centred (mode 3) on its centre.
fn rooftop_to_plan(s: &Session, ui: &mut Ui) {
    if let Some(r) = ui.roof.take() {
        let (x, y) = r.centre();
        ui.view.centre(x * plan::BLOCK / 480, y * plan::BLOCK / 480, &s.world);
    }
    ui.plan_pick = None;
}

/// The Rooftop view's pick press (0x753FD0) or Space (0x754E30): a street view centred (mode 3) on map point (x, y).
fn rooftop_to_street(s: &Session, ui: &mut Ui, x: i32, y: i32) {
    if let Some(st) = &mut ui.street {
        ui.roof = None;
        st.view.centre_on(x, y, &s.world);
        ui.in_street = true;
        ui.orders.col.close();
        ui.orders.balloons.clear();
    }
}

fn switch_view(s: &Session, ui: &mut Ui) {
    // Insert in the Rooftop view: back to the City Plan (0x754E30 → 0x753DD0 zone 0x66)
    if ui.roof.is_some() && !ui.in_street {
        return rooftop_to_plan(s, ui);
    }
    // Insert on the City Plan: nothing (its key handler 0x4EC770 reads '/', Home, PgUp, P, Ctrl+Q, F5..F8 and Esc,
    // not scan code 0xD2; only `StreetView_update` and the Rooftop view 0x754E30 test Insert). The plan reaches the
    // street view through its Street View pick (button 0x68 / PgUp, `open_view_at`).
    if !ui.in_street {
        return;
    }
    // a new City Plan starts with its pick mode off (0x4EAD90: `+0x128` = 0)
    ui.plan_pick = None;
    if let Some(st) = &mut ui.street {
        st.to_plan(&mut ui.view, s);
        ui.in_street = false;
        // the street view closes (0x707B80) and a new one starts with the column hidden and no balloons
        ui.orders.col.close();
        ui.orders.balloons.clear();
    }
}

/// A key in the Rooftop view (0x754E30); false when the view does not take it. PgUp (scan 0xC9): its street-view pick
/// on; Space (0x39): a street view centred on its centre; Home: nothing (the view does not test it); H: Center on
/// Headquarters (as strip zone 0x69, mode 1); arrows: a block a press (front end, not decoded). Insert falls through
/// to [`switch_view`].
fn rooftop_key(s: &Session, ui: &mut Ui, k: u32) -> bool {
    let Some(r) = &mut ui.roof else { return false };
    match k {
        0x21 => r.pick_on(),
        0x24 => {}
        // once per press (0x754E30 byte `+0x86`, view_keys.rs; run 73 j)
        0x20 => {
            if view_keys::space_take() {
                let (x, y) = r.centre();
                rooftop_to_street(s, ui, x, y);
            }
        }
        0x48 => {
            let p = &sim::week::gang_data(&s.world, s.player()).pos_2d0;
            if p.x >= 0 {
                r.centre_on(i32::from(p.x) * 0x60 + 0x30, i32::from(p.y) * 0x60 + 0x30, 1, street_balloons::now_ms());
            }
        }
        // 1..8: the lieutenant keys (0x754E30, slot 29 mode 3 on the next of his crew)
        0x31..=0x38 => {
            r.lt_key(s, (k - 0x31) as usize, street_balloons::now_ms());
        }
        0x25..=0x28 => {
            let (dx, dy) = [(-1, 0), (0, -1), (1, 0), (0, 1)][(k - 0x25) as usize];
            r.sx += dx * 5 * rooftop::CELL;
            r.sy += dy * 5 * rooftop::CELL;
            r.clamp();
        }
        _ => return false,
    }
    true
}

/// Ctrl held (the selection key of 0x708470: scan codes 0x1D / 0x9D of the key table 0x8FCC10).
fn ctrl_held() -> bool {
    #[cfg(windows)]
    {
        #[link(name = "user32")]
        extern "system" {
            fn GetKeyState(vk: i32) -> i16;
        }
        // SAFETY: GetKeyState only reads the thread's key state.
        unsafe { GetKeyState(0x11) < 0 }
    }
    #[cfg(not(windows))]
    {
        platform::win32::key_held(0x11)
    }
}

/// Run 82 an: the CPU cycles the calling thread has used (`QueryThreadCycleTime`; 0 off Windows). For the bench
/// switches: a busy PC moves it much less than the wall time.
fn thread_cycles() -> u64 {
    #[cfg(windows)]
    {
        #[link(name = "kernel32")]
        extern "system" {
            fn GetCurrentThread() -> *mut std::ffi::c_void;
            fn QueryThreadCycleTime(h: *mut std::ffi::c_void, c: *mut u64) -> i32;
        }
        let mut c = 0u64;
        // SAFETY: the pseudo handle of the calling thread and a valid out pointer.
        unsafe { QueryThreadCycleTime(GetCurrentThread(), &mut c) };
        c
    }
    #[cfg(not(windows))]
    {
        0
    }
}

/// Runs up to `n` ticks, dismissing ordinary week-end boxes but stopping at a game ending.
fn run_ticks(s: &mut Session, n: u32) {
    for _ in 0..n {
        if s.game_over.is_some() {
            break;
        }
        if s.tick() {
            s.close_week_box();
            s.hit_the_streets();
        }
    }
}

fn local_app_data_dir() -> std::path::PathBuf {
    #[cfg(windows)]
    let base = std::env::var_os("LOCALAPPDATA")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("USERPROFILE").map(|home| std::path::PathBuf::from(home).join("AppData/Local")));
    #[cfg(not(windows))]
    let base = std::env::var_os("XDG_STATE_HOME")
        .map(std::path::PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|home| std::path::PathBuf::from(home).join(".local/state")));
    base.unwrap_or_else(std::env::temp_dir)
}

fn install_panic_handler() {
    std::panic::set_hook(Box::new(|info| {
        let location = info.location().map(|loc| format!("{}:{}:{}", loc.file(), loc.line(), loc.column()));
        let backtrace = std::backtrace::Backtrace::force_capture().to_string();
        let mods_profile = std::env::var("OPEN_GOC_MODS_PROFILE").ok();
        let report = diagnostics::panic_report(BUILD_ID, location.as_deref(), mods_profile.as_deref(), &backtrace);
        let path = diagnostics::crash_log_path(
            &local_app_data_dir(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_millis(),
            std::process::id(),
        );
        let write_error = path
            .parent()
            .ok_or_else(|| std::io::Error::other("crash log has no parent directory"))
            .and_then(std::fs::create_dir_all)
            .and_then(|()| std::fs::write(&path, report))
            .err()
            .map(|error| error.to_string());
        let notice = diagnostics::panic_notice(&path, write_error.as_deref());
        use std::io::Write;
        let _ = writeln!(std::io::stderr(), "{notice}");
        #[cfg(windows)]
        platform::win32::message_box(APP_NAME, &notice);
    }));
}

/// The front end's start attempt loop (`App_start_game` 0x72BA90 from the menu): `launch` shows the menu (or returns a
/// scripted launch), `start` builds the session. A failed start calls `show_error` and - when `interactive`, i.e. the
/// real menu window - the menu is shown again; a scripted launch (`--menu`, `--menu-click`) has no menu to return to,
/// so its error ends the loop. Returns `Ok(None)` when the menu chose Exit.
fn menu_attempt<T, S>(
    interactive: bool,
    mut launch: impl FnMut() -> Option<T>,
    mut start: impl FnMut(&T) -> Result<S, String>,
    mut show_error: impl FnMut(&str),
) -> Result<Option<(T, S)>, String> {
    loop {
        let Some(choice) = launch() else { return Ok(None) };
        match start(&choice) {
            Ok(s) => return Ok(Some((choice, s))),
            Err(e) => {
                show_error(&e);
                if !interactive {
                    return Err(e);
                }
            }
        }
    }
}

/// The box text of a failed start: the game's own corrupt-save text (0x7B_DA28, drawn by the same message box the
/// in-game Load uses), which names no file; the detailed error (with the path) goes to stderr only. Empty when the
/// install's text cannot be read (a damaged install), so the caller falls back to a generic line.
fn start_error_box_text() -> &'static str {
    crate::organiser::corrupt_text()
}

/// Reports a failed start: the detail on stderr, the box text on stderr as a `box:` line (so a headless run and a test
/// can see what the player would be shown) and, when not headless, the game's message box.
fn show_start_error(args: &[String], detail: &str) {
    use std::io::Write;
    let _ = writeln!(std::io::stderr(), "menu: {detail}");
    let text = start_error_box_text();
    let shown = if text.is_empty() { "The game could not be started." } else { text };
    let _ = writeln!(std::io::stderr(), "box: {shown}");
    if diagnostics::show_message_boxes(args) {
        platform::win32::message_box(APP_NAME, shown);
    }
}

/// Applies the edition switches of a menu pick (main's `App_start_game` between the menu and the load): the edition,
/// the fix switches, the display settings, the street zoom, the organiser size and the Fan feature switches. Run for
/// every attempt, so a pick after a failed start takes effect too.
fn apply_edition(args: &[String], e: edition::Edition, display_toml: Option<&str>, headless: bool) -> Option<i32> {
    fixes::init(args, e);
    edition::set_running(e);
    #[cfg(feature = "mods")]
    mods_glue::init_once();
    platform::win32::set_display_settings(edition::display_settings(e, platform::win32::display_settings(), args, display_toml));
    let stored_zoom = (!headless).then(|| platform::registry::read_dword(DISPLAY_KEY, edition::VALUE_STREET_ZOOM)).flatten();
    let street_zoom = edition::street_zoom(e, args, display_toml, stored_zoom);
    if let Some(q) = (!headless).then(|| platform::registry::read_dword(DISPLAY_KEY, edition::VALUE_STREET_ZOOM_F9)).flatten().and_then(|v| edition::street_zoom_value(&v.to_string())) {
        edition::set_street_zoom_f9(q);
    }
    let stored_org = (!headless).then(|| platform::registry::read_dword(DISPLAY_KEY, edition::VALUE_ORGANISER_SIZE)).flatten();
    edition::set_organiser_size(edition::organiser_size(e, args, display_toml, stored_org));
    sim::gang_difficulty::set_enabled(edition::gang_difficulty_on(e, args, display_toml));
    edition::set_collect_taken(edition::collect_taken_on(e, args, display_toml));
    sim::order_issue::set_lawyer_multi(edition::lawyer_multi_on(e, args, display_toml));
    street_zoom
}

fn direct_launch(args: &[String]) -> bool {
    !["--menu", "--menu-click"].iter().any(|n| args.iter().any(|a| a == n))
        && ["--save", "--new", "--png", "--save-out"].iter().any(|n| args.iter().any(|a| a == n))
}

fn direct_start(g: &GameDir, args: &[String], clock: Option<fn() -> u32>) -> Result<Session, String> {
    let arg = |name: &str| args.windows(2).find(|w| w[0] == name).map(|w| w[1].as_str());
    if let Some(seed) = arg("--new-city").and_then(|v| v.parse::<u32>().ok()) {
        let leader = setup::Leader { first: "Earl".into(), ..setup::Leader::default() };
        return Session::new_city(g, &setup::Setup::default(), &leader, seed);
    }
    let mut s = match (arg("--new"), arg("--save")) {
        (Some(scenario), _) => Session::new_game(g, scenario),
        (_, Some(save)) => Session::load(g, save),
        _ => Session::load(g, "Week 25.011"),
    }?;
    s.finish_file_launch(clock);
    Ok(s)
}

fn main() {
    install_panic_handler();
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|arg| arg == "--version") {
        println!("{}", diagnostics::version_line(APP_NAME, env!("CARGO_PKG_VERSION"), BUILD_ID));
        return;
    }
    // The build's one-line answer to "has this program the mod layer?" (crates/launcher, docs/mods-launcher.md).
    // It is a per-feature constant on purpose: the sentence is stored in the binary as it is, so a program
    // can be told apart **without starting it** — the launcher reads these bytes out of the file instead of
    // running an older build (which would know no such option and simply start the game).
    #[cfg(feature = "mods")]
    const MOD_SUPPORT_LINE: &str = "mods-supported: yes";
    #[cfg(not(feature = "mods"))]
    const MOD_SUPPORT_LINE: &str = "mods-supported: no";
    if args.iter().any(|a| a == "--mods-supported") {
        println!("{MOD_SUPPORT_LINE}");
        std::process::exit(0);
    }
    let fail = |e: String| -> ! {
        eprintln!("{e}");
        std::process::exit(1)
    };
    let headless = ["--png", "--menu-png", "--menu-click", "--save-out"].iter().any(|n| arg(&args, n).is_some());
    let edition = edition::Edition::Legacy;
    // display only (platform::display): the scale mode (fit / integer / stretch), smooth sampling and fullscreen, kept
    // in the port's own registry key (Ctrl+F11 / Shift+F11 / F11 store them), the command-line options over them
    platform::win32::init_display(DISPLAY_KEY, &args);
    // run 79 b: the Fan edition's pixel-art display filter (edition::display_settings, docs/fan_pixel_filter.md);
    // set again below once the menu has settled the edition
    let display_toml = std::fs::read_to_string("opengoc.toml").ok();
    let set_display = |e: edition::Edition| {
        platform::win32::set_display_settings(edition::display_settings(e, platform::win32::display_settings(), &args, display_toml.as_deref()))
    };
    set_display(edition);
    let g = match GameDir::locate(&args) {
        Ok(game_dir) => game_dir,
        Err(error) => {
            let message = error.to_string();
            use std::io::Write;
            let _ = writeln!(std::io::stderr(), "{message}");
            #[cfg(windows)]
            if diagnostics::show_missing_install_dialog(&args) {
                platform::win32::message_box(APP_NAME, &message);
            }
            std::process::exit(1);
        }
    };
    let art = Art::load(&g).unwrap_or_else(|e| fail(e));
    org_art::init(&g);
    // run 80 b: the organiser's record tables read on a thread of their own while the game loads
    std::thread::spawn(organiser::warm_up);
    portrait::init(&g);
    names::init(&g);
    // --new: a new game from a scenario (file or Data\Scenario.txt title), sim::new_game; else load --save.
    // No --save / --new / --png / --save-out: the front end's main menu first (mainmenu.rs).
    // The front end's loop: the menu's choice, then `App_start_game` (mainmenu::start). A start that fails - a corrupt
    // save picked in the list, a missing/corrupt scenario or new game - shows the game's message box and the menu is
    // shown again. Interactive menu/game transitions keep one HWND; scripted launches retain their CLI behavior.
    let mut interactive = !["--menu", "--menu-click"].iter().any(|n| args.iter().any(|a| a == n));
    let mut direct = direct_launch(&args);
    let mut shared_window = if interactive && !direct && !headless {
        Some(Window::create(APP_NAME, 640, 480, 1, false).unwrap_or_else(|e| fail(e)))
    } else {
        None
    };
    let mut menu_args = args.clone();
    let seed = arg(&args, "--seed").and_then(|v| v.parse::<u32>().ok());
    let mut street_zoom = None;
    let clock = (!headless).then_some(platform::win32::tick_count as fn() -> u32);
    'frontend: loop {
    // one menu attempt: the launch and the pick
    struct Attempt {
        launch: mainmenu::Launch,
        picked: mainmenu::Picked,
    }
    let mut return_to_menu = false;
    let menu_out = if direct {
        street_zoom = apply_edition(&args, edition, display_toml.as_deref(), headless);
        let s = direct_start(&g, &args, clock).unwrap_or_else(|e| fail(e));
        Ok(Some((Attempt {
            launch: mainmenu::Launch::Quit,
            picked: mainmenu::Picked { res: String::new(), ui: None },
        }, s)))
    } else {
        menu_attempt(
        interactive,
        || {
            let l = mainmenu::launch(&g, &art, &menu_args, shared_window.as_ref());
            let (launch, picked) = l?;
            Some(Attempt { launch, picked })
        },
        |a: &Attempt| {
            street_zoom = apply_edition(&args, edition, display_toml.as_deref(), headless);
            mainmenu::start(&g, a.launch.clone(), seed, clock).map(|o| o.unwrap_or_else(|| std::process::exit(0)))
        },
        |e| show_start_error(&args, e),
    )
    };
    let menu_res: Option<String>;
    let menu_ui: Option<edition::UiScale>;
    let mut s = match menu_out {
        Ok(Some((a, s))) => {
            menu_res = (!direct).then_some(a.picked.res);
            menu_ui = (!direct).then_some(a.picked.ui).flatten();
            s
        }
        Ok(None) => std::process::exit(0),
        Err(_) => std::process::exit(1),
    };
    // every game starts in the organiser (App_start_game opens window type 0xD): its opening runs News_build
    // run 82 ah: the answer to a gang-merger offer without the dialog (`--merger-answer yes|no`; merger_ui.rs)
    merger_ui::set_auto(match arg(&args, "--merger-answer") {
        Some("yes") => Some(true),
        Some("no") => Some(false),
        Some(v) => fail(format!("--merger-answer {v}: yes or no")),
        None => None,
    });
    s.open_organiser();
    // the window size: `--res`, else the menu's Game Options resolution, else 800 x 600
    let mut res = arg(&args, "--res").map(str::to_string).or(menu_res);
    // Legacy: 640 / 800 / 1024 only; the Fan edition (`--edition fan`) also takes `--res WxH` and `--res desktop`
    // (edition.rs, docs/fan_hires.md)
    // run 71 b: a Fan game started without the menu and without `--res` (`--save`, `--new`; not `--png`) takes the
    // menu's stored choice (Desktop on the first run)
    if edition == edition::Edition::Fan && res.is_none() && arg(&args, "--png").is_none() {
        let f = edition::FanScreen::from_code(platform::registry::read_dword(DISPLAY_KEY, edition::VALUE_SCREEN));
        if f.on {
            res = Some(f.res().to_string());
        }
    }
    // "Desktop": the monitor's size (at a whole DPI factor); its window starts fullscreen unless the fullscreen
    // setting is stored or given (`--windowed` / `--fullscreen`)
    let desktop = edition == edition::Edition::Fan && res.as_deref().is_some_and(|r| r.trim().eq_ignore_ascii_case("desktop"));
    let desktop_full = desktop
        && platform::registry::read_dword(DISPLAY_KEY, platform::display::VALUE_FULLSCREEN).is_none()
        && !args.iter().any(|a| a == "--windowed" || a == "--fullscreen");
    let res = edition::resolve_desktop(edition, res, platform::win32::desktop_size);
    let ((w, h), res_err) = edition.screen(res.as_deref());
    if let Some(e) = res_err {
        eprintln!("{e}");
    }
    // `--view-size WxH` (prototype, off by default; docs/design/hires-street.md): a frame larger than the game's own
    // with every control at 1:1 - the street client grows, so more tiles are on screen. Legacy only; nothing else
    // about the drawing changes when it is absent ([`hires::frame_size`] returns the edition's size then).
    let view_size = arg(&args, "--view-size").and_then(|v| {
        let p = hires::parse(&v);
        if p.is_none() {
            eprintln!("--view-size {v}: expected WxH larger than 1024x768 (e.g. 1920x1080)");
        } else if !hires::allowed(edition) {
            eprintln!("--view-size: the Fan edition has its own larger screens (--res WxH, docs/fan_hires.md); ignored");
            return None;
        }
        p
    });
    let (w, h) = hires::frame_size((w, h), view_size);
    // The hi-res view's own UI scale (`--view-size ... --ui-scale 2`, off by default): the UI layer only - the frame
    // stays the view size, the world keeps 1:1 tiles and the toolbar / windows / organiser are drawn on a frame of
    // frame / k and blitted back k times as large (`uiscale`). Inert without `--view-size` and at 1x.
    let ui_scale_hi = if view_size.is_some() {
        let toml = std::fs::read_to_string("opengoc.toml").ok();
        let asked = uiscale::parse(&args, toml.as_deref()).unwrap_or(1);
        let k = uiscale::Scale::new((w, h), asked);
        if asked > k.k {
            let requested = (w / asked, h / asked);
            eprintln!("UI scale {asked}x needs a logical frame of at least {}x{}; {w}x{h} gives {}x{}, using {}x", uiscale::MIN_LOGICAL.0, uiscale::MIN_LOGICAL.1, requested.0, requested.1, k.k);
        }
        k
    } else {
        uiscale::Scale::none((w, h))
    };
    uiscale::set_scale(ui_scale_hi.k);
    uiscale::set_smooth(platform::win32::display_settings().smooth);
    let (lw, lh) = ui_scale_hi.logical;
    if ui_scale_hi.active() {
        eprintln!("UI scale {}x: frame {}x{}, UI layer {}x{}", ui_scale_hi.k, w, h, lw, lh);
    }
    // run 72 a: the Fan edition's UI scale (edition.rs `UiScale`): the game draws a frame of the chosen size / k and
    // the window shows it k times as big. `--ui-scale` / `opengoc.toml` `ui_scale`, else 1x in a `--png` run (its
    // picture is the frame), else the menu's choice, else the stored one (`RS_UI_SCALE`), else Auto. Legacy: always 1.
    let ui_scale = if let Some(k) = hires::forces_ui_1x(view_size) {
        k
    } else if edition == edition::Edition::Fan {
        let toml = std::fs::read_to_string("opengoc.toml").ok();
        edition::UiScale::parse(&args, toml.as_deref())
            .or_else(|| arg(&args, "--png").map(|_| edition::UiScale::X(1)))
            .or(menu_ui)
            .unwrap_or_else(|| edition::UiScale::from_code(platform::registry::read_dword(DISPLAY_KEY, edition::VALUE_UI_SCALE)))
    } else {
        edition::UiScale::X(1)
    };
    let ((w, h), ui_k) = ui_scale.logical((w, h));
    // run 79 e: nothing chose the street zoom: automatic (2x at UI scale 1 from 1600 x 900, edition.rs)
    edition::set_street_zoom(hires::street_zoom(view_size).unwrap_or_else(|| street_zoom.unwrap_or_else(|| edition::street_zoom_auto(w, h, ui_k, headless))));
    // Portraits: the 64x64 faces of Interface/640 at 640 wide (0x5FDF90).
    portrait::set_small(w == 640);
    // the City Plan's client below its frame and toolbar (toolbar.rs)
    // the plan's client: the UI layout is the logical one; the world draws at 1:1, so its client is k times it
    let (vx, vy, vw, vh) = toolbar::Layout::new(&art, toolbar::Kind::Plan, lw, lh).client();
    let (vx, vy, vw, vh) = (vx * ui_scale_hi.k, vy * ui_scale_hi.k, vw * ui_scale_hi.k, vh * ui_scale_hi.k);
    // `--building-buttons`: no effect since run 70 h (the original shows the building window's strip 7 on the
    // player's own tiles, building_win.rs); the flag is still accepted and only sets `SHOW_BUTTONS`, which nothing reads
    building_win::SHOW_BUTTONS.store(args.iter().any(|a| a == "--building-buttons"), std::sync::atomic::Ordering::Relaxed);
    let mut ui = Ui {
        view: View { x: vx, y: vy, w: vw, h: vh, sx: 0, sy: 0 },
        debug_info: args.iter().any(|a| a == "--debug-info"),
        sel: None,
        // the original draws no people / vehicles on the City Plan (plan.rs); the dots are a watching aid
        people: args.iter().any(|a| a == "--people"),
        // `--overlay a,b,...`: each set in turn (the exclusions of `plan::Overlays::set` apply)
        overlay: arg(&args, "--overlay").map_or(plan::Overlays::NONE, |v| {
            let mut o = plan::Overlays::NONE;
            for name in v.split(',') {
                o.set(match name.trim() {
                    "land" => plan::Overlay::LandValue,
                    "territory" => plan::Overlay::Territory,
                    "security" => plan::Overlay::Security,
                    "hostility" => plan::Overlay::Hostility,
                    "crime" => plan::Overlay::Crime,
                    "lieutenant" => plan::Overlay::LieutenantArea,
                    "controlled" => plan::Overlay::ControlledBusinesses,
                    "types" => plan::Overlay::BuildingTypes,
                    "events" => plan::Overlay::RecentEvents,
                    _ => plan::Overlay::None,
                });
            }
            o
        }),
        paused: false,
        plan_pick: None,
        roof: None,
        message: String::new(),
        notice: (String::new(), 0),
        pause_seen: (false, 0),
        organiser: None,
        left_held: false,
        ctrl: false,
        street_hold: None,
        picking: None,
        buildings: Vec::new(),
        clock: clock::ClockPanel::new(&g, lw, lh),
        #[cfg(feature = "mods")]
        hud_clock_saved: None,
        #[cfg(feature = "mods")]
        hud_follow: None,
        #[cfg(feature = "mods")]
        hud_portrait: None,
        quit: None,
        merger: None,
        week_proc: None,
        layer_switch: None,
        leave: None,
        tb_pressed: None,
        tips: None,
        blink: false,
        ms: 0,
        legend: None,
        legend_pick: None,
        lt_list: None,
        lt_list_front: true,
        street: None,
        in_street: false,
        log: msglog::LogUi::default(),
        area_drag: None,
        plan_drag: None,
        plan_label: None,
        box_pressed: false,
        orders: street_orders::Orders::new(&art),
        persons: Default::default(),
        tagged: None,
        autosave: arg(&args, "--png").is_none() || args.iter().any(|a| a == "--autosave"),
        headless: arg(&args, "--png").is_some(),
        cursor: cursor::ARROW,
        help: false,
        help_win: None,
        win_drag: None,
        week_at: None,
    };
    // `--no-popup-strip`: the person popups without their button strip (person_popup.rs; test aid, the original
    // always has it: `Popups_add_person` 0x752820 sets it with `Window_set_strip` 0x62EA80(window, 4))
    person_popup::set_strip(!args.iter().any(|a| a == "--no-popup-strip"));
    if let Some(v) = arg(&args, "--biz-type").and_then(|v| v.parse::<i32>().ok()) {
        overlays::set_filter(v);
        ui.legend_pick = Some(v);
    }
    if let Some(v) = arg(&args, "--biz-mode").and_then(|v| v.parse::<u8>().ok()) {
        overlays::set_mode(v);
    }
    if let Some(v) = arg(&args, "--lieutenant").and_then(|v| v.parse::<usize>().ok()) {
        overlays::set_lieutenant(v);
    }
    hq_centre(&s, &mut ui);
    let mut frame = Frame::new(w, h);
    if args.iter().any(|a| a == "--demo-msg") {
        // debug: one under-attack and one fight message from the player's boss at his position
        let boss = s.world.gangs[usize::from(s.world.values.g_505)].boss;
        if let Some(p) = sim::message_log::pos_of(&s.world, boss) {
            let f = s.world.obj(boss).data.hood_base().map_or(u32::from(s.world.values.g_505), |h| h.flags);
            sim::message_log::under_attack(&mut s.world, boss, f, p);
            sim::message_log::fight(&mut s.world, boss, f, p);
        }
    }
    // `--log N`: the message log window on list N (`MessageLog_open` 0x482770, msglog.rs)
    msglog::init(&g);
    ui.log.load_flags(&s.world);
    if let Some(i) = arg(&args, "--log").and_then(|v| v.parse::<usize>().ok()) {
        ui.log.open(&s, &art, i, (w, h));
        ui.log.update(&mut s, &art);
    }

    if let Some(out) = arg(&args, "--save-out") {
        // Write the live world (after --weeks / --ticks) to a save file, no window (save_out.rs).
        for _ in 0..arg(&args, "--weeks").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0) {
            s.end_week();
            if s.game_over.is_some() {
                break;
            }
            s.close_week_box();
            s.hit_the_streets();
        }
        run_ticks(&mut s, arg(&args, "--ticks").and_then(|v| v.parse().ok()).unwrap_or(0));
        save_out::write(&mut s, out).unwrap_or_else(|e| fail(e));
        return;
    }
    if let Some(out) = arg(&args, "--png") {
        // Snapshot without a window: optionally run weeks / ticks, scroll and click first.
        for _ in 0..arg(&args, "--weeks").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0) {
            s.end_week();
            if let Some(over) = s.game_over {
                println!("Game over (ending {}).", over.code);
                break;
            }
            println!("{}", s.week_box.as_deref().unwrap_or(""));
            s.close_week_box();
            s.hit_the_streets();
        }
        run_ticks(&mut s, arg(&args, "--ticks").and_then(|v| v.parse().ok()).unwrap_or(0));
        // `--week-box`: one more weekly turn, its week-ended box left open (msgbox.rs)
        if args.iter().any(|a| a == "--week-box") {
            s.end_week();
        }
        if arg(&args, "--view") == Some("street") {
            // street view snapshot (street_ui.rs); --at = the tile to centre on
            let mut st = street_ui::Street::new(&g, &s, w, h - STRIP).unwrap_or_else(|e| fail(e));
            if let Some((x, y)) = arg(&args, "--at").and_then(pair) {
                st.centre_on_tile(&s, x, y);
            }
            // the game starts with the cut-away of the view's rectangle (+0x2534 = +0x984 = 1); `--cut` cuts every
            // block (Remove Buildings), `--no-cut` none (key B)
            st.rect = !args.iter().any(|a| a == "--cut");
            st.cut = !args.iter().any(|a| a == "--no-cut");
            if args.iter().any(|a| a == "--flip") {
                st.toggle_flip(&s);
            }
            st.set_zoom(initial_street_zoom(edition::street_zoom_now()), &art.rgb, (w, h - STRIP), &s);
            st.render(&mut frame, &art, &s, 0, 0);
            // the mod layer over this view (no-op when no mod is enabled): the owner's headless frame check
            #[cfg(feature = "mods")]
            {
                let mouse = arg(&args, "--cursor").or_else(|| arg(&args, "--hover")).and_then(pair).unwrap_or((0, 0));
                // one draw first, so an overlay a `--mod-keys` key opens sees the frame's snapshot
                mods_glue::draw_over_street(&mut frame, &art, &s, &st, &ui.orders.sel, mouse);
                let mut no_marks: Vec<Marker> = Vec::new();
                mod_keys(&args, &mut frame, &mut no_marks, &mut s, &mut ui, &art, (w, h), mouse);
                mods_glue::draw_over_street(&mut frame, &art, &s, &st, &ui.orders.sel, mouse);
            }
            std::fs::write(out, snapshot_png(&args, &frame.px, w as usize, h as usize, None)).unwrap_or_else(|e| fail(format!("{out}: {e}")));
            println!("street view -> {out}: scroll {},{}", st.view.sx, st.view.sy);
            return;
        }
        if let Some((x, y)) = arg(&args, "--at").and_then(pair) {
            ui.view.sx = x;
            ui.view.sy = y;
            ui.view.clamp(&s.world);
        }
        // `--mod-keys` and the mods' own draws take it by reference (mods feature only)
        #[cfg_attr(not(feature = "mods"), allow(unused_mut))]
        let mut marks = plan::markers(&s.world);
        // The street view behind the strip's "Street View" button (a --click on it switches).
        ui.street = street_view(&g, &art, &s, w, h);
        // the Tagged window's TagButtons.spr / Arrows.spr (as the window loop)
        tagged::init(&g);
        rooftop::init(&g);
        // `--bench N` (headless): N ticks and N frames (street view) at each clock speed; prints the time per tick and
        // per frame (owner report 2026-11-06 "full speed")
        // `--bench-week SPEED` (headless): the week processing, then ticks at SPEED until the week ends; prints the
        // tick time of that week (run 61 b)
        // `--play-weeks N` (headless, run 82 an): N weeks played tick by tick at speed `--speed` (default 10), each
        // week's end through the organiser's opening (the streets button after it); prints one line per week with
        // the FNV-1a hash of the save file made at the organiser's opening (the same bytes as `--save-out` there),
        // the ticks and the play time. `--play-out FILE` also writes the last week's file. For the exactness
        // checks of speed-ups (docs/fan_large_city_step15.md): two builds must print the same hashes.
        if let Some(n) = arg(&args, "--play-weeks").and_then(|v| v.parse::<u32>().ok()) {
            s.close_week_box();
            s.hit_the_streets();
            let speed = arg(&args, "--speed").and_then(|v| v.parse::<u8>().ok()).unwrap_or(10);
            for wk in 1..=n {
                // the week turn sets the clock back to its own speed
                s.set_speed(speed);
                let t0 = Instant::now();
                let c0 = thread_cycles();
                let mut ticks = 0u64;
                while s.game_over.is_none() && !s.tick() {
                    ticks += 1;
                }
                let secs = t0.elapsed().as_secs_f64();
                let mcyc = (thread_cycles() - c0) as f64 / 1e6;
                s.close_week_box();
                let bytes = save_out::file_bytes(&mut s).unwrap_or_else(|e| fail(e));
                let h = bytes.iter().fold(0xcbf2_9ce4_8422_2325u64, |h, &b| (h ^ u64::from(b)).wrapping_mul(0x100_0000_01b3));
                println!("play-week {wk}: week {} hash {h:016x} ticks {ticks} {secs:.2} s {:.3} Mcycles/tick, seed {:#x}", s.world.week(), mcyc / ticks.max(1) as f64, s.world.rng.seed);
                if wk == n || s.game_over.is_some() {
                    if let Some(out) = arg(&args, "--play-out") {
                        std::fs::write(out, &bytes).unwrap_or_else(|e| fail(e.to_string()));
                    }
                    return;
                }
                s.hit_the_streets();
            }
            return;
        }
        if let Some(sp) = arg(&args, "--bench-week").and_then(|v| v.parse::<u8>().ok()) {
            s.close_week_box();
            s.hit_the_streets();
            s.set_speed(sp);
            let t0 = Instant::now();
            let c0 = thread_cycles();
            let mut n = 0u64;
            let mut last = Instant::now();
            let mut c_last = c0;
            while s.game_over.is_none() && !s.tick() {
                n += 1;
                last = Instant::now();
                c_last = thread_cycles();
            }
            let el = t0.elapsed();
            println!("bench-week speed {sp}: {n} ticks, {:.3} s, {:.3} ms/tick, seed {:#x}", el.as_secs_f64(), el.as_secs_f64() * 1e3 / n as f64, s.world.rng.seed);
            // run 82 c: the same without the last call (the week-ending tick and `Week_end`, see `--bench-turn`)
            let ticks = last - t0;
            println!("bench-week ticks only: {:.3} ms/tick, week end {:.1} ms", ticks.as_secs_f64() * 1e3 / n.max(1) as f64, (el - ticks).as_secs_f64() * 1e3);
            // run 82 an: the main thread's CPU cycles of the ticks (QueryThreadCycleTime: the time other processes
            // take of the core is left out, so a busy PC changes it much less than the wall time)
            println!("bench-week ticks only: {:.3} Mcycles/tick", (c_last - c0) as f64 / 1e6 / n.max(1) as f64);
            // run 73 f: the people live table's counters
            if std::env::var("GX_LIVE_STATS").is_ok_and(|v| v == "1") {
                println!("live table: {:?}", s.world.objects.live_stats());
            }
            return;
        }
        // `--bench-turn N` (headless, run 82 c, performance gate P6 of docs/fan_large_city.md): N week turns, each
        // timed in its three parts: `Session::end_week` (`Week_end`: police week, population week, ...), the
        // organiser's opening (`close_week_box`: `News_build`) and the streets button (`hit_the_streets`: the week
        // processing with the gangs' AI turns and their plan searches); no ticks between them. Prints each turn and
        // the median of the totals.
        if let Some(n) = arg(&args, "--bench-turn").and_then(|v| v.parse::<u32>().ok()) {
            s.close_week_box();
            s.hit_the_streets();
            let mut times = Vec::new();
            for k in 0..n {
                let t0 = Instant::now();
                s.end_week();
                let t1 = Instant::now();
                s.close_week_box();
                let t2 = Instant::now();
                // `hit_the_streets` step by step (0: set-up and gang 0's turn, 1..3 human gangs, 4..7 computer gangs)
                let mut steps = Vec::new();
                for step in 0..sim::week::week_processing_steps(&s.world) {
                    let t = Instant::now();
                    s.week_step(step);
                    steps.push(format!("{:.0}", t.elapsed().as_secs_f64() * 1e3));
                }
                let t3 = Instant::now();
                let ms = |a: Instant, b: Instant| (b - a).as_secs_f64() * 1e3;
                sim::timing::report(&format!("turn {k}"));
                let total = ms(t0, t3);
                println!(
                    "bench-turn {k}: {total:.1} ms (week end {:.1}, organiser {:.1}, processing {:.1} = steps {}), week {}",
                    ms(t0, t1),
                    ms(t1, t2),
                    ms(t2, t3),
                    steps.join("/"),
                    s.world.week()
                );
                times.push(total);
                if s.game_over.is_some() {
                    break;
                }
            }
            times.sort_by(f64::total_cmp);
            if let Some(m) = times.get(times.len() / 2) {
                println!("bench-turn median {m:.1} ms over {n} turns, seed {:#x}", s.world.rng.seed);
            }
            return;
        }
        if let Some(n) = arg(&args, "--bench").and_then(|v| v.parse::<u32>().ok()) {
            ui.in_street = ui.street.is_some();
            for &sp in &clock::SPEEDS {
                s.set_speed(sp);
                let t0 = Instant::now();
                let (mut worst, mut weeks) = (Duration::ZERO, 0);
                for _ in 0..n {
                    let t = Instant::now();
                    if s.tick() {
                        weeks += 1;
                        s.close_week_box();
                        s.hit_the_streets();
                        s.set_speed(sp);
                    }
                    worst = worst.max(t.elapsed());
                }
                let sim = t0.elapsed();
                let t1 = Instant::now();
                for _ in 0..n.min(200) {
                    render(&mut frame, &art, &s, &mut ui, &marks);
                }
                let draw = t1.elapsed() / n.min(200).max(1);
                println!("speed {sp:2}: tick {:.3} ms (worst {:.1} ms, {weeks} week ends), frame {:.2} ms", sim.as_secs_f64() * 1e3 / f64::from(n.max(1)), worst.as_secs_f64() * 1e3, draw.as_secs_f64() * 1e3);
            }
            return;
        }
        // `--in-rooftop`: the Rooftop view (type 1) centred on the player's headquarters (mode 3, no flash)
        if args.iter().any(|a| a == "--in-rooftop") {
            let p = &sim::week::gang_data(&s.world, s.player()).pos_2d0;
            let (x, y) = if p.x >= 0 { (i32::from(p.x) * 0x60 + 0x30, i32::from(p.y) * 0x60 + 0x30) } else { (100 * 96, 80 * 96) };
            // run 82 j: `--roof-at TX,TY` centres it on that tile instead (the P8 bench of fan_large_city_step7.md)
            let (x, y) = arg(&args, "--roof-at").and_then(pair).map_or((x, y), |(tx, ty)| (tx * 0x60 + 0x30, ty * 0x60 + 0x30));
            open_rooftop(&s, &mut ui, &art, x, y, 3);
        }

        // `--in-street`: the street view with its toolbar as the game starts (`App_start_game` window type 2);
        // `--select-lieutenant N` (implies it): lieutenant key N, then a click on the hood it centres on
        if args.iter().any(|a| a == "--in-street") || arg(&args, "--select-lieutenant").is_some() {
            ui.in_street = ui.street.is_some();
            // run 82 j: `--street-at TX,TY` centres it on that tile (the P8 bench of fan_large_city_step7.md)
            if let (Some((x, y)), Some(st)) = (arg(&args, "--street-at").and_then(pair), ui.street.as_mut()) {
                st.centre_on_tile(&s, x, y);
            }
        }
        if let Some(n) = arg(&args, "--select-lieutenant").and_then(|v| v.parse::<usize>().ok()) {
            match select_lieutenant(&mut frame, &mut s, &mut ui, &art, &marks, n) {
                Some((id, (x, y))) => {
                    let c = &ui.orders.col;
                    println!("lieutenant {n}: hood #{} clicked at {x},{y}; selected {}, order column {}", id.0, ui.orders.sel.len(), if c.visible() { "open" } else { "closed" });
                }
                None => println!("lieutenant {n}: no own hood to select"),
            }
        }
        // `--target-hood ID|near` (headless, after `--select-lieutenant`): centres the street view on that hood
        // (`near`: the nearest living hood of another gang on the street) without clicking and prints where its
        // sprite is, for a following `--click` (order button, then the target).
        if let Some(t) = arg(&args, "--target-hood") {
            match target_hood(&mut frame, &mut s, &mut ui, &art, &marks, t) {
                Some((id, (x, y))) => println!("target hood #{} \"{}\" (class {:#x}, gang {}) at {x},{y}", id.0, person_popup::title(&s, id).trim(), street_orders::kind(&s.world, id), street_orders::f84(&s.world, id) & 0x1F),
                None => println!("target hood {t}: none on the street"),
            }
        }
        // `--popup ID|lt|mwK|civK` (headless, implies the street view): a person popup for object ID (`lt`: the
        // player's first lieutenant; `mwK`: the K-th most-wanted slot; `civK`: the K-th Civilian) as the street view's double click opens it
        // (`Popups_add_person` 0x752820)
        if let Some(p) = arg(&args, "--popup") {
            ui.in_street = ui.street.is_some();
            // `mwK` (a measuring aid for the render oracle): the K-th most-wanted slot's person (game `+0x1E4 + 4K`),
            // the same object the original's own frame shows when the oracle opens its popup for that slot.
            let mw = p.strip_prefix("mw").and_then(|k| k.parse::<usize>().ok()).and_then(|k| sim::week_people::most_wanted(&s.world).get(k).copied());
            // `civK` (the same measuring aid's other side): the K-th Civilian object (type 0x10) of the world - the
            // class whose map position the original's popup scroll reads, and which the oracle's `civK` selects in
            // the same order.
            let civ = p.strip_prefix("civ").and_then(|k| k.parse::<usize>().ok()).and_then(|k| {
                s.world.objects.iter().enumerate().filter(|(_, o)| o.class == sim::world::Class::Civilian).map(|(i, _)| sim::world::ObjId(i as u32)).nth(k)
            });
            let id = mw.or(civ).or_else(|| p.parse::<u32>().ok().map(sim::world::ObjId)).or_else(|| s.world.gang(s.player()).child_list("t1f_a").first().copied());
            if let (Some(id), true) = (id, ui.street.is_some()) {
                let others: Vec<popups::Place> = ui.buildings.iter().rev().map(|b| b.place()).collect();
                let open = ui.persons.open(&art, &mut s, id, &others, (w, h));
                let at = ui.persons.list.last().map(|p| (p.place.x, p.place.y, p.place.w, p.place.h));
                println!("popup for #{}: {open}, frame / client {at:?}", id.0);
            }
        }
        // `--building X,Y` (headless, a measuring aid for the render oracle): the building window of a map tile, as
        // the street view's double click / label click opens it (`Popups_add_location` 0x752BD0); prints its place.
        if let Some(p) = arg(&args, "--building") {
            let auto = match p {
                "auto-controlled" => Some(true),
                "auto-plain" => Some(false),
                _ => None,
            };
            let coords = auto.and_then(|controlled| screen_walk_building_tile(&s.world, controlled)).or_else(|| {
                let (x, y) = p.split_once(',')?;
                Some((x.trim().parse::<i32>().ok()?, y.trim().parse::<i32>().ok()?))
            });
            if auto.is_some() && coords.is_none() {
                fail(format!("no matching building tile for --building {p}"));
            }
            if let Some((tx, ty)) = coords {
                // the windows are drawn only while a tile is selected (`ui.sel`), as after the click
                ui.sel = Some(Selection::Place { bx: tx / 5, by: ty / 5, tx, ty });
                if let Some(mut b) = building_win::BuildingWin::open(&mut s, tx as i16, ty as i16) {
                    // Draw it once into a scratch frame of the UI layer's size, so its place is the drawn one (the
                    // popup walk in `popups::place`) and the harness can see whether it is visible: the layer is
                    // the logical frame with the hi-res UI scale on ([`uiscale`]).
                    let k = uiscale::runtime_scale();
                    let mut probe = Frame::ui((w / k).max(1), (h / k).max(1));
                    b.draw(&mut probe, &art, &s);
                    let at = b.place();
                    // the drawn pixels inside the window's rectangle (a window that draws nothing is the harness's
                    // usual trap: an empty tile has a small popup, not a blank frame)
                    let (rx, ry) = (at.x.max(0), at.y.max(0));
                    let (rw, rh) = ((at.x + at.w + 8).min(probe.w) - rx, (at.y + at.h + 21 + 4).min(probe.h) - ry);
                    let mut drawn = 0;
                    for yy in ry..(ry + rh).max(ry) {
                        for xx in rx..(rx + rw).max(rx) {
                            let i = (yy * probe.w + xx) as usize;
                            if probe.mask.as_ref().is_some_and(|m| m[i]) {
                                drawn += 1;
                            }
                        }
                    }
                    println!("building for tile {tx},{ty}: frame / client {}, {}, {}x{}, title {:?}", at.x, at.y, at.w, at.h, b.title());
                    println!("  at 1x  {},{}  {}x{}  drawn {drawn} px of the UI layer {}x{}", at.x, at.y, at.w, at.h, probe.w, probe.h);
                    println!("  drawn in the frame at {}x: {},{} {}x{}", k, at.x * k, at.y * k, (at.w + 8) * k, (at.h + 21 + 4) * k);
                    println!("  body {:?}", b.body_text(&s));
                    println!("  header {:?}", b.header_text(&s));
                    ui.buildings.push(b);
                } else {
                    println!("building for tile {tx},{ty}: no building window (empty tile?)");
                }
            }
        }
        if let Some(p) = arg(&args, "--organiser") {
            let mut o = organiser::Organiser::new();
            o.page = organiser::Page::from_name(p);
            ui.organiser = Some(o);
        }
        // `--click X,Y;X,Y;…`: clicks in order, each on the frame drawn after the previous one (the organiser's
        // buttons are laid out while drawing). `X,Y>X2,Y2` presses at X,Y and releases at X2,Y2 (a drag).
        for item in arg(&args, "--click").unwrap_or("").split(';') {
            let (a, b) = item.split_once('>').unwrap_or((item, item));
            // `X,Y!`: a double click (a second press at once); otherwise the clicks are a second apart
            let double = a.ends_with('!');
            let a = a.trim_end_matches('!');
            let (Some((x, y)), Some((x2, y2))) = (pair(a), pair(b.trim_end_matches('!'))) else { continue };
            street_balloons::advance(ui.orders.dbl.time + 1);
            render(&mut frame, &art, &s, &mut ui, &marks);
            if double {
                click(&mut s, &mut ui, &art, &marks, x, y);
                release(&mut s, &mut ui, &art, x, y);
            }
            click(&mut s, &mut ui, &art, &marks, x, y);
            release(&mut s, &mut ui, &art, x2, y2);
            org_settle(&mut s, &mut ui);
            ui.log.update(&mut s, &art);
            // an automatic scroll (Flip Screen's block, 0x707EB0) runs to its end
            if let Some(st) = &mut ui.street {
                for _ in 0..10_000 {
                    if !st.auto_step() {
                        break;
                    }
                }
            }
        }
        // `--drag X1,Y1:X2,Y2;…`: the left button pressed at X1,Y1, held while the mouse goes to X2,Y2 in 4-pixel
        // frames, released there (a window's title bar / edge drag, windrag.rs). The mouse moves relatively as the
        // original's DirectInput one, so a `SetCursorPos` of a resize (corner, limit) shifts the rest of the path.
        for item in arg(&args, "--drag").unwrap_or("").split(';') {
            let Some((Some((x1, y1)), Some((x2, y2)))) = item.split_once(':').map(|(a, b)| (pair(a), pair(b))) else { continue };
            street_balloons::advance(ui.orders.dbl.time + 1);
            render(&mut frame, &art, &s, &mut ui, &marks);
            ui.left_held = true;
            click(&mut s, &mut ui, &art, &marks, x1, y1);
            let n = (x2 - x1).abs().max((y2 - y1).abs()) / 4 + 1;
            let mut off = (0, 0);
            let at = |k: i32, off: (i32, i32)| (x1 + (x2 - x1) * k / n + off.0, y1 + (y2 - y1) * k / n + off.1);
            for k in 0..=n {
                let (mx, my) = at(k, off);
                if let Some((wx, wy)) = win_drag_step(&s, &mut ui, &art, mx, my, true) {
                    off = (off.0 + wx - mx, off.1 + wy - my);
                }
                render(&mut frame, &art, &s, &mut ui, &marks);
            }
            let (mx, my) = at(n, off);
            let target = ui.win_drag.map(|(t, _)| t);
            ui.left_held = false;
            release(&mut s, &mut ui, &art, mx, my);
            match target.and_then(|t| win_geom(&s, &ui, &art, t).map(|g| (t, g))) {
                Some((t, g)) => println!("drag {x1},{y1} -> {mx},{my}: {t:?} frame at {},{} client {}x{}", g.x, g.y, g.w, g.h),
                None => println!("drag {x1},{y1} -> {mx},{my}: no window drag"),
            }
        }
        // `--keys VK,VK,…` (virtual key codes, `0x28` or `40`) and `--type TEXT` (characters; `<` = Backspace): sent
        // to the open clipboard after the clicks (keys 0x50E330, typed search 0x50B720)
        for k in arg(&args, "--keys").unwrap_or("").split(',').filter_map(|v| v.strip_prefix("0x").map_or_else(|| v.parse().ok(), |h| u32::from_str_radix(h, 16).ok())) {
            render(&mut frame, &art, &s, &mut ui, &marks);
            // the organiser's hot keys (0x593080, organiser/hotkeys.rs; `0x1004C` = Ctrl+L)
            if let Some(c) = ui.organiser.as_mut().and_then(|o| o.hot_key(&mut s, k & 0xFFFF, k & platform::KEY_CTRL != 0, false)) {
                org_result(&mut s, &mut ui, c);
                continue;
            }
            if let Some(o) = &mut ui.organiser {
                // `/` outside the clipboard: the organiser's Help zone 0x1B6 (0x593080)
                if k == 0xBF && !o.keys_box_open() {
                    ui.help = true;
                } else {
                    // the Set up business panel's keys (0x5420B0) and the clipboard's (0x50E330) both read the key
                    o.biz_key(k);
                    o.clip_key(&mut s, k);
                }
            }
        }
        if let (Some(t), Some(o)) = (arg(&args, "--type"), &mut ui.organiser) {
            for c in t.chars() {
                let c = if c == '<' { '\u{8}' } else { c };
                // a focused edit box (the team name box, teamname.rs; the Save panel's name) takes it first
                if o.wins_focus() {
                    o.wins_key(&mut s, c as u32);
                } else if !o.biz_char(&mut s, c) {
                    o.clip_char(c);
                }
            }
        }
        // `--type` into the map legend's edit box (focused by a `--click` on it; `<` = Backspace)
        if let (Some(t), None, Some(lg)) = (arg(&args, "--type"), &ui.organiser, &mut ui.legend) {
            for c in t.chars() {
                lg.key(&s.world, if c == '<' { 8 } else { c as u32 }, street_balloons::now_ms());
            }
            println!("legend: typed {t:?}, selected type {} (mode {})", lg.selected_type(), lg.mode());
        }
        // `--hover X,Y`: the mouse rests there past the tooltip delay (1 s, tooltip.rs)
        if let Some((x, y)) = arg(&args, "--hover").and_then(pair) {
            ui.tips = Some(tooltip::Tooltips::load(&g));
            render(&mut frame, &art, &s, &mut ui, &marks);
            for ms in [1, 1100] {
                tips_at(&s, &mut ui, &art, w, h, x, y, ms);
            }
            println!("tooltip at {x},{y}: {:?}", ui.tips.as_ref().and_then(|t| t.boxed()));
        }
        // `--script FILE`: a played stretch of steps (playscript.rs)
        if let Some(p) = arg(&args, "--script") {
            let mut marks = marks.clone();
            playscript::run(&g, &art, &mut s, &mut ui, &mut frame, &mut marks, p).unwrap_or_else(|e| fail(e));
        }
        ui.clock.sync(&s);
        println!("clock speed index {} at {},{}, title \"{}\"", ui.clock.index, ui.clock.x, ui.clock.y, ui.message);
        // `--keys` on the views (after the clicks; the clipboard's keys above): `/` help mode, Home / PgUp the City
        // Plan's pick mode
        if ui.organiser.is_none() {
            for k in arg(&args, "--keys").unwrap_or("").split(',').filter_map(|v| v.strip_prefix("0x").map_or_else(|| v.parse().ok(), |h| u32::from_str_radix(h, 16).ok())) {
                match k {
                    0xBF => ui.help = true,
                    k2 if ui.roof.is_some() && rooftop_key(&s, &mut ui, k2) => {}
                    0x2D => switch_view(&s, &mut ui),
                    0x24 | 0x21 if !ui.in_street => ui.plan_pick = Some(plan::Pick::key(k == 0x24, &ui.view)),
                    0x24 if ui.in_street => open_rooftop_from_street(&s, &mut ui, &art),
                    _ => {}
                }
            }
        }
        // the pick mode's rectangle at the `--cursor` / `--hover` point (0x4EB9C0)
        if let Some((x, y)) = arg(&args, "--cursor").or_else(|| arg(&args, "--hover")).and_then(pair) {
            pick_hover(&s, &mut ui, &art, x, y);
            if let Some(p) = ui.plan_pick {
                println!("plan pick ({}): size {:?}, rectangle at {:?}", if p.rooftop { "rooftop" } else { "street" }, p.size, p.at);
            }
            if let Some(Some(at)) = ui.roof.as_ref().map(|r| r.pick) {
                println!("rooftop pick (street): size {:?}, rectangle at {at:?}", ui.roof.as_ref().map(|r| r.pick_size));
            }
        }
        #[cfg(feature = "mods")]
        {
            let mouse = arg(&args, "--cursor").or_else(|| arg(&args, "--hover")).and_then(pair).unwrap_or((0, 0));
            mod_keys(&args, &mut frame, &mut marks, &mut s, &mut ui, &art, (w, h), mouse);
        }
        ui.log.update(&mut s, &art);
        let t_first = Instant::now();
        render(&mut frame, &art, &s, &mut ui, &marks);
        // the mod layer's post-frame draw hook (headless snapshot path; a no-op when no mod is enabled)
        #[cfg(feature = "mods")]
        {
            let mouse = arg(&args, "--cursor").or_else(|| arg(&args, "--hover")).and_then(pair).unwrap_or((0, 0));
            mods_glue::draw(&mut frame, &art, &s, &mut ui, mouse);
        }
        if args.iter().any(|a| a == "--bench-frames") {
            println!("bench first frame: draw {:.2} ms", t_first.elapsed().as_secs_f64() * 1e3);
        }
        if let Some(lg) = &ui.legend {
            println!("{}", lg.summary(&s.world));
        }

        // `--cursor X,Y` (else the `--hover` point): the software cursor drawn there (cursor.rs)
        if let Some((x, y)) = arg(&args, "--cursor").or_else(|| arg(&args, "--hover")).and_then(pair) {
            let id = cursor_at(&s, &mut ui, &art, w, h, x, y);
            println!("cursor {id} at {x},{y}");
            cursor::draw(&mut frame, &art, id, x, y);
        }
        // the window's view (run 79 a): the Fan organiser's 800x600 area alone
        let view = edition::organiser_view(edition, &frame.px, w, h, ui.organiser.as_ref().and_then(|o| o.view_rect()), edition::organiser_size_now());
        // `--bench-frames N` (headless, run 79 l): N more frames drawn 15 ms apart as the window loop does; prints the
        // draw time per frame, the rows that changed from the frame before, and (with `--shown WxH`) the presenter's
        // time on that sequence
        if let Some(n) = arg(&args, "--bench-frames").and_then(|v| v.parse::<u32>().ok()) {
            bench_frames(&args, &mut frame, &art, &mut s, &mut ui, &marks, n, view, edition);
        }
        std::fs::write(out, snapshot_png(&args, &frame.px, w as usize, h as usize, view)).unwrap_or_else(|e| fail(format!("{out}: {e}")));
        println!(
            "{} -> {out}: week {}, {} people / vehicles on the map, view at {},{}",
            s.source.display(),
            s.world.week(),
            marks.len(),
            ui.view.sx,
            ui.view.sy
        );
        if let Some(r) = &ui.roof {
            let (cx, cy) = r.centre();
            println!("rooftop view: scroll {},{}, centre tile {},{}, label {:?}", r.sx, r.sy, cx / 0x60, cy / 0x60, r.label.as_ref().map(|l| (&l.text, l.tile)));
        }
        if ui.in_street {
            if let Some(st) = &ui.street {
                let (cx, cy) = st.view.centre();
                println!("street view: centre tile {},{} zoom {}", cx / 0x60, cy / 0x60, edition::street_zoom_name(st.q()));
            }
        }
        return;
    }

    // Create one game window for direct/scripted starts as well, so leaving those games also returns to an in-process
    // menu rather than re-executing the program. New windows use monitor DPI/work-area sizing.
    if shared_window.is_none() {
        shared_window = Some(Window::create_ui(APP_NAME, w as u32, h as u32, ui_k as u32, desktop_full).unwrap_or_else(|e| fail(e)));
    }
    let win = shared_window.as_ref().expect("game window created above");
    win.set_frame_size(w as u32, h as u32);
    win.trace_transition(if direct { "direct->game" } else if interactive { "menu->game" } else { "script->game" });
    // run 81 a: the Fan street view zooms with the mouse wheel; Legacy gets no wheel events (the original reads no
    // wheel: `Input_poll_mouse` 0x765760 takes DIMOUSESTATE's x / y moves and buttons, never its z)
    let wheel_for_mods = {
        #[cfg(feature = "mods")]
        {
            mods_glue::wants_wheel()
        }
        #[cfg(not(feature = "mods"))]
        {
            false
        }
    };
    if edition == edition::Edition::Fan || wheel_for_mods {
        win.enable_wheel();
    }
    let mut wheel_acc = 0;
    // the game draws its own cursor (cursor.rs; `WM_SETCURSOR` shows no Windows cursor in game)
    win.set_system_cursor(false);
    // run 35 J / 36 G: the loading animation of `App_start_game` 0x72BA90: `Video\City<res>.smk` frames 1 and 2 at
    // once, the third after the city is made (here: the views below; the session is loaded already), then one
    // second's busy wait and `Palette_fade_out(5)` before the game (video.rs `Loading`); `--no-video` leaves it out
    // (and the one of the focus return below)
    let videos = !args.iter().any(|a| a == "--no-video");
    // the settings kept between runs (prefs.rs: volumes, CD player, Advanced Options) from the registry, and the
    // sound device: the original makes both in `App_init` 0x729EF0, before the loading screens, whose construction
    // noises (0x702270 / 0x702470) need the device
    prefs::enable_store();
    let mute_arg = args.iter().any(|a| a == "--mute");
    let mute = mute_arg || !prefs::get().advanced[0];
    let mut sound = if mute { None } else { audio::Audio::open(&g).map_err(|e| eprintln!("no sound: {e}")).ok() };
    let mut anim_frame = Frame::new(w, h);
    let mut anim = if videos { video::Loading::open(&g, &mut anim_frame) } else { None };
    if let Some(l) = &mut anim {
        l.frame(&win, &mut anim_frame);
        if let Some(a) = &mut sound {
            a.construction_tick();
        }
        l.frame(&win, &mut anim_frame);
        if let Some(a) = &mut sound {
            a.construction_tick();
        }
    }
    // the game starts in the street view (`App_start_game` opens window type 2)
    ui.street = street_view(&g, &art, &s, w, h);
    ui.in_street = ui.street.is_some();
    // ... and opens the organiser over it: every game, new or loaded, starts there (0x72BA90 -> state 10); its
    // The streets button runs the week processing (Session::hit_the_streets)
    let mut o = organiser::Organiser::open();
    // 0x750750 from `Organiser_open` 0x5FD740: the "DIPLOMACY" box (week 0: every stance; later: the changes)
    o.diplomacy_box(&s);
    ui.organiser = Some(o);
    // `--perf SPEED[,SECONDS]`: no organiser at the start (the week processing runs, then the clock at SPEED); every
    // 5 s a line on stderr with the ticks, frames and the time spent per part; the window closes after SECONDS
    let mut perf = arg(&args, "--perf").map(|v| {
        let (sp, secs) = v.split_once(',').unwrap_or((v, "0"));
        ui.organiser = None;
        Perf::new(sp.parse().unwrap_or(10), secs.parse().unwrap_or(0))
    });
    if let Some(mut l) = anim {
        l.frame(&win, &mut anim_frame);
        if let Some(a) = &mut sound {
            a.construction_tick();
        }
        l.finish(&win, &mut anim_frame, Duration::from_secs(1));
        if let Some(a) = &mut sound {
            a.construction_stop();
        }
    }
    // `App_start_game` 0x72BA90 stops the CD for the city video, then plays `CurrentTrack`
    if let Some(a) = &mut sound {
        a.start_music();
    }
    // the CD player is its own device: with the sound toggle off (or no sound device) the music still plays when
    // "Enable CD" is on (App_init 0x729EF0 makes the two apart); `--mute` silences both
    let mut music_only = (sound.is_none() && !mute_arg).then(|| {
        let mut m = audio::MusicPlayer::new(&g, 1);
        m.start();
        m
    });
    let _timer = platform::win32::TimerResolution::new();
    let tick_len = Duration::from_millis(30);
    let mut next_tick = Instant::now();
    let mut marks = plan::markers(&s.world);
    let mut marks_at = Instant::now();
    let mut title_week = u32::MAX;
    let started = Instant::now();
    ui.tips = Some(tooltip::Tooltips::load(&g));
    tagged::init(&g);
    rooftop::init(&g);
    // the window has the focus (`0x7C0044`: program state 10 runs the game only while it is set) and the mouse's
    // last place in the frame (the release a lost focus swallowed, below)
    let mut active = true;
    let mut last_mouse = (0, 0);
    // an organiser hot key's letter / digit: its `WM_CHAR` (queued right after the key-down) is not typed into the box
    // the key may just have opened (the original reads the key table, its boxes the characters before the update)
    let mut skip_char = false;
    // the mouse buttons as `Input_poll_mouse` 0x765760 reports them to `UI_frame` (bit 0 left 0x7B3B70, bit 1 right
    // 0x7B3B74): held now, or pressed since the last frame (the latches `+0xA68` / `+0xA6C`)
    let mut buttons_held = 0u8;
    let mut buttons_pressed = 0u8;
    'game: while win.is_open() {
        // focus lost: nothing runs or draws until it comes back (the last frame stays on the window); wait for messages.
        // The input runs on the main thread: orders, organiser actions and loads draw from its C runtime generator
        // (crt.rs), the ticks below from the sim thread's (`World::crt`)
        crt::enter(&mut s.world);
        for e in win.poll_events(!active) {
            if let Event::Mouse(x, y, held) = e {
                last_mouse = win.to_frame(x, y);
                buttons_held = held & 3;
            }
            if let Event::Click(_, _, right) = e {
                buttons_pressed |= if right { 2 } else { 1 };
            }
            if let Event::Key(_) = e {
                skip_char = false;
            }
            if let (Event::Char(_), true) = (&e, std::mem::take(&mut skip_char)) {
                continue;
            }
            // the week-processing box is modal (`MessageBox_open` 0x4A5800) and has no buttons: no presses or keys
            // reach the windows under it while it is up (a few frames)
            if ui.week_proc.is_some() && matches!(e, Event::Click(..) | Event::Key(_) | Event::Char(_)) {
                continue;
            }
            match e {
                // the mod layer's manager screen / Ctrl+M (compiled out without the `mods` feature):
                // when the screen is open it consumes keys, clicks and chars; Ctrl+M toggles it.
                #[cfg(feature = "mods")]
                Event::Key(k) if mods_glue::key(k) => {}
                #[cfg(feature = "mods")]
                Event::Click(..) if mods_glue::blocks_input() => {}
                #[cfg(feature = "mods")]
                Event::Char(_) if mods_glue::blocks_input() => {}
                // `WndProc` 0x69F1E0, `WM_SIZE` `SIZE_MINIMIZED` (the original's fullscreen window is minimised when it
                // loses the focus): 0x72DE90 (the sound manager's suspend 0x732F50) and `App_focus_lost` 0x72DD90:
                // the game stops (`0x7C0044` = 0: no tick, no drawing), DirectInput released, `CD_pause`, the mixer
                // settings written to the registry (0x4BB7A0; here prefs.rs, even in the middle of a knob drag)
                // (`--perf` runs on without the focus)
                Event::Focus(false) if perf.is_none() => {
                    active = false;
                    if let Some(a) = &mut sound {
                        a.focus(false);
                    }
                    if let Some(m) = &mut music_only {
                        m.focus(false);
                    }
                    prefs::save();
                }
                // back (`WM_PAINT` 0x69F8E0 -> 0x72D4E0 after the restore): the sounds and the CD play on, input
                // reacquired (0x7653D0), `0x7C0044` = 1; a press held when the focus went is released where the mouse
                // was (DirectInput reports the button up after the reacquire); the 30-ms tick goes on from now
                Event::Focus(true) => {
                    active = true;
                    // 0x72D4E0 starts a new sim thread (0x72DE90 ended the old one): its C runtime generator is 1
                    crt::restart_sim(&mut s.world);
                    // run 35 J: `App_restore` 0x72D4E0 steps the twenty frames of the loading animation while it
                    // restores the surfaces, sprites and sounds, then fades it out (`Palette_fade_out(5)`)
                    if videos {
                        video::loading(&win, &g, &mut Frame::new(w, h), 20, Duration::ZERO);
                    }
                    if let Some(a) = &mut sound {
                        a.focus(true);
                    }
                    if let Some(m) = &mut music_only {
                        m.focus(true);
                    }
                    if ui.left_held {
                        ui.left_held = false;
                        release(&mut s, &mut ui, &art, last_mouse.0, last_mouse.1);
                    }
                    next_tick = Instant::now();
                }
                // the quit box (type 0x11, 0x5A8D40): Enter quits, Esc closes, other keys wait
                // the gang-merger dialog (merger_ui.rs): Enter accepts, Esc declines, other keys wait
                Event::Key(k) if ui.merger.is_some() => {
                    let a = ui.merger.as_ref().map_or(merger_ui::Answer::None, |m| m.key(k & 0xFFFF));
                    merger_ui::answer(&mut s, &mut ui.merger, a);
                }
                Event::Key(k) if ui.quit.is_some() => match ui.quit.as_ref().map(|q| q.key(k & 0xFFFF)) {
                    Some(quitbox::Answer::Quit) => win.close(),
                    Some(quitbox::Answer::Close) => ui.quit = None,
                    _ => {}
                },
                // the organiser's hot keys (`Org_hit_keys` 0x593080, organiser/hotkeys.rs): F1..F8 nav tabs, 1..8
                // lieutenant tabs, C / H / V / W, Ctrl+L / Ctrl+S / Ctrl+Q (Fan edition also R / E / I / A / P, the order
                // verbs, run 79 k); once per press, not while an edit box has
                // the focus (the key goes on to the box below), nothing while the organiser is not the hovered window.
                // They win over the port's own keys inside the organiser (C / V / L / S overlays, F5..F8 logs, H).
                Event::Key(k)
                    if ui.organiser.as_ref().is_some_and(|o| !o.edit_focus() && o.hot_key_of(k & 0xFFFF, k & platform::KEY_CTRL != 0).is_some()) =>
                {
                    skip_char = (0x30..=0x5A).contains(&(k & 0xFFFF));
                    if k & platform::KEY_REPEAT == 0 {
                        let (ux, uy) = uiscale::to_logical(last_mouse);
                        let covered = ui.help_win.as_ref().is_some_and(|h| h.zone(ux, uy).is_some())
                            || ui.organiser.as_ref().is_some_and(|o| o.keys_covered(&art, ux, uy));
                        if let Some(c) = ui.organiser.as_mut().and_then(|o| o.hot_key(&mut s, k & 0xFFFF, k & platform::KEY_CTRL != 0, covered)) {
                            org_result(&mut s, &mut ui, c);
                        }
                    }
                }
                // Ctrl+Q: the quit box (`UI_open_quit_dialog` 0x738EB0) over the views (the organiser's Ctrl+Q is its
                // hot key above: no box)
                Event::Key(k) if k & 0xFFFF == 0x51 && ctrl_held() && ui.organiser.is_none() => ui.quit = Some(quitbox::QuitBox::open(&art, w, h)),
                // the open clipboard (0x50E330: Down / PgDn / Up / PgUp; its edit box takes the other keys; Esc and
                // Enter go on below) and its typed search (0x50B720); not while the legend's edit box over the
                // organiser has the focus (one focus for every edit box, 0x7B3B80)
                Event::Key(k) if !matches!(k & 0xFFFF, 0x1B | 0x0D) && ui.organiser.as_ref().is_some_and(|o| o.keys_box_open() && !o.wins_focus()) => {
                    if let Some(o) = &mut ui.organiser {
                        // the clipboard's keys (the Set up business panel's, 0x5420B0, are read every frame below)
                        o.clip_key(&mut s, k & 0xFFFF);
                    }
                }
                // the map legend's edit box with the focus (0x5FAAF0): cursor keys as 0x765230's codes (the
                // organiser's own legend over its map pages too, organiser/mapwins.rs)
                Event::Key(k)
                    if !matches!(k & 0xFFFF, 0x1B | 0x0D)
                        && match &ui.organiser {
                            Some(o) => o.wins_focus(),
                            None => ui.legend.as_ref().is_some_and(|l| l.has_focus()),
                        } =>
                {
                    let code = match k & 0xFFFF {
                        0x24 => Some(0x80),
                        0x25 => Some(0x83),
                        0x27 => Some(0x84),
                        0x23 => Some(0x85),
                        0x2E => Some(0x89),
                        _ => None,
                    };
                    match (code, &mut ui.organiser, &mut ui.legend) {
                        (Some(c), Some(o), _) => o.wins_key(&mut s, c),
                        (Some(c), None, Some(lg)) => lg.key(&s.world, c, street_balloons::now_ms()),
                        _ => {}
                    }
                }
                Event::Char(c) => {
                    // the I LOVE HANSON cheat (`UI_frame` 0x62D850) reads the typed characters while no edit box has
                    // the focus (the open clipboard's search box counts as focused here, as it takes the characters)
                    let focus = ui.organiser.as_ref().is_some_and(|o| o.wins_focus() || o.keys_box_open()) || ui.legend.as_ref().is_some_and(|l| l.has_focus());
                    if !focus {
                        let p = s.player();
                        cheats::hanson(&mut s.world, p, c);
                    }
                    if let Some(o) = ui.organiser.as_mut().filter(|o| o.wins_focus()) {
                        o.wins_key(&mut s, c);
                    } else if let (Some(o), Some(c)) = (&mut ui.organiser, char::from_u32(c)) {
                        // the Set up business panel's edit box with the focus (0x541B90), else the clipboard's
                        if !o.biz_char(&mut s, c) {
                            o.clip_char(c);
                        }
                    } else if let Some(lg) = ui.legend.as_mut().filter(|l| l.has_focus()) {
                        lg.key(&s.world, c, street_balloons::now_ms());
                    }
                }
                Event::Key(k) => match k & 0xFFFF {
                    0x1B => esc(&mut s, &mut ui),
                    // F5..F8: `MessageLog_open` 0x482770; with Ctrl the main view goes to that list's newest message
                    // (0x482960)
                    0x74..=0x77 if ctrl_held() => {
                        if let Some((x, y)) = msglog::newest_place(&s, (k & 0xFFFF) as usize - 0x74) {
                            centre_main(&s, &mut ui, x, y);
                        }
                    }
                    0x74..=0x77 => ui.log.open(&s, &art, (k & 0xFFFF) as usize - 0x74, (w, h)),
                    // run 79 e: F9 in the street view, Fan edition: the street zoom 1x <-> 2x (docs/fan_pixel_filter.md)
                    0x78 if edition == edition::Edition::Fan && ui.in_street && ui.organiser.is_none() && k & platform::KEY_REPEAT == 0 => {
                        toggle_street_zoom(&s, &mut ui, &art, (w, h));
                    }
                    // run 79 h: F9 in the organiser, Fan edition: the organiser size Original / 1.25x / Fill
                    0x78 if edition == edition::Edition::Fan && ui.organiser.is_some() && k & platform::KEY_REPEAT == 0 => {
                        let z = edition::organiser_size_now().next();
                        edition::set_organiser_size(z);
                        if !platform::registry::write_dwords(DISPLAY_KEY, &[(edition::VALUE_ORGANISER_SIZE, z.code())]) {
                            eprintln!("settings: could not write HKEY_CURRENT_USER\\{DISPLAY_KEY}");
                        }
                    }
                    // `/` (scan code 0x35, `DAT_008FCC45`; VK_OEM_2 on a US layout): help mode on in the views
                    // (0x709380 / 0x4EC770) and in the organiser (0x593080 makes it its Help zone 0x1B6, which
                    // 0x5E4500 acts on like a press: on, as help mode clears the zone once it is on)
                    0xBF => ui.help = true,
                    // F1..F4 / End in the street view (0x709380): the order column's modes, as its zones 0x19D..0x1A1
                    // (view_keys.rs; run 73 j)
                    k2 if ui.in_street && ui.organiser.is_none() && view_keys::order_zone(k2).is_some() && !ui.legend.as_ref().is_some_and(|l| l.has_focus()) => {
                        let z = view_keys::order_zone(k2).unwrap_or(street_orders::ZONE_KILL);
                        let a = street_orders::press_column(&mut ui.orders, &mut s, z);
                        #[cfg(feature = "mods")]
                        if mods_glue::hud_active() && (z == street_orders::ZONE_CANCEL || matches!(a, street_orders::Act::Order(_))) {
                            ui.sel = None;
                            ui.hud_follow = None;
                        }
                        if let Some(m) = street_orders::describe(&a) {
                            ui.message = m;
                            ui.notice.0.clear();
                        }
                    }
                    // Space in the street view (0x709380, latch `+0x1C5`): the Rooftop view at its centre, as Home
                    // (view_keys.rs; run 73 j)
                    0x20 if ui.in_street && ui.organiser.is_none() && !ui.legend.as_ref().is_some_and(|l| l.has_focus()) => {
                        if view_keys::space_take() {
                            open_rooftop_from_street(&s, &mut ui, &art);
                        }
                    }
                    // Space in the organiser (`DAT_008FCC49`, 0x5E5050): its map pages swap the Rooftop View and the
                    // the plan window
                    0x20 if ui.organiser.is_some() => {
                        if let Some(o) = &mut ui.organiser {
                            o.space();
                        }
                    }
                    // the Rooftop view's keys (0x754E30): PgUp its street-view pick on, Space a street view at its
                    // centre, H Center on Headquarters, arrows scroll (front end: a block a press)
                    k2 if ui.roof.is_some() && ui.organiser.is_none() && rooftop_key(&s, &mut ui, k2 & 0xFFFF) => {}
                    // Home / PgUp on the City Plan (0x4EC770, scan codes 0xC7 / 0xC9): its pick mode on for the
                    // Rooftop / street view; Home in the street view opens the Rooftop view (0x707B80 zone 0x67)
                    0x24 | 0x21 if !ui.in_street && ui.organiser.is_none() => ui.plan_pick = Some(plan::Pick::key((k & 0xFFFF) == 0x24, &ui.view)),
                    0x24 if ui.in_street && ui.organiser.is_none() => open_rooftop_from_street(&s, &mut ui, &art),

                    // O: the organiser only between weeks (run 58 j, P4 / P8: `o_key`), never over the week-end box
                    0x4F => o_key(&s, &mut ui),
                    // Insert: street view <-> City Plan at the same map point (0x707B80)
                    0x2D => switch_view(&s, &mut ui),
                    // 1..8: the lieutenant keys (StreetView_update: centre on the next of his crew + balloon)
                    0x31..=0x38 if ui.in_street => {
                        if let Some(st) = &mut ui.street {
                            street_balloons::lt_key(&mut ui.orders, &s, st, &art, (k & 0xFFFF) as usize - 0x31, street_balloons::now_ms());
                        }
                    }
                    0x25..=0x28 if ui.in_street => {
                        if let Some(st) = &mut ui.street {
                            let (dx, dy) = [(-96, 0), (0, -48), (96, 0), (0, 48)][(k & 0xFFFF) as usize - 0x25];
                            st.scroll(dx, dy, &s);
                        }
                    }
                    // F: Flip Screen (zone 0x6C)
                    0x46 if ui.in_street => {
                        if let Some(st) = &mut ui.street {
                            st.toggle_flip(&s);
                        }
                    }
                    // B: cut-away of the buildings (game +0x2534)
                    0x42 if ui.in_street => {
                        if let Some(st) = &mut ui.street {
                            st.cut = !st.cut;
                        }
                    }
                    0x48 if ui.in_street => {
                        if let Some(st) = &mut ui.street {
                            st.centre_on_hq(&s);
                        }
                    }
                    0x25 => ui.view.sx -= plan::BLOCK,
                    0x27 => ui.view.sx += plan::BLOCK,
                    0x26 => ui.view.sy -= plan::BLOCK,
                    0x28 => ui.view.sy += plan::BLOCK,
                    0x0D => enter_key(&mut s, &mut ui),
                    0x48 => hq_centre(&s, &mut ui),
                    0x50 => ui.paused = !ui.paused,
                    0x44 => ui.people = !ui.people,
                    // front-end keys for the overlay buttons (each toggles its flag as the button does)
                    0x54 => ui.overlay.toggle(plan::Overlay::Territory),
                    0x4C => ui.overlay.toggle(plan::Overlay::LandValue),
                    0x53 => ui.overlay.toggle(plan::Overlay::Security),
                    0x56 => ui.overlay.toggle(plan::Overlay::Hostility),
                    0x43 => ui.overlay.toggle(plan::Overlay::Crime),
                    0x4A => lt_area_toggle(&s, &mut ui, &art, (w, h)),
                    0x42 => ui.overlay.toggle(plan::Overlay::ControlledBusinesses),
                    0x59 => ui.overlay.toggle(plan::Overlay::BuildingTypes),
                    0x52 => ui.overlay.toggle(plan::Overlay::RecentEvents),
                    // mode / lieutenant of those overlays: ; the mode, ' the lieutenant (front-end keys; the business-type
                    // filter is the legend's, legend.rs: `,` and `.` are the original's speed keys below)
                    0xBA => overlays::set_mode(overlays::mode() + 1),
                    0xDE => overlays::step_lieutenant(&s.world, 1),
                    0x45 => s.skip_to_week_end(),
                    // the clock's speed steps (`ClockPanel` update 0x74E2C0, DirectInput key states: `]` or `.` faster,
                    // `[` or `,` slower; + / - are front-end additions)
                    0x6B | 0xBB | 0xDD | 0xBE => ui.clock.step(&mut s, 1),
                    0x6D | 0xBD | 0xDB | 0xBC => ui.clock.step(&mut s, -1),
                    // Fan edition (owner play-test 2026-11-15 B4): Backspace = normal speed (clock.rs `normal`); not
                    // while an organiser edit box has the focus (the map legend's box took the key above)
                    0x08 if edition::running_fan() && !ui.organiser.as_ref().is_some_and(|o| o.edit_focus()) => ui.clock.normal(&mut s),
                    _ => {}
                },
                // the organiser's Rooftop window (right page 4 / the spread) scrolls with the right-button drag too
                Event::Mouse(x, y, b) if ui.organiser.is_some() => {
                    let (fx, fy) = win.to_frame(x, y);
                    if let Some(o) = &mut ui.organiser {
                        o.right_drag(b & 2 != 0, fx, fy);
                        // its City Plan windows too (0x4EB4E0; run 58 c, owner play-test M1)
                        o.plan_right_drag(&s.world, b & 2 != 0, fx, fy);
                    }
                }
                // the Rooftop view's right-button drag scrolls it (slot 19 0x753C80, rooftop.rs)
                Event::Mouse(x, y, b) if ui.roof.is_some() && ui.organiser.is_none() && !ui.in_street => {
                    let (fx, fy) = win.to_frame(x, y);
                    if let Some(r) = &mut ui.roof {
                        r.right_drag(b & 2 != 0, fx, fy);
                    }
                }
                // run 58 c (owner play-test M3 / M1): the street view's (`StreetView_drag_move` 0x7079B0) and the City
                // Plan's (0x4EB4E0) right-button drag scroll them too, as slot 19 of each map window; the City Plan's
                // also while it picks an order target for the organiser
                Event::Mouse(x, y, b) if ui.organiser.is_none() && ui.roof.is_none() => {
                    let (fx, fy) = win.to_frame(x, y);
                    let held = b & 2 != 0;
                    match &mut ui.street {
                        Some(st) if ui.in_street => st.right_drag(held, fx, fy, &s),
                        _ => {
                            let v = &mut ui.view;
                            match (held, ui.plan_drag) {
                                (true, Some((px, py))) => {
                                    v.sx += fx - px;
                                    v.sy += fy - py;
                                    v.clamp(&s.world);
                                    ui.plan_drag = Some((fx, fy));
                                }
                                (true, None) if v.to_plan(fx, fy).is_some() => ui.plan_drag = Some((fx, fy)),
                                (true, None) => {}
                                (false, _) => ui.plan_drag = None,
                            }
                        }
                    }
                }
                // the mod layer's pointer: a press on a mod's own panel (the minimap) is taken, its moves
                // follow while the button is held and its release ends the drag -- none of it reaches the
                // street under the panel (no selection, no order); a click without a move is the mod's request
                #[cfg(feature = "mods")]
                Event::Click(x, y, false) if mods_glue::pointer_click(win.to_frame(x, y)) => {}
                #[cfg(feature = "mods")]
                Event::Move(x, y) if mods_glue::pointer_move(win.to_frame(x, y), buttons_held & 1 != 0) => {}
                #[cfg(feature = "mods")]
                Event::Release(x, y, _) if mods_glue::pointer_release(win.to_frame(x, y)) => {}
                // the middle button: the street-camera mod's drag (a press, its moves as Mouse events, the release)
                #[cfg(feature = "mods")]
                Event::Middle(x, y, held) if mods_glue::middle_button(win.to_frame(x, y), held) => {}
                Event::Click(x, y, right) => {
                    let (fx, fy) = win.to_frame(x, y);
                    // the organiser first: the street's person windows stay open under it (they are not drawn) and
                    // took the right clicks on the job card's Manpower button where one lay (owner report 2026-11-11 R4)
                    if right && ui.organiser.as_mut().is_some_and(|o| o.right_click(fx, fy)) {
                    } else if right && ui.organiser.is_none() && (ui.in_street || ui.roof.is_some()) && ui.persons.right_click(&art, &s, fx, fy) {
                    } else if right && ui.organiser.is_none() && right_log_button(&s, &mut ui, &art, fx, fy) {
                    } else if right && {
                        #[cfg(feature = "mods")]
                        { mods_glue::pointer_right((fx, fy)) }
                        #[cfg(not(feature = "mods"))]
                        { false }
                    } {
                        // An opaque mod panel is not map ground; keep the selected hood.
                    } else if right && ui.picking.is_some() && !ui.in_street && ui.roof.is_none() && ui.view.to_plan(fx, fy).is_some() {
                        // run 58 c (owner play-test M1): a right press on the plan while it picks an order target starts
                        // the plan's drag scroll (0x4EB4E0) and keeps the pick (Esc, or a right click off the plan,
                        // still cancels it; the parked pick is the front end's stand-in for the organiser's own City Plan)
                    } else if right {
                        end_pick(&s, &mut ui, None);
                        ui.sel = None;
                    } else {
                        ui.left_held = true;
                        ui.ctrl = ctrl_held();
                        // the original's window system fires Sound_click 0x6ABA10 on a button press (0x74DF90);
                        // the press reports whether a window / control took it (the map views' presses do not)
                        let press = click(&mut s, &mut ui, &art, &marks, fx, fy);
                        if let (true, Some(a)) = (press, &sound) {
                            a.click();
                        }
                        if let (true, Some(a)) = (std::mem::take(&mut ui.orders.not_valid), &sound) {
                            a.not_valid();
                        }
                    }
                }
                Event::Move(x, y) if ui.area_drag.is_some() || ui.left_held => {
                    let (fx, fy) = win.to_frame(x, y);
                    let cap = captured(&ui);
                    if let (Some(t), false) = (&mut ui.tagged, cap) {
                        t.drag(&art, fx, fy);
                    }
                    drag_to(&s, &mut ui, fx, fy);
                    ui.clock.drag_to(fx, fy);
                    if ui.left_held && !cap && ui.organiser.is_none() && ui.roof.is_none() && !ui.in_street && ui.plan_pick.is_none() && ui.area_drag.is_none() && ui.plan_label.is_some() {
                        plan_label_at(&s, &mut ui, &art, fx, fy);
                    }
                }
                Event::Release(x, y, _) => {
                    ui.left_held = false;
                    let (fx, fy) = win.to_frame(x, y);
                    release(&mut s, &mut ui, &art, fx, fy);
                }
                // run 81 a (Fan): the wheel over the street view's map zooms it (120 a notch; finer wheels add up).
                // Mod layer: the Fan edition keeps its own path (the two never run together); otherwise an enabled
                // mod that asked for the wheel (`Mod::wants_wheel`) gets the turn over the street view's map.
                Event::Wheel(x, y, d) => {
                    let (fx, fy) = win.to_frame(x, y);
                    let over = wheel_on_street(&s, &ui, &art, w, h, fx, fy);
                    if over && edition == edition::Edition::Fan {
                        wheel_acc += d;
                        let n = wheel_acc / 120;
                        wheel_acc -= n * 120;
                        if n != 0 {
                            wheel_street_zoom(&s, &mut ui, &art, (w, h), (fx, fy), n);
                        }
                    } else {
                        wheel_acc = 0;
                        #[cfg(feature = "mods")]
                        if over {
                            mods_glue::wheel(d, (fx, fy));
                        }
                    }
                }
                _ => {}
            }
        }
        // the organiser's D+A+R+T cheat (0x5E4500, cheats.rs) and the views' Space latch (view_keys.rs), each frame
        if active && ui.organiser.is_some() {
            let p = s.player();
            cheats::dart(&mut s.world, p, cheats::dart_keys());
        }
        // the mod layer's command requests (the F10 palette, the street-zoom mod): run through the existing
        // command path, after the frame's input and before the frame's work. A mod that wants the wheel may
        // have been enabled from the manager screen after the window opened, so the platform is asked for
        // wheel events again whenever one does (the latch is one-way and idle-cheap).
        #[cfg(feature = "mods")]
        {
            if mods_glue::wants_wheel() {
                win.enable_wheel();
            }
            dispatch_mod_requests(&mut s, &mut ui, &art, (lw, lh), uiscale::to_logical(last_mouse));
        }
        view_keys::space_poll();
        // the Set up business panel's Down / PgDn / Up / PgUp (0x5420B0): the key table is read every frame while the
        // organiser is the hovered window, so a held key moves the chosen row once a frame (run 73 n)
        if let (true, Some(o)) = (active, &mut ui.organiser) {
            let (ux, uy) = uiscale::to_logical(last_mouse);
            if o.biz_panel_shown() && !o.keys_covered(&art, ux, uy) {
                for vk in [0x28u32, 0x22, 0x26, 0x21] {
                    if view_keys::vk_held(vk as i32) {
                        o.biz_key(vk);
                    }
                }
            }
        }
        crt::leave(&mut s.world);
        if !active {
            continue;
        }
        // `UI_frame` 0x62D850 (0x62E022..0x62E04A): both mouse buttons down in one frame (held or pressed since the
        // last one) at speed 8 or 10 (game `+0x16D8` >= 5) -> `Clock_week_reset_speed` 0x74E470 (index 0, speed 1).
        // Missing before run 82 l (player report: the clicks did not stop the fast clock as in the original).
        if chord_resets_speed(buttons_held | std::mem::take(&mut buttons_pressed), s.world.game.city.g_16d8) {
            ui.clock.normal(&mut s);
        }
        if let (true, Some(o), Some((mx, my))) = (ui.left_held, &mut ui.organiser, win.cursor_frame_pos()) {
            o.held(mx, my);
            o.wins_held(&art, mx, my);
        }
        // the organiser's City Plan pick follows the mouse (0x4EB9C0, organiser/ltmap.rs)
        // run 78 l: the original's cursor is DirectInput's relative one, clamped to the screen (0x765550: `+0xA38` /
        // `+0xA3C` within `+0xA48..+0xA54`), so a mouse that leaves the window leaves it at the frame's edge, where
        // no squad row is (0x5E6C20 clears record `+0x21` every frame); without the focus the game stops and the
        // hover stays as it was
        // the per-frame window hover and drags take UI-layer points ([`uiscale`]): every window is drawn there
        if let (Some(o), Some((mx, my))) = (&mut ui.organiser, win.cursor_frame_pos()) {
            let (ux, uy) = uiscale::to_logical((mx, my));
            o.hover_window(ux, uy, lw, lh);
        }
        // a window drag / resize follows the held mouse every frame (`Window_update` 0x7368C0, windrag.rs)
        if let (true, Some((mx, my))) = (ui.left_held && ui.win_drag.is_some(), win.cursor_frame_pos()) {
            let (ux, uy) = uiscale::to_logical((mx, my));
            win_drag_step(&s, &mut ui, &art, ux, uy, true);
        }
        // the legend list's thumb drag while held (0x6FF460), the lieutenant list's too
        if let (true, Some((mx, my)), Some(lg)) = (ui.left_held, win.cursor_frame_pos(), &mut ui.legend) {
            let (ux, uy) = uiscale::to_logical((mx, my));
            lg.held(&art, ux, uy);
        }
        if let (true, Some((_, my)), Some(l)) = (ui.left_held, win.cursor_frame_pos(), &mut ui.lt_list) {
            l.held(&art, uiscale::to_logical((0, my)).1);
        }
        // the street view's automatic scroll, one step a frame (0x707EB0)
        if let (Some(st), true) = (&mut ui.street, ui.in_street) {
            st.auto_step();
        }
        // a held map press in the street view runs 0x708470 again (street_balloons::map_click)
        if ui.street_hold.is_some() {
            street_hold_frame(&mut s, &mut ui, &art, win.cursor_frame_pos());
            if let (true, Some(a)) = (std::mem::take(&mut ui.orders.not_valid), &sound) {
                a.not_valid();
            }
        }
        // tooltips of the toolbar zone under the mouse (0x42B4C0 / 0x42B600) and the message buttons' blink
        let ms = started.elapsed().as_millis() as u64;
        ui.blink = ms / 1000 % 2 == 0;
        ui.ms = ms;
        if let Some((mx, my)) = win.cursor_frame_pos() {
            tips_at(&s, &mut ui, &art, w, h, mx, my, ms);
            pick_hover(&s, &mut ui, &art, mx, my);
        }
        // edge scrolling
        if let Some((mx, my)) = win.cursor_frame_pos() {
            if (0..w).contains(&mx) && (0..h).contains(&my) {
                const EDGE: i32 = 6;
                const STEP: i32 = 12;
                if let (Some(r), false) = (&mut ui.roof, ui.in_street) {
                    // the Rooftop view (front end: a tile a frame; the original's edge scroll is not decoded)
                    r.sx += if mx < EDGE { -rooftop::CELL } else if mx >= w - EDGE { rooftop::CELL } else { 0 };
                    r.sy += if my < EDGE { -rooftop::CELL } else if my >= h - EDGE { rooftop::CELL } else { 0 };
                    r.clamp();
                } else if let (Some(st), true) = (&mut ui.street, ui.in_street) {
                    let dx = if mx < EDGE { -4 * STEP } else if mx >= w - EDGE { 4 * STEP } else { 0 };
                    let dy = if my < EDGE { -2 * STEP } else if my >= h - EDGE { 2 * STEP } else { 0 };
                    if dx != 0 || dy != 0 {
                        st.scroll(dx, dy, &s);
                    }
                } else if mx < EDGE {
                    ui.view.sx -= STEP;
                } else if mx >= w - EDGE {
                    ui.view.sx += STEP;
                }
                if ui.in_street || ui.roof.is_some() {
                } else if my < EDGE {
                    ui.view.sy -= STEP;
                } else if my >= h - EDGE {
                    ui.view.sy += STEP;
                }
            }
        }
        ui.view.clamp(&s.world);
        // g_sound +0x27DC: the sim's one-shot sounds draw their CRT numbers only while the sound system is up
        s.world.sound_on = sound.is_some();
        let one_shots = std::mem::take(&mut s.world.sound_events);
        let speech = std::mem::take(&mut s.world.speech_events);
        // 0x481C20: a new message on the player's log plays IncommingMessage.raw (0x6ABA50)
        let beep = std::mem::take(&mut s.world.message_log.beep);
        let org_voice = ui.organiser.as_mut().and_then(|o| o.voice.take());
        let org_wav = ui.organiser.as_mut().and_then(|o| o.sample.take());
        // the Game Options page's Volume / CD player panels (organiser/soundopts.rs): test sound, music restart
        let snd_cmds = ui.organiser.as_mut().map(|o| o.take_sound()).unwrap_or_default();
        if let Some(m) = &mut music_only {
            if snd_cmds.contains(&organiser::soundopts::SoundCmd::RestartMusic) {
                m.restart();
            }
            m.update(ui.organiser.is_some() as u8);
        }
        if let Some(a) = &mut sound {
            for c in snd_cmds {
                match c {
                    organiser::soundopts::SoundCmd::Test(on) => a.test_sound(on),
                    organiser::soundopts::SoundCmd::RestartMusic => a.restart_music(),
                }
            }
            if ui.organiser.is_none() {
                a.test_sound(false);
            }
            a.update(ui.organiser.is_some() as u8);
            if let Some((name, female)) = org_voice {
                a.org_sample(name, female);
            }
            if let Some(path) = org_wav {
                a.org_wav(&path);
            }
            if beep {
                a.incoming_message();
            }
            match (&ui.street, ui.in_street && ui.organiser.is_none() && !ui.paused && s.week_box.is_none()) {
                (Some(st), true) => {
                    // the Fan edition's big screens hear from an 800 x 600 view at the same centre (`StreetView::ear`;
                    // run 81 a: with the street zoom the unzoomed client's, `Street::ear`)
                    let ear = st.ear();
                    a.street_ambient(&s.world, &ear, &one_shots);
                    a.speech(&speech, &ear);
                }
                // City Plan and Rooftop both call `Sound_scan_map` 0x6A6D60. The Rooftop caller at 0x754E30
                // converts its own client centre from 20-pixel tiles to map units before the call.
                (_, false) if ui.roof.is_some() && ui.organiser.is_none() && !ui.paused && s.week_box.is_none() => {
                    let ear = ui.roof.as_ref().unwrap().sound_view();
                    a.plan_ambient(&s.world, &ear, &one_shots);
                    a.speech(&speech, &ear);
                }
                _ if !ui.in_street && ui.roof.is_none() && ui.organiser.is_none() && !ui.paused && s.week_box.is_none() => {
                    let v = &ui.view;
                    // the plan's centre in world pixels (plan pixel = world pixel · BLOCK / 480) -> a street view
                    // scroll, as the original's 0x737F20 call does before 0x6A6D60
                    let (cx, cy) = ((v.sx + v.w / 2) * 480 / plan::BLOCK, (v.sy + v.h / 2) * 480 / plan::BLOCK);
                    let (sx, sy) = street::StreetView::scroll_for(cx, cy, v.w, v.h, false);
                    let ear = street::StreetView { sx, sy, w: v.w, h: v.h, flip: false };
                    a.plan_ambient(&s.world, &ear, &one_shots);
                    a.speech(&speech, &ear);
                }
                _ => a.stop_ambient(),
            }
        }
        // changed volumes / CD settings to the registry (not in the middle of a knob drag)
        if !ui.left_held {
            prefs::save();
        }
        // the organiser closed some other way than the streets button (Esc, O): the week processing still runs
        // before the clock (Session::hit_the_streets)
        if ui.organiser.is_none() && ui.picking.is_none() && s.week_box.is_none() {
            open_week_proc(&s, &mut ui);
        }
        if let Some(p) = &mut perf {
            if p.want_speed && ui.week_proc.is_none() && !s.processing_due {
                p.want_speed = false;
                // the message log's four "do not slow the time" filters on (msglog.rs), so a message does not end full speed
                ui.log.filter = [true; 4];
                ui.clock.step(&mut s, 4);
                ui.clock.step(&mut s, clock::SPEEDS.iter().position(|&v| v >= p.speed).unwrap_or(4) as i32 - 4);
            }
            p.mark(0);
        }
        // simulation (the sim thread 0x729D90 -> 0x729DD0, started by App_start_game 0x72BA90): below speed 10 one
        // Game_tick per 30 ms; at speed 10 ("full speed") Game_tick back to back for 400 ms, then a 5-ms sleep
        let alerts_before = msglog::local_alerts(&s);
        let can_tick = |ui: &Ui, s: &Session| !ui.paused && ui.organiser.is_none() && ui.picking.is_none() && ui.week_proc.is_none() && !s.processing_due && s.week_box.is_none();
        let now = Instant::now();
        // Fan large city (run 82 f, `sim::tick::lod`): the residents around the street view's centre tick every slow tick
        s.tick.lod.view = if ui.in_street { ui.street.as_ref().map(|st| { let (x, y) = st.view.centre(); (x / 96, y / 96) }) } else { None };
        let burst = s.tick.clock.speed >= 10 && can_tick(&ui, &s);
        let mut ticks = 0;
        while if burst { ticks == 0 || (now.elapsed() < FULL_SPEED_BURST && can_tick(&ui, &s)) } else { next_tick <= now && ticks < 10 } {
            next_tick += tick_len;
            ticks += 1;
            if let Some(p) = &mut perf {
                p.ticks += u32::from(can_tick(&ui, &s));
            }
            // Week_end 0x65FA00 closes the person popups first (`Popups_close_all` 0x753150 on the current layer)
            if can_tick(&ui, &s) && s.tick_with(|w| ui.persons.close_all(w)) {
                ui.message = "Weekly turn done".into();
                // the gang's weekly turn frees the selection +0x2DC (gang_week.md)
                ui.orders.clear(&mut s.world);
                ui.orders.col.close();
                marks = plan::markers(&s.world);
            }
            // a message that slows the time (below) ends full speed at once: the rest of the burst runs at speed 1
            // as the original's (0x481C20 resets the speed inside the tick); the beep itself stays for the sound
            if burst && s.world.message_log.beep {
                let now_alerts = msglog::local_alerts(&s);
                if (0..4).any(|k| now_alerts[k] && !alerts_before[k] && !ui.log.filter[k]) {
                    ui.clock.step(&mut s, -4);
                }
            }
        }
        if burst {
            next_tick = Instant::now() + tick_len;
        }
        // 0x481C20: each message added to the local log restarts its button's 5-s blink (msglog.rs)
        ui.log.note_added(&s, started.elapsed().as_millis() as u64);
        // 0x481C20: the beep and the clock reset 0x74E470 only for a list whose filter `+0x8C + list` is off
        // (msglog.rs): the lists flagged by these ticks
        if s.world.message_log.beep {
            let now_alerts = msglog::local_alerts(&s);
            if (0..4).any(|k| now_alerts[k] && !alerts_before[k] && !ui.log.filter[k]) {
                ui.clock.step(&mut s, -4);
            } else {
                s.world.message_log.beep = false;
            }
        }
        // a weekly turn that ended the game: program state 11 (gameover.rs)
        if let Some(o) = s.game_over {
            // 0x72C570 (run 36 G2): the loading bitmap at once (no fade before it), then `Palette_fade_out(5)`
            if videos {
                video::leave_game(&win, &g, &mut frame, &s.world, s.player(), false);
            }
            if let Some(window) = shared_window.as_ref() {
                menu_args = gameover::restart_args(&args, Some(o));
                window.set_frame_size(640, 480);
                window.set_system_cursor(true);
                window.trace_transition("game->menu");
                return_to_menu = true;
                break 'game;
            }
            std::process::exit(0);
        }
        if next_tick < now {
            next_tick = now + tick_len;
        }
        if marks_at.elapsed() > Duration::from_millis(500) {
            marks = plan::markers(&s.world);
            marks_at = Instant::now();
        }
        // the message log window's update (0x69B4B0: a new message in its list) and the organiser's update states
        // (organiser/confirm.rs): main thread
        crt::enter(&mut s.world);
        ui.log.update(&mut s, &art);
        if org_frame(&mut s, &mut ui) {
            marks = plan::markers(&s.world);
        }
        crt::leave(&mut s.world);
        // the organiser's Quit Game / new city: leave state 7's (quit) or 0x7045F0's (new city) `Palette_fade_out(5)`,
        // then state 11's loading bitmap and its fade (run 36 G2, video::leave_game)
        if let Some(o) = ui.leave.take() {
            if videos {
                video::leave_game(&win, &g, &mut frame, &s.world, s.player(), true);
            }
            if let Some(window) = shared_window.as_ref() {
                menu_args = gameover::restart_args(&args, o);
                window.set_frame_size(640, 480);
                window.set_system_cursor(true);
                window.trace_transition("game->menu");
                return_to_menu = true;
                break 'game;
            }
            std::process::exit(0);
        }
        // a layer switch (run 35 J): the last screen faded out, the loading bitmap shown, then the new layer
        if ui.layer_switch.take().is_some() && videos {
            video::layer_switch(&win, &g, &mut frame, &s.world, s.player());
        }
        if let Some(p) = &mut perf {
            p.mark(1);
        }
        render(&mut frame, &art, &s, &mut ui, &marks);
        // the mod layer's post-frame draw hook (compiled out without the `mods` feature; a no-op when no
        // mod is enabled and the manager screen is closed)
        #[cfg(feature = "mods")]
        mods_glue::draw(&mut frame, &art, &s, &mut ui, uiscale::to_logical(last_mouse));
        // run 69 d: the street drawing steps the marker counts `+0x84` (0x5C8F80 writes them back)
        if let Some(st) = ui.street.as_mut().filter(|_| ui.in_street) {
            st.take_counters(&mut s.world);
        }
        // run 79 a: the Fan window shows only the organiser's 800x600 area, scaled up, while the organiser is open
        // and nothing is drawn beside it (edition.rs `organiser_view`); checked before the cursor is drawn.
        // Legacy: always the whole frame.
        let org_view = edition::organiser_view(edition, &frame.px, w, h, ui.organiser.as_ref().and_then(|o| o.view_rect()), edition::organiser_size_now());
        win.set_view(org_view);
        // the software cursor (cursor.rs), last; the mouse is kept on the screen as 0x765760 clamps it
        if let Some((mx, my)) = win.cursor_frame_pos() {
            let (vx, vy, vw, vh) = org_view.unwrap_or((0, 0, w, h));
            let (cx, cy) = (mx.clamp(vx, vx + vw - 1), my.clamp(vy, vy + vh - 1));
            let id = cursor_at(&s, &mut ui, &art, w, h, cx, cy);
            cursor::draw(&mut frame, &art, id, cx, cy);
        }
        if let Some(p) = &mut perf {
            p.mark(2);
        }
        // run 79 o: a frame equal to the shown one is not scaled and blitted again (`present_px`)
        win.present_px(&frame.px, w as u32, h as u32);
        if let Some(p) = &mut perf {
            p.mark(3);
        }
        if title_week != s.shown_week() {
            title_week = s.shown_week();
            win.set_title(&format!("{APP_NAME} - {} - week {title_week}", s.source.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_default()));
        }
        // 0x729DD0: `Sleep(5)` after a full-speed burst
        platform::win32::sleep_ms(if burst { 5 } else { 15 });
        if let Some(p) = &mut perf {
            p.mark(4);
            if p.frame_end(&s) {
                win.close();
            }
        }
    }
    if return_to_menu {
        // Direct and scripted starts become ordinary front-end sessions after their first return.
        direct = false;
        interactive = true;
        continue 'frontend;
    }
    break 'frontend;
    }
}

/// 0x729DD0 at game speed 10: the sim thread runs `Game_tick` back to back until 400 ms of `GetTickCount` have passed
/// (holding the UI critical section 0x8FCD18, so nothing is drawn meanwhile), then sleeps 5 ms.
const FULL_SPEED_BURST: Duration = Duration::from_millis(400);

/// `--perf`: time per part of the window loop's frames (0 events + ticks, 1 render, 2 present, 3 sleep, 4 other).
struct Perf {
    speed: u8,
    want_speed: bool,
    quit: Duration,
    start: Instant,
    since: Instant,
    last: Instant,
    parts: [Duration; 4],
    ticks: u32,
    frames: u32,
    game_time: Option<u32>,
}

impl Perf {
    fn new(speed: u8, secs: u64) -> Self {
        let now = Instant::now();
        Perf { speed, want_speed: true, quit: Duration::from_secs(secs), start: now, since: now, last: now, parts: [Duration::ZERO; 4], ticks: 0, frames: 0, game_time: None }
    }

    /// Ends part `k - 1` (k 0: the frame start, which closes the "other" part 4 with the sleep).
    fn mark(&mut self, k: usize) {
        let now = Instant::now();
        if k > 0 {
            self.parts[(k - 1).min(3)] += now - self.last;
        }
        self.last = now;
    }

    /// Counts a frame, prints a line every 5 s; true when the run is over.
    fn frame_end(&mut self, s: &Session) -> bool {
        self.frames += 1;
        let el = self.since.elapsed();
        if el >= Duration::from_secs(5) {
            let secs = el.as_secs_f64();
            let gt = s.tick.clock.time;
            let rate = self.game_time.map_or(0.0, |g| f64::from(gt.wrapping_sub(g)) / secs / 30.0);
            let ms = |d: Duration| d.as_secs_f64() * 1e3 / f64::from(self.frames.max(1));
            eprintln!(
                "perf: speed {}, {:.1} ticks/s, {:.1} frames/s, game time {:.1} speed-1 ticks/s; per frame: ticks {:.1} ms, render {:.1} ms, present {:.1} ms, sleep + events {:.1} ms",
                s.tick.clock.speed, f64::from(self.ticks) / secs, f64::from(self.frames) / secs, rate, ms(self.parts[0]), ms(self.parts[1]), ms(self.parts[2]), ms(self.parts[3])
            );
            *self = Perf { game_time: Some(gt), start: self.start, want_speed: self.want_speed, last: self.last, ..Perf::new(self.speed, self.quit.as_secs()) };
        }
        !self.quit.is_zero() && self.start.elapsed() >= self.quit
    }
}
