// SPDX-License-Identifier: GPL-3.0-or-later
//! The Win32 front end (program states 6-8, docs/systems/ui.md "Front end"), drawn into a 640x480 frame: Main Menu
//! (page 1), Hall of Fame (2) / Top Gangsters (3), New Game (4), Change Details (5), Game Options (6), Scenarios
//! (7), Short Game (8), Advanced Options (9), Load Game (10), Tutorials (0xB) with its Overview slide show (0x12),
//! and a stand-in for the videos (ending videos of state 12, `Video\Cut\Credits.smk`).
//!
//! The original builds each page from GDI child windows over a background bitmap (`FE_set_background` 0x6352F0,
//! `Graphics\Menu\*.bmp`); its buttons (`FE_create_button` 0x6441D0) are owner drawn (`WM_DRAWITEM` 0x642E40):
//! a bevel of colour fills 0x0A0A0A / 0xE6E6E6 / 0xDCDCDC (nearest entries of the page palette) and a face sprite of
//! `Menu Buttons.spr` (button `+0x40`, disabled face `+0x44`), the text centred, one pixel up-left unless pressed.
//! Face buttons (0x643EE0) are the same without a disabled face, colour buttons (0x643BD0) have a colour face. Labels (0x644FA0) are
//! centred `static`s, text statics (0x644CE0) left-aligned, edits (0x644780) white on black (the scroll values grey on white), scrollbars (0x645250)
//! horizontal with the track colour 0xC8C8C8.
//!
//! Positions are the original's (page functions 0x635480, 0x635960, 0x636080, 0x636C60, 0x636EF0, 0x6372C0,
//! 0x638550, 0x638810, 0x639290, 0x6399B0, 0x639D00, 0x64A0E0; handlers in `FrontEnd_on_command` 0x63C0B2, the
//! Overview's buttons made by `FrontEnd_frame` 0x63BD00 when a slide's narration ends). The GDI fonts
//! (0x646C90("Arial", 100) and ("Arial", 80)) are drawn with Windows' Arial through GDI (run 36 G2, [`gdi_text`];
//! run 36 G3 the edits and the list box as Windows' controls paint them, [`Menu::render_edit`], [`Menu::render_list`]).
//! Run 50 f4: the bevel of 0x642E40 from its disassembly (see [`Menu::render`]); every create call's faces are
//! (0, 15) for the big buttons, (9, 12) for the 128-wide ones, (1, 11) for the 20 small option buttons and (16, 16)
//! for the Overview's. The scrollbars, edits and list box are Windows' own controls in the original, painted by the
//! system in the running Windows version's style (classic 3-D on 9x / 2000, the visual style of XP and later unless
//! the program opts out); decided (run 50 f5): the port draws the classic look throughout, no one look to match.

use crate::gfx::{Art, Frame};
use crate::hof;
use crate::setup::{money, Leader, Setup};
use formats::{bmp, spr, GameDir};
use std::path::PathBuf;

/// What the front end hands to the game (launch mode `+0x1048` of `FrontEnd_frame` 0x63BD00).
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Launch {
    /// 1: Exit.
    Quit,
    /// 3: a saved game (Continue Previous Game / Load Game).
    Save(PathBuf),
    /// 4: a scenario of `Data\Scenario.txt` (its title; the launch `+0x2C` = "Scenarios\<file>", `+0x30` = its
    /// description) and the menu's leader record (`+0x9FC` -> launch `+0x34`, applied by `Launch_apply_leaders`
    /// 0x669190 after `Game_load` 0x450F80).
    Scenario { title: String, leader: Leader },
    /// 6: a tutorial of `Data\Tutorial.txt` (Tutorials page, Load Tutorial / a double click; or `--menu tutorial
    /// FILE`): the file (launch `+0x2C`, "Tutorials\<file>") and the menu's leader record (`+0x9FC` -> launch `+0x34`,
    /// applied by `Launch_apply_leaders` 0x669190 after the load).
    Tutorial { file: String, leader: Leader },
    /// 2: a new city (Start Game): the set-up block (`+0xA50` -> launch `+0x04`) and the leader record (`+0x9FC` ->
    /// launch `+0x34`).
    NewCity { setup: Setup, leader: Leader },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Page {
    Main,
    HallOfFame,
    TopGangsters,
    NewGame,
    ChangeDetails,
    Options,
    Scenarios,
    ShortGame,
    Advanced,
    Load,
    /// 0xB `FE_page_tutorials` 0x639D00: the list of `Data\Tutorial.txt`, Load Tutorial, Overview, Cancel.
    Tutorials,
    /// 0x12 `FE_page_tutorial_text` 0x64A0E0: the Overview slide show of `Tutorials\Tutorial1.txt` (a full-screen
    /// picture per slide while its narration plays, then Previous / Cancel / Next).
    Overview,
    /// A video of `Video\Cut` (not played in this version): its name, then the page that follows.
    Video,
    /// Fan edition (run 81 f, docs/fan_gang_difficulty.md): Rival Gangs, a difficulty per rival gang (Game Options).
    Rivals,
    /// Fan edition (run 82 aa, docs/fan_eight_gangs.md): Gangs, the number of gangs (2..8) and the "Hold the city"
    /// win / "A rival holds the city" loss options (Game Options).
    FanGangs,
}

/// One tutorial of `Data\Tutorial.txt` (`Tutorials_load` 0x648500, list `+0x103C`): title, description, file.
#[derive(Clone, Debug)]
pub struct TutorialEntry {
    pub title: String,
    pub description: String,
    pub file: String,
}

/// The Overview slide show (`FE_page_tutorial_text` 0x64A0E0): the pictures (`+0x11D8`) and narrations (`+0x11DC`)
/// of `Tutorials\Tutorial<n+1>.txt` (count, then per slide a BMP and a WAV path), the slide shown (`+0x11E4`) and
/// whether its narration still plays (`+0x11E8` != -1: the buttons are made only when it has ended).
#[derive(Clone, Debug, Default)]
pub struct Overview {
    pub slides: Vec<(String, String)>,
    pub idx: usize,
    pub playing: bool,
}

/// Reads `Tutorials\Tutorial<n+1>.txt` (the encrypted `.xtx` of the install) as 0x64A0E0 does: a count, then that
/// many (picture, narration) path pairs. `None` when the file is missing (0x701470 fails: the page stays as it was).
pub fn overview_slides(g: &GameDir, n: u32) -> Option<Vec<(String, String)>> {
    let data = formats::xtx::load(g, &format!("Tutorials\\Tutorial{}.txt", n + 1)).ok()?;
    let mut r = formats::xtx::TextReader::new(&data);
    let count = r.int().ok()?;
    let mut out = Vec::new();
    for _ in 0..count.max(0) {
        let bmp = r.string().ok()?;
        let wav = r.string().ok()?;
        out.push((bmp, wav));
    }
    (!out.is_empty()).then_some(out)
}

/// The length of a WAV narration in milliseconds (from its data size and byte rate); the menu waits this long when
/// no sound device plays it.
pub fn wav_ms(g: &GameDir, path: &str) -> Option<u64> {
    let d = g.read(path).ok()?;
    let w = formats::sound::parse_wav(&d).ok()?;
    let rate = u64::from(w.rate) * u64::from(w.channels) * u64::from(w.bits / 8);
    (rate > 0).then(|| w.data.len() as u64 * 1000 / rate)
}

/// One saved game of `Saved Games\*.0<i>` (0x648C40: slots 1..12, the first file of each).
#[derive(Clone, Debug)]
pub struct SaveEntry {
    pub slot: u32,
    /// The file name with its extension stripped.
    pub name: String,
    pub file: PathBuf,
    /// The file's write time (Unix seconds) for the date shown as "[%s] - %s".
    pub time: u64,
}

/// `FE_save_description` 0x6495F0: the first 0x28 bytes of the save's chunk 25 (the game set-up, game `+0x25A8`)
/// as "<game type>\nEconomy=<Weak|Normal|Strong>\nOpponents=<Passive|Normal|Aggressive|Random>"; the game type
/// the normal-length line or "Short game. The winner will be ..." with the blocks (`+4`), the assets (`+8`, as the
/// money text of 0x6A3C50) or the weeks (`+0xC`); economy `+0x14`, opponents `+0x15`. Empty when the file cannot be
/// read (the original's three read steps failing).
///
/// Run 82 j (Fan large city step 7): a save of a city other than 40 x 32 blocks (chunk 2's `+8` / `+0xC`, chunk id
/// 0x82 in the Fan V2 layout) gets a fourth line "City Size=Huge (80x64 blocks)" (or "WxH blocks"); every save of
/// the original's size reads as before.
pub fn save_description(path: &std::path::Path) -> String {
    let Some(chunks) = std::fs::read(path).ok().and_then(|d| formats::chunks::load_packed(&d).ok()) else {
        return String::new();
    };
    let size = chunks.iter().find(|c| c.id == 2 || c.id == formats::save::CHUNK2_V2).filter(|c| c.data.len() >= 0x10).map(|c| {
        let u = |o: usize| u32::from_le_bytes([c.data[o], c.data[o + 1], c.data[o + 2], c.data[o + 3]]);
        (u(8), u(0xC))
    });
    let Some(set) = chunks.into_iter().find(|c| c.id == 25).filter(|c| c.data.len() >= 0x28).map(|c| c.data) else {
        return String::new();
    };
    let u = |o: usize| u32::from_le_bytes([set[o], set[o + 1], set[o + 2], set[o + 3]]) as i32;
    // the exe's own sentences and lines (0x7B879C .. 0x7B88EC), the arguments in the original's places
    let kind = match set[0] {
        0 => formats::tables::ui_text::exe(0x7B879C).to_string(),
        1 => formats::tables::ui_text::fill(0x7B87B0, &u(4).to_string()),
        2 => formats::tables::ui_text::fill(0x7B87FC, &crate::setup::money(u(8))),
        3 => formats::tables::ui_text::fill(0x7B884C, &u(0xC).to_string()),
        // the original leaves its buffer as it was (stack garbage)
        _ => String::new(),
    };
    let economy = match set[0x14] {
        0 => formats::tables::ui_text::exe(0x7B88A0),
        1 => formats::tables::ui_text::exe(0x7B88A8),
        _ => formats::tables::ui_text::exe(0x7B88B0),
    };
    let opponents = match set[0x15] {
        0 => formats::tables::ui_text::exe(0x7B88C8),
        1 => formats::tables::ui_text::exe(0x7B88D0),
        2 => formats::tables::ui_text::exe(0x7B88D8),
        _ => formats::tables::ui_text::exe(0x7B88E4),
    };
    let city = match size {
        Some((40, 32)) | None => String::new(),
        Some((80, 64)) => "\nCity Size=Huge (80x64 blocks)".to_string(),
        Some((w, h)) => format!("\nCity Size={w}x{h} blocks"),
    };
    format!("{kind}\n{}\n{}{city}", formats::tables::ui_text::fill(0x7B88B9, economy), formats::tables::ui_text::fill(0x7B88EC, opponents))
}

/// 0x648C40: for slot i = 1..=12 the first file matching `Saved Games\*.0<i>` (so `.011` / `.012` are slots 11 /
/// 12, the weekly autosaves). Continue Previous Game takes the one found in slot 12 (`+0x1044`; the test at
/// 0x648EA0 is only the file's write time > 0, no comparison with another file, so any real file passes).
/// The original's `Saved Games` is the one its organiser writes to; the port writes to its own `Saved Games` in
/// the current folder (the install stays read-only, organiser/pages.rs `save_slot` / `autosave`), so a slot is
/// looked up there first, then in the install's (as the organiser's `slot_files`). Run 60 b (owner report R5):
/// before, only the install's folder was read, so the port's own saves (all 10 slots and the autosaves) were
/// missing from the Load Game page.
pub fn scan_saves(g: &GameDir) -> Vec<SaveEntry> {
    scan_saves_in(&[crate::session::user_data_path("Saved Games"), g.path("Saved Games")])
}

/// [`scan_saves`] over the folders `dirs` in order (a slot takes the first folder that has a file for it; a folder
/// named twice is read once).
pub fn scan_saves_in(dirs: &[PathBuf]) -> Vec<SaveEntry> {
    let mut seen = Vec::new();
    let folders: Vec<Vec<(String, PathBuf, u64)>> = dirs
        .iter()
        .filter(|d| {
            let c = d.canonicalize().unwrap_or_else(|_| d.to_path_buf());
            let new = !seen.contains(&c);
            seen.push(c);
            new
        })
        .map(|dir| {
            let mut files: Vec<(String, PathBuf, u64)> = std::fs::read_dir(dir)
                .map(|rd| {
                    rd.filter_map(|e| e.ok())
                        .filter(|e| e.path().is_file())
                        .map(|e| {
                            let t = e.metadata().and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |d| d.as_secs());
                            (e.file_name().to_string_lossy().into_owned(), e.path(), t)
                        })
                        .collect()
                })
                .unwrap_or_default();
            // _findfirst order on NTFS is by name (case-insensitive)
            files.sort_by_key(|f| f.0.to_ascii_lowercase());
            files
        })
        .collect();
    let mut out = Vec::new();
    for slot in 1..=12u32 {
        let ext = format!(".0{slot}");
        if let Some((n, p, t)) = folders.iter().find_map(|fs| fs.iter().find(|f| f.0.to_ascii_lowercase().ends_with(&ext))) {
            let name = n.rsplit_once('.').map_or(n.as_str(), |(a, _)| a).to_string();
            out.push(SaveEntry { slot, name, file: p.clone(), time: *t });
        }
    }
    out
}

/// A Unix time as the short date of `GetDateFormatA(0, DATE_SHORTDATE | LOCALE_NOUSEROVERRIDE)` (shown here as
/// dd/mm/yyyy; the real format follows the system locale).
pub fn short_date(t: u64) -> String {
    let days = (t / 86_400) as i64;
    // civil from days (H. Hinnant)
    let z = days + 719_468;
    let era = z.div_euclid(146_097);
    let doe = z - era * 146_097;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + i64::from(m <= 2);
    format!("{d:02}/{m:02}/{y}")
}

/// The list line "[%s] - %s" (date, name).
pub fn save_line(e: &SaveEntry) -> String {
    format!("[{}] - {}", short_date(e.time), e.name)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Act {
    NewGame,
    Continue,
    LoadPage,
    Multiplayer,
    Tutorial,
    HallOfFame,
    Credits,
    Exit,
    ChangeDetails,
    Options,
    Start,
    Cancel,
    /// Game type buttons of Game Options: Normal / Scenarios / Short Game.
    TypeNormal,
    TypeScenarios,
    TypeShort,
    Res(i32),
    /// The Fan edition's size button (run 71 b): chooses its size, or the next one.
    FanRes,
    /// Run 72 a, Fan edition only: the UI scale button (Auto / 1x / 2x / 3x).
    UiScale,
    Economy(u8),
    Opponents(u8),
    RestoreDefaults,
    Advanced,
    OptionsOk,
    /// Fan (run 81 f): Game Options' Rival Gangs button; on its page rival k's choice (0..=3, [`RIVAL_GAME`] = the
    /// game's Opponents), OK and Restore Defaults (Cancel is `Act::Cancel`).
    Rivals,
    Rival(u8, u8),
    /// Fan (run 82 j): Game Options' city size button (Original / Huge, owner answer Q1).
    CitySize,
    /// Fan (run 82 aa): Game Options' Gangs button; on its page the gang count n, the two "Hold the city" check
    /// boxes, OK and Restore Defaults (Cancel is `Act::Cancel`).
    FanGangs,
    GangCount(u8),
    HoldCity,
    HoldCityLoss,
    /// Fan (run 82 ah): the Gangs page's "Gang merger" check box.
    GangMerger,
    FanGangsOk,
    FanGangsRestore,
    RivalsOk,
    RivalsRestore,
    LoadSave,
    LoadScenario,
    NextBest,
    TopGangsters,
    HofClear,
    HofYes,
    HofNo,
    /// Change Details: sex button, face arrows, look arrows, gang colour, OK.
    Sex,
    Face(i32),
    Look(i32),
    Colour(u8),
    DetailsOk,
    /// Short Game: Power (3) / Wealth (2) / Territory (1), OK.
    Short(u8),
    ShortOk,
    /// Advanced Options: check box k, OK, Restore Defaults.
    Check(usize),
    AdvOk,
    AdvRestore,
    VideoDone,
    /// Tutorials page: Load Tutorial (`+0x1B68`), Overview (`+0x1B74`); Overview page: Previous / Next (`+0x1BD0` /
    /// `+0x1BD8`; its Cancel `+0x1BD4` is `Act::Cancel`).
    LoadTutorial,
    Overview,
    Previous,
    Next,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Look {
    /// 0x6441D0: bevel, face sprite `+0x40`, disabled face `+0x44`, centred text.
    Text,
    /// 0x643EE0: the same bevelled button with a face sprite `+0x40` and no disabled face (`+0x44` = -1).
    Sprite,
    /// 0x643BD0: a colour face `+0x10` (`COLORREF` turned into 0xRRGGBB), `+0x40` = `+0x44` = -1.
    Swatch(u32),
}

struct Button {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    text: &'static str,
    face: usize,
    disabled_face: usize,
    enabled: bool,
    act: Act,
    look: Look,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Align {
    Centre,
    Left,
}

struct Label {
    x: i32,
    y: i32,
    w: i32,
    text: String,
    ink: u32,
    align: Align,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Field {
    First,
    Nick,
    Last,
    /// A read-only number of a scrollbar.
    Value(Bar),
}

struct Edit {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    field: Field,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Bar {
    Money,
    Hoods,
    Businesses,
    Power,
    Wealth,
    Territory,
}

struct Scroll {
    x: i32,
    y: i32,
    w: i32,
    h: i32,
    bar: Bar,
    enabled: bool,
}

/// A sprite of `Menu Buttons.spr` (false) or `Flags.spr` (true) at a place (0x645FF0).
struct Pic {
    flags: bool,
    idx: usize,
    x: i32,
    y: i32,
}

/// A portrait (type byte, face bits, id; 0x5A30A0 + 0x645C30) at a place.
struct Face {
    x: i32,
    y: i32,
    face: (u8, u32, u32),
}

pub struct Menu {
    pub page: Page,
    /// The main page's version label (static at (10, 10), 0x80 x 0x2D; the exe's text), None on other pages.
    version: Option<&'static str>,
    bg: Option<bmp::Bmp>,
    /// The background's install-relative path (`--menu-rects`, tools/ui_measure.py).
    bg_path: String,
    rgb: [u32; 256],
    sprites: Vec<spr::Sprite>,
    flags: Vec<spr::Sprite>,
    buttons: Vec<Button>,
    labels: Vec<Label>,
    edits: Vec<Edit>,
    scrolls: Vec<Scroll>,
    pics: Vec<Pic>,
    faces: Vec<Face>,
    /// The list box of the page (Load Game / Scenarios): lines and the selection.
    list: Vec<String>,
    pub sel: Option<usize>,
    pressed: Option<usize>,
    /// The last [`Menu::press`] hit an owner-drawn button (the original's window system fires `Sound_click` 0x6ABA10
    /// on a button press, 0x74DF90): the front-end loop plays it.
    pub clicked: bool,
    /// The button with the keyboard focus (`ODS_FOCUS`: a button takes it at its press and keeps it, enabled or
    /// not, until another control takes it or the page is cleared).
    btn_focus: Option<usize>,
    /// The edit with the keyboard focus.
    focus: Option<usize>,
    /// A scrollbar thumb being dragged.
    drag: Option<usize>,
    /// Run 36 G3: the focused edit's caret and selection anchor (character indices; the selection is between them, as
    /// a Windows edit control's `EM_GETSEL`) and a selection drag with the left button held.
    caret: usize,
    anchor: usize,
    edit_drag: bool,
    /// Run 36 G3: the list box's top item (`LB_GETTOPINDEX`), its keyboard focus (focus rectangle on the selected
    /// item) and a drag of its scrollbar's thumb (the press's offset into the thumb).
    list_top: usize,
    list_focus: bool,
    list_drag: Option<i32>,
    pub saves: Vec<SaveEntry>,
    /// The Load Game page's description of the selected save (0x6495F0), made when the line is selected.
    save_desc: Option<String>,
    scenarios: Vec<(String, String)>,
    /// `Data\Tutorial.txt` (list `+0x103C`).
    pub tutorials: Vec<TutorialEntry>,
    /// The Overview slide show (page 0x12).
    pub overview: Overview,
    /// A narration to start (taken by the window loop, [`Menu::take_wav`]).
    wav_request: Option<String>,
    /// The game set-up (`+0xA50`), the copy Game Options' Cancel restores and Short Game's (`+0xEF4`).
    pub setup: Setup,
    setup_saved: Setup,
    /// Run 71 b: the Fan edition's screen choice of Game Options (edition.rs `FanScreen`, the fourth button right of
    /// the original three; `None` in the Legacy edition, whose page is the original's) and its copy for Cancel.
    pub fan: Option<crate::edition::FanScreen>,
    fan_saved: Option<crate::edition::FanScreen>,
    /// Runtime mode used by the remaining optional Game Options pages.
    pub edition: crate::edition::Edition,
    pub ui: Option<crate::edition::UiScale>,
    ui_saved: Option<crate::edition::UiScale>,
    short_saved: Setup,
    /// Fan (run 81 f, docs/fan_gang_difficulty.md): each rival gang's difficulty (`None`: the game's Opponents; rival
    /// k = the k-th gang slot after the player's), the copy Game Options' Cancel restores and the one of the Rival
    /// Gangs page; and whether Game Options offers the page (the Fan edition with `gang_difficulty` on).
    pub rivals: Vec<Option<u8>>,
    rivals_saved: Vec<Option<u8>>,
    rivals_page_saved: Vec<Option<u8>>,
    pub rivals_on: bool,
    /// Fan (run 82 j, docs/fan_large_city_step7.md): the new city's size, Huge (80 x 64 blocks) or Original (40 x 32;
    /// the default), and the copy Game Options' Cancel restores. Only the Fan edition shows and uses it.
    pub huge: bool,
    huge_saved: bool,
    /// Fan (run 82 aa, docs/fan_eight_gangs.md section 5): the new city's gang count (default 4 = the original),
    /// the "Hold the city" win and "A rival holds the city" loss options (both off by default), the copy Game
    /// Options' Cancel restores and the one of the Gangs page. Only the Fan edition shows and uses them.
    pub gangs: usize,
    pub hold_city: bool,
    pub hold_city_loss: bool,
    gangs_saved: (usize, bool, bool),
    gangs_page_saved: (usize, bool, bool),
    /// Fan (run 82 ah, docs/fan_gang_merger.md): the "Gang merger" option (on by default) and its copies for Game
    /// Options' and the Gangs page's Cancel. Only the Fan edition shows and uses it.
    pub gang_merger: bool,
    merger_saved: bool,
    merger_page_saved: bool,
    /// The leader record (`+0x9FC`) and its copy for Cancel (`+0xE98`).
    pub leader: Leader,
    leader_saved: Leader,
    /// Advanced Options: sound, CD, VSync, MMX, mouse reversal (0x902738..0x90273C) and the copy for Cancel. Kept in
    /// the registry as `SP_SOUND` .. `SP_MOUSE` (prefs.rs; the menu window loads and stores them): the sound toggle off
    /// = no sound device, "Enable CD" off = no music (read when the game window opens; the original at the next
    /// program start, App_init 0x729EF0); VSync, MMX and mouse reversal are only kept.
    pub advanced: [bool; 5],
    advanced_saved: [bool; 5],
    /// The Hall of Fame table and the entry shown in red (global 0x80CB94, the player's rank of the last game).
    pub hof: hof::Table,
    pub hof_rank: Option<usize>,
    /// The video of the Video page (`Video\Cut\<name>.smk`) and the page after it.
    video: (String, Page),
    /// Fan "Hold the city" (run 82 ac): the ending code 16 / 17 whose text the Video page shows (0: none), and
    /// whether the window has played its video and now waits on the text page.
    fan_ending: u8,
    fan_ending_text: bool,
    /// Run 35 J: the window plays the videos (video.rs; `--no-video` off: the Video page's stand-in then) and, at the
    /// program's start, the opening videos first (program states 3 / 4; not after a game: `--game-over` /
    /// `--no-intro` from gameover.rs).
    pub videos: bool,
    pub intro: bool,
    /// A note under the buttons (actions not in this version), drawn at y 0x1A4 (the old 0x1D8 was off the 480-high screen).
    pub note: String,
    /// Run 36 G2: the `Palette_fade_out` step the window runs before it hands over (0x63C090: Start Game `+0x1A48`
    /// and Exit `+0x1A0C` call `FE_clear_page` 0x646400 then `Palette_fade_out(10)` before they set the launch mode;
    /// Continue, Load Game, Load Scenario and the tutorials hand over without a fade).
    pub leave_fade: Option<u32>,
    g: GameDir,
}

/// The list box of Load Game / Scenarios: (0x40, 0x26, 0x200 x 0xB4).
const LIST: (i32, i32, i32, i32) = (0x40, 0x26, 0x200, 0xB4);
/// The line height of the Arial 10-pt statics (`DrawText` lines) and of the list box's items (the default item
/// height of a `LBS_NOTIFY` list box is the font's `tmHeight`): 16 with Windows GDI (run 36 G2,
/// `platform::gdifont`; the port had 14 for `Font.spr`).
const LINE_H: i32 = 16;
/// The list box's items fully shown: the box has no `LBS_NOINTEGRALHEIGHT`, so Windows shrinks its 0xB4 to a whole
/// number of items, 11 x 16 = 176 (`LISTBOX_UpdateSize`).
const LIST_VIS: usize = (LIST.3 / LINE_H) as usize;
/// `SM_CXVSCROLL` / `SM_CYVSCROLL` of Windows 9x / NT with the standard metrics (16).
const SB_W: i32 = 16;
/// The smallest scrollbar thumb (Windows: `SM_CYVTHUMB` / 2).
const SB_MIN_THUMB: i32 = 8;
/// The Windows standard (classic) colours the controls' default paint uses: `COLOR_HIGHLIGHT`,
/// `COLOR_HIGHLIGHTTEXT`, `COLOR_GRAYTEXT`, `COLOR_3DFACE`, `COLOR_3DHILIGHT`, `COLOR_3DSHADOW`, `COLOR_3DDKSHADOW`.
const SYS_HIGHLIGHT: u32 = 0x000080;
const SYS_HIGHLIGHTTEXT: u32 = 0xFFFFFF;
const SYS_GRAYTEXT: u32 = 0x808080;
const SYS_FACE: u32 = 0xC0C0C0;
const SYS_HILIGHT: u32 = 0xFFFFFF;
const SYS_SHADOW: u32 = 0x808080;
const SYS_DKSHADOW: u32 = 0x000000;
/// The tab stop of the text statics: the STATIC controls (0x644CE0, subclass 0x6427B0 sends `WM_SETFONT` with the
/// item's font on `WM_PAINT`, then the default paint, `DrawText` with `DT_EXPANDTABS`) expand a tab to the next multiple
/// of 8 x `tmAveCharWidth`. The Hall of Fame statics use font `+0x550` = `Font_create` 0x646C90("Arial", 100, 100, 0,
/// 1): lfHeight -(100 * 96 / 72 / 10 + 0.5) = -13, lfWidth = its own average width; Windows GDI gives 6 (run 36 G,
/// GetTextMetrics), so 48 pixels: "Score:", "Territory:", "Wealth:", "Hoods:" (38 / 51 / 45 / 41 pixels in that
/// font) all put their numbers at x + 144. Run 36 G2: the text itself is drawn with GDI Arial too ([`gdi_text`]).
const TAB: i32 = 48;

/// `GetNearestPaletteIndex`: the first entry with the least squared RGB distance.
fn nearest_index(pal: &[u32; 256], c: u32) -> usize {
    let ch = |v: u32, s: u32| ((v >> s) & 0xFF) as i32;
    let d = |p: u32| (0..3).map(|k| (ch(p, 8 * k) - ch(c, 8 * k)).pow(2)).sum::<i32>();
    (0..256).min_by_key(|&i| (d(pal[i]), i)).unwrap_or(0)
}

const BIG: (usize, usize) = (0, 15);
const MID: (usize, usize) = (9, 12);
const SMALL: (usize, usize) = (1, 11);

/// The gang colours of the Change Details buttons (0x63B5D0 `COLORREF`s 0x0000FF, 0x00FF00, 0xFF0000, 0x0196D7);
/// the chosen one is shown as 0xC8C8C8.
const GANG_COLOURS: [u32; 4] = [0xFF0000, 0x00FF00, 0x0000FF, 0xD79601];

/// Fan (run 81 f): the rival gangs of a single-player game (four gang slots, the player's and three rivals).
pub const RIVALS: usize = 3;
/// The Rival Gangs page's "Game" button: the rival follows the game's Opponents choice.
const RIVAL_GAME: u8 = 4;
static COLOUR_NAMES: std::sync::LazyLock<[&str; 4]> = std::sync::LazyLock::new(|| [formats::tables::ui_text::tip(161), formats::tables::ui_text::tip(162), formats::tables::ui_text::tip(163), "Gold Gang"]);
/// Fan (run 82 aa): the Game Options' Gangs button by the chosen count, and the count buttons' texts.
const GANG_LABELS: [&str; 9] = ["Gangs: 0", "Gangs: 1", "Gangs: 2", "Gangs: 3", "Gangs: 4", "Gangs: 5", "Gangs: 6", "Gangs: 7", "Gangs: 8"];
const COUNT_LABELS: [&str; 9] = ["0", "1", "2", "3", "4", "5", "6", "7", "8"];
/// The "Hold the city" threshold and weeks shown on the Gangs page (owner answer 2026-11-21: fixed 60 %, 4 week
/// ends; the rule itself is the simulation's).
const HOLD_CITY_PERCENT: u32 = 60;
const HOLD_CITY_WEEKS: u32 = 4;

/// The smallest gang count the new city builds (`NewGameSettings::gang_slots` clamps to it: 2 since run 82 ab, owner
/// answer 1).
pub fn min_gangs() -> usize {
    sim::new_city::build::NewGameSettings { gangs: 2, ..sim::new_city::build::NewGameSettings::single_player(0, 0) }.gang_slots()
}

impl Menu {
    pub fn new(g: &GameDir) -> Menu {
        let sprites = g.read("Graphics/Menu/Menu Buttons.spr").ok().and_then(|d| spr::parse(&d).ok()).unwrap_or_default();
        let flags = g.read("Graphics/Menu/Flags.spr").ok().and_then(|d| spr::parse(&d).ok()).unwrap_or_default();
        let tables = formats::tables::Tables::load(g).ok();
        let scenarios = tables.as_ref().map(|t| t.scenarios.iter().map(|e| (e.title.clone(), e.description.clone())).collect()).unwrap_or_default();
        let tutorials = tables
            .as_ref()
            .map(|t| t.tutorials.iter().map(|e| TutorialEntry { title: e.title.clone(), description: e.description.clone(), file: e.file.clone() }).collect())
            .unwrap_or_default();
        crate::portrait::init_menu(g);
        let mut m = Menu {
            page: Page::Main,
            bg: None,
            bg_path: String::new(),
            rgb: [0; 256],
            sprites,
            flags,
            buttons: Vec::new(),
            labels: Vec::new(),
            edits: Vec::new(),
            scrolls: Vec::new(),
            pics: Vec::new(),
            faces: Vec::new(),
            list: Vec::new(),
            sel: None,
            pressed: None,
            clicked: false,
        btn_focus: None,
            focus: None,
            drag: None,
            caret: 0,
            anchor: 0,
            edit_drag: false,
            list_top: 0,
            list_focus: false,
            list_drag: None,
            saves: scan_saves(g),
            save_desc: None,
            scenarios,
            tutorials,
            overview: Overview::default(),
            wav_request: None,
            // DEFAULT_* of the registry in the original; their first-run values here
            setup: Setup::default(),
            setup_saved: Setup::default(),
            fan: None,
            fan_saved: None,
            edition: crate::edition::Edition::Legacy,
            ui: None,
            ui_saved: None,
            short_saved: Setup::default(),
            rivals: vec![None; RIVALS],
            rivals_saved: vec![None; RIVALS],
            rivals_page_saved: vec![None; RIVALS],
            rivals_on: false,
            huge: false,
            huge_saved: false,
            gangs: sim::gang_slots::ORIGINAL_GANGS,
            hold_city: false,
            hold_city_loss: false,
            gangs_saved: (sim::gang_slots::ORIGINAL_GANGS, false, false),
            gangs_page_saved: (sim::gang_slots::ORIGINAL_GANGS, false, false),
            gang_merger: true,
            merger_saved: true,
            merger_page_saved: true,
            leader: Leader::default(),
            leader_saved: Leader::default(),
            advanced: [true, true, true, true, false],
            advanced_saved: [true, true, true, true, false],
            hof: hof::Table::load(g),
            hof_rank: None,
            video: (String::new(), Page::Main),
            fan_ending: 0,
            fan_ending_text: false,
            videos: true,
            intro: false,
            note: String::new(),
            leave_fade: None,
            g: GameDir::new(g.root.clone()),
            version: None,
        };
        m.open(Page::Main);
        m
    }

    /// The front end after a game (`MainMenu_init` with `+0x16D1`): the ending screen (codes 2..15), then page 1
    /// (Scenarios), 2 (Hall of Fame), 3 (Top Gangsters), 6 (Tutorials: a tutorial's stop in week 1 / 2, or its
    /// organiser "new city" button 0x7045F0) or the Main Menu (0, 4, others); `rank` = 0x80CB94, the player's entry
    /// shown in red.
    pub fn after_game(g: &GameDir, code: u8, page: u8, rank: Option<usize>) -> Menu {
        let mut m = Menu::new(g);
        m.hof_rank = rank;
        let next = match page {
            1 => Page::Scenarios,
            2 => Page::HallOfFame,
            3 => Page::TopGangsters,
            6 => Page::Tutorials,
            _ => Page::Main,
        };
        match crate::gameover::ending_name(code) {
            Some(name) => m.play(name, next),
            // Fan "Hold the city" endings 16 / 17 (run 82 ac): their own text on the video page
            None => match crate::gameover::fan_ending(code) {
                Some(e) => {
                    m.fan_ending = code;
                    m.play(e.video, next);
                }
                None => m.open(next),
            },
        }
        m
    }

    /// `--menu-rects` (with `--menu-png`): the page's background path and the boxes it draws over it, one per line
    /// (`bg <install-relative path>` then `rect x y w h <kind>`), for `tools/ui_measure.py`, which compares the
    /// picture with the install's bitmap outside these boxes. Each box is the pixels the control can draw on: a
    /// button's box covers the pressed / disabled face, which `FE_draw_button` 0x642E40 draws two pixels further in
    /// (so up to w + 1 past its left edge).
    pub fn dump_rects(&self) {
        println!("page {:?}", self.page);
        println!("bg {}", self.bg_path);
        for b in &self.buttons {
            println!("rect {} {} {} {} button {:?}", b.x - 1, b.y - 1, b.w + 3, b.h + 3, b.act);
        }
        for l in &self.labels {
            let h = LINE_H * wrap(&l.text, l.w).len().max(1) as i32;
            println!("rect {} {} {} {} label", l.x - 1, l.y - 1, l.w + 2, h + 2);
        }
        for e in &self.edits {
            println!("rect {} {} {} {} edit", e.x - 1, e.y - 1, e.w + 2, e.h + 2);
        }
        for s in &self.scrolls {
            println!("rect {} {} {} {} scroll", s.x - 1, s.y - 1, s.w + 2, s.h + 2);
        }
        if matches!(self.page, Page::Load | Page::Scenarios | Page::Tutorials) {
            // the list box (`render_list`: LIST at (0x40, 0x26), 0x200 wide, whole items of LINE_H)
            println!("rect {} {} {} {} list", LIST.0 - 1, LIST.1 - 1, LIST.2 + 2, LIST_VIS as i32 * LINE_H + 2);
        }
        for p in &self.pics {
            let set = if p.flags { &self.flags } else { &self.sprites };
            let (x, y, w, h) = set.get(p.idx).map_or((p.x, p.y, 0, 0), |s| {
                (p.x + i32::from(s.x), p.y + i32::from(s.y), i32::from(s.w), i32::from(s.h))
            });
            println!("rect {} {} {} {} pic", x - 1, y - 1, w + 2, h + 2);
        }
        if !self.faces.is_empty() {
            // a face picture is built from Heads.dat, not from the page bitmap: its 80 x 80 box (portrait::SIZE)
            for fc in &self.faces {
                println!("rect {} {} {} {} face", fc.x - 1, fc.y - 1, 82, 82);
            }
        }
        if let Some(v) = self.version {
            // the version static (0x80 x 0x2D at (10, 10), mainmenu.rs render)
            let _ = v;
            println!("rect 9 9 130 47 version");
        }
        if !self.note.is_empty() {
            println!("rect -1 419 642 34 note");
        }
    }

    fn play(&mut self, name: &str, next: Page) {
        self.video = (name.to_string(), next);
        self.open(Page::Video);
    }

    fn background(&mut self, file: &str) {
        self.background_path(&format!("Graphics/Menu/{file}"));
    }

    /// `FE_set_background` 0x6352F0: a 640x480 bitmap of the install and its palette.
    fn background_path(&mut self, path: &str) {
        self.bg_path = path.to_string();
        self.bg = self.g.read(path).ok().and_then(|d| bmp::parse(&d).ok());
        if let Some(b) = &self.bg {
            for (i, c) in b.palette.0.iter().enumerate().take(256) {
                self.rgb[i] = (u32::from(c.r) << 16) | (u32::from(c.g) << 8) | u32::from(c.b);
            }
        }
    }

    fn button(&mut self, x: i32, y: i32, w: i32, h: i32, text: &'static str, faces: (usize, usize), act: Act) {
        self.buttons.push(Button { x, y, w, h, text, face: faces.0, disabled_face: faces.1, enabled: true, act, look: Look::Text });
    }

    fn sprite_button(&mut self, x: i32, y: i32, w: i32, h: i32, face: usize, act: Act) {
        self.buttons.push(Button { x, y, w, h, text: "", face, disabled_face: face, enabled: true, act, look: Look::Sprite });
    }

    fn label(&mut self, x: i32, y: i32, w: i32, text: &str) {
        self.label_ink(x, y, w, text, 0xFFFFFF);
    }

    fn label_ink(&mut self, x: i32, y: i32, w: i32, text: &str, ink: u32) {
        self.labels.push(Label { x, y, w, text: text.to_string(), ink, align: Align::Centre });
    }

    fn text_static(&mut self, x: i32, y: i32, w: i32, text: &str) {
        self.labels.push(Label { x, y, w, text: text.to_string(), ink: 0xFFFFFF, align: Align::Left });
    }

    fn enable(&mut self, act: Act, on: bool) {
        for b in self.buttons.iter_mut().filter(|b| b.act == act) {
            b.enabled = on;
        }
    }

    /// `FE_clear_page` 0x646400 + the page function.
    pub fn open(&mut self, page: Page) {
        self.page = page;
        self.version = None;
        self.buttons.clear();
        self.labels.clear();
        self.edits.clear();
        self.scrolls.clear();
        self.pics.clear();
        self.faces.clear();
        self.list.clear();
        self.sel = None;
        self.pressed = None;
        self.btn_focus = None;
        self.focus = None;
        self.drag = None;
        self.caret = 0;
        self.anchor = 0;
        self.edit_drag = false;
        self.list_top = 0;
        self.list_focus = false;
        self.list_drag = None;
        self.wav_request = None;
        self.overview.playing = false;
        match page {
            Page::Main => {
                self.background("Main Menu.bmp");
                // The button labels and the version label are the exe's own strings (`MainMenu_init` 0x634B20's
                // page 0 code: [`main_texts`]); the generic words are the fallback when the exe is not the expected
                // build.
                let texts = main_texts(&self.g);
                let acts = [Act::NewGame, Act::Continue, Act::LoadPage, Act::Multiplayer, Act::Tutorial, Act::HallOfFame, Act::Credits, Act::Exit];
                let generic = [formats::tables::ui_text::exe(0x7B4174), formats::tables::ui_text::exe(0x7B4180), formats::tables::ui_text::exe(0x7B4198), formats::tables::ui_text::exe(0x7B41A4), formats::tables::ui_text::exe(0x7B41B8), formats::tables::ui_text::exe(0x7B41C4), "Credits", "Exit"];
                self.version = texts.map(|t| t.version);
                for (i, a) in acts.into_iter().enumerate() {
                    let t = texts.map_or(generic[i], |t| t.items[i]);
                    self.button(0xE0, 0x57 + 0x28 * i as i32, 0xC0, 0x18, t, BIG, a);
                }
                // +0x102C (an autosave of slot 12) / +0x1028 (any save)
                let cont = self.continue_save().is_some();
                let any = !self.saves.is_empty();
                self.enable(Act::Continue, cont);
                self.enable(Act::LoadPage, any);
            }
            Page::HallOfFame | Page::TopGangsters => self.open_hof(page),
            Page::NewGame => {
                self.background("New Game Menu.bmp");
                self.label(0xDC, 0x14, 200, formats::tables::ui_text::exe(0x7B458C));
                self.button(0x100, 0x90, 0x80, 0x18, formats::tables::ui_text::exe(0x7B4598), MID, Act::ChangeDetails);
                self.button(0x100, 0x150, 0x80, 0x18, formats::tables::ui_text::exe(0x7B45A8), MID, Act::Options);
                self.button(0x40, 0x1B8, 0x80, 0x18, formats::tables::ui_text::exe(0x7B45B8), MID, Act::Start);
                self.button(0x1C0, 0x1B8, 0x80, 0x18, "Cancel", MID, Act::Cancel);
                // 0x63A7F0(0x120, 0x28): the leader; 0x63A950(0xF0, 0x28, 1): the flags of the colour's second set
                self.leader_pics(0x28, 1);
                let name = self.leader.full_name();
                self.label(0xB4, 0x70, 0x118, &name);
                // Setup_describe 0x63AC90 at (0x40, 200)
                let s = self.summary();
                self.text_static(0x40, 200, 0x200, &s);
            }
            Page::ChangeDetails => {
                self.background("Change Details.bmp");
                self.label(0x7C, 6, 0x188, formats::tables::ui_text::exe(0x7B458C));
                self.label(0x7C, 0xD4, 0x188, formats::tables::ui_text::exe(0x7B45FC));
                self.label(0x7C, 0xFC, 0x188, formats::tables::ui_text::exe(0x7B4608));
                self.label(0x7C, 0x126, 0x188, formats::tables::ui_text::exe(0x7B4614));
                self.label(0x7C, 0x158, 0x188, formats::tables::ui_text::exe(0x7B4620));
                self.sprite_button(0x110, 100, 0x60, 0x20, if self.leader.female { 4 } else { 3 }, Act::Sex);
                self.sprite_button(0x110, 0x84, 0x20, 0x20, 5, Act::Face(-1));
                self.sprite_button(0x150, 0x84, 0x20, 0x20, 6, Act::Face(1));
                self.sprite_button(0x110, 0xA4, 0x20, 0x20, 5, Act::Look(-1));
                self.sprite_button(0x150, 0xA4, 0x20, 0x20, 6, Act::Look(1));
                self.button(0x40, 0x1A0, 0x80, 0x18, "OK", MID, Act::DetailsOk);
                self.button(0x1C0, 0x1A0, 0x80, 0x18, "Cancel", MID, Act::Cancel);
                self.pics.push(Pic { flags: false, idx: 8, x: 0x130, y: 0x84 });
                self.pics.push(Pic { flags: false, idx: 7, x: 0x130, y: 0xA4 });
                for (y, field) in [(0xE4, Field::First), (0x10E, Field::Nick), (0x138, Field::Last)] {
                    self.edits.push(Edit { x: 0x110, y, w: 0x60, h: 0x10, field });
                }
                // 0x63B5D0(0xFF): the four colour buttons
                for (i, c) in GANG_COLOURS.into_iter().enumerate() {
                    let c = if usize::from(self.leader.colour) == i { 0xC8C8C8 } else { c };
                    self.buttons.push(Button { x: 0x100 + 0x20 * i as i32, y: 0x16D, w: 0x20, h: 0x20, text: "", face: 0, disabled_face: 0, enabled: true, act: Act::Colour(i as u8), look: Look::Swatch(c) });
                }
                self.leader_pics(0x1C, 0);
            }
            Page::Options => {
                self.background("Game Options.bmp");
                self.label(0x7C, 0x14, 0x188, formats::tables::ui_text::exe(0x7B45A8));
                self.label(0x20, 0xDE, 0x10C, formats::tables::ui_text::exe(0x7B47E4));
                self.label(0x20, 0x108, 0x10C, "Economy");
                self.label(0x20, 0x132, 0x10C, formats::tables::ui_text::exe(0x7B4800));
                self.label(0x186, 0xDE, 200, "Money");
                self.label(0x186, 0x108, 200, "Hoods");
                self.label(0x186, 0x132, 200, formats::tables::ui_text::exe(0x7B481C));
                self.button(0x40, 0x2E, 0x80, 0x18, "Normal", MID, Act::TypeNormal);
                self.button(0x100, 0x2E, 0x80, 0x18, "Scenarios", MID, Act::TypeScenarios);
                self.button(0x1C0, 0x2E, 0x80, 0x18, formats::tables::ui_text::exe(0x7B483C), MID, Act::TypeShort);
                for (x, t, r) in [(0x42, "640x480", 640), (0x86, "800x600", 800), (0xCA, "1024x768", 1024)] {
                    self.button(x, 0xF0, 0x40, 0x10, t, SMALL, Act::Res(r));
                }
                // the Fan edition's fourth size button, one step (0x44) right of the original three, wider for "1920x1080"
                // (run 71 b)
                if let Some(fs) = self.fan_on() {
                    self.button(0x10E, 0xF0, 0x50, 0x10, fs.label(), SMALL, Act::FanRes);
                }
                if let Some(u) = self.ui_on() {
                    self.button(0x1C0, 0x18A, 0x80, 0x18, u.label(), MID, Act::UiScale);
                }
                // run 81 f: the Fan edition's Rival Gangs page, in the middle of that row (under Restore Defaults)
                if self.rivals_shown() {
                    self.button(0x100, 0x18A, 0x80, 0x18, "Rival Gangs", MID, Act::Rivals);
                }
                // run 82 j: the Fan edition's city size, left of Restore Defaults (a free place on the original page)
                if self.edition == crate::edition::Edition::Fan {
                    self.button(0x40, 0x164, 0x80, 0x18, self.city_label(), MID, Act::CitySize);
                    // run 82 aa: the Fan edition's Gangs page, right of Restore Defaults (a free place on the page)
                    self.button(0x1C0, 0x164, 0x80, 0x18, GANG_LABELS[self.gangs.min(8)], MID, Act::FanGangs);
                }
                for (i, (x, t)) in [(0x42, "Weak"), (0x86, "Normal"), (0xCA, "Strong")].into_iter().enumerate() {
                    self.button(x, 0x11A, 0x40, 0x10, t, SMALL, Act::Economy(i as u8));
                }
                for (i, (x, t)) in [(0x20, "Passive"), (100, "Normal"), (0xA8, formats::tables::ui_text::exe(0x7B488C)), (0xEC, "Random")].into_iter().enumerate() {
                    self.button(x, 0x144, 0x40, 0x10, t, SMALL, Act::Opponents(i as u8));
                }
                self.button(0x100, 0x164, 0x80, 0x18, formats::tables::ui_text::exe(0x7B48A0), MID, Act::RestoreDefaults);
                self.button(0x100, 0x1B8, 0x80, 0x18, formats::tables::ui_text::exe(0x7B48B4), MID, Act::Advanced);
                self.button(0x40, 0x1B8, 0x80, 0x18, "OK", MID, Act::OptionsOk);
                self.button(0x1C0, 0x1B8, 0x80, 0x18, "Cancel", MID, Act::Cancel);
                for (y, bar) in [(0xF0, Bar::Money), (0x11A, Bar::Hoods), (0x144, Bar::Businesses)] {
                    self.scrolls.push(Scroll { x: 0x186, y, w: 0x80, h: 0x10, bar, enabled: true });
                    self.edits.push(Edit { x: 0x20D, y, w: 0x40, h: 0x10, field: Field::Value(bar) });
                }
                self.sync_options();
            }
            Page::Scenarios => {
                self.background("Scenarios.bmp");
                self.label(0x7C, 0x14, 0x188, "Scenarios");
                self.button(0x40, 0x1B8, 0x80, 0x18, formats::tables::ui_text::exe(0x7B4A7C), MID, Act::LoadScenario);
                self.button(0x1C0, 0x1B8, 0x80, 0x18, "Cancel", MID, Act::Cancel);
                self.enable(Act::LoadScenario, false);
                self.list = self.scenarios.iter().map(|s| s.0.clone()).collect();
            }
            Page::ShortGame => {
                self.background("Short Game.bmp");
                self.label(0x7C, 0x14, 0x188, formats::tables::ui_text::exe(0x7B4AF4));
                self.button(0x100, 0x3E, 0x80, 0x18, "Power", MID, Act::Short(3));
                self.button(0x100, 0xA9, 0x80, 0x18, "Wealth", MID, Act::Short(2));
                self.button(0x100, 0x114, 0x80, 0x18, formats::tables::ui_text::exe(0x7B4B10), MID, Act::Short(1));
                self.button(0x40, 0x1B8, 0x80, 0x18, "OK", MID, Act::ShortOk);
                self.button(0x1C0, 0x1B8, 0x80, 0x18, "Cancel", MID, Act::Cancel);
                for (y, bar) in [(0x5E, Bar::Power), (0xC9, Bar::Wealth), (0x134, Bar::Territory)] {
                    self.scrolls.push(Scroll { x: 0x9C, y, w: 0x100, h: 0x10, bar, enabled: true });
                    self.edits.push(Edit { x: 0x1A4, y, w: 0x40, h: 0x10, field: Field::Value(bar) });
                }
                self.sync_short();
            }
            Page::Advanced => {
                self.background("Advanced Options.bmp");
                self.label(0x7C, 0x14, 0x188, formats::tables::ui_text::exe(0x7B48B4));
                let texts = main_texts(&self.g).and_then(|t| t.advanced).unwrap_or([""; 5]);
                // check boxes: faces 13 (on) / 14 (off), 0x643EE0 sized (width of face 13 (0x6A08C0) + 3, height of
                // face 14 (0x6A08D0) + 3): the sprite record's +0 / +2 (29 x 29 -> 32 x 32)
                let cw = self.sprites.get(13).map_or(16, |s| i32::from(s.w) + 3);
                let ch = self.sprites.get(14).map_or(16, |s| i32::from(s.h) + 3);
                for (k, t) in texts.into_iter().enumerate() {
                    let y = 0x47 + 0x38 * k as i32;
                    self.text_static(0x100, y, 200, t);
                    let face = if self.advanced[k] { 13 } else { 14 };
                    self.sprite_button(0xD0, y, cw, ch, face, Act::Check(k));
                }
                self.button(0x40, 0x1B8, 0x80, 0x18, "OK", MID, Act::AdvOk);
                self.button(0x100, 0x1B8, 0x80, 0x18, formats::tables::ui_text::exe(0x7B48A0), MID, Act::AdvRestore);
                self.button(0x1C0, 0x1B8, 0x80, 0x18, "Cancel", MID, Act::Cancel);
            }
            Page::Rivals => self.open_rivals(),
            Page::FanGangs => self.open_fan_gangs(),
            Page::Load => {
                self.background("Load Game.bmp");
                self.label(0x7C, 0x14, 0x188, formats::tables::ui_text::exe(0x7B4198));
                self.button(0x40, 0x1B8, 0x80, 0x18, formats::tables::ui_text::exe(0x7B4198), MID, Act::LoadSave);
                self.button(0x1C0, 0x1B8, 0x80, 0x18, "Cancel", MID, Act::Cancel);
                self.enable(Act::LoadSave, false);
                self.list = self.saves.iter().map(save_line).collect();
            }
            Page::Tutorials => {
                // 0x639D00: `Tutorial.bmp`, the title, Load Tutorial (disabled until a line is picked), Cancel, the
                // list box (0x40, 0x26, 0x200 x 0xB4) of the titles, Overview
                self.background("Tutorial.bmp");
                self.label(0x7C, 0x14, 0x188, "Tutorials");
                self.button(0x40, 0x1B8, 0x80, 0x18, formats::tables::ui_text::exe(0x7B5038), MID, Act::LoadTutorial);
                self.enable(Act::LoadTutorial, false);
                self.button(0x1C0, 0x1B8, 0x80, 0x18, "Cancel", MID, Act::Cancel);
                self.button(0x100, 0x1B8, 0x80, 0x18, formats::tables::ui_text::exe(0x7B5050), MID, Act::Overview);
                self.list = self.tutorials.iter().map(|t| t.title.clone()).collect();
            }
            Page::Overview => {
                // the slide's picture; the buttons come when its narration has ended (`narration_done`)
                let ov = &self.overview;
                if let Some((bmp, wav)) = ov.slides.get(ov.idx).cloned() {
                    self.background_path(&bmp);
                    self.wav_request = Some(wav);
                    self.overview.playing = true;
                }
            }
            Page::Video => {
                // the videos run full screen on black (0x6B80A0 player, state 12 / 0x649BB0)
                self.bg = None;
                self.bg_path.clear();
                self.rgb = [0; 256];
                let name = self.video.0.clone();
                if let Some(e) = crate::gameover::fan_ending(self.fan_ending) {
                    // Fan "Hold the city" (run 82 ac): the ending's title and text above the reused video's line
                    self.label(0, 0x90, 640, e.title);
                    self.label(0, 0xB0, 640, &e.text[0]);
                    self.label(0, 0xC0, 640, &e.text[1]);
                    self.label(0, 0xF0, 640, &format!("(Video\\Cut\\{name}.smk is not played in this version)"));
                    self.label(0, 0x110, 640, "Click or press a key to go on.");
                    return;
                }
                self.label(0, 0xD0, 640, &name);
                self.label(0, 0xF0, 640, &format!("(Video\\Cut\\{name}.smk is not played in this version)"));
                self.label(0, 0x110, 640, "Click or press a key to go on.");
            }
        }
    }

    /// The leader's portrait at (0x120, y) and the two flags of `Flags.spr` (colour + 4 set) x 2 (+1) at (0xF0, y)
    /// and (0x160, y) (0x63A7F0 / 0x63A950).
    fn leader_pics(&mut self, y: i32, set: usize) {
        let base = (usize::from(self.leader.colour) + set * 4) * 2;
        self.pics.push(Pic { flags: true, idx: base, x: 0xF0, y });
        self.pics.push(Pic { flags: true, idx: base + 1, x: 0x160, y });
        self.faces.push(Face { x: 0x120, y, face: (0x1E, self.leader.face_bits, 0) });
    }

    /// Pages 2 / 3 (0x635960 / 0x636080): the three best entries over `Hall Of Fame1.bmp`, the other eight over
    /// `Hall Of Fame2.bmp`; the player's rank of the last game is red.
    fn open_hof(&mut self, page: Page) {
        let first = page == Page::HallOfFame;
        self.background(if first { "Hall Of Fame1.bmp" } else { "Hall Of Fame2.bmp" });
        self.label(200, if first { 0x14 } else { 10 }, 0xF0, formats::tables::ui_text::exe(0x7B41C4));
        self.button(0x30, 0x1B8, 0x80, 0x18, if first { formats::tables::ui_text::exe(0x7B4448) } else { formats::tables::ui_text::exe(0x7B4534) }, MID, if first { Act::NextBest } else { Act::TopGangsters });
        self.button(0x100, 0x1B8, 0x80, 0x18, "Clear", MID, Act::HofClear);
        self.button(0x1D0, 0x1B8, 0x80, 0x18, "Exit", MID, Act::Cancel);
        let all_default = self.hof.all_default();
        self.enable(Act::HofClear, !all_default);
        let rank = self.hof_rank;
        let ink = |k: usize| if rank == Some(k) { 0xFF0000 } else { 0xFFFFFF };
        let entries: Vec<hof::Entry> = self.hof.entries.clone();
        if first {
            // (portrait, names x / y, stats static x / y)
            let place = [((0x120, 0x28), (0x100, 0x68), (0xD0, 0x96)), ((0x80, 0xE0), (0x60, 0x120), (0x2D, 0x14E)), ((0x1C0, 0xE0), (0x1A0, 0x120), (0x170, 0x14E))];
            for (k, ((px, py), (nx, ny), (sx, sy))) in place.into_iter().enumerate() {
                let Some(e) = entries.get(k) else { continue };
                self.faces.push(Face { x: px, y: py, face: e.face() });
                self.label_ink(nx, ny, 0x80, &e.first(), ink(k));
                self.label_ink(nx, ny + 0xF, 0x80, &format!("\"{}\"", e.nick()), ink(k));
                self.label_ink(nx, ny + 0x1E, 0x80, &e.last(), ink(k));
                let mut stats = format!("Score:\t\t\t{}\nTerritory:\t\t{}\nWealth:\t\t\t{}\nHoods:\t\t\t{}\n", e.score(), e.blocks(), money(e.worth()), e.people());
                // Fan (run 82 j, owner answer Q3): an entry of a large city says its size under the raw numbers
                if let Some(c) = e.city_name().filter(|_| self.edition == crate::edition::Edition::Fan) {
                    stats.push_str(&format!("City:\t\t\t{c}\n"));
                }
                self.text_static(sx, sy, 0xF4, &stats);
            }
        } else {
            for k in 3..11 {
                let Some(e) = entries.get(k) else { continue };
                let (col, row) = ((k - 3) % 2, (k - 3) / 2);
                let (px, nx) = if col == 0 { (0x18, 0x58) } else { (0x148, 0x188) };
                let y = 0x24 + 0x60 * row as i32;
                self.faces.push(Face { x: px, y, face: e.face() });
                self.label_ink(nx, y + 1, 0xA0, &e.first(), ink(k));
                self.label_ink(nx, y + 0x10, 0xA0, &format!("\"{}\"", e.nick()), ink(k));
                self.label_ink(nx, y + 0x1F, 0xA0, &e.last(), ink(k));
                // Fan (run 82 j): "(Huge)" after the score of a large city's entry
                let size = e.city_name().filter(|_| self.edition == crate::edition::Edition::Fan).map_or(String::new(), |c| format!("  ({c} city)"));
                self.label(nx, y + 0x2E, 0xA0, &format!("Score: {}{size}", e.score()));
            }
        }
    }

    /// `Setup_describe` 0x63AC90's text; in the Fan edition with one of its sizes chosen, that size as the "Screen
    /// Resolution" (run 71 b).
    fn summary(&self) -> String {
        let s = self.setup.summary();
        // run 82 j: a Huge city (Original: the original's text)
        let s = if self.huge_shown() { format!("{s}\nCity Size=Huge (80x64 blocks)") } else { s };
        // run 82 aa: the Fan gang count and Hold the city options (4 gangs, both off: the original's text)
        let s = if self.fan_gangs_shown() && self.gangs != sim::gang_slots::ORIGINAL_GANGS { format!("{s}\nGangs={}", self.gangs) } else { s };
        let s = match (self.fan_gangs_shown(), self.hold_city, self.hold_city_loss) {
            (true, true, true) => format!("{s}\nHold the City=Win and Loss"),
            (true, true, false) => format!("{s}\nHold the City=Win"),
            (true, false, true) => format!("{s}\nHold the City=Loss"),
            _ => s,
        };
        // run 82 ah: the Gang merger option when it is off (on, the default: the text as before)
        let s = if self.fan_gangs_shown() && !self.gang_merger { format!("{s}\nGang Merger=Off") } else { s };
        // run 81 f: the rivals with their own difficulty (none: the original's text)
        let s = match self.rivals_text() {
            Some(r) => format!("{s}\nRival Gangs={r}"),
            None => s,
        };
        match self.fan_on() {
            Some(f) if f.on => s
                .lines()
                .map(|l| match formats::tables::ui_text::exe(0x7B5CDA).split_once("%s") {
                    Some((head, _)) if !head.is_empty() && l.starts_with(head) => format!("{head}{}", f.label()),
                    _ => l.to_string(),
                })
                .collect::<Vec<_>>()
                .join("\n"),
            _ => s,
        }
    }

    /// The screen size the launch asks for (a `--res` value): the Fan edition's size when one is chosen, else the
    /// original three's 640 / 800 / 1024.
    pub fn res_choice(&self) -> String {
        match self.fan_on() {
            Some(f) if f.on => f.res().to_string(),
            _ => self.setup.res.to_string(),
        }
    }

    /// The Fan edition's size choice, when its button shows (the Fan edition; a Fan build in Legacy mode keeps the
    /// choice for later but shows the original page).
    pub fn fan_on(&self) -> Option<crate::edition::FanScreen> {
        self.fan.filter(|_| self.edition == crate::edition::Edition::Fan)
    }

    /// Fan (run 82 j): a Huge city is chosen and the edition is the Fan edition (the one that offers it).
    pub fn huge_shown(&self) -> bool {
        self.huge && self.edition == crate::edition::Edition::Fan
    }

    /// The city size button's text.
    fn city_label(&self) -> &'static str {
        if self.huge {
            "City: Huge"
        } else {
            "City: Original"
        }
    }

    /// Fan (run 82 aa): Game Options shows the Gangs button (the Fan edition).
    pub fn fan_gangs_shown(&self) -> bool {
        self.edition == crate::edition::Edition::Fan
    }

    /// The gang count of a new game: the chosen one in the Fan edition, else the original's 4.
    pub fn gang_count(&self) -> usize {
        if self.fan_gangs_shown() {
            self.gangs.clamp(min_gangs(), sim::gang_slots::MAX_GANGS)
        } else {
            sim::gang_slots::ORIGINAL_GANGS
        }
    }

    /// The Rival Gangs list as long as the rivals of the chosen gang count (the player's gang and n - 1 rivals);
    /// a rival past the list keeps the game's Opponents.
    fn fit_rivals(&mut self) {
        let n = self.gang_count().saturating_sub(1).max(1);
        self.rivals.resize(n, None);
    }

    /// The Gangs page (Fan, run 82 aa), on the Game Options background: the title, a line of help in the summary
    /// frame, the gang count buttons 2..8 (the chosen one disabled, as the Opponents buttons; counts the new city
    /// cannot build yet disabled too), the two check boxes of the "Hold the city" win and the "A rival holds the
    /// city" loss (faces 13 / 14, as Advanced Options), then OK / Restore Defaults / Cancel.
    fn open_fan_gangs(&mut self) {
        self.background("Game Options.bmp");
        self.label(0x7C, 0x14, 0x188, "Gangs");
        self.text_static(
            0x40,
            0x4E,
            0x200,
            &format!(
                "The number of gangs in a new city (4 is the original game). Hold the City: controlling {}% of the city's business buildings at {} week ends in a row wins the game; the second option makes a rival who does it win instead. Gang merger: a bankrupt computer gang is taken over by the strongest gang that pays its value.",
                HOLD_CITY_PERCENT, HOLD_CITY_WEEKS
            ),
        );
        self.label(0x20, 0xE0, 0x90, "Number of Gangs");
        let min = min_gangs();
        for n in 2..=sim::gang_slots::MAX_GANGS {
            let x = 0xC0 + 0x2C * (n as i32 - 2);
            self.button(x, 0xE4, 0x28, 0x10, COUNT_LABELS[n], SMALL, Act::GangCount(n as u8));
            let on = n != self.gangs && n >= min;
            self.enable(Act::GangCount(n as u8), on);
        }
        let cw = self.sprites.get(13).map_or(16, |s| i32::from(s.w) + 3);
        let ch = self.sprites.get(14).map_or(16, |s| i32::from(s.h) + 3);
        for (k, (t, on, act)) in [
            ("Hold the City: you win", self.hold_city, Act::HoldCity),
            ("A rival holds the City: you lose", self.hold_city_loss, Act::HoldCityLoss),
            ("Gang merger: a bankrupt gang joins the strongest gang that pays", self.gang_merger, Act::GangMerger),
        ]
        .into_iter()
        .enumerate()
        {
            let y = 0x112 + 0x30 * k as i32;
            self.text_static(0x100, y + 8, 0x160, t);
            self.sprite_button(0xD0, y, cw, ch, if on { 13 } else { 14 }, act);
        }
        self.button(0x40, 0x1B8, 0x80, 0x18, "OK", MID, Act::FanGangsOk);
        self.button(0x100, 0x1B8, 0x80, 0x18, formats::tables::ui_text::exe(0x7B48A0), MID, Act::FanGangsRestore);
        self.button(0x1C0, 0x1B8, 0x80, 0x18, "Cancel", MID, Act::Cancel);
        if matches!(self.btn_focus.and_then(|i| self.buttons.get(i)).map(|b| b.act), Some(Act::GangCount(_))) {
            self.btn_focus = None;
        }
    }

    /// Fan (run 81 f): Game Options shows the Rival Gangs button (the Fan edition with the rule on).
    pub fn rivals_shown(&self) -> bool {
        self.rivals_on && self.edition == crate::edition::Edition::Fan
    }

    /// The name of rival `k`: its gang colour (0x46B7C0 gives the rivals the colours other than the leader's, in
    /// ascending order), "Rival Gang n" past the four colours.
    pub fn rival_name(&self, k: usize) -> String {
        let others: Vec<usize> = (0..4).filter(|&c| c != usize::from(self.leader.colour)).collect();
        // Fan, more than four gangs (run 82 aa): rivals 4.. are gangs 4..7, colours 4..7 (purple, orange, cyan, white)
        match others.get(k) {
            Some(&c) => COLOUR_NAMES[c].to_string(),
            None if self.gang_count() > sim::gang_slots::ORIGINAL_GANGS && k + 1 < self.gang_count() => {
                format!("{} Gang", crate::gang_colour::NAMES.get(k + 1).copied().unwrap_or("Rival"))
            }
            None => format!("Rival Gang {}", k + 1),
        }
    }

    /// "Green: Aggressive, Gold: Passive" for the rivals with their own difficulty; `None` when all follow the game.
    fn rivals_text(&self) -> Option<String> {
        if !self.rivals_shown() {
            return None;
        }
        let parts: Vec<String> = self
            .rivals
            .iter()
            .enumerate()
            .filter_map(|(k, r)| r.map(|b| format!("{}: {}", self.rival_name(k).trim_end_matches(" Gang"), sim::gang_difficulty::name(b))))
            .collect();
        (!parts.is_empty()).then(|| parts.join(", "))
    }

    /// The Rival Gangs page (Fan, run 81 f), on the Game Options background: the title, a line of help in the summary
    /// frame, per rival its name and five small option buttons (Game, Passive, Normal, Aggressive, Random; the chosen
    /// one disabled, as the Opponents buttons), then OK / Restore Defaults / Cancel where Advanced Options has them.
    fn open_rivals(&mut self) {
        self.background("Game Options.bmp");
        self.label(0x7C, 0x14, 0x188, "Rival Gangs");
        let opp = crate::setup::OPPONENTS.get(usize::from(self.setup.opponents)).copied().unwrap_or("Random");
        self.text_static(0x40, 0x4E, 0x200, &format!("Each rival gang plays at the game's difficulty (Opponents={opp}) unless you choose another for it."));
        let n = self.rivals.len().min(7);
        let step = if n <= 4 { 0x2A } else { 0x18 };
        for k in 0..n {
            let y = 0xE0 + step * k as i32;
            let name = self.rival_name(k);
            self.label(0x20, y, 0xB0, &name);
            for (i, (x, t)) in [(0xD8, "Game"), (0x11C, "Passive"), (0x160, "Normal"), (0x1A4, formats::tables::ui_text::exe(0x7B488C)), (0x1E8, "Random")].into_iter().enumerate() {
                let c = if i == 0 { RIVAL_GAME } else { i as u8 - 1 };
                self.button(x, y, 0x40, 0x10, t, SMALL, Act::Rival(k as u8, c));
            }
        }
        self.button(0x40, 0x1B8, 0x80, 0x18, "OK", MID, Act::RivalsOk);
        self.button(0x100, 0x1B8, 0x80, 0x18, formats::tables::ui_text::exe(0x7B48A0), MID, Act::RivalsRestore);
        self.button(0x1C0, 0x1B8, 0x80, 0x18, "Cancel", MID, Act::Cancel);
        self.sync_rivals();
    }

    /// The chosen button of each rival disabled; no focus frame (as the Opponents buttons, 16 pixels high).
    fn sync_rivals(&mut self) {
        let rivals = self.rivals.clone();
        for b in &mut self.buttons {
            if let Act::Rival(k, c) = b.act {
                let cur = rivals.get(usize::from(k)).copied().flatten().unwrap_or(RIVAL_GAME);
                b.enabled = c != cur;
            }
        }
        if matches!(self.btn_focus.and_then(|i| self.buttons.get(i)).map(|b| b.act), Some(Act::Rival(..))) {
            self.btn_focus = None;
        }
    }

    /// The UI scale choice, when its button shows (the Fan edition).
    pub fn ui_on(&self) -> Option<crate::edition::UiScale> {
        self.ui.filter(|_| self.edition == crate::edition::Edition::Fan)
    }

    /// The chosen option of a group is a disabled button (`EnableWindow(…, 0)` in 0x6372C0); the summary static
    /// (0x40, 0x4E, 0x200 x 0x80) is made again on every change (`+0xEF0`).
    fn sync_options(&mut self) {
        let s = self.setup;
        let fan_on = self.fan_on().is_some_and(|f| f.on);
        for b in &mut self.buttons {
            match b.act {
                Act::TypeNormal => b.enabled = s.objective != 0,
                Act::Res(r) => b.enabled = r != s.res || fan_on,
                Act::Economy(i) => b.enabled = i != s.economy,
                Act::Opponents(i) => b.enabled = i != s.opponents,
                _ => {}
            }
        }
        self.labels.retain(|l| l.align != Align::Left);
        let text = self.summary();
        self.text_static(0x40, 0x4E, 0x200, &text);
    }

    /// Short Game (0x638810): the chosen objective's button disabled, only its scrollbar enabled, its goal text.
    fn sync_short(&mut self) {
        let o = self.setup.objective;
        for b in &mut self.buttons {
            if let Act::Short(k) = b.act {
                b.enabled = k != o;
            }
        }
        for sc in &mut self.scrolls {
            sc.enabled = matches!((sc.bar, o), (Bar::Power, 3) | (Bar::Wealth, 2) | (Bar::Territory, 1));
        }
        self.labels.retain(|l| l.align != Align::Left);
        let goal = match o {
            1 => Some((0x14C, 0)),
            2 => Some((0xE1, 1)),
            3 => Some((0x76, 2)),
            _ => None,
        };
        if let Some((y, index)) = goal {
            if let Some(t) = main_texts(&self.g).and_then(|m| m.goals).and_then(|a| a.get(index).copied()) {
                self.text_static(0x40, y, 0x200, t);
            }
        }
    }

    /// A scrollbar's range and position (`SetScrollRange` / `SetScrollPos` of 0x6372C0 and 0x638810).
    fn bar_range(&self, bar: Bar) -> (i32, i32, i32) {
        let s = &self.setup;
        match bar {
            Bar::Money => (30, 100, s.money / 100),
            Bar::Hoods => (6, 10, s.hoods),
            Bar::Businesses => (1, 10, s.businesses),
            Bar::Power => (20, 100, s.power),
            Bar::Wealth => (1000, 5000, s.wealth / 100),
            Bar::Territory => (100, 500, s.territory),
        }
    }

    /// The scrollbar handlers: the new position into the set-up (money / wealth x 100).
    fn set_bar(&mut self, bar: Bar, pos: i32) {
        let (lo, hi, _) = self.bar_range(bar);
        let p = pos.clamp(lo, hi);
        let s = &mut self.setup;
        match bar {
            Bar::Money => s.money = p * 100,
            Bar::Hoods => s.hoods = p,
            Bar::Businesses => s.businesses = p,
            Bar::Power => s.power = p,
            Bar::Wealth => s.wealth = p * 100,
            Bar::Territory => s.territory = p,
        }
        if self.page == Page::Options {
            self.sync_options();
        }
    }

    fn bar_value(&self, bar: Bar) -> i32 {
        let s = &self.setup;
        match bar {
            Bar::Money => s.money,
            Bar::Hoods => s.hoods,
            Bar::Businesses => s.businesses,
            Bar::Power => s.power,
            Bar::Wealth => s.wealth,
            Bar::Territory => s.territory,
        }
    }

    /// The thumb's x of a scrollbar (arrows h wide at both ends, a thumb h wide).
    fn thumb_x(&self, sc: &Scroll) -> i32 {
        let (lo, hi, pos) = self.bar_range(sc.bar);
        let track = (sc.w - 3 * sc.h).max(1);
        sc.x + sc.h + (pos - lo).clamp(0, hi - lo) * track / (hi - lo).max(1)
    }

    /// The save of Continue Previous Game (`+0x1044`): the last found in slot 12.
    pub fn continue_save(&self) -> Option<&SaveEntry> {
        self.saves.iter().rev().find(|e| e.slot > 11)
    }

    /// The list box's item under (x, y) in its client area (left of the scrollbar, the integral height).
    fn list_hit(&self, x: i32, y: i32) -> Option<usize> {
        let (lx, ly, _, _) = LIST;
        if self.list.is_empty() || x < lx || x >= lx + self.list_client_w() || y < ly || y >= ly + LIST_VIS as i32 * LINE_H {
            return None;
        }
        let i = self.list_top + ((y - ly) / LINE_H) as usize;
        (i < self.list.len()).then_some(i)
    }

    /// The list box's own `WS_VSCROLL` bar is shown (no `LBS_DISABLENOSCROLL`: only while the items do not fit).
    fn list_bar(&self) -> bool {
        self.list.len() > LIST_VIS
    }

    /// The list box's client width: the window's 0x200 less the scrollbar's `SM_CXVSCROLL` while it is shown.
    fn list_client_w(&self) -> i32 {
        LIST.2 - if self.list_bar() { SB_W } else { 0 }
    }

    /// The scrollbar's thumb: (top y, length) on the screen (the Windows scrollbar geometry: range 0..n-1, page
    /// `LIST_VIS`, track between the two arrow buttons).
    fn list_thumb(&self) -> (i32, i32) {
        let track = LIST_VIS as i32 * LINE_H - 2 * SB_W;
        let n = self.list.len() as i32;
        let len = (track * LIST_VIS as i32 / n.max(1)).max(SB_MIN_THUMB);
        let span = (n - LIST_VIS as i32).max(1);
        (LIST.1 + SB_W + (track - len) * self.list_top as i32 / span, len)
    }

    /// `LB_SETTOPINDEX` clamped to the items that keep the box full.
    fn set_list_top(&mut self, top: i32) {
        let max = self.list.len().saturating_sub(LIST_VIS) as i32;
        self.list_top = top.clamp(0, max) as usize;
    }

    /// A press on the list box's scrollbar: arrows a line, the track a page (`SB_PAGEUP` / `SB_PAGEDOWN` scroll by
    /// the items fully shown), the thumb starts a drag.
    fn list_bar_press(&mut self, y: i32) {
        let (ly, h) = (LIST.1, LIST_VIS as i32 * LINE_H);
        let (ty, tl) = self.list_thumb();
        let top = self.list_top as i32;
        if y < ly + SB_W {
            self.set_list_top(top - 1);
        } else if y >= ly + h - SB_W {
            self.set_list_top(top + 1);
        } else if y < ty {
            self.set_list_top(top - LIST_VIS as i32);
        } else if y >= ty + tl {
            self.set_list_top(top + LIST_VIS as i32);
        } else {
            self.list_drag = Some(y - ty);
        }
    }

    /// An edit's text.
    fn edit_text(&self, f: Field) -> String {
        match f {
            Field::First => self.leader.first.clone(),
            Field::Nick => self.leader.nick.clone(),
            Field::Last => self.leader.last.clone(),
            Field::Value(b) => self.bar_value(b).to_string(),
        }
    }

    /// The character boundary nearest to x (an edit's `EM_CHARFROMPOS`: past a character's middle = after it).
    fn edit_char_at(e: &Edit, text: &str, x: i32) -> usize {
        let rel = x - e.x - edit_margin();
        let chars: Vec<char> = text.chars().collect();
        let mut prev = 0;
        for i in 0..chars.len() {
            let w = gdi_width(false, &chars[..=i].iter().collect::<String>());
            if rel < prev + (w - prev) / 2 {
                return i;
            }
            prev = w;
        }
        chars.len()
    }

    /// The focused edit's selection as a char range.
    fn edit_sel(&self) -> (usize, usize) {
        (self.caret.min(self.anchor), self.caret.max(self.anchor))
    }

    fn button_at(&self, x: i32, y: i32) -> Option<usize> {
        self.buttons.iter().position(|b| b.enabled && x >= b.x && y >= b.y && x < b.x + b.w && y < b.y + b.h)
    }

    /// A left press: buttons show pressed (acted on at the release); a name edit takes the focus; a scrollbar steps
    /// (arrows and track 1: 0x641EE0 steps the position by 1 for SB_LINE* and SB_PAGE* alike) or starts a thumb
    /// drag; a list line is
    /// selected (LBN_SELCHANGE), a second press on the selected line loads it (LBN_DBLCLK stand-in).
    pub fn press(&mut self, x: i32, y: i32) -> Option<Launch> {
        self.clicked = false;
        if self.page == Page::Video {
            return self.act(Act::VideoDone);
        }
        self.pressed = self.button_at(x, y);
        self.clicked = self.pressed.is_some();
        if self.pressed.is_some() {
            // an owner-drawn button takes the focus when pressed
            self.btn_focus = self.pressed;
            self.list_focus = false;
            self.focus = None;
            return None;
        }
        let inside = |(ex, ey, ew, eh): (i32, i32, i32, i32)| x >= ex && y >= ey && x < ex + ew && y < ey + eh;
        if let Some(i) = self.edits.iter().position(|e| !matches!(e.field, Field::Value(_)) && inside((e.x, e.y, e.w, e.h))) {
            // `WM_LBUTTONDOWN` of an edit: the focus, the caret at the nearest character boundary, no selection
            let e = &self.edits[i];
            self.caret = Self::edit_char_at(e, &self.edit_text(e.field), x);
            self.anchor = self.caret;
            self.focus = Some(i);
            self.btn_focus = None;
            self.edit_drag = true;
            return None;
        }
        if let Some(i) = self.scrolls.iter().position(|s| s.enabled && inside((s.x, s.y, s.w, s.h))) {
            let sc = &self.scrolls[i];
            let (bar, tx, h, sx, sw) = (sc.bar, self.thumb_x(sc), sc.h, sc.x, sc.w);
            let (_, _, pos) = self.bar_range(bar);
            let step = if x < sx + h {
                -1
            } else if x >= sx + sw - h {
                1
            } else if x < tx {
                -1
            } else if x >= tx + h {
                1
            } else {
                self.drag = Some(i);
                0
            };
            self.set_bar(bar, pos + step);
            return None;
        }
        let (lx, ly, lw, _) = LIST;
        if self.list_bar() && x >= lx + lw - SB_W && x < lx + lw && y >= ly && y < ly + LIST_VIS as i32 * LINE_H {
            self.list_bar_press(y);
            return None;
        }
        if let Some(i) = self.list_hit(x, y) {
            self.list_focus = true;
            self.btn_focus = None;
            if self.sel == Some(i) {
                return self.act(self.list_load());
            }
            self.select(i);
        }
        None
    }

    /// The page's load action for the selected line (Load Game / Load Scenario / Load Tutorial).
    fn list_load(&self) -> Act {
        match self.page {
            Page::Load => Act::LoadSave,
            Page::Tutorials => Act::LoadTutorial,
            _ => Act::LoadScenario,
        }
    }

    /// LBN_SELCHANGE: the line selected, the page's load button enabled (the description static of Scenarios /
    /// Tutorials, (0x40, 0xE2, 0x200 x 0x80), is drawn from the selection).
    fn select(&mut self, i: usize) {
        self.sel = Some(i);
        // Load Game (0x63C090 LBN_SELCHANGE): the static at (0x40, 0xE2, 0x200 x 0x80) shows 0x6495F0's text
        self.save_desc = (self.page == Page::Load).then(|| self.saves.get(i).map(|e| save_description(&e.file)).unwrap_or_default());
        self.enable(Act::LoadSave, true);
        self.enable(Act::LoadScenario, true);
        self.enable(Act::LoadTutorial, true);
    }

    /// The narration the window loop should start now (a slide of the Overview just opened).
    pub fn take_wav(&mut self) -> Option<String> {
        self.wav_request.take()
    }

    /// `FrontEnd_frame` 0x63BD00 on page 0x12 once the narration has stopped (0x730F80 = 0): the sound freed, then
    /// Previous (only after the first slide), Cancel and Next at (0x40 / 0x100 / 0x1C0, 0x1B8), 0x82 x 0x18, face 16.
    pub fn narration_done(&mut self) {
        if self.page != Page::Overview || !self.overview.playing {
            return;
        }
        self.overview.playing = false;
        const NEXT: (usize, usize) = (16, 16);
        if self.overview.idx > 0 {
            self.button(0x40, 0x1B8, 0x82, 0x18, formats::tables::ui_text::exe(0x7B6444), NEXT, Act::Previous);
        }
        self.button(0x100, 0x1B8, 0x82, 0x18, "Cancel", NEXT, Act::Cancel);
        self.button(0x1C0, 0x1B8, 0x82, 0x18, "Next", NEXT, Act::Next);
    }

    /// The mouse moved with the left button held: a thumb drag sets the position.
    pub fn motion(&mut self, x: i32, y: i32) {
        if self.edit_drag {
            // a selection drag: the caret follows the mouse, the anchor stays at the press
            if let Some(e) = self.focus.and_then(|i| self.edits.get(i)) {
                self.caret = Self::edit_char_at(e, &self.edit_text(e.field), x);
            }
            return;
        }
        if let Some(off) = self.list_drag {
            // `SB_THUMBTRACK`: the thumb's top follows the mouse, the top item from its place on the track
            let (_, len) = self.list_thumb();
            let track = LIST_VIS as i32 * LINE_H - 2 * SB_W - len;
            let span = self.list.len().saturating_sub(LIST_VIS) as i32;
            let p = y - off - LIST.1 - SB_W;
            self.set_list_top(if track > 0 { (p * span + track / 2).div_euclid(track) } else { 0 });
            return;
        }
        let Some(i) = self.drag else { return };
        let sc = &self.scrolls[i];
        let (lo, hi, _) = self.bar_range(sc.bar);
        let track = (sc.w - 3 * sc.h).max(1);
        let pos = lo + ((x - sc.x - sc.h - sc.h / 2) * (hi - lo) + track / 2).div_euclid(track);
        let bar = sc.bar;
        self.set_bar(bar, pos);
    }

    /// The left release: a button released over itself acts (`WM_COMMAND`, `FrontEnd_on_command` 0x63C0B2).
    pub fn release(&mut self, x: i32, y: i32) -> Option<Launch> {
        self.drag = None;
        self.edit_drag = false;
        self.list_drag = None;
        let p = self.pressed.take()?;
        if self.button_at(x, y) != Some(p) {
            return None;
        }
        self.act(self.buttons[p].act)
    }

    /// Keys: Esc = Cancel (the main menu has no key), Enter = the page's first button for the selected line, up /
    /// down move the list selection, Backspace in a name edit.
    pub fn key(&mut self, vk: u32) -> Option<Launch> {
        if self.page == Page::Video {
            return self.act(Act::VideoDone);
        }
        match vk {
            // the Overview has no Cancel while a narration plays
            0x1B if self.page != Page::Main && !(self.page == Page::Overview && self.overview.playing) => self.act(Act::Cancel),
            0x0D if self.sel.is_some() => self.act(self.list_load()),
            // Backspace / Delete: the selection, else the character before / after the caret
            0x08 | 0x2E if self.focus.is_some() => {
                let (a, b) = self.edit_sel();
                let caret = self.caret;
                let mut at = None;
                if let Some(s) = self.focused_name() {
                    let mut c: Vec<char> = s.chars().collect();
                    let (a, b) = if a < b {
                        (a, b)
                    } else if vk == 0x08 {
                        (caret.saturating_sub(1), caret)
                    } else {
                        (caret, (caret + 1).min(c.len()))
                    };
                    c.drain(a.min(c.len())..b.min(c.len()));
                    *s = c.into_iter().collect();
                    at = Some(a);
                }
                if let Some(a) = at {
                    self.caret = a;
                    self.anchor = a;
                }
                None
            }
            // caret keys of the edit (no Shift here: the selection collapses)
            0x23 | 0x24 | 0x25 | 0x27 if self.focus.is_some() => {
                let n = self.focus.and_then(|i| self.edits.get(i)).map_or(0, |e| self.edit_text(e.field).chars().count());
                let (a, b) = self.edit_sel();
                self.caret = match vk {
                    0x24 => 0,
                    0x23 => n,
                    0x25 if a < b => a,
                    0x27 if a < b => b,
                    0x25 => self.caret.saturating_sub(1),
                    _ => (self.caret + 1).min(n),
                };
                self.anchor = self.caret;
                None
            }
            0x26 | 0x28 if !self.list.is_empty() => {
                let n = self.list.len() as i32;
                let cur = self.sel.map_or(-1, |s| s as i32);
                let next = (cur + if vk == 0x28 { 1 } else { -1 }).clamp(0, n - 1);
                self.select(next as usize);
                // `LISTBOX_MakeItemVisible`
                let top = self.list_top as i32;
                if next < top {
                    self.set_list_top(next);
                } else if next >= top + LIST_VIS as i32 {
                    self.set_list_top(next - LIST_VIS as i32 + 1);
                }
                self.list_focus = true;
                None
            }
            _ => None,
        }
    }

    fn focused_name(&mut self) -> Option<&mut String> {
        let f = self.edits.get(self.focus?)?.field;
        Some(match f {
            Field::First => &mut self.leader.first,
            Field::Nick => &mut self.leader.nick,
            Field::Last => &mut self.leader.last,
            Field::Value(_) => return None,
        })
    }

    /// A typed character into the focused name edit: 13 characters (`EM_LIMITTEXT` 0xD) of the filter
    /// "A..Za..z" and the accented letters 0xC0..0xFF (`DAT_007b464c`); `EN_CHANGE` copies it to the record.
    pub fn char(&mut self, c: u32) {
        let Some(ch) = char::from_u32(c) else { return };
        if !(ch.is_ascii_alphabetic() || (0xC0..=0xFF).contains(&c)) {
            return;
        }
        // `EM_REPLACESEL` of the typed character over the selection: refused past 13 characters (`EM_LIMITTEXT`) and,
        // as the edits have no `ES_AUTOHSCROLL` (style 0x50000000), when the text would be wider than the format
        // rectangle (the control's width less both margins; Windows undoes the change and beeps)
        let (a, b) = self.edit_sel();
        let room = self.focus.and_then(|i| self.edits.get(i)).map_or(0, |e| e.w - 2 * edit_margin());
        let mut at = None;
        if let Some(s) = self.focused_name() {
            let mut c: Vec<char> = s.chars().collect();
            let (a, b) = (a.min(c.len()), b.min(c.len()));
            c.splice(a..b, [ch]);
            let t: String = c.iter().collect();
            if c.len() <= 13 && gdi_width(false, &t) <= room {
                *s = t;
                at = Some(a + 1);
            }
        }
        if let Some(a) = at {
            self.caret = a;
            self.anchor = a;
        }
    }

    fn act(&mut self, a: Act) -> Option<Launch> {
        self.note.clear();
        match a {
            Act::NewGame => self.open(Page::NewGame),
            Act::Continue => return self.continue_save().map(|e| Launch::Save(e.file.clone())),
            Act::LoadPage => self.open(Page::Load),
            Act::Exit => {
                self.leave_fade = Some(10);
                return Some(Launch::Quit);
            }
            Act::Multiplayer => {
                self.note = "Not in this version yet.".into();
            }
            // 0x63C0B2 page 1, button `+0x1A00`: FE_page_tutorials(0)
            Act::Tutorial => self.open(Page::Tutorials),
            // `+0x1B68` (or a double click, LBN_DBLCLK): "Tutorials\<file>" of the selected line to `+0x1074`, the
            // description to `+0x1078`, the leader record `+0x9FC` to `+0x107C`, launch mode 6
            Act::LoadTutorial => {
                return self.sel.and_then(|i| self.tutorials.get(i)).map(|t| Launch::Tutorial {
                    file: self.g.path(&format!("Tutorials/{}", t.file)).to_string_lossy().into_owned(),
                    leader: self.leader.clone(),
                })
            }
            // `+0x1B74`: the page cleared, `Palette_fade_out(10)`, FE_page_tutorial_text(0) = always the slide show
            // of `Tutorials\Tutorial1.txt`, whatever line is selected
            Act::Overview => match overview_slides(&self.g, 0) {
                Some(slides) => {
                    self.overview = Overview { slides, idx: 0, playing: false };
                    self.open(Page::Overview);
                }
                None => self.note = "Tutorials\\Tutorial1.txt not found.".into(),
            },
            // `+0x1BD0`: the slide before
            Act::Previous => {
                self.overview.idx = self.overview.idx.saturating_sub(1);
                self.open(Page::Overview);
            }
            // `+0x1BD8`: the next slide; after the last one the Tutorials page (FE_page_tutorials(1))
            Act::Next => {
                self.overview.idx += 1;
                if self.overview.idx < self.overview.slides.len() {
                    self.open(Page::Overview);
                } else {
                    self.open(Page::Tutorials);
                }
            }
            Act::HallOfFame => {
                self.hof = hof::Table::load(&self.g);
                self.open(Page::HallOfFame);
            }
            // 0x649BB0: `Video\Cut\Credits.smk`, then the Main Menu
            Act::Credits => self.play("Credits", Page::Main),
            Act::VideoDone => {
                self.fan_ending = 0;
                self.fan_ending_text = false;
                let next = self.video.1;
                self.open(next);
            }
            Act::NextBest => self.open(Page::TopGangsters),
            Act::TopGangsters => self.open(Page::HallOfFame),
            Act::HofClear => {
                // the confirmation question with Yes / No in place of the three buttons
                self.buttons.clear();
                self.label(0xDC, 0x1A1, 200, formats::tables::ui_text::exe(0x7B4554));
                self.button(0xB8, 0x1B8, 0x80, 0x18, "Yes", MID, Act::HofYes);
                self.button(0x148, 0x1B8, 0x80, 0x18, "No", MID, Act::HofNo);
            }
            Act::HofYes => {
                // HallOfFame_write_default 0x646FA0, then the table is read again
                let t = hof::Table::defaults(&self.g);
                if let Err(e) = t.save() {
                    self.note = e;
                }
                self.hof = t;
                self.hof_rank = None;
                let p = self.page;
                self.open(p);
            }
            Act::HofNo => {
                let p = self.page;
                self.open(p);
            }
            Act::ChangeDetails => {
                self.leader_saved = self.leader.clone();
                self.open(Page::ChangeDetails);
            }
            Act::Sex => {
                self.leader.toggle_sex();
                self.reopen_details();
            }
            Act::Face(d) => {
                self.leader.step_face(d);
                self.reopen_details();
            }
            Act::Look(d) => {
                let counts = crate::portrait::face_counts((self.leader.face_bits & 0x3F) as usize);
                self.leader.step_look(d, counts);
                self.reopen_details();
            }
            Act::Colour(c) => {
                self.leader.colour = c;
                self.reopen_details();
            }
            Act::DetailsOk => self.open(Page::NewGame),
            Act::Options => {
                self.rivals_saved = self.rivals.clone();
                self.huge_saved = self.huge;
                self.gangs_saved = (self.gangs, self.hold_city, self.hold_city_loss);
                self.merger_saved = self.gang_merger;
                self.setup_saved = self.setup;
                self.fan_saved = self.fan;
                self.ui_saved = self.ui;
                self.open(Page::Options);
            }
            // Start Game: launch mode 2 with the set-up and the leader (0x63C0B2 page 4, `+0x1A48`)
            Act::Start => {
                self.leave_fade = Some(10);
                return Some(Launch::NewCity { setup: self.setup, leader: self.leader.clone() });
            }
            Act::Cancel => match self.page {
                Page::ChangeDetails => {
                    self.leader = self.leader_saved.clone();
                    self.open(Page::NewGame);
                }
                Page::Options => {
                    // 0x647840: the set-up as it was when the page opened
                    self.setup = self.setup_saved;
                    self.rivals = self.rivals_saved.clone();
                    self.huge = self.huge_saved;
                    (self.gangs, self.hold_city, self.hold_city_loss) = self.gangs_saved;
                    self.gang_merger = self.merger_saved;
                    self.fan = self.fan_saved;
                    self.ui = self.ui_saved;
                    self.open(Page::NewGame);
                }
                Page::ShortGame => {
                    self.setup = self.short_saved;
                    self.open(Page::Options);
                }
                Page::Advanced => {
                    self.advanced = self.advanced_saved;
                    self.open(Page::Options);
                }
                Page::Rivals => {
                    self.rivals = self.rivals_page_saved.clone();
                    self.open(Page::Options);
                }
                Page::FanGangs => {
                    (self.gangs, self.hold_city, self.hold_city_loss) = self.gangs_page_saved;
                    self.gang_merger = self.merger_page_saved;
                    self.fit_rivals();
                    self.open(Page::Options);
                }
                Page::Scenarios => self.open(Page::NewGame),
                // `+0x1BD4`: back to the Tutorials page (FE_page_tutorials(1))
                Page::Overview => self.open(Page::Tutorials),
                // Tutorials `+0x1B6C`: FE_page_main_menu(0)
                _ => self.open(Page::Main),
            },
            Act::TypeNormal => {
                self.setup.objective = 0;
                self.sync_options();
            }
            Act::TypeScenarios => self.open(Page::Scenarios),
            Act::TypeShort => {
                self.short_saved = self.setup;
                self.open(Page::ShortGame);
            }
            Act::Res(r) => {
                self.setup.res = r;
                if let Some(f) = &mut self.fan {
                    f.on = false;
                }
                self.sync_options();
            }
            Act::FanRes => {
                if let Some(f) = &mut self.fan {
                    f.click();
                    let label = f.label();
                    for b in self.buttons.iter_mut().filter(|b| b.act == Act::FanRes) {
                        b.text = label;
                    }
                }
                // no focus frame: on a 16 pixel high button it runs through the text (the original's size buttons
                // never keep the focus, the clicked one is disabled)
                self.btn_focus = None;
                self.sync_options();
            }
            Act::UiScale => {
                if let Some(u) = &mut self.ui {
                    *u = u.next();
                    let label = u.label();
                    for b in self.buttons.iter_mut().filter(|b| b.act == Act::UiScale) {
                        b.text = label;
                    }
                }
                self.btn_focus = None;
            }
            Act::Economy(e) => {
                self.setup.economy = e;
                self.sync_options();
            }
            Act::Opponents(o) => {
                self.setup.opponents = o;
                self.sync_options();
            }
            Act::CitySize => {
                self.huge = !self.huge;
                let label = self.city_label();
                for b in self.buttons.iter_mut().filter(|b| b.act == Act::CitySize) {
                    b.text = label;
                }
                self.sync_options();
            }
            Act::RestoreDefaults => {
                self.setup.restore_defaults();
                // run 82 j: the Fan city size: Original
                if self.edition == crate::edition::Edition::Fan {
                    self.huge = false;
                    for b in self.buttons.iter_mut().filter(|b| b.act == Act::CitySize) {
                        b.text = "City: Original";
                    }
                    // run 82 aa: four gangs, Hold the city off
                    (self.gangs, self.hold_city, self.hold_city_loss) = (sim::gang_slots::ORIGINAL_GANGS, false, false);
                    self.gang_merger = true;
                    self.fit_rivals();
                    for b in self.buttons.iter_mut().filter(|b| b.act == Act::FanGangs) {
                        b.text = GANG_LABELS[4];
                    }
                }
                // the Fan edition's default screen: Desktop
                if self.fan_on().is_some() {
                    self.fan = Some(crate::edition::FanScreen::DEFAULT);
                }
                // and its UI scale: Auto (the edition stays as it is)
                if self.ui_on().is_some() {
                    self.ui = Some(crate::edition::UiScale::Auto);
                    for b in self.buttons.iter_mut().filter(|b| b.act == Act::UiScale) {
                        b.text = crate::edition::UiScale::Auto.label();
                    }
                }
                self.sync_options();
            }
            Act::Advanced => {
                self.advanced_saved = self.advanced;
                self.open(Page::Advanced);
            }
            Act::OptionsOk => self.open(Page::NewGame),
            Act::Rivals => {
                self.rivals_page_saved = self.rivals.clone();
                self.open(Page::Rivals);
            }
            Act::Rival(k, c) => {
                if let Some(r) = self.rivals.get_mut(usize::from(k)) {
                    *r = (c <= 3).then_some(c);
                }
                self.sync_rivals();
            }
            Act::RivalsOk => self.open(Page::Options),
            Act::FanGangs => {
                self.gangs_page_saved = (self.gangs, self.hold_city, self.hold_city_loss);
                self.merger_page_saved = self.gang_merger;
                self.open(Page::FanGangs);
            }
            Act::GangCount(n) => {
                self.gangs = usize::from(n);
                self.fit_rivals();
                self.open(Page::FanGangs);
            }
            Act::HoldCity => {
                self.hold_city = !self.hold_city;
                self.open(Page::FanGangs);
            }
            Act::HoldCityLoss => {
                self.hold_city_loss = !self.hold_city_loss;
                self.open(Page::FanGangs);
            }
            Act::GangMerger => {
                self.gang_merger = !self.gang_merger;
                self.open(Page::FanGangs);
            }
            Act::FanGangsOk => self.open(Page::Options),
            Act::FanGangsRestore => {
                (self.gangs, self.hold_city, self.hold_city_loss) = (sim::gang_slots::ORIGINAL_GANGS, false, false);
                self.gang_merger = true;
                self.fit_rivals();
                self.open(Page::FanGangs);
            }
            Act::RivalsRestore => {
                self.rivals.iter_mut().for_each(|r| *r = None);
                self.sync_rivals();
            }
            Act::Short(k) => {
                self.setup.objective = k;
                self.sync_short();
            }
            Act::ShortOk => self.open(Page::Options),
            Act::Check(k) => {
                self.advanced[k] = !self.advanced[k];
                self.open(Page::Advanced);
            }
            Act::AdvOk => self.open(Page::Options),
            Act::AdvRestore => {
                self.advanced = [true, true, true, true, false];
                self.open(Page::Advanced);
            }
            Act::LoadSave => return self.sel.and_then(|i| self.saves.get(i)).map(|e| Launch::Save(e.file.clone())),
            Act::LoadScenario => return self.sel.and_then(|i| self.scenarios.get(i)).map(|s| Launch::Scenario { title: s.0.clone(), leader: self.leader.clone() }),
        }
        None
    }

    /// The Change Details page drawn again after a change, keeping the edit focus.
    fn reopen_details(&mut self) {
        let (focus, caret, anchor) = (self.focus, self.caret, self.anchor);
        self.open(Page::ChangeDetails);
        (self.focus, self.caret, self.anchor) = (focus, caret, anchor);
    }

    /// A centred static (0x644FA0, style `SS_CENTER`): the default paint's `DrawText(DT_CENTER | DT_WORDBREAK)` in
    /// the control's rectangle with font `+0x550` (Arial 10 pt): lines of `tmHeight` from the top, each centred,
    /// `left + (w - line width) / 2`.
    fn text_centred(f: &mut Frame, x: i32, y: i32, w: i32, s: &str, ink: u32) {
        let mut cy = y;
        for l in wrap(s, w) {
            gdi_text(f, false, x + (w - gdi_width(false, &l)) / 2, cy, &l, ink);
            cy += LINE_H;
        }
    }

    /// A text static (0x644CE0, `SS_LEFT`): `DrawText(DT_WORDBREAK | DT_EXPANDTABS)` with Arial 10 pt, lines of
    /// `tmHeight`, tab stops every 8 x `tmAveCharWidth` ([`TAB`]).
    fn text_left(f: &mut Frame, x: i32, y: i32, w: i32, s: &str, ink: u32) {
        let mut cy = y;
        for line in s.split('\n') {
            if line.contains('\t') {
                let mut cx = x;
                for (i, part) in line.split('\t').enumerate() {
                    if i > 0 {
                        cx = x + ((cx - x) / TAB + 1) * TAB;
                    }
                    if !part.is_empty() {
                        gdi_text(f, false, cx, cy, part, ink);
                        cx += gdi_width(false, part);
                    }
                }
                cy += LINE_H;
            } else {
                for l in wrap(line, w) {
                    gdi_text(f, false, x, cy, &l, ink);
                    cy += LINE_H;
                }
            }
        }
    }

    pub fn render(&self, f: &mut Frame, art: &Art) {
        f.reset_clip();
        f.fill(0, 0, f.w, f.h, 0);
        if let Some(b) = &self.bg {
            for y in 0..b.h.min(f.h as usize) {
                for x in 0..b.w.min(f.w as usize) {
                    f.px[y * f.w as usize + x] = self.rgb[usize::from(b.pixels[y * b.w + x])];
                }
            }
        }
        let prev = art.use_org_font.replace(true);
        let prev_ink = art.ink.get();
        for p in &self.pics {
            let set = if p.flags { &self.flags } else { &self.sprites };
            if let Some(s) = set.get(p.idx) {
                f.sprite(&self.rgb, s, p.x, p.y);
            }
        }
        for fc in &self.faces {
            if let Some(p) = crate::portrait::build_face(fc.face.1, fc.face.0, fc.face.2) {
                // the page palette: `FE_draw_person` 0x645C30 builds the face through the remap `+0x450` (0x53DB80 ->
                // 0x4C27C0: pixel = remap[pixel]) that `FE_set_palette` 0x646AB0 makes from the page bitmap's colour
                // table: remap[i] = `GetNearestPaletteIndex`(the realized page palette, page colour i), the same
                // colour as index i (the 18 duplicates of entry 1 map to 1; entry 0, the colour key 0x00FF00, is
                // unique in every menu bitmap), run 36 G code-read
                crate::portrait::blit_at(f, &self.rgb, &p, fc.x, fc.y);
            }
        }
        for l in &self.labels {
            match l.align {
                Align::Centre => Self::text_centred(f, l.x, l.y, l.w, &l.text, l.ink),
                Align::Left => Self::text_left(f, l.x, l.y, l.w, &l.text, l.ink),
            }
        }
        // the version label (a text static 0x644CE0 at (10, 10), white, the overlay's bold face)
        if let Some(v) = self.version {
            gdi_text_w(f, false, true, 10, 10, v, 0xFFFFFF);
        }
        // `FE_draw_button` 0x642E40 (run 50 f4, disassembly 0x642E40..0x6438EC): the colours are the nearest page
        // palette entries (`GetNearestPaletteIndex`, 0x6441D0) of every create call's 0xE6E6E6 (`+0x18`, light),
        // 0xDCDCDC (`+0x20`, shade) and 0x0A0A0A (`+0x28`, dark); DirectDraw colour fills on the primary surface
        let pal = |c: u32| self.rgb[nearest_index(&self.rgb, c)];
        let (light, shade, dark) = (pal(0xE6E6E6), pal(0xDCDCDC), pal(0x0A0A0A));
        for (i, b) in self.buttons.iter().enumerate() {
            let down = self.pressed == Some(i);
            let (l, t, r, bm) = (b.x, b.y, b.x + b.w - 1, b.y + b.h - 1);
            // 0x6466F0(l, t, r, b, colour): a one-pixel frame, both corners inclusive
            let outline = |f: &mut Frame, l: i32, t: i32, r: i32, bm: i32, c: u32| f.rect(l, t, r - l + 1, bm - t + 1, c);
            // the face: a sprite of `Menu Buttons.spr` (0x6A15D0, clipped only to the 640x480 screen, so a 128-wide
            // face of a 128-wide button covers the outline's right column and one pixel past it) or a colour
            let (face, fill) = match b.look {
                Look::Swatch(c) => (None, pal(c)),
                _ => (Some(if b.enabled || down { b.face } else { b.disabled_face }), 0),
            };
            let sprite = |f: &mut Frame, idx: usize, x: i32, y: i32| {
                if let Some(s) = self.sprites.get(idx) {
                    f.sprite(&self.rgb, s, x, y);
                }
            };
            outline(f, l, t, r, bm, dark);
            if down {
                // `ODS_SELECTED`: a second frame in the shade, the face one pixel further in
                outline(f, l + 1, t + 1, r - 1, bm - 1, shade);
                match face {
                    Some(idx) => sprite(f, idx, l + 2, t + 2),
                    None => f.fill(l + 2, t + 2, r - l - 3, bm - t - 3, fill),
                }
            } else if !b.enabled && b.look == Look::Text {
                // `ODS_DISABLED` with a disabled face `+0x44`: the pressed frames and that face
                outline(f, l + 1, t + 1, r - 1, bm - 1, shade);
                if let Some(idx) = face {
                    sprite(f, idx, l + 2, t + 2);
                }
            } else {
                // normal (and disabled without a face `+0x44`): dark right / bottom two pixels wide, light top / left
                // and shade inside them (right / bottom exclusive fills)
                f.fill(r - 1, t + 1, 1, bm - t - 1, dark);
                f.fill(l + 1, bm - 1, r - l - 1, 1, dark);
                f.fill(l + 1, t + 1, r - l - 2, 1, light);
                f.fill(l + 1, t + 2, 1, bm - t - 3, light);
                f.fill(l + 2, bm - 2, r - l - 4, 1, shade);
                f.fill(r - 2, t + 2, 1, bm - t - 3, shade);
                if !b.enabled {
                    // the face area in `+0x10` (a colour button) or else the shade `+0x20`, no sprite
                    f.fill(l + 2, t + 2, r - l - 4, bm - t - 4, if face.is_none() { fill } else { shade });
                } else {
                    match face {
                        Some(idx) => sprite(f, idx, l + 1, t + 1),
                        None => f.fill(l + 2, t + 2, r - l - 4, bm - t - 4, fill),
                    }
                }
            }
            if self.btn_focus == Some(i) {
                // `ODS_FOCUS` (0x643891): 0x646810, the same frame, in the dark colour 5 pixels in
                outline(f, l + 5, t + 5, r - 5, bm - 5, dark);
            }
            if b.text.is_empty() {
                continue;
            }
            // the text colour `+0xC` in every state (0x642E40 sets it once for normal, pressed and disabled faces;
            // every `Button_create` 0x6441D0 call passes 0 = black, run 36 G). Run 36 G2: the button's font `+0x30`
            // (Arial 8 pt `+0xEEC` for the 20 small 64x16 buttons, Arial 10 pt `+0x550` for all others), measured
            // with `DrawText(DT_CALCRECT)` and put by `TextOut` at ((w - tw) >> 1, (h - tmHeight) >> 1), one pixel up
            // and left of that when not pressed (`ODS_SELECTED` clear), in the button's DC (clipped to it)
            let small = b.h <= 16;
            let o = if down { 0 } else { -1 };
            let tx = b.x + ((b.w - gdi_width_bold(small, b.text)) >> 1) + o;
            let ty = b.y + ((b.h - gdi_height(small)) >> 1) + o;
            f.set_clip(b.x, b.y, b.x + b.w, b.y + b.h);
            gdi_text_w(f, small, true, tx, ty, b.text, 0x000000);
            f.reset_clip();
        }
        for (i, e) in self.edits.iter().enumerate() {
            self.render_edit(f, e, self.focus == Some(i));
        }
        for sc in &self.scrolls {
            // track 0xC8C8C8, two arrow boxes and the thumb
            f.fill(sc.x, sc.y, sc.w, sc.h, 0xC8C8C8);
            for ax in [sc.x, sc.x + sc.w - sc.h] {
                f.fill(ax, sc.y, sc.h, sc.h, 0xC0C0C0);
                f.rect(ax, sc.y, sc.h, sc.h, 0x404040);
            }
            let ink = if sc.enabled { 0x000000 } else { 0x808080 };
            let (cy, ch) = (sc.y + sc.h / 2, sc.h / 4);
            for d in 0..ch {
                f.fill(sc.x + sc.h / 2 - ch / 2 + d, cy - d, 1, 2 * d + 1, ink);
                f.fill(sc.x + sc.w - sc.h / 2 + ch / 2 - d, cy - d, 1, 2 * d + 1, ink);
            }
            if sc.enabled {
                let tx = self.thumb_x(sc);
                f.fill(tx, sc.y, sc.h, sc.h, 0xC0C0C0);
                f.rect(tx, sc.y, sc.h, sc.h, 0x404040);
            }
        }
        if matches!(self.page, Page::Load | Page::Scenarios | Page::Tutorials) {
            self.render_list(f);
            // the description of the selected scenario / tutorial (static at (0x40, 0xE2, 0x200 x 0x80))
            let desc = match (self.page, self.sel) {
                (Page::Scenarios, Some(i)) => self.scenarios.get(i).map(|s| s.1.as_str()),
                (Page::Tutorials, Some(i)) => self.tutorials.get(i).map(|t| t.description.as_str()),
                (Page::Load, Some(_)) => self.save_desc.as_deref(),
                _ => None,
            };
            if let Some(d) = desc {
                Self::text_left(f, 0x40, 0xE2, 0x200, d, 0xFFFFFF);
            }
        }
        if !self.note.is_empty() {
            Self::text_centred(f, 0, 0x1A4, f.w, &self.note, 0xFFFFFF);
        }
        art.ink.set(prev_ink);
        art.use_org_font.set(prev);
    }
}

impl Menu {
    /// An edit (0x644780: class "edit", style 0x50000000 = child, visible, no border, `ES_LEFT`, no
    /// `ES_AUTOHSCROLL`) as Windows paints it. The subclass 0x642200 -> 0x642230 fills the window's rectangle on
    /// `WM_ERASEBKGND` with the background colour `+0x14` (a DirectDraw colour-fill `Blt` of its nearest palette
    /// index; names black, the scroll values white) and sends `WM_SETFONT`(Arial 10 pt `+0x550`) before every
    /// `WM_PAINT`. Name edits: `WM_CTLCOLOREDIT` (0x6438F0) sets text `+0xC` white on `+0x14` black, opaque. The
    /// scroll-value edits are read-only and disabled (`EM_SETREADONLY`, `EnableWindow(0)`), so they ask
    /// `WM_CTLCOLORSTATIC` (0x643A40), which sets no colour for an edit (type 2) and returns the hollow brush: the
    /// text is `COLOR_GRAYTEXT` on the DC's default white, opaque. The text starts at the left margin
    /// (`EC_USEFONTINFO` for a TrueType font: half of `GdiGetCharDimensions`) at the control's top (a single-line
    /// format rectangle is one line, 16, high). Focused: the selection `COLOR_HIGHLIGHTTEXT` on `COLOR_HIGHLIGHT`,
    /// the caret (`CreateCaret`(1 x line height), an inverted column) before the caret character. Windows blinks
    /// the caret (`GetCaretBlinkTime`, a user setting, 530 ms by default); decided (run 50 f5): the port shows it
    /// steadily, which keeps the headless screenshots and tests independent of the clock.
    fn render_edit(&self, f: &mut Frame, e: &Edit, focused: bool) {
        let text = self.edit_text(e.field);
        let value = matches!(e.field, Field::Value(_));
        f.fill(e.x, e.y, e.w, e.h, if value { 0xFFFFFF } else { 0 });
        let (bk, ink) = if value { (0xFFFFFF, SYS_GRAYTEXT) } else { (0, 0xFFFFFF) };
        let left = e.x + edit_margin();
        let chars: Vec<char> = text.chars().collect();
        let (a, b) = if focused { self.edit_sel() } else { (0, 0) };
        let (a, b) = (a.min(chars.len()), b.min(chars.len()));
        let h = gdi_height(false);
        f.set_clip(e.x, e.y, e.x + e.w, e.y + e.h);
        // the three runs of `EDIT_PaintLine`: before, in and after the selection, each opaque in its colours
        let mut x = left;
        for (run, sel) in [(&chars[..a], false), (&chars[a..b], true), (&chars[b..], false)] {
            if run.is_empty() {
                continue;
            }
            let t: String = run.iter().collect();
            let w = gdi_width(false, &t);
            let (rb, ri) = if sel { (SYS_HIGHLIGHT, SYS_HIGHLIGHTTEXT) } else { (bk, ink) };
            f.fill(x, e.y, w, h, rb);
            gdi_text(f, false, x, e.y, &t, ri);
            x += w;
        }
        if focused {
            let cx = left + gdi_width(false, &chars[..self.caret.min(chars.len())].iter().collect::<String>());
            for y in e.y..e.y + h {
                self.invert_px(f, cx, y);
            }
        }
        f.reset_clip();
    }

    /// One pixel inverted as a palette display does (`PATINVERT` / `DSTINVERT`: the palette index XOR 0xFF, in the
    /// page's palette), inside the clip.
    fn invert_px(&self, f: &mut Frame, x: i32, y: i32) {
        let (x0, y0, x1, y1) = f.clip;
        if x < x0 || y < y0 || x >= x1 || y >= y1 {
            return;
        }
        let p = &mut f.px[(y * f.w + x) as usize];
        let dist = |c: u32| {
            let d = |s: u32| ((c >> s & 0xFF) as i32 - (*p >> s & 0xFF) as i32).pow(2);
            d(0) + d(8) + d(16)
        };
        let idx = (0..256).min_by_key(|&i| dist(self.rgb[i])).unwrap_or(0);
        let inv = self.rgb[idx ^ 0xFF];
        // without a page palette (no game files) the colour itself is inverted
        *p = if self.rgb.iter().all(|&c| c == 0) { !*p & 0xFFFFFF } else { inv };
    }

    /// The list box (0x644A60: class "listbox", style 0x50200001 = child, visible, `WS_VSCROLL`, `LBS_NOTIFY`; no
    /// border, no `LBS_NOINTEGRALHEIGHT`) as Windows paints it: `WM_CTLCOLORLISTBOX` (0x6439B0) gives text `+0xC`
    /// white on `+0x14` black, opaque, and the black brush for the client; the box is 11 items (176) high; items
    /// 16 high, the text at the item's left + 1 (`ExtTextOut(ETO_OPAQUE)`), the selected one `COLOR_HIGHLIGHTTEXT` on
    /// `COLOR_HIGHLIGHT` over the client width, with the dotted focus rectangle (`DrawFocusRect`) while the box has
    /// the focus; the vertical scrollbar (16 wide, right) only while the items do not fit.
    fn render_list(&self, f: &mut Frame) {
        let (lx, ly, lw, _) = LIST;
        let (cw, ch) = (self.list_client_w(), LIST_VIS as i32 * LINE_H);
        f.fill(lx, ly, cw, ch, 0);
        f.set_clip(lx, ly, lx + cw, ly + ch);
        for (i, line) in self.list.iter().enumerate().skip(self.list_top).take(LIST_VIS + 1) {
            let y = ly + (i - self.list_top) as i32 * LINE_H;
            let ink = if self.sel == Some(i) {
                f.fill(lx, y, cw, LINE_H, SYS_HIGHLIGHT);
                SYS_HIGHLIGHTTEXT
            } else {
                0xFFFFFF
            };
            gdi_text(f, false, lx + 1, y, line, ink);
            if self.sel == Some(i) && self.list_focus {
                // `DrawFocusRect`: every other pixel of the rectangle's edges inverted (the 50 % brush, `PATINVERT`)
                for x in lx..lx + cw {
                    for yy in [y, y + LINE_H - 1] {
                        if (x + yy) & 1 == 0 {
                            self.invert_px(f, x, yy);
                        }
                    }
                }
                for yy in y + 1..y + LINE_H - 1 {
                    for x in [lx, lx + cw - 1] {
                        if (x + yy) & 1 == 0 {
                            self.invert_px(f, x, yy);
                        }
                    }
                }
            }
        }
        f.reset_clip();
        if self.list_bar() {
            let bx = lx + lw - SB_W;
            sb_button(f, bx, ly, SB_W, SB_W, Some(true));
            sb_button(f, bx, ly + ch - SB_W, SB_W, SB_W, Some(false));
            // the track: the halftone of `COLOR_3DHILIGHT` and `COLOR_3DFACE` (`COLOR_SCROLLBAR` = the face colour)
            for y in ly + SB_W..ly + ch - SB_W {
                for x in bx..bx + SB_W {
                    f.fill(x, y, 1, 1, if (x + y) & 1 == 0 { SYS_HILIGHT } else { SYS_FACE });
                }
            }
            let (ty, tl) = self.list_thumb();
            sb_button(f, bx, ty, SB_W, tl, None);
        }
    }
}

/// `GdiGetCharDimensions` of Arial 10 pt (the width of "a..zA..Z" / 26, rounded) halved: an edit's default left and
/// right margins for a TrueType font (`EM_SETMARGINS(EC_USEFONTINFO)` on `WM_SETFONT`).
fn edit_margin() -> i32 {
    let w = gdi_width(false, "abcdefghijklmnopqrstuvwxyzABCDEFGHIJKLMNOPQRSTUVWXYZ");
    ((w / 26 + 1) / 2) / 2
}

/// A raised scrollbar part (`DrawFrameControl(DFC_SCROLL)` / the thumb's `DrawEdge(EDGE_RAISED)`): the face, the
/// outer light / dark-shadow and inner highlight / shadow edges, and an arrow (`Some(true)` up, `Some(false)` down)
/// of 4 rows, 7..1 wide, in its middle.
fn sb_button(f: &mut Frame, x: i32, y: i32, w: i32, h: i32, arrow: Option<bool>) {
    f.fill(x, y, w, h, SYS_FACE);
    f.fill(x, y + h - 1, w, 1, SYS_DKSHADOW);
    f.fill(x + w - 1, y, 1, h, SYS_DKSHADOW);
    f.fill(x + 1, y + 1, w - 2, 1, SYS_HILIGHT);
    f.fill(x + 1, y + 1, 1, h - 2, SYS_HILIGHT);
    f.fill(x + 1, y + h - 2, w - 2, 1, SYS_SHADOW);
    f.fill(x + w - 2, y + 1, 1, h - 2, SYS_SHADOW);
    if let Some(up) = arrow {
        let (cx, cy) = (x + (w - 1) / 2, y + (h - 4) / 2);
        for r in 0..4 {
            let half = if up { r } else { 3 - r };
            f.fill(cx - half, cy + r, 2 * half + 1, 1, 0x000000);
        }
    }
}

fn wrap(s: &str, w: i32) -> Vec<String> {
    let mut out = Vec::new();
    for para in s.split('\n') {
        let mut line = String::new();
        for word in para.split_whitespace() {
            let cand = if line.is_empty() { word.to_string() } else { format!("{line} {word}") };
            if gdi_width(false, &cand) > w && !line.is_empty() {
                out.push(std::mem::replace(&mut line, word.to_string()));
            } else {
                line = cand;
            }
        }
        out.push(line);
    }
    out
}

/// The main page's texts as the exe holds them: the version label and the eight button labels, in the order
/// `MainMenu_init` 0x634B20 pushes their addresses for its page 0 (the static at (10, 10), then the buttons at
/// y 0x57 + 0x28 i). `None` unless the exe has all nine as short printable strings at those addresses and the page's
/// code pushes exactly those addresses (so another build does not show unrelated bytes).
struct MainTexts {
    version: &'static str,
    items: [&'static str; 8],
    advanced: Option<[&'static str; 5]>,
    goals: Option<[&'static str; 3]>,
}

fn main_texts(g: &GameDir) -> Option<&'static MainTexts> {
    static T: std::sync::OnceLock<Option<MainTexts>> = std::sync::OnceLock::new();
    T.get_or_init(|| {
        const VAS: [u32; 9] = [0x7B_416C, 0x7B_4174, 0x7B_4180, 0x7B_4198, 0x7B_41A4, 0x7B_41B8, 0x7B_41C4, 0x7B_41D4, 0x7B_41DC];
        let exe = g.read_executable().ok()?;
        let code = crate::org_art::pe_slice(&exe, 0x63_5480, 0x2E0)?;
        let mut out = Vec::new();
        for va in VAS {
            // `push imm32` of the address in the page's code
            let mut pat = vec![0x68u8];
            pat.extend_from_slice(&va.to_le_bytes());
            code.windows(5).any(|w| w == pat.as_slice()).then_some(())?;
            let mut text = String::new();
            for k in 0..40 {
                let b = crate::org_art::pe_slice(&exe, va + k, 1)?[0];
                match b {
                    0 => break,
                    0x20..=0x7E => text.push(b as char),
                    _ => return None,
                }
            }
            (!text.is_empty() && text.len() < 40).then_some(())?;
            out.push(&*Box::leak(text.into_boxed_str()));
        }
        let advanced = [0x7B_4DCC, 0x7B_4DE8, 0x7B_4E00, 0x7B_4E1C, 0x7B_4E34]
            .map(|va| crate::org_art::pe_text_at(&exe, va, 64))
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .and_then(|v| v.try_into().ok());
        let goals = [0x7B_4BE8, 0x7B_4BA8, 0x7B_4B58]
            .map(|va| crate::org_art::pe_text_at(&exe, va, 128))
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .and_then(|v| v.try_into().ok());
        Some(MainTexts { version: out[0], items: out[1..].try_into().ok()?, advanced, goals })
    })
    .as_ref()
}

/// A string rendered by GDI: (width, height, 0 / 1 per pixel).
type Mask = std::rc::Rc<(i32, i32, Vec<u8>)>;

thread_local! {
    /// The front end's two GDI fonts (`MainMenu_init` 0x634B20: `Font_create` 0x646C90("Arial", 100) -> `+0x550`,
    /// ("Arial", 80) -> `+0xEEC`) and the strings drawn with them so far. The bold pair is the face the store build's
    /// shim overlay draws button labels and statics with (docs/ui-parity.md item 3): the same Arial sizes, weight 700.
    static GDI: (Option<platform::gdifont::GdiFont>, Option<platform::gdifont::GdiFont>) =
        (platform::gdifont::GdiFont::create("Arial", 100), platform::gdifont::GdiFont::create("Arial", 80));
    static GDI_BOLD: (Option<platform::gdifont::GdiFont>, Option<platform::gdifont::GdiFont>) =
        (platform::gdifont::GdiFont::create_weight("Arial", 100, 700), platform::gdifont::GdiFont::create_weight("Arial", 80, 700));
    static MASKS: std::cell::RefCell<std::collections::HashMap<(bool, bool, String), Mask>> = Default::default();
}

fn gdi<R>(small: bool, f: impl FnOnce(&platform::gdifont::GdiFont) -> R) -> Option<R> {
    GDI.with(|g| if small { g.1.as_ref() } else { g.0.as_ref() }.map(f))
}

fn gdi_b<R>(small: bool, bold: bool, f: impl Fn(&platform::gdifont::GdiFont) -> R) -> Option<R> {
    if !bold {
        return gdi(small, f);
    }
    // a failed bold face falls back to the regular one
    GDI_BOLD.with(|g| if small { g.1.as_ref() } else { g.0.as_ref() }.map(&f)).or_else(|| gdi(small, f))
}

/// `GetTextExtentPoint32` of `s` in Arial 10 pt (`small`: 8 pt).
fn gdi_width(small: bool, s: &str) -> i32 {
    gdi(small, |g| g.width(s)).unwrap_or(0)
}

/// [`gdi_width`] in the bold face of the shim overlay (button labels, the main menu's version label).
fn gdi_width_bold(small: bool, s: &str) -> i32 {
    gdi_b(small, true, |g| g.width(s)).unwrap_or_else(|| gdi_width(small, s))
}

/// `tmHeight` of Arial 10 pt (16) / 8 pt (13).
fn gdi_height(small: bool) -> i32 {
    gdi(small, |g| g.height).unwrap_or(LINE_H)
}

/// `s` drawn in GDI Arial with its cell's top-left at (x, y), transparent, in `ink`, inside the frame's clip.
fn gdi_text(f: &mut Frame, small: bool, x: i32, y: i32, s: &str, ink: u32) {
    gdi_text_w(f, small, false, x, y, s, ink)
}

/// [`gdi_text`] in the bold face when `bold`.
fn gdi_text_w(f: &mut Frame, small: bool, bold: bool, x: i32, y: i32, s: &str, ink: u32) {
    if s.is_empty() {
        return;
    }
    let key = (small, bold, s.to_string());
    let cached = MASKS.with(|c| c.borrow().get(&key).cloned());
    let Some(m) = cached.or_else(|| {
        let m: Mask = std::rc::Rc::new(gdi_b(small, bold, |g| g.render(s))?);
        MASKS.with(|c| c.borrow_mut().insert(key, m.clone()));
        Some(m)
    }) else {
        return;
    };
    let (w, h, px) = (m.0, m.1, &m.2);
    let (cx0, cy0, cx1, cy1) = f.clip;
    for yy in 0..h {
        let py = y + yy;
        if py < cy0.max(0) || py >= cy1.min(f.h) {
            continue;
        }
        for xx in 0..w {
            let pxx = x + xx;
            if px[(yy * w + xx) as usize] != 0 && pxx >= cx0.max(0) && pxx < cx1.min(f.w) {
                f.px[(py * f.w + pxx) as usize] = ink;
            }
        }
    }
}

/// The Overview's narration: playing on the sound device (`Snd_play_wav_file` 0x7301E0, full volume, centre), or
/// without one (`--mute`, no device) a wait as long as the WAV.
enum Narration {
    Voice(platform::audio::VoiceId),
    Until(std::time::Instant),
}

/// Runs the front end in a 640x480 logical frame until a launch is chosen (or the window is closed: Quit). It may
/// borrow the interactive process's existing window; `mute`:
/// no sound device (the Overview's narrations are then timed waits) and no music.
pub fn run(menu: &mut Menu, art: &Art, mute: bool, reuse: Option<&platform::win32::Window>) -> Launch {
    use platform::window::{Event, Window};
    // the settings kept between runs (prefs.rs): Advanced Options, the sound effects volume of the narrations
    crate::prefs::enable_store();
    menu.advanced = crate::prefs::get().advanced;
    // run 35 J: the set-up and the gang colour as the registry holds them (`DEFAULT_*`, 0x63AC90 / 0x634B20)
    menu.setup = crate::prefs::get().setup;
    menu.leader.colour = crate::prefs::get().colour;
    // run 35 N: the leader kept between runs (`DEFAULT_GENDER` .. `DEFAULT_NICKNAME`, prefs.rs)
    menu.leader = crate::prefs::get().leader.apply(&menu.leader);
    menu.leader_saved = menu.leader.clone();
    menu.advanced_saved = menu.advanced;
    // run 71 b: the Fan edition's screen choice, in the port's own subkey (never the original's key; missing:
    // Desktop); written whenever it changes, as the original writes its `DEFAULT_SCREENRES`
    let fan_key = crate::DISPLAY_KEY;
    if menu.fan.is_some() {
        menu.fan = Some(crate::edition::FanScreen::from_code(platform::registry::read_dword(fan_key, crate::edition::VALUE_SCREEN)));
    }
    let mut fan_stored = menu.fan;
    // run 72 a: the UI scale (missing: Auto) and a Fan build's edition choice, the same subkey; the edition the menu
    // starts with is the program's (command line / opengoc.toml / the stored choice, main.rs)
    if menu.ui.is_some() {
        menu.ui = Some(crate::edition::UiScale::from_code(platform::registry::read_dword(fan_key, crate::edition::VALUE_UI_SCALE)));
    }
    let mut ui_stored = menu.ui;
    // the music: `MainMenu_init` 0x634B20 calls `CD_next_track(0)` when there is a CD player (Advanced Options'
    // "Enable CD", read at program start) and nothing plays; a track's end plays the next one for layer 0 (0x704E10).
    // It stops when the menu hands over (`App_start_game` 0x72BA90 stops the CD, then plays the current track).
    // `--mute` keeps it off as it keeps the sound device closed.
    let mute_all = mute;
    let mute = mute || !menu.advanced[0];
    let (w, h) = (640, 480);
    let owned = if reuse.is_none() {
        match Window::create(crate::APP_NAME, w as u32, h as u32, 1, false) {
            Ok(win) => Some(win),
            Err(_) => return Launch::Quit,
        }
    } else {
        None
    };
    let Some(win) = reuse.or(owned.as_ref()) else { return Launch::Quit };
    win.set_frame_size(w as u32, h as u32);
    win.trace_transition("menu");
    win.set_system_cursor(true);
    let mut frame = Frame::new(w, h);
    // the sound device, opened at the first narration or video
    let mut out: Option<Option<platform::audio::AudioOut>> = None;
    let open_out = |out: &mut Option<Option<platform::audio::AudioOut>>| {
        let dev = out.get_or_insert_with(|| if mute { None } else { platform::audio::AudioOut::open().map_err(|e| eprintln!("no sound: {e}")).ok() });
        // the Volume panel's sound effects volume / mute (the original's wave-out mixer line, set at start-up)
        if let Some(d) = dev.as_ref() {
            d.mixer().master = crate::prefs::get().sfx_gain();
        }
    };
    // run 35 J: program states 3 / 4 play the discovered intro video; the initial logo clip is omitted.
    // Esc or the left button (0x6B83B0; also when held) skips it before the Main Menu (state 5 -> 6).
    if menu.intro {
        open_out(&mut out);
        for path in crate::video::Video::opening_paths(&menu.g) {
            if let Some(v) = crate::video::Video::open(&menu.g, &path) {
                if crate::video::play(&win, &mut frame, v, out.as_ref().and_then(|d| d.as_ref()), true) == crate::video::End::Closed {
                    return Launch::Quit;
                }
            }
        }
    }
    // the ending video of state 12 comes before the front end too (its music starts with `MainMenu_init`)
    if let Some(l) = menu_video(menu, &win, &mut frame, &mut out, &open_out) {
        return l;
    }
    let mut music = (!mute_all).then(|| {
        let mut m = crate::audio::MusicPlayer::new(&menu.g, 0);
        m.start_menu();
        m
    });
    let mut narration: Option<Narration> = None;
    // the window has the focus (the front end's `+0x18` clear)
    let mut active = true;
    while win.is_open() {
        if !active {
            // focus lost: the menu waits (its last frame stays on the window) until the focus comes back
            for e in win.poll_events(true) {
                match e {
                    // `FrontEnd_focus_back` 0x641F90 (on the next `WM_PAINT`): the sounds and the CD play on, the
                    // menu redrawn
                    Event::Focus(true) => {
                        active = true;
                        focus(&mut music, &out, true);
                    }
                    Event::Closed => return Launch::Quit,
                    _ => {}
                }
            }
            continue;
        }
        if let Some(m) = &mut music {
            m.update(0);
        }
        if let Some(l) = menu_video(menu, &win, &mut frame, &mut out, &open_out) {
            return l;
        }
        if let Some(wav) = menu.take_wav() {
            let path = wav.replace('\\', "/");
            open_out(&mut out);
            let dev = out.as_ref().unwrap_or(&None);
            let pcm = menu.g.read(&path).ok().and_then(|d| crate::audio::wav_pcm(&d));
            narration = match (dev.as_ref(), pcm) {
                (Some(d), Some(p)) => Some(Narration::Voice(d.mixer().play(&p, 0, 0, false))),
                _ => Some(Narration::Until(std::time::Instant::now() + std::time::Duration::from_millis(wav_ms(&menu.g, &path).unwrap_or(0)))),
            };
        }
        let done = match &narration {
            Some(Narration::Voice(v)) => !out.as_ref().and_then(|d| d.as_ref()).is_some_and(|d| d.mixer().is_playing(*v)),
            Some(Narration::Until(t)) => std::time::Instant::now() >= *t,
            None => false,
        };
        if done {
            narration = None;
            menu.narration_done();
        }
        for e in win.poll_events(false) {
            let r = match e {
                Event::Click(x, y, false) => {
                    let (fx, fy) = win.to_frame(x, y);
                    let r = menu.press(fx, fy);
                    // `Sound_click` 0x6ABA10 on a window button press (0x74DF90), `Log[2000]` = -1432 cB, centre
                    if menu.clicked {
                        open_out(&mut out);
                        if let Some(d) = out.as_ref().and_then(|d| d.as_ref()) {
                            let pcm = menu.g.read("Sound/Click.raw").ok().map(|b| platform::audio::Pcm::from_le_bytes(&b, 22_050));
                            if let Some(p) = pcm {
                                d.mixer().play(&p, -1432, 0, false);
                            }
                        }
                    }
                    r
                }
                Event::Release(x, y, _) => {
                    let (fx, fy) = win.to_frame(x, y);
                    menu.release(fx, fy)
                }
                Event::Move(x, y) => {
                    let (fx, fy) = win.to_frame(x, y);
                    menu.motion(fx, fy);
                    None
                }
                Event::Key(k) => menu.key(k & 0xFFFF),
                Event::Char(c) => {
                    menu.char(c);
                    None
                }
                Event::Closed => Some(Launch::Quit),
                // `WM_SIZE` `SIZE_MINIMIZED` in the front end: 0x72DE90 (the sound manager's suspend 0x732F50),
                // `App_focus_lost` 0x72DD90 (`CD_pause`, the mixer settings to the registry) and 0x63C070 (`+0x18`)
                Event::Focus(false) => {
                    active = false;
                    focus(&mut music, &out, false);
                    crate::prefs::save();
                    None
                }
                _ => None,
            };
            if let Some(l) = r {
                // the screen as last shown fades (the destroyed GDI buttons are not repainted meanwhile)
                if let Some(step) = menu.leave_fade.take().filter(|_| menu.videos) {
                    crate::video::fade_out(&win, &mut frame, step);
                }
                return l;
            }
        }
        // each Advanced Options toggle (and Cancel) writes the registry at once (0x641F90)
        // the Game Options / Short Game controls and the colour buttons write their `DEFAULT_*` value at once (0x63C090)
        if (menu.setup, menu.leader.colour) != (crate::prefs::get().setup, crate::prefs::get().colour) {
            crate::prefs::update(|p| {
                p.setup = menu.setup;
                p.colour = menu.leader.colour;
            });
            crate::prefs::save();
        }
        // the Change Details page writes every change of the leader at once (0x63C0B2 page 5, Cancel 0x647710)
        let lp = crate::prefs::LeaderPrefs::of(&menu.leader);
        if lp != crate::prefs::get().leader {
            crate::prefs::update(|p| p.leader = lp);
            crate::prefs::save();
        }
        if menu.advanced != crate::prefs::get().advanced {
            crate::prefs::update(|p| p.advanced = menu.advanced);
            crate::prefs::save();
        }
        if let Some(f) = menu.fan.filter(|_| menu.fan != fan_stored) {
            if !platform::registry::write_dwords(fan_key, &[(crate::edition::VALUE_SCREEN, f.code())]) {
                eprintln!("settings: could not write HKEY_CURRENT_USER\\{fan_key}");
            }
            fan_stored = menu.fan;
        }
        if let Some(u) = menu.ui.filter(|_| menu.ui != ui_stored) {
            if !platform::registry::write_dwords(fan_key, &[(crate::edition::VALUE_UI_SCALE, u.code())]) {
                eprintln!("settings: could not write HKEY_CURRENT_USER\\{fan_key}");
            }
            ui_stored = menu.ui;
        }
        menu.render(&mut frame, art);
        win.present(frame.px.clone(), w as u32, h as u32);
        platform::win32::sleep_ms(15);
    }
    Launch::Quit
}

/// The Video page with the window (run 35 J, video.rs): its `Video\Cut\<name>.smk` played (Esc / left button end
/// it), Credits between two `Palette_fade_out(5)` (0x649BB0), then the page after it; the stand-in page stays only
/// without the file, `--no-video` goes straight on. `Some` for a launch / quit.
fn menu_video(
    menu: &mut Menu,
    win: &platform::win32::Window,
    frame: &mut Frame,
    out: &mut Option<Option<platform::audio::AudioOut>>,
    open_out: &dyn Fn(&mut Option<Option<platform::audio::AudioOut>>),
) -> Option<Launch> {
    if menu.page != Page::Video {
        return None;
    }
    let name = menu.video.0.clone();
    // Fan "Hold the city" endings (run 82 ac): the reused video (when videos play), then the ending's text page,
    // which a click or key closes as the stand-in does
    if menu.fan_ending != 0 {
        if menu.fan_ending_text {
            return None;
        }
        menu.fan_ending_text = true;
        if menu.videos {
            if let Some(v) = crate::video::Video::open(&menu.g, &format!("Video/Cut/{name}.smk")) {
                open_out(out);
                if crate::video::play(win, frame, v, out.as_ref().and_then(|d| d.as_ref()), true) == crate::video::End::Closed {
                    return Some(Launch::Quit);
                }
            }
        }
        return None;
    }
    if !menu.videos {
        return menu.act(Act::VideoDone);
    }
    let v = crate::video::Video::open(&menu.g, &format!("Video/Cut/{name}.smk"))?;
    let credits = name == "Credits";
    if credits {
        crate::video::fade_out(win, frame, 5);
    }
    open_out(out);
    if crate::video::play(win, frame, v, out.as_ref().and_then(|d| d.as_ref()), true) == crate::video::End::Closed {
        return Some(Launch::Quit);
    }
    if credits {
        crate::video::fade_out(win, frame, 5);
    }
    menu.act(Act::VideoDone)
}

/// The menu's sounds on a focus change: the narration's device held / playing on, the CD paused / resumed.
fn focus(music: &mut Option<crate::audio::MusicPlayer>, out: &Option<Option<platform::audio::AudioOut>>, on: bool) {
    if let Some(m) = music {
        m.focus(on);
    }
    if let Some(Some(d)) = out {
        d.mixer().paused = !on;
    }
}

/// The front end for `main`: `None` when the command line picks the game itself (`--save`, `--new`, `--png`,
/// `--save-out`); `--menu-png out.png [--menu-click X,Y;…]` draws the menu headless and exits; otherwise the menu
/// window runs and its choice is returned. `--game-over <code> --menu-page <page> [--hof-rank <k>]` (the state set
/// when returning from a game, gameover.rs) starts with the ending screen and that page. With the launch comes the screen
/// resolution of Game Options (`App_frontend_leave` 0x72ADD0 reads it from the registry for every launch; here the
/// menu's set-up, 640 by default), as a `--res` value ([`Picked`]).
pub fn launch(g: &GameDir, art: &Art, args: &[String], reuse: Option<&platform::win32::Window>) -> Option<(Launch, Picked)> {
    let arg = |n: &str| args.windows(2).find(|w| w[0] == n).map(|w| w[1].as_str());
    let num = |n: &str| arg(n).and_then(|v| v.parse::<u8>().ok());
    let menu = || {
        let m = match (num("--game-over"), num("--menu-page")) {
            (None, None) => Menu::new(g),
            (c, p) => Menu::after_game(g, c.unwrap_or(0), p.unwrap_or(0), num("--hof-rank").map(usize::from)),
        };
        m
    };
    if let Some(out) = arg("--menu-png") {
        match snapshot(menu(), art, arg("--menu-click").unwrap_or(""), out) {
            Ok(l) => println!("menu -> {out}: launch {l:?}"),
            Err(e) => eprintln!("{e}"),
        }
        std::process::exit(0);
    }
    // `--menu new|load NAME|scenario TITLE|tutorial FILE` (headless with --png, or windowed): the menu's launch without
    // its window, as Start Game (default set-up and leader), Load Game, a scenario of Load Game or Load Tutorial (the
    // default leader) hand it to `start`.
    if let Some(m) = arg("--menu") {
        let name = || args.windows(3).find(|w| w[0] == "--menu").map(|w| w[2].clone()).unwrap_or_default();
        let l = match m {
            "new" => Launch::NewCity { setup: Setup::default(), leader: Leader::default() },
            "load" => Launch::Save(PathBuf::from(name())),
            "scenario" => Launch::Scenario { title: name(), leader: Leader::default() },
            "tutorial" => Launch::Tutorial { file: name(), leader: Leader::default() },
            _ => Launch::Quit,
        };
        return Some((l, Picked { res: Setup::default().res.to_string(), ui: None }));
    }
    // `--menu-click X,Y;…` without `--menu-png`: the clicks played on the menu headless (`wait` = a narration ended)
    // and the launch they end with started (with `--png` / `--script` a headless game; no launch: exit)
    if let Some(c) = arg("--menu-click") {
        let mut m = menu();
        match m.script(c) {
            Some(l) => return Some((l, m.picked())),
            None => {
                eprintln!("--menu-click: no launch (page {:?})", m.page);
                std::process::exit(1);
            }
        }
    }
    if ["--save", "--new", "--png", "--save-out"].iter().any(|n| arg(n).is_some()) {
        return None;
    }
    let mut m = menu();
    let flag = |n: &str| args.iter().any(|a| a == n);
    m.videos = !flag("--no-video");
    m.intro = m.videos && !flag("--no-intro") && num("--game-over").is_none();
    let l = run(&mut m, art, flag("--mute"), reuse);
    Some((l, m.picked()))
}

/// What the menu chose besides the launch: the screen size (a `--res` value) and UI scale (`None`: not offered).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Picked {
    pub res: String,
    pub ui: Option<crate::edition::UiScale>,
}

impl Menu {
    /// The menu's [`Picked`] for its launch.
    pub fn picked(&self) -> Picked {
        Picked { res: self.res_choice(), ui: self.ui_on() }
    }
}

/// Builds the session of a launch (`App_start_game` 0x72BA90 by launch mode); `Ok(None)` for Exit. Games started
/// here record the Hall of Fame (hof.rs).
/// `seed`: an explicit new-city seed overrides the uptime read in 0x46A940.
/// `clock`: the live uptime for startup and gang creation, omitted for deterministic snapshots.
pub fn start(g: &GameDir, l: Launch, seed: Option<u32>, clock: Option<fn() -> u32>) -> Result<Option<crate::session::Session>, String> {
    use crate::session::Session;
    hof::enable_recording(g);
    let mut s = match l {
        Launch::Quit => return Ok(None),
        Launch::Save(p) => Session::load(g, &p.to_string_lossy())?,
        Launch::Scenario { title, leader } => Session::new_game_with(g, &title, &leader)?,
        Launch::Tutorial { file, leader } => Session::start_tutorial(g, &file, &leader)?,
        Launch::NewCity { setup, leader } => {
            let seed = seed.unwrap_or_else(clock.unwrap_or(platform::win32::tick_count));
            return Session::new_city_with_clock(g, &setup, &leader, seed, &[], sim::map_size::MapSize::ORIGINAL, sim::gang_slots::ORIGINAL_GANGS, clock).map(Some);
        }
    };
    s.finish_file_launch(clock);
    Ok(Some(s))
}

/// `--menu-png out.png [--menu-click X,Y;…]`: the front end drawn headless after the given clicks (press + release);
/// `X,Y>X2,Y2` drags from X,Y to X2,Y2 (scrollbar thumbs), `"text` types text into the focused edit, `wait` ends the
/// Overview slide's narration (its buttons appear), `X,Y!` presses and holds (the button drawn pressed).
pub fn snapshot(mut menu: Menu, art: &Art, clicks: &str, out: &str) -> Result<Option<Launch>, String> {
    let launch = menu.script(clicks);
    let mut f = Frame::new(640, 480);
    menu.render(&mut f, art);
    if std::env::args().any(|a| a == "--menu-rects") {
        menu.dump_rects();
    }
    std::fs::write(out, platform::png::encode(&f.px, 640, 480)).map_err(|e| format!("{out}: {e}"))?;
    Ok(launch)
}

impl Menu {
    /// Runs a `--menu-click` script; returns the last launch.
    pub fn script(&mut self, clicks: &str) -> Option<Launch> {
        let mut launch = None;
        for item in clicks.split(';') {
            if item.trim() == "wait" {
                self.take_wav();
                self.narration_done();
                continue;
            }
            if let Some(t) = item.strip_prefix('"') {
                for c in t.chars() {
                    self.char(c as u32);
                }
                continue;
            }
            // `X,Y!`: a press held (no release), to draw a button pressed
            if let Some(held) = item.trim().strip_suffix('!') {
                if let Some((x, y)) = held.split_once(',').and_then(|(a, b)| Some((a.trim().parse::<i32>().ok()?, b.trim().parse::<i32>().ok()?))) {
                    launch = self.press(x, y).or(launch);
                }
                continue;
            }
            let (a, b) = item.split_once('>').unwrap_or((item, item));
            let pair = |s: &str| s.split_once(',').and_then(|(a, b)| Some((a.trim().parse::<i32>().ok()?, b.trim().parse::<i32>().ok()?)));
            let (Some((x, y)), Some((x2, y2))) = (pair(a), pair(b)) else { continue };
            launch = self.press(x, y).or_else(|| {
                self.motion(x2, y2);
                self.release(x2, y2)
            });
        }
        launch
    }
}

#[cfg(test)]
#[path = "mainmenu_tests.rs"]
mod tests;
