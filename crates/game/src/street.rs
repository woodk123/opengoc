// SPDX-License-Identifier: GPL-3.0-or-later
//! The Street View (window type 2, `StreetView_ctor` 0x706E30): the isometric close-up of the city
//! (docs/systems/street_view.md).
//!
//! This module holds the art the view needs, the scroll position and the coordinate conversions, the list of
//! things to draw ("draw items", 0x34-byte records of the original, made by 0x71FDF0 / 0x71FFB0 / 0x71FEE0 /
//! 0x71FBC0) built by walking the tiles in screen order (`StreetDraw_collect` 0x5C31B0 / 0x5C2C30), and their
//! order: the original sorts the items front to back with the C runtime `qsort` (0x6FE000) and the comparator
//! 0x720080, then draws each one *under* what is already there (a pixel is only written where the buffer is still
//! empty). Drawing the reversed list back to front with colour 0 transparent gives the same picture, which is what
//! [`crate::street_draw`] does.

use formats::{locations::LocationsDat, people::PeopleSprites, spr::Sprite, tyl::LocationTile, vehicles::VehicleSprites, GameDir};
use sim::map::Map;
use sim::world::{ObjId, World};

/// The street view's art (loaded by `Game_load_map_graphics` 0x5C1E50 / `Map_loadSpriteFiles` 0x5C1E80).
pub struct StreetArt {
    /// `locations.tyl` (game `+0x7C8`): 32×32 pieces; `kind` 1 or 4 are drawn (two 32×16 halves).
    pub pieces: Vec<LocationTile>,
    /// `locations.dat` (game `+0x7B8`): locations (`+0x7DC`), building records (`+0x7BC`), the four special
    /// locations `words` (`+0x80C..+0x812`) and the tile-overlay list `lists[2]` (`+0x828`).
    pub loc: LocationsDat,
    /// `PeopleSprites.dat` (map object `+0x838`: animations `+0x858`, looks `+0x84C`, layer bases `+0x85C`,
    /// sprites `+0x840`).
    pub people: PeopleSprites,
    /// `VehicleAndStreetFurnitureSprites.dat` (`+0x934`: types `+0x940`, sprites `+0x938`).
    pub veh: VehicleSprites,
    /// `shadow.spr` (`+0x844`): drawn under every person.
    pub shadow: Sprite,
    /// `Damage.dat` overlay banks (game `+0x7F0`, 8 bytes each: frame count, sprites `+4` of 0x18 bytes): the frames
    /// of the map markers' effect entities (class 4, `sim::map_markers`). Empty when the file is missing.
    pub damage: Vec<Vec<Sprite>>,
    /// Fan "up to 8 gangs" (run 82 aa): the first of the marker animations of colour slots 4..7 appended to
    /// sprite type 33 ([`StreetArt::add_fan_marks`]); `None` when type 33 has not the original's 20 animations.
    pub fan_marks: Option<usize>,
}

/// The palette index of the red gang's markers (sprite type 33, animations 0, 6, 12 and 16 use only it: test
/// `fan_marks_from_the_red_ones`).
pub const RED_MARK: u8 = 179;

/// Fan, more than four gangs (run 82 aa): the street canvas's palette indices of colour slots 4..7, four entries of
/// `game.pal` that no street art uses (a census of the location pieces, people, vehicle / furniture, shadow and
/// damage sprites: 2, 7, 62, 92 and 94 are free; 2 is a second black). In a game of more than four gangs the street
/// view's palette gives them the remapped red ([`street_palette`]); in any other game they are never drawn.
pub const FAN_MARK_INDEX: [u8; 4] = [7, 62, 92, 94];

/// The street view's palette: `base` itself in a game of up to four gangs; in a game of more, the four
/// [`FAN_MARK_INDEX`] entries set to the red marker colour remapped to colour slots 4..7 (crate::gang_colour).
pub fn street_palette(base: &[u32; 256], wide: bool) -> std::borrow::Cow<'_, [u32; 256]> {
    if !wide {
        return std::borrow::Cow::Borrowed(base);
    }
    let mut p = *base;
    for (k, &i) in FAN_MARK_INDEX.iter().enumerate() {
        p[usize::from(i)] = crate::gang_colour::recolour_rgb(base[usize::from(RED_MARK)], 4 + k);
    }
    std::borrow::Cow::Owned(p)
}

impl StreetArt {
    pub fn load(g: &GameDir) -> Result<StreetArt, String> {
        let read = |p: &str| g.read(p).map_err(|e| format!("{p}: {e}"));
        let pieces = formats::tyl::parse_locations(&read("Graphics/Map Graphics/locations.tyl")?).map_err(|e| e.to_string())?;
        let loc = formats::locations::parse_locations(&read("Graphics/Map Graphics/locations.dat")?).map_err(|e| e.to_string())?;
        let people = formats::people::parse(&read("Graphics/PeopleSprites.dat")?).map_err(|e| e.to_string())?;
        let veh = formats::vehicles::parse(&read("Graphics/VehicleAndStreetFurnitureSprites.dat")?).map_err(|e| e.to_string())?;
        let shadow = formats::spr::parse(&read("Graphics/shadow.spr")?)
            .map_err(|e| e.to_string())?
            .into_iter()
            .next()
            .ok_or("shadow.spr: no sprite")?;
        let damage = read("Graphics/Damage.dat")
            .ok()
            .and_then(|b| formats::locations::parse_damage(&b).ok())
            .map(|d| {
                d.overlays
                    .into_iter()
                    .map(|bank| {
                        bank.into_iter()
                            .map(|s| Sprite { w: s.w, h: s.h, x: s.x, y: s.y, frame_w: s.frame_w, frame_h: s.frame_h, pixels: s.pixels })
                            .collect()
                    })
                    .collect()
            })
            .unwrap_or_default();
        let mut art = StreetArt { pieces, loc, people, veh, shadow, damage, fan_marks: None };
        art.add_fan_marks();
        Ok(art)
    }

    /// The marker animation of colour slot `col` at offset `off` (0 the hood's mark, 6 its count, 12 the car's
    /// mark, 16 its count) in a game of more than four gangs: slots 4..7 take the appended copies, the others
    /// `col + off` as the original.
    pub fn mark_anim(&self, col: usize, off: usize) -> usize {
        match (self.fan_marks, col) {
            (Some(base), 4..=7) => base + 4 * [0, 6, 12, 16].iter().position(|&o| o == off).unwrap_or(0) + (col - 4),
            _ => col + off,
        }
    }

    /// Appends to sprite type 33 the markers of colour slots 4..7: for each of the red animations 0, 6, 12 and 16
    /// one copy per slot whose sprites are the red ones with [`RED_MARK`] turned to the slot's
    /// [`FAN_MARK_INDEX`] (new sprites at the end of the sprite list). Order: offset-major, then slot.
    fn add_fan_marks(&mut self) {
        let Some(t) = self.veh.types.get(33) else { return };
        if t.anims.len() != 20 {
            return;
        }
        let mut anims = Vec::new();
        for off in [0usize, 6, 12, 16] {
            for &idx in &FAN_MARK_INDEX {
                let mut a = self.veh.types[33].anims[off].clone();
                for d in a.dirs.iter_mut() {
                    for f in d.iter_mut() {
                        for sid in f.sprites.iter_mut() {
                            let Some(src) = self.veh.sprites.get(usize::from(*sid)) else { continue };
                            let mut s = src.clone();
                            for p in s.pixels.iter_mut().filter(|p| **p == RED_MARK) {
                                *p = idx;
                            }
                            self.veh.sprites.push(s);
                            *sid = (self.veh.sprites.len() - 1) as u16;
                        }
                    }
                }
                anims.push(a);
            }
        }
        let t = &mut self.veh.types[33];
        self.fan_marks = Some(t.anims.len());
        t.anims.extend(anims);
    }
}

/// Map units of a position: tile · 96 + sub-tile (0..0x5F).
pub fn map_units(tile: i16, sub: u8) -> i32 {
    i32::from(tile) * 0x60 + i32::from(sub as i8)
}

/// The street view's scroll position: the world pixel at the view's top-left (window `+0x110`, always a multiple
/// of 4, and `+0x114`), and the view size. World pixels: a map point (X, Y) in map units lies at
/// (X + Y, (Y − X) / 2 − 0x30); a tile is a 192×96 diamond.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StreetView {
    pub sx: i32,
    pub sy: i32,
    pub w: i32,
    pub h: i32,
    /// Flip Screen (window `+0x13C`, zone 0x6C): the view turned by 180° (world pixel = scroll − view pixel),
    /// buildings from their other side (grid 1 of each location).
    pub flip: bool,
}

impl StreetView {
    /// `0x737F20` (mode 0): the scroll position that puts map point (X, Y) at the view's centre.
    pub fn scroll_for(x: i32, y: i32, w: i32, h: i32, flip: bool) -> (i32, i32) {
        if flip {
            (w / 2 + y + x, (y - x) / 2 + h / 2 + 0x90)
        } else {
            (x + y - w / 2, (y - x) / 2 - h / 2 - 0x30)
        }
    }

    /// The view the ambient sounds and speech are heard from (docs/fan_hires.md, Fan edition): a view up to
    /// 1024 x 768 is itself; a bigger one (`--edition fan --res WxH`) hears from the 800 x 600 street view client
    /// (792 x 551) at the same centre, so the ambient scan (its window, its C-runtime draws on the main thread),
    /// loudness and pan stay those of the original screen.
    pub fn ear(&self) -> StreetView {
        if self.w <= 1024 && self.h <= 768 {
            return *self;
        }
        let (ew, eh) = (792, 551);
        let (dx, dy) = ((self.w - ew) / 2, (self.h - eh) / 2);
        let (sx, sy) = if self.flip { (self.sx - dx, self.sy - dy) } else { (self.sx + dx, self.sy + dy) };
        StreetView { sx, sy, w: ew, h: eh, flip: self.flip }
    }

    /// `0x737FD0` (mode 0): the map point at the view's centre.
    pub fn centre(&self) -> (i32, i32) {
        self.map_at(self.w / 2, self.h / 2)
    }

    /// The map point (X, Y) under view pixel (px, py) (0x737FD0 generalised to any pixel).
    pub fn map_at(&self, px: i32, py: i32) -> (i32, i32) {
        let (a, b) = if self.flip { ((self.sx - px) / 2, self.sy - py - 0x90) } else { ((self.sx + px) / 2, self.sy + py + 0x30) };
        (a - b, a + b)
    }

    /// `StreetView_centre_on` (vtable slot 29, 0x7090C0): clamp (X, Y) to the map (window `+0x12C..+0x138`:
    /// 0 .. blocks · 480), scroll so it is at the centre, x rounded down to a multiple of 4.
    pub fn centre_on(&mut self, x: i32, y: i32, w: &World) {
        let (mx, my) = (w.game.city.blocks_w as i32 * 0x1E0, w.game.city.blocks_h as i32 * 0x1E0);
        let (sx, sy) = Self::scroll_for(x.clamp(0, mx), y.clamp(0, my), self.w, self.h, self.flip);
        self.sx = sx & !3;
        self.sy = sy;
    }

    /// The scroll clamp of a drag / keyboard scroll (0x7079B0, 0x7078E0): the centre must stay on the map.
    pub fn clamp(&mut self, w: &World) {
        let (x, y) = self.centre();
        let (mx, my) = (w.game.city.blocks_w as i32 * 0x1E0, w.game.city.blocks_h as i32 * 0x1E0);
        if x < 0 || y < 0 || x > mx || y > my {
            self.centre_on(x, y, w);
        } else {
            self.sx &= !3;
        }
    }
}

/// What a draw item draws (`+0` of the original's 0x34-byte record).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ItemKind {
    /// 0: a person or a plain map object (0x5C8F80).
    Object = 0,
    /// 1: a type-4 map object (0x5C8F80, `Damage.dat` overlay sprites; run 50 f4: bank `+0xC`, frame `+0xF`, at the
    /// anchor of classes 2..4 plus `+0x18` / minus `+0x1C`, through the same sprite blit 0x5CC720 as the others).
    Entity4 = 1,
    /// 2: a building tile (or a railway / river tile): its location pieces (0x5C7430).
    Building = 2,
    /// 3: a car, truck or tram (0x5C8F80).
    Vehicle = 3,
    /// 4: the shadow of a person or vehicle.
    Shadow = 4,
    /// 5: a street tile (0x5C7430).
    Street = 5,
    /// 6: an object of a tile's second list (`+0x24`).
    Flat = 6,
    /// 7: the tile's overlay location (tile `+6` → `locations.dat` list `+0x828`).
    Overlay = 7,
    /// 8: train or carriage.
    Train = 8,
    /// 9: a marker (type 6 map object).
    Marker = 9,
}

/// The thing an item refers to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Thing {
    /// A map tile (x, y).
    Tile(i16, i16),
    /// A world object.
    Obj(ObjId),
    /// Map object `k` of tile (x, y)'s saved list (street furniture: `TileSub`, 0x18-byte objects of type 1–7).
    Sub(i16, i16, u16),
    /// Follower `k` (load order: chain `+0x18`, then `+0x2C`, then `+0x30`) of the bird flock `ObjId` (a class-6
    /// "Marker" of the save's "Junction" object, `sim::tick::birds`).
    Bird(ObjId, u8),
}

/// One draw item (the fields the comparator and the draw functions use).
#[derive(Debug, Clone, Copy)]
pub struct Item {
    pub kind: ItemKind,
    pub thing: Thing,
    /// `+8`: X − Y (map units): larger = further back.
    pub depth: i32,
    /// `+0xC`, `+0xE`: tile x / y (y + 1 for trains).
    pub tx: i16,
    pub ty: i16,
    /// `+0x14`, `+0x18`: screen column (32 px) and row (32 px; odd columns 16 px higher) of the tile the item
    /// was made for.
    pub col: i32,
    pub row: i32,
    /// `+0x2C`: the elevated railway's tile column (game `+0x2DC` · 5 + 2).
    pub rail: i32,
    /// The object's class byte (`+0x0A`; 0 for tiles).
    pub class: u8,
    /// Stand-in for the object's address (the comparator's last resort): the original compares heap pointers, the
    /// creation order is used here. Decided (run 50 f5): the pointers are the C runtime heap's, which depends on every
    /// allocation since the process started (front end, DirectX, earlier games, freed blocks reused), so no fixed
    /// order exists to match; a loaded save allocates in file order (`organiser::targets`, emulator-checked), which
    /// this follows.
    pub addr: u32,
    /// The object's `+0x24` word (life state bits etc.) and `+0x40` id (ties of kinds 1 / 6).
    pub f24: i32,
    pub f40: i32,
    /// Index of the object in [`Objects::all`] (`u32::MAX` for tiles).
    pub obj: u32,
}

/// `0x720D70` and the inline copies in 0x720080: items west of the elevated railway come before (in front of)
/// those east of it; otherwise the smaller X − Y (lower on the screen) first.
fn rail_depth(a: &Item, b: &Item) -> i32 {
    let r = a.rail;
    let (ax, bx) = (i32::from(a.tx), i32::from(b.tx));
    if ax < r && r <= bx {
        return -1;
    }
    if r <= ax && bx < r {
        return 1;
    }
    (a.depth > b.depth) as i32 - (a.depth < b.depth) as i32
}

fn depth_only(a: &Item, b: &Item) -> i32 {
    (a.depth > b.depth) as i32 - (a.depth < b.depth) as i32
}

fn by_addr(a: &Item, b: &Item) -> i32 {
    (a.addr > b.addr) as i32 - (a.addr < b.addr) as i32
}

/// The draw-item comparator 0x720080 (via the qsort thunk 0x5C2A90): negative = `a` is drawn first (in front).
pub fn compare(a: &Item, b: &Item) -> i32 {
    use ItemKind::*;
    let tx_lt = |a: &Item, b: &Item| if a.tx < b.tx { -1 } else { 1 };
    let tx_le = |a: &Item, b: &Item| if a.tx <= b.tx { -1 } else { 1 };
    match a.kind {
        Object => match b.kind {
            Object => match rail_depth(a, b) {
                0 => by_addr(a, b),
                v => v,
            },
            Entity4 | Building | Vehicle => rail_depth(a, b),
            Shadow | Street | Flat => -1,
            Overlay | Train => tx_lt(a, b),
            Marker => 1,
        },
        Entity4 => match b.kind {
            Object | Building | Vehicle => rail_depth(a, b),
            Entity4 => match rail_depth(a, b) {
                0 => (a.f24 < b.f24) as i32 - (a.f24 > b.f24) as i32,
                v => v,
            },
            Shadow | Street | Flat => -1,
            Overlay | Train => tx_lt(a, b),
            Marker => 1,
        },
        Building => match b.kind {
            Object | Entity4 | Building | Vehicle => rail_depth(a, b),
            Shadow | Street | Flat => -1,
            Overlay | Train => tx_lt(a, b),
            Marker => 1,
        },
        Vehicle => match b.kind {
            Object | Entity4 | Building | Vehicle => rail_depth(a, b),
            Shadow | Street | Flat => -1,
            Overlay | Train => tx_lt(a, b),
            Marker => 1,
        },
        Shadow => match b.kind {
            Object | Entity4 | Building | Vehicle => 1,
            Shadow => shadow_cmp(a, b),
            Street | Flat => -1,
            Overlay | Train | Marker => 1,
        },
        Street => match b.kind {
            Street => rail_depth(a, b),
            _ => 1,
        },
        Flat => match b.kind {
            Street => -1,
            Flat => flat_cmp(a, b),
            _ => 1,
        },
        Overlay => match b.kind {
            Object | Entity4 | Building | Vehicle => tx_le(a, b),
            Shadow | Street | Flat => -1,
            Overlay => depth_only(a, b),
            Train | Marker => 1,
        },
        Train => match b.kind {
            Object | Entity4 | Building | Vehicle => tx_le(a, b),
            Shadow | Street | Flat | Overlay => -1,
            Train => depth_only(a, b),
            Marker => 1,
        },
        Marker => match b.kind {
            Marker => depth_only(a, b),
            _ => -1,
        },
    }
}

/// `0x720A80`: two shadows — people's (class ≥ 0xF) before the others', then rail / depth, then the address.
fn shadow_cmp(a: &Item, b: &Item) -> i32 {
    let (ap, bp) = (a.class >= 0xF, b.class >= 0xF);
    if !ap && bp {
        return 1;
    }
    if ap && !bp {
        return -1;
    }
    match rail_depth(a, b) {
        0 => by_addr(a, b),
        v => v,
    }
}

/// `0x720C10`: two items of the tiles' second list.
fn flat_cmp(a: &Item, b: &Item) -> i32 {
    let v = rail_depth(a, b);
    if v != 0 {
        return v;
    }
    if a.class > 0xE {
        if b.class < 0xF {
            return -1;
        }
        return (a.f40 > b.f40) as i32 - (a.f40 < b.f40) as i32;
    }
    1
}

/// The C runtime `qsort` of the game (0x6FE000, the old MSVC version: median-less middle pivot, insertion of the
/// maximum for 8 elements or fewer). With the comparator not being a total order the result depends on the
/// algorithm, so it is reproduced step by step.
pub fn msvc_qsort<T, F: FnMut(&T, &T) -> i32>(v: &mut [T], mut cmp: F) {
    let n = v.len();
    if n < 2 {
        return;
    }
    let mut stack: Vec<(usize, usize)> = Vec::new();
    let (mut lo, mut hi) = (0usize, n - 1);
    loop {
        let size = hi - lo + 1;
        if size <= 8 {
            // shortsort: move the largest to the end, repeatedly
            let mut h = hi;
            while h > lo {
                let mut max = lo;
                for p in lo + 1..=h {
                    if cmp(&v[p], &v[max]) > 0 {
                        max = p;
                    }
                }
                v.swap(max, h);
                h -= 1;
            }
        } else {
            let mid = lo + size / 2;
            v.swap(mid, lo);
            let mut loguy = lo;
            let mut higuy = hi + 1;
            loop {
                loop {
                    loguy += 1;
                    if !(loguy <= hi && cmp(&v[loguy], &v[lo]) <= 0) {
                        break;
                    }
                }
                loop {
                    higuy -= 1;
                    if !(higuy > lo && cmp(&v[higuy], &v[lo]) >= 0) {
                        break;
                    }
                }
                if higuy < loguy {
                    break;
                }
                v.swap(loguy, higuy);
            }
            v.swap(lo, higuy);
            // MSVC: `if (higuy - 1 - lo >= hi - loguy)` on byte pointers = more elements below than above
            if higuy as isize - lo as isize > hi as isize - loguy as isize {
                if lo + 1 < higuy {
                    stack.push((lo, higuy - 1));
                }
                if loguy < hi {
                    lo = loguy;
                    continue;
                }
            } else {
                if loguy < hi {
                    stack.push((loguy, hi));
                }
                if lo + 1 < higuy {
                    hi = higuy - 1;
                    continue;
                }
            }
        }
        match stack.pop() {
            Some((l, h)) => {
                lo = l;
                hi = h;
            }
            None => return,
        }
    }
}

/// The fields of a drawable object the street code reads.
#[derive(Debug, Clone, Copy)]
pub struct Drawable {
    pub thing: Thing,
    /// `+0x0A`.
    pub class: u8,
    /// `+4`, `+6`, `+8`, `+9`.
    pub x: i16,
    pub y: i16,
    pub sub_x: u8,
    pub sub_y: u8,
    /// `+0x0C` (sprite type / look), `+0x0E` facing, `+0x0F` frame, `+0x10` second facing, `+0x11` animation
    /// (vehicles and map objects), `+0x59` animation (people).
    pub f0c: u16,
    pub dir: u8,
    pub frame: u8,
    pub dir2: u8,
    pub f11: u8,
    pub anim: u8,
    /// `+0x24` (life state bits 27–29), `+0x40` id.
    pub f24: i32,
    pub f40: i32,
    /// Hoods: `+0x84` (bits 0–4 gang, bits 12–16 marker animation) and the "seen by gang" bytes `+0x5C..+0x5F`.
    pub f84: u32,
    pub seen: [u8; 4],
    /// Hoods: the anim-11 marker condition of 0x5C8F80 (current order `+0x54` of type 0x1E, or of type 4 whose head
    /// goal is of kind 1, or of kind 6 with a sub-list headed by kind 1; [`order_marker`]).
    pub order_mark: bool,
    /// Hoods (classes 0x1C / 0x1D / 0x1F): the current weapon `+0xC4` (the `sim::combat::kind` values; 0 = none).
    /// Not carried before run 83 (the unit-info mod needed it); added as a copied, display-safe field. 0 for
    /// non-hoods (law officers carry theirs at `+0x73`, a different field, not copied here). Only read by the
    /// mod layer, hence the allow when the feature is off.
    #[cfg_attr(not(feature = "mods"), allow(dead_code))]
    pub weapon: u8,
    /// Cars / trucks (classes 0xC / 0xD): the passenger whose marker they show ([`first_rider`]).
    pub rider: Option<Rider>,
    /// Projectiles (class 5): `+0x1E`, the height above the ground (the anchor rises by it, 0x5C9135).
    pub height: u8,
    /// Vehicles: `+0x54` (bit 0 of a train / carriage moves its anchor one pixel, 0x5C9199 / 0x5C91E4).
    pub f54: u32,
    /// Birds (class 6): `+0x1C`, the wobble (`sim::tick::bird_wobble`); the body's anchor moves down by it
    /// (0x5C8F80), the shadow's does not (0x5C35D0 case 4).
    pub wobble: i32,
    /// Class 4 (the map markers' effects): the drawing offsets `+0x18` / `+0x1C` (the sprite at anchor + (x, -y)).
    pub off: (i32, i32),
    /// The person's own head goal kind (`+0x54` order's goal list head `+5`; `None`: no order or no goal). Only
    /// read by the mod layer.
    #[cfg_attr(not(feature = "mods"), allow(dead_code))]
    pub goal_kind: Option<u8>,
    /// A close fight at the head (kind 13): the fight health, bits 10–13 of the goal's `+0x10` (0..15; the fight
    /// goal is created with 15, `Person_start_goal` 0x5D7110 / `0x4E0620`, and `Melee_receive` 0x465C20 lowers
    /// it). `None`: not in a fight — there is no health outside one (docs/systems/combat.md "Death and injury").
    #[cfg_attr(not(feature = "mods"), allow(dead_code))]
    pub fight_health: Option<u8>,
    /// The fight's stance, bits 14–15 of the fight goal's `+0x10` (0 standing, 1 hit, 2 down, 3). Only meaningful
    /// with [`Self::fight_health`].
    #[cfg_attr(not(feature = "mods"), allow(dead_code))]
    pub fight_stance: u8,
    pub addr: u32,
}

impl Drawable {
    fn map_x(&self) -> i32 {
        map_units(self.x, self.sub_x)
    }
    fn map_y(&self) -> i32 {
        map_units(self.y, self.sub_y)
    }
    pub fn life(&self) -> u8 {
        ((self.f24 as u32 >> 27) & 7) as u8
    }
}

/// A car's / truck's marker passenger (0x5C8F80 tail, classes 0xC / 0xD): his `+0x84` and "seen by gang" bytes.
#[derive(Debug, Clone, Copy)]
pub struct Rider {
    pub id: ObjId,
    pub f84: u32,
    pub seen: [u8; 4],
}

/// The passenger whose marker a car / truck shows (0x5C8F80, run 69 d): the walk over its list `+0x28` (cursor `+0x30`)
/// stops at the first person of class 0x1C or 0x1F (the decompile's loop ends as soon as one is found).
pub fn first_rider(w: &World, car: ObjId) -> Option<Rider> {
    sim::car_riders::passengers(w, car).into_iter().filter(|p| !w.removed.contains(p)).find_map(|p| {
        let o = w.obj(p);
        if !matches!(o.data.entity()?.kind, 0x1C | 0x1F) {
            return None;
        }
        Some(Rider {
            id: p,
            f84: o.data.hood_base().map(|h| h.flags).unwrap_or(0),
            seen: o.data.civilian().map(|c| c.seen_by_gang.orig4()).unwrap_or([0; 4]),
        })
    })
}

/// The anim-11 marker of an own hood without the tag bit 0x80 (0x5CA29A..0x5CA2E2): his current order `+0x54` has the
/// type `+0x10` = 0x1E, or type 4 and its goal list's head (`GoalList_head` 0x563190 on order `+0x54`) is of kind
/// `+5` = 1, or of kind 6 whose own list (`+0xC`) is headed by a kind-1 goal.
#[cfg_attr(not(test), allow(dead_code))] // run 73 f: the drawing takes `order_marker_of`; the rule on a saved route
pub fn order_marker(route: Option<&formats::save::objects::person::Route>) -> bool {
    use formats::save::objects::person::StepArgs;
    let Some(r) = route else { return false };
    let head = r.steps.first().map(|g| (g.kind, if let StepArgs::F { steps, .. } = &g.args { steps.first().map(|h| h.kind) } else { None }));
    order_marker_rule(r.head.f_10, head)
}

/// [`order_marker`] of person `id` in `w` (run 73 f: his head goal from the people live table when it holds,
/// `sim::tick::people::head_kinds`; his route steps may be older).
pub fn order_marker_of(w: &sim::world::World, id: sim::world::ObjId, route: Option<&formats::save::objects::person::Route>) -> bool {
    let Some(r) = route else { return false };
    match r.head.f_10 {
        0x1E => true,
        4 => order_marker_rule(4, sim::tick::people::head_kinds(w, id)),
        _ => false,
    }
}

/// The rule of [`order_marker`]: order type `f10`, the kind of the head goal and of its own list's first goal.
fn order_marker_rule(f10: u8, head: Option<(u8, Option<u8>)>) -> bool {
    match f10 {
        0x1E => true,
        4 => matches!(head, Some((1, _)) | Some((6, Some(1)))),
        _ => false,
    }
}

/// The drawable objects and the list of each tile.
#[derive(Default)]
pub struct Objects {
    pub all: Vec<Drawable>,
    /// Tile (x, y) → indices into `all` (the tile's list `+0x20`).
    pub by_tile: std::collections::HashMap<(i16, i16), Vec<u32>>,
    /// Tile (x, y) → indices into `all` of its body list `+0x24` (head first): the killed people
    /// (`TilePeople::bodies_at`, tile slot `+0x38` 0x61F1B0; empty after a load, the list is not saved).
    pub bodies: std::collections::HashMap<(i16, i16), Vec<u32>>,
}

impl Objects {
    fn add(&mut self, d: Drawable) {
        self.add_at((d.x, d.y), d);
    }

    /// `d` at the tail of tile `at`'s list.
    fn add_at(&mut self, at: (i16, i16), d: Drawable) {
        self.by_tile.entry(at).or_default().push(self.all.len() as u32);
        self.all.push(d);
    }
}

/// Stand-ins for the heap addresses the comparator's last tie-break compares (`Item::addr`), in allocation order:
/// the tile sub-objects (read with the city, chunk 2: from 0), then the world objects (chunks 5..15, creation
/// order), then what is made in play: the map markers' effects (0x4000_0000 + serial) and the puffs.
const ADDR_OBJ: u32 = 0x1000_0000;
/// Room per world object for what its load allocates right after it (a bird flock's followers).
const ADDR_STEP: u32 = 8;
const ADDR_PUFF: u32 = 0x5000_0000;

/// A drawable world object (a person with an actor part, not retired, a road / rail vehicle, a projectile or a bird
/// flock's leader) on the map.
fn object_drawable(w: &World, size: (i32, i32), id: ObjId) -> Option<Drawable> {
    if w.removed.contains(&id) {
        return None;
    }
    let o = w.obj(id);
    let e = o.data.entity()?;
    let class = e.kind;
    let is_vehicle = (0x08..=0x0E).contains(&class);
    let civ = o.data.civilian();
    let actor = o.data.actor();
    // the projectiles (class 5, `sim::tick::projectile`) are on the tile lists too
    let projectile = match &o.data {
        sim::world::ObjData::T7219(t) => Some(t),
        _ => None,
    };
    // run 68 f: the birds (class 6, the save's "Junction" objects, game list `+0xC4`) are on the tile lists too
    let bird = match &o.data {
        sim::world::ObjData::Junction(j) => Some(j),
        _ => None,
    };
    if !is_vehicle && actor.is_none() && projectile.is_none() && bird.is_none() {
        return None;
    }
    let p = &e.pos;
    on_map(size, p.x, p.y).then_some(())?;
    let f24 = actor.map(actor_word24).unwrap_or(0);
    if actor.is_some() && (f24 as u32 >> 27) & 7 == 3 {
        return None;
    }
    let hood = o.data.hood_base();
    // The head goal and its fight health are only read by the mod layer, so a build without it does not pay for
    // the lookup (the projection is built on every street frame).
    #[cfg(feature = "mods")]
    let (goal_kind, fight_health, fight_stance) = match actor.is_some().then(|| sim::tick::people::head_goal(w, id)).flatten() {
        Some((kind, _, fl)) if kind == 13 => (Some(kind), Some(((fl >> 10) & 0xF) as u8), ((fl >> 14) & 3) as u8),
        Some((kind, _, _)) => (Some(kind), None, 0),
        None => (None, None, 0),
    };
    #[cfg(not(feature = "mods"))]
    let (goal_kind, fight_health, fight_stance) = (None, None, 0);
    Some(Drawable {
        thing: Thing::Obj(id),
        class,
        x: p.x,
        y: p.y,
        sub_x: p.f_4,
        sub_y: p.f_5,
        f0c: e.f_0c,
        dir: e.f_0e,
        frame: e.f_0f,
        dir2: e.f_10,
        f11: e.f_11,
        anim: civ.map(|c| c.base.anim).unwrap_or(0),
        f24,
        f40: o.data.game_id().unwrap_or(0) as i32,
        f84: hood.map(|h| h.flags).unwrap_or(0),
        seen: civ.map(|c| c.seen_by_gang.orig4()).unwrap_or([0; 4]),
        order_mark: civ.is_some_and(|c| order_marker_of(w, id, c.base.route.as_ref())),
        weapon: sim::tick::hood_goals::hood(&o.data).map_or(0, |h| h.weapon),
        rider: if matches!(class, 0xC | 0xD) { first_rider(w, id) } else { None },
        height: projectile.map(|t| t.f_1e).unwrap_or(0),
        f54: o.data.vehicle().map(|v| sim::tick::vehicle_run::unpack_54(v.b_0)).unwrap_or(0),
        wobble: bird.map(|j| j.f_1c as i32).unwrap_or(0),
        off: (0, 0),
        goal_kind,
        fight_health,
        fight_stance,
        addr: ADDR_OBJ + id.0 * ADDR_STEP,
    })
}

/// Follower `k` of bird flock `id` (class 6, `sim::tick::birds`): marker `k` of `birds::markers` (the 0x24-byte
/// "Marker" objects that `Junction_load` 0x624980 makes after the leader's `Entity_load`: chain `+0x18`, then `+0x2C`,
/// then `+0x30`, each marker's own `+0x18` chain after it). Each is an entity of its own on the tile lists (EmuCut,
/// owner's Week 3.011: flock 2542's leader and its `+0x30` follower are both drawn on (42, 39)); run 68 h:
/// `World::tile_people` lists them by their own join stamps (`TilePeople::bird_entries`).
fn bird_follower(w: &World, id: ObjId, k: u8) -> Option<Drawable> {
    let sim::world::ObjData::Junction(j) = &w.obj(id).data else { return None };
    let mk = *sim::tick::run::birds::markers(j).get(k as usize)?;
    let e = &mk.base;
    let k = u32::from(k) + 1;
    Some(Drawable {
        thing: Thing::Bird(id, (k - 1) as u8),
        class: e.kind,
        x: e.pos.x,
        y: e.pos.y,
        sub_x: e.pos.f_4,
        sub_y: e.pos.f_5,
        f0c: e.f_0c,
        dir: e.f_0e,
        frame: e.f_0f,
        dir2: e.f_10,
        f11: e.f_11,
        anim: 0,
        f24: 0,
        f40: 0,
        f84: 0,
        seen: [0; 4],
        order_mark: false,
        rider: None,
        height: 0,
        f54: 0,
        wobble: mk.f_1c as i32,
        weapon: 0,
        off: (0, 0),
        goal_kind: None,
        fight_health: None,
        fight_stance: 0,
        // allocated right after the leader (`operator new` in the load)
        addr: ADDR_OBJ + id.0 * ADDR_STEP + k.min(ADDR_STEP - 1),
    })
}

/// Puff `i` of `game.chunk19.t07` (`sim::puffs`, type 7): sprite type `+0x0C` = 0x20 of the vehicle / street
/// furniture sprites, animation `+0x11`, facing `+0x0E`, frame `+0x0F`; drawn like the furniture (0x5C2C30: type 7
/// is below 0xF and not 4, so a shadow item and an object item).
pub fn puff_drawable(i: usize, o: &formats::save::objects::chunks::Type07, stamp: u64) -> Drawable {
    let e = &o.base;
    Drawable {
        thing: Thing::Sub(e.pos.x, e.pos.y, 0x4000 | i as u16),
        class: e.kind,
        x: e.pos.x,
        y: e.pos.y,
        sub_x: e.pos.f_4,
        sub_y: e.pos.f_5,
        f0c: e.f_0c,
        dir: e.f_0e,
        frame: e.f_0f,
        dir2: e.f_10,
        f11: e.f_11,
        anim: 0,
        f24: 0,
        f40: 0,
        f84: 0,
        seen: [0; 4],
        order_mark: false,
        rider: None,
        height: 0,
        f54: 0,
        wobble: 0,
        off: (0, 0),
        goal_kind: None,
        fight_health: None,
        fight_stance: 0,
        addr: ADDR_PUFF.wrapping_add(stamp as u32),
        weapon: 0,
    }
}

/// The objects standing on each tile, in the order of the tile's list `+0x20` (head first), the order in which
/// `StreetDraw_tile_items` 0x5C2C30 makes their draw items (it matters where the comparator 0x720080 does not order
/// two items; run 34 AC). The original keeps one list per tile and inserts at the head: the tile's sub-objects
/// (street furniture, `Tile_read` 0x61F530, chunk 2) come first, so the entities loaded later (chunks 5..15,
/// `Entity_load` 0x7126D0) and the puffs of chunk 19 are in front of them, and every later join (a move, a new puff
/// of `Tile_impact_puff` 0x6201F0) goes to the head. So a list here is: the world objects and puffs by falling join
/// stamp (`World::tile_people`), then the subs in `TileBase::subs` order. Drawable objects on no list: run 50 f5
/// counted them (Week 25.011 at 0 / 3000 ticks, sadasd.01 and sds.02 at 3000): only the type-0x0F actors (the
/// building controllers, 1948 in Week 25.011), which `Entity_load` 0x7126D0 never attaches, so the original never
/// draws them (they were drawn here on a street tile, e.g. the four at (0, 0)): skipped; any other (none seen)
/// follows in creation order. Entities taken off the map (riders) are not drawn. Furniture made in play (run 49 f3): `Tile_add_rubble` 0x529140 attaches each
/// pile through `Entity_set_pos` (TileSub vt `+4`) -> tile vt `+0x30` = `Tile_add_entity` 0x61EEA0, the list head:
/// in the original a new pile is in front of the people already on its tile until the next save / load (which reads
/// the subs first again); run 50 f6: `World::tile_people` gives each in-play sub a join stamp
/// (`TilePeople::add_sub`, `sim::damage_looks::add_rubble`), so it takes its place among the people by it; the subs
/// read with the city stay at the tail. The new city's furniture is made by the generator before its people join, so
/// the tail order holds there.
pub fn objects_by_tile(w: &World, map: &Map) -> Objects {
    objects_where(w, (map.tiles_w(), map.tiles_h()), None)
}

/// Run 80 e: [`objects_by_tile`] for the tiles x0..=x1, y0..=y1 only (the Rooftop window's view): the lists
/// (`by_tile`, `bodies`) of those tiles are the same drawables in the same order as the whole build's (indices into
/// `all` differ); no other tile has a list. The map size is the city's (`Map::tiles_w` / `tiles_h` of
/// `Map::from_game`), so no map is built. Test `objects_in_rect_are_the_whole_lists`.
///
/// Run 82 j (Fan large city step 7, gate P8): the work is the rectangle's, not the city's: the tile lists are read
/// for the rectangle's tiles only, the subs of the blocks it touches only (their allocation order from a cached count
/// per block, [`sub_offsets`]), and whether an unlisted object is on some tile list is asked only for an object that
/// would be drawn (none on most frames).
pub fn objects_in_rect(w: &World, size: (i32, i32), rect: (i32, i32, i32, i32)) -> Objects {
    objects_where(w, size, Some(rect))
}

/// Run 82 j: the number of subs (`TileBase::subs`) before each block in file order (blocks, then tiles: the
/// allocation order [`objects_where`] gives their `addr`); cached per thread by the blocks' id and versions (a block
/// that was not mutably accessed kept its subs). The versions are compared per call (one word per block).
fn sub_offsets<R>(w: &World, f: impl FnOnce(&[u32]) -> R) -> R {
    struct Cache {
        id: u64,
        ver: Vec<u64>,
        count: Vec<u32>,
        start: Vec<u32>,
    }
    thread_local! {
        static CACHE: std::cell::RefCell<Option<Cache>> = const { std::cell::RefCell::new(None) };
    }
    let blocks = &w.game.city.blocks;
    let ver = blocks.versions();
    let n_of = |bi: usize| blocks[bi].tiles.iter().map(|t| t.base.subs.len() as u32).sum::<u32>();
    CACHE.with(|c| {
        let mut c = c.borrow_mut();
        let fresh = !matches!(&*c, Some(k) if k.id == blocks.id() && k.ver.len() == ver.len() && k.count.len() == blocks.len());
        if fresh {
            *c = Some(Cache { id: blocks.id(), ver: ver.to_vec(), count: (0..blocks.len()).map(n_of).collect(), start: Vec::new() });
        }
        let k = c.as_mut().expect("set above");
        let mut moved = fresh;
        for bi in 0..ver.len() {
            if k.ver[bi] != ver[bi] {
                k.ver[bi] = ver[bi];
                let n = n_of(bi);
                moved |= n != k.count[bi];
                k.count[bi] = n;
            }
        }
        if moved || k.start.len() != k.count.len() + 1 {
            k.start.clear();
            let mut a = 0u32;
            k.start.push(0);
            for &n in &k.count {
                a += n;
                k.start.push(a);
            }
        }
        f(&k.start)
    })
}

/// The map size in tiles of `Map::from_game(&w.game)` (`tiles_w`, `tiles_h`).
pub fn city_size(w: &World) -> (i32, i32) {
    (w.game.city.blocks_w as i32 * 5, w.game.city.blocks_h as i32 * 5)
}

/// `Map::tile(x, y).is_some()` for a map of `size` tiles.
fn on_map(size: (i32, i32), x: i16, y: i16) -> bool {
    let (x, y) = (i32::from(x), i32::from(y));
    x >= 0 && y >= 0 && x < size.0 && y < size.1
}

/// [`objects_by_tile`] keeping only the lists of the tiles where `keep` holds. Every object is still counted as
/// listed / on a body list (that decides which objects go to the unlisted tail), but drawables are made only for kept
/// tiles; a tile's list depends only on what stands on it, so a kept tile's list is the whole build's.
///
/// `rect` (run 82 j): `None` keeps every tile (and reads every list); `Some((x0, y0, x1, y1))` keeps the tiles x0..=x1,
/// y0..=y1 and reads only theirs ([`objects_in_rect`]).
fn objects_where(w: &World, size: (i32, i32), rect: Option<(i32, i32, i32, i32)>) -> Objects {
    let keep = |(x, y): (i16, i16)| rect.is_none_or(|(x0, y0, x1, y1)| (x0..=x1).contains(&i32::from(x)) && (y0..=y1).contains(&i32::from(y)));
    let mut out = Objects::default();
    // the world objects of each tile list and the puffs, head first
    let mut lists: std::collections::BTreeMap<(i16, i16), Vec<(u64, Drawable)>> = Default::default();
    // the objects on a tile or body list, by id (a flag per world object; run 80 e, was a hash set)
    let mut listed = vec![false; w.objects.len()];
    let list = |listed: &mut Vec<bool>, id: ObjId| {
        let i = id.0 as usize;
        if i >= listed.len() {
            listed.resize(i + 1, false);
        }
        listed[i] = true;
    };
    // whether `listed` holds the tile lists' objects (the whole build); a rectangle (run 82 j) reads only its own
    // tiles' lists, `listed` then holds the body lists' objects only (the tile lists are asked below when needed)
    let tiles_marked = rect.is_none();
    let mut tile_list = |x: i16, y: i16, ids: &[ObjId], listed: &mut Vec<bool>| {
        for &id in ids {
            if tiles_marked {
                list(listed, id);
            }
            if !keep((x, y)) {
                continue;
            }
            if let Some(d) = object_drawable(w, size, id) {
                let stamp = w.tile_people.stamp_of(id).unwrap_or(0);
                lists.entry((x, y)).or_default().push((stamp, d));
            }
        }
    };
    match rect {
        None => {
            for ((x, y), ids) in w.tile_people.tiles() {
                tile_list(x, y, ids, &mut listed);
            }
        }
        Some((x0, y0, x1, y1)) => {
            for x in x0.max(i32::from(i16::MIN))..=x1.min(i32::from(i16::MAX)) {
                for y in y0.max(i32::from(i16::MIN))..=y1.min(i32::from(i16::MAX)) {
                    let (x, y) = (x as i16, y as i16);
                    tile_list(x, y, w.tile_people.at(x, y), &mut listed);
                }
            }
        }
    }
    // the bird flocks' followers by their own join stamps (run 68 h: `sim::tick::run::birds_step` moves each between
    // the lists on its own tile change, 0x624CE0 / 0x624550; the load joins them right after their leader)
    for ((id, k), (at, stamp)) in w.tile_people.bird_entries() {
        if !keep(at) {
            continue;
        }
        if let Some(f) = bird_follower(w, id, k) {
            lists.entry(at).or_default().push((stamp, f));
        }
    }
    // run 68 h: the effect entities of game list +0x84 (class 4, `sim::map_markers`) by their join stamps when the
    // sim kept them (made in play / loaded through `World::build_tile_people`)
    let effect_stamps = w.tile_people.effect_stamps(w.map_markers.effects.len());
    if let Some(st) = effect_stamps {
        for (k, e) in w.map_markers.effects.iter().enumerate() {
            if on_map(size, e.x, e.y) && keep((e.x, e.y)) {
                lists.entry((e.x, e.y)).or_default().push((st[k], effect_drawable(k, e)));
            }
        }
    }
    for (i, o) in w.game.chunk19.t07.iter().enumerate() {
        if !on_map(size, o.base.pos.x, o.base.pos.y) || !keep((o.base.pos.x, o.base.pos.y)) {
            continue;
        }
        // a puff set up outside `sim::puffs` has no stamp: taken as the newest
        let stamp = w.tile_people.puff_stamp(i).unwrap_or(u64::MAX);
        lists.entry((o.base.pos.x, o.base.pos.y)).or_default().push((stamp, puff_drawable(i, o, stamp)));
    }
    let mut tail_subs = Vec::new();
    let mut in_play_subs = std::collections::HashSet::new();
    // the subs (at the tails, below); their x / y are the tile's own `+4` / `+5` (`Tile_read`), their list the tile's (the
    // block's tile order, not those bytes: run 34 AC, bug GX5)
    let bw = (w.game.city.blocks_w as usize).max(1);
    let nb = w.game.city.blocks.len();
    // the blocks to read, in file order, each with its first sub's allocation number: every block, or (run 82 j)
    // the blocks the rectangle touches
    let block_list: Vec<(usize, u32)> = match rect {
        None => {
            let mut a = 0u32;
            (0..nb)
                .map(|bi| {
                    let s = a;
                    a += w.game.city.blocks[bi].tiles.iter().map(|t| t.base.subs.len() as u32).sum::<u32>();
                    (bi, s)
                })
                .collect()
        }
        Some((x0, y0, x1, y1)) => {
            let bh = (nb / bw) as i32;
            let (bx0, bx1) = (x0.max(0) / 5, x1.min(bw as i32 * 5 - 1).div_euclid(5));
            let (by0, by1) = (y0.max(0) / 5, y1.min(bh * 5 - 1).div_euclid(5));
            if bx0 > bx1 || by0 > by1 {
                Vec::new()
            } else {
                sub_offsets(w, |start| (by0..=by1).flat_map(|by| (bx0..=bx1).map(move |bx| by as usize * bw + bx as usize)).filter(|&bi| bi < nb).map(|bi| (bi, start[bi])).collect())
            }
        }
    };
    for (bi, mut addr) in block_list {
        let b = &w.game.city.blocks[bi];
        for (k, t) in b.tiles.iter().enumerate() {
            let at = (((bi % bw) * 5 + k % 5) as i16, ((bi / bw) * 5 + k / 5) as i16);
            let (x, y) = ((t.base.b_4 as i16), (t.base.b_5 as i16));
            let n = t.base.subs.len() as u32;
            if !keep(at) {
                addr += n;
                continue;
            }
            for (j, s) in t.base.subs.iter().enumerate() {
                let d = Drawable {
                    thing: Thing::Sub(at.0, at.1, j as u16),
                    class: s.kind,
                    x,
                    y,
                    sub_x: s.pos.c,
                    sub_y: s.pos.d,
                    f0c: s.w_c,
                    dir: s.b_e,
                    frame: s.b_f,
                    dir2: s.b_10,
                    f11: s.b_11,
                    anim: 0,
                    f24: 0,
                    f40: 0,
                    f84: 0,
                    seen: [0; 4],
                    order_mark: false,
                    rider: None,
                    height: 0,
                    f54: 0,
                    wobble: 0,
                    off: (0, 0),
                    goal_kind: None,
                    fight_health: None,
                    fight_stance: 0,
                    // allocated in file order, the reverse of the list's
                    addr: addr + (n - 1 - j as u32),
                    weapon: 0,
                };
                // a sub made in play joined the head of the list (`Tile_add_rubble` 0x529140 -> `Tile_add_entity`
                // 0x61EEA0, run 50 f6): by its join stamp among the people; the others at the tail
                match w.tile_people.sub_stamp(at.0, at.1, j, n as usize) {
                    Some(stamp) => {
                        in_play_subs.insert((at.0, at.1, j as u16));
                        lists.entry(at).or_default().push((stamp, d))
                    }
                    None => tail_subs.push((at, d)),
                }
            }
            addr += n;
        }
    }
    for (at, mut v) in lists {
        v.sort_by(|a, b| b.0.cmp(&a.0));
        for (_, d) in v {
            out.add_at(at, d);
        }
    }
    // the body lists (tile `+0x24`)
    for i in 0..w.objects.len() {
        let id = ObjId(i as u32);
        let Some(at) = w.tile_people.body_tile(id) else { continue };
        if out.bodies.contains_key(&at) {
            continue;
        }
        let kept = keep(at);
        for &b in w.tile_people.bodies_at(at.0, at.1) {
            list(&mut listed, b);
            if !kept {
                continue;
            }
            if let Some(d) = object_drawable(w, size, b) {
                out.bodies.entry(at).or_default().push(out.all.len() as u32);
                out.all.push(d);
            }
        }
    }
    // run 82 j: for a rectangle, the objects on some tile list (what the whole build marks in `listed`), made only
    // when an object that would be drawn is not on the list its `tile_of` names (the same answers; none on most
    // frames)
    let mut on_tile_list: Option<Vec<bool>> = None;
    for i in 0..w.objects.len() {
        let id = ObjId(i as u32);
        if listed[i] || w.tile_people.is_off_map(id) {
            continue;
        }
        // it goes to the list of its own tile (`Objects::add`): made only when that tile is kept
        if !w.removed.contains(&id) && w.obj(id).data.entity().is_some_and(|e| !keep((e.pos.x, e.pos.y))) {
            continue;
        }
        if !tiles_marked && w.tile_people.tile_of(id).is_some_and(|(x, y)| w.tile_people.at(x, y).contains(&id)) {
            continue;
        }
        if let Some(d) = object_drawable(w, size, id) {
            // the actors (type 0x0F: the building controllers) are never on a tile list (`Entity_load` 0x7126D0),
            // so 0x5C2C30 never draws them
            if d.class == 0x0F {
                continue;
            }
            if !tiles_marked {
                let on = on_tile_list.get_or_insert_with(|| {
                    let mut v = vec![false; w.objects.len()];
                    for (_, ids) in w.tile_people.tiles() {
                        for &e in ids {
                            if let Some(f) = v.get_mut(e.0 as usize) {
                                *f = true;
                            }
                        }
                    }
                    v
                });
                if on[i] {
                    continue;
                }
            }
            out.add(d);
        }
    }
    for (at, d) in tail_subs {
        out.add_at(at, d);
    }
    // the effect entities of game list +0x84 (the fire / smoke of a map marker, sim::map_markers; type byte 4). Run
    // 68 g: in front of their tiles' lists, the newest first: each joins the head when it is made (and the loader
    // reads them with chunk 19, after the entities of chunks 5..15, in file order = creation order). EmuCut, Week
    // 25.011 40 / 120 ticks after a dynamite throw: only this order gives the original's sorted list (at the tails,
    // or at the heads oldest first, the qsort breaks depth ties near them differently). The effects have no join
    // stamps (`World::tile_people`), so they are put behind the rubble made in play on their tile (a bomb's piles
    // come after its marker's effects, `bomb_rubble_is_drawn`) and in front of everything else.
    for (k, e) in w.map_markers.effects.iter().enumerate() {
        if effect_stamps.is_some() || !on_map(size, e.x, e.y) || !keep((e.x, e.y)) {
            continue;
        }
        let i = out.all.len() as u32;
        out.all.push(effect_drawable(k, e));
        let l = out.by_tile.entry((e.x, e.y)).or_default();
        let all = &out.all;
        let at = l
            .iter()
            .rposition(|&j| matches!(all[j as usize].thing, Thing::Sub(x, y, s) if in_play_subs.contains(&(x, y, s))))
            .map_or(0, |p| p + 1);
        l.insert(at, i);
    }
    out
}

/// An effect entity of `sim::map_markers` as a class-4 drawable: bank `+0xC`, frame `+0xF`; the drawing offsets
/// `+0x18` / `+0x1C` in `off`, the serial `+0x24` in `f24`, the bytes `+0x28` and `+0x20` in `f84` (bits 0–7 / 8–15).
pub fn effect_drawable(k: usize, e: &sim::map_markers::Effect) -> Drawable {
    {
        Drawable {
            thing: Thing::Sub(e.x, e.y, 0x8000 | k as u16),
            class: 4,
            x: e.x,
            y: e.y,
            sub_x: e.sx,
            sub_y: e.sy,
            f0c: e.bank as u16,
            dir: 0,
            frame: e.frame,
            dir2: 0,
            f11: 0,
            anim: 0,
            // `+0x24`: the serial, which the comparator 0x720080 compares between two kind-1 items of one depth
            // (run 68 g, EmuCut: not the offset `+0x18`, which gave other orders)
            f24: e.serial as i32,
            f40: 0,
            f84: u32::from(e.b_28) | u32::from(e.side) << 8,
            weapon: 0,
            seen: [0; 4],
            order_mark: false,
            rider: None,
            height: 0,
            f54: 0,
            wobble: 0,
            off: (e.dx, e.dy),
            goal_kind: None,
            fight_health: None,
            fight_stance: 0,
            addr: 0x4000_0000 + e.serial,
        }
    }
}

/// The `+0x24` word of an actor: the save keeps it as bytes (`bits_24`, docs/formats/save_objects.md); only the
/// life state (bits 27–29, `bits_24b`) is used here.
fn actor_word24(a: &formats::save::objects::person::Actor) -> i32 {
    ((u32::from(a.bits_24b) & 7) << 27) as i32
}

/// One tile as the street code reads it.
pub struct TileLook<'a> {
    pub kind: u8,
    pub street_kind: u8,
    /// `+6`: overlay location index into `locations.dat` list `+0x828` (−1 = none).
    pub b6: i8,
    /// `+0x0C..+0x1E` (`TilePath`): location per level, row offset per level, building record, the two
    /// alternative pieces, level bit mask.
    pub pieces: &'a [u16],
    pub offsets: &'a [u8],
    pub path_e: u16,
    pub path_10: u16,
    pub mask: u8,
    /// Building tiles: state (`+0x38` bits 0–2, virtual `+0xC8`) and `+0x38` bit 14 (0x529110).
    pub state: u8,
    pub bit14: bool,
    /// The block's map-marker count (`+0x78`): blocks with markers are never cut away.
    pub block_markers: u8,
}

/// Index of the saved tiles by position.
pub struct TileIndex {
    pub w: i32,
    pub h: i32,
    /// Blocks per row (at least 1).
    bw: i32,
}

impl TileIndex {
    /// Tile (x, y) is tile `(y % 5) · 5 + x % 5` of block `(y / 5) · blocks_w + x / 5`, by the block's tile order
    /// (`Map_tile_at`), not the tiles' position bytes (run 34 AC, bug GX5); a block's tiles past its 25th or past its
    /// list are none. Run 82 j: computed per lookup (it was a table of the whole map, made per Rooftop frame: 128 000
    /// entries on a Fan Huge city).
    pub fn new(w: &World) -> TileIndex {
        let c = &w.game.city;
        TileIndex { w: c.blocks_w as i32 * 5, h: c.blocks_h as i32 * 5, bw: (c.blocks_w as i32).max(1) }
    }

    pub fn get<'a>(&self, w: &'a World, x: i32, y: i32) -> Option<TileLook<'a>> {
        if x < 0 || y < 0 || x >= self.w || y >= self.h {
            return None;
        }
        let (b, k) = ((y / 5) * self.bw + x / 5, (y % 5) * 5 + x % 5);
        let blk = w.game.city.blocks.get(b as usize)?;
        let t = blk.tiles.get(..blk.tiles.len().min(25))?.get(k as usize)?;
        let st = sim::map::Tile::from_saved(t);
        Some(TileLook {
            kind: t.kind,
            street_kind: st.street_kind,
            b6: t.base.b_6 as i8,
            pieces: &t.base.path_words,
            offsets: &t.base.path_bytes,
            path_e: t.base.path_e,
            path_10: t.base.path_10,
            mask: t.base.path_12,
            state: (st.bits38 & 7) as u8,
            bit14: st.bits38 & 0x4000 != 0,
            block_markers: blk.b_78,
        })
    }
}

/// The draw list of one frame: the tiles in the order of `StreetDraw_collect` 0x5C31B0 with the items of each
/// (0x5C2C30: the objects standing on it — shadow then object —, then the tile itself, then its overlay), sorted
/// front to back. `(sx, sy)` = render origin (the scroll position with y − 1, as 0x5C5400 passes it), `cols` /
/// `rows` = (w >> 5) + 7, (h >> 5) + 5. `flip`: the mirrored view (window `+0x13C`): tiles are walked the other
/// way and the items' X, Y, depth, tile x / y and rail column are negated.
#[allow(clippy::too_many_arguments)]
pub fn collect(
    w: &World,
    tiles: &TileIndex,
    objs: &Objects,
    sx: i32,
    sy: i32,
    cols: i32,
    rows: i32,
    flip: bool,
) -> Vec<Item> {
    let rail = w.game.chunk0.g_2dc as i32 * 5 + 2;
    let mut items: Vec<Item> = Vec::new();
    walk(sx, sy, cols, rows, flip, |x, y, col, row| tile_items(&mut items, w, tiles, objs, x, y, col, row, rail, flip));
    if let Some(path) = std::env::var_os("STREET_SORT_SPEC") {
        // oracle input for tools/ghidra_scripts/EmuSort.java (unsorted items)
        let _ = std::fs::write(path, sort_spec(&items));
    }
    msvc_qsort(&mut items, compare);
    items
}

/// Run 80 e: the tiles [`collect`] reads the object lists of (`tile_items` looks up `(x as i16, y as i16)` only), as
/// a rectangle x0..=x1, y0..=y1 (empty, x0 > x1, when none): [`objects_in_rect`] of it gives `collect` the same
/// lists as [`objects_by_tile`].
pub fn collect_rect(sx: i32, sy: i32, cols: i32, rows: i32, flip: bool) -> (i32, i32, i32, i32) {
    let mut r = (i32::MAX, i32::MAX, i32::MIN, i32::MIN);
    walk(sx, sy, cols, rows, flip, |x, y, _, _| {
        let (x, y) = (i32::from(x as i16), i32::from(y as i16));
        r = (r.0.min(x), r.1.min(y), r.2.max(x), r.3.max(y));
    });
    r
}

/// The main list of each street tile before sorting, as walked at
/// 0x5C2CC3. Bodies and people inside buildings do not get this call.
pub fn periodic_people(w: &World, tiles: &TileIndex, view: &StreetView) -> Vec<ObjId> {
    let mut ids = Vec::new();
    walk(view.sx, view.sy - 1, (view.w >> 5) + 7, (view.h >> 5) + 5, view.flip, |x, y, _, _| {
        if !tiles.get(w, x, y).is_some_and(|t| t.kind == 0) {
            return;
        }
        for &id in w.tile_people.at(x as i16, y as i16) {
            if !w.is_removed(id) && w.obj(id).data.entity().is_some_and(|e| {
                e.kind >= 0x0F && i32::from(e.pos.x) == x && i32::from(e.pos.y) == y
            }) {
                ids.push(id);
            }
        }
    });
    ids
}

/// The tile walk of `StreetDraw_collect` 0x5C31B0: `f(x, y, col, row)` for each tile in [`collect`]'s order.
fn walk(sx: i32, sy: i32, cols: i32, rows: i32, flip: bool, mut f: impl FnMut(i32, i32, i32, i32)) {
    let step = if flip { -1 } else { 1 };
    let a = sx + 96000;
    let iv5 = (a - a % 0xC0 - 96000) >> 1;
    let b = sy + 96000;
    let iv6 = b - b % 0x60;
    let t = iv5 - 96000 + iv6;
    let t = (t + if t < 0 { 31 } else { 0 }) >> 5;
    let mut y0 = t / 3;
    let u = iv5 - (iv6 - 96000);
    let u = (u + if u < 0 { 31 } else { 0 }) >> 5;
    let mut x0 = u / 3;
    let mut row = if flip { 3 } else { 0 };
    while row < rows + 16 {
        let (mut x, mut y, mut col) = (x0, y0, 0);
        while col < cols {
            f(x, y, col, row);
            col += 6;
            x += step;
            y += step;
        }
        x0 -= step;
        let (mut x, mut y, mut col) = (x0, y0, -3);
        while col < cols {
            f(x, y, col, row + 2);
            col += 6;
            x += step;
            y += step;
        }
        row += 3;
        y0 += step;
    }
}

/// The items as `EmuSort.java` reads them: "kind depth tx ty rail class f24 f40 objrank" per line; objrank orders
/// the object addresses like `Item::addr` (tiles after all objects).
pub fn sort_spec(items: &[Item]) -> String {
    let mut addrs: Vec<u32> = items.iter().filter(|i| i.obj != u32::MAX).map(|i| i.addr).collect();
    addrs.sort_unstable();
    addrs.dedup();
    let mut out = String::new();
    let mut tile_rank = addrs.len();
    for it in items {
        let rank = if it.obj != u32::MAX {
            addrs.binary_search(&it.addr).unwrap_or(0)
        } else {
            tile_rank += 1;
            tile_rank
        };
        out += &format!("{} {} {} {} {} {} {} {} {}
", it.kind as u8, it.depth, it.tx, it.ty, it.rail, it.class, it.f24, it.f40, rank);
    }
    out
}

/// Parses a [`sort_spec`] line back into an item (tests).
#[cfg(test)]
fn item_from_spec(l: &str) -> Item {
    let v: Vec<i64> = l.split_whitespace().map(|x| x.parse().unwrap()).collect();
    let kind = [
        ItemKind::Object,
        ItemKind::Entity4,
        ItemKind::Building,
        ItemKind::Vehicle,
        ItemKind::Shadow,
        ItemKind::Street,
        ItemKind::Flat,
        ItemKind::Overlay,
        ItemKind::Train,
        ItemKind::Marker,
    ][v[0] as usize];
    Item {
        kind,
        thing: Thing::Tile(0, 0),
        depth: v[1] as i32,
        tx: v[2] as i16,
        ty: v[3] as i16,
        col: 0,
        row: 0,
        rail: v[4] as i32,
        class: v[5] as u8,
        addr: v[8] as u32,
        f24: v[6] as i32,
        f40: v[7] as i32,
        obj: 0,
    }
}

#[allow(clippy::too_many_arguments)]
fn tile_items(
    items: &mut Vec<Item>,
    w: &World,
    tiles: &TileIndex,
    objs: &Objects,
    x: i32,
    y: i32,
    col: i32,
    row: i32,
    rail: i32,
    flip: bool,
) {
    let Some(tl) = tiles.get(w, x, y) else { return };
    let sg: i32 = if flip { -1 } else { 1 };
    let rail = rail * sg;
    let push = |items: &mut Vec<Item>, it: Item| {
        if items.len() + 1 < 0x1000 {
            items.push(it);
        }
    };
    let (tx, ty) = (x as i16, y as i16);
    let obj_item = |di: u32, kind: ItemKind, dy: i16| {
        let d = &objs.all[di as usize];
        let (mx, my) = (d.map_x(), d.map_y() + i32::from(dy) * 0x60);
        Item {
            kind,
            thing: d.thing,
            depth: (mx - my) * sg,
            tx: d.x * sg as i16,
            ty: (d.y + dy) * sg as i16,
            col,
            row,
            rail,
            class: d.class,
            addr: d.addr,
            f24: d.f24,
            f40: d.f40,
            obj: di,
        }
    };
    // 0x71FBC0: the item kind of an object by its class
    let kind_of = |c: u8| -> (ItemKind, i16) {
        match c {
            4 => (ItemKind::Entity4, 0),
            6 => (ItemKind::Marker, 0),
            8 | 0xB..=0xE => (ItemKind::Vehicle, 0),
            9 | 0xA => (ItemKind::Train, 1),
            _ => (ItemKind::Object, 0),
        }
    };
    // class 4 (the map markers' effects, 0x5C2C30): only with `+0x28` set, and `+0x20` (the side) clear in the
    // normal view, set in the flipped one (run 68 g); no shadow. The others are drawn by their building tile
    // (`draw_tile`, state 2).
    let effect_shown = |d: &Drawable| d.f84 & 0xFF != 0 && (d.f84 & 0xFF00 != 0) == flip;
    if let Some(list) = objs.by_tile.get(&(tx, ty)) {
        if tl.kind == 0 {
            for &di in list {
                let d = &objs.all[di as usize];
                if d.x != tx || d.y != ty {
                    continue;
                }
                if d.class < 0xF {
                    if d.class != 4 {
                        push(items, obj_item(di, ItemKind::Shadow, 0));
                        let (k, dy) = kind_of(d.class);
                        push(items, obj_item(di, k, dy));
                    } else if effect_shown(d) {
                        push(items, obj_item(di, ItemKind::Entity4, 0));
                    }
                } else {
                    push(items, obj_item(di, ItemKind::Shadow, 0));
                    push(items, obj_item(di, ItemKind::Object, 0));
                }
            }
        } else {
            for &di in list {
                let d = &objs.all[di as usize];
                if matches!(d.class, 6 | 9 | 0xA) {
                    let (k, dy) = kind_of(d.class);
                    push(items, obj_item(di, k, dy));
                } else if d.class == 4 && effect_shown(d) {
                    // run 68 g: a building tile's list draws the class-4 effects too, under the same test as a
                    // street tile's (0x5C2C30; EmuCut, Week 25.011 40 ticks after a dynamite throw: 53 effects of
                    // the explosion on building tile (101, 62))
                    push(items, obj_item(di, ItemKind::Entity4, 0));
                }
            }
        }
    }
    // the body list `+0x24` of a street tile (0x61F250 / 0x61F270, head first): kind 6 items (0x71FBC0 flag 1), no
    // shadow, whatever their position; 0x5C2C30 walks it after the entity list, also when that list is empty (run
    // 69 a: the port drew it only on a tile with a live-object list)
    if tl.kind == 0 {
        for &di in objs.bodies.get(&(tx, ty)).map_or(&[][..], |v| v.as_slice()) {
            push(items, obj_item(di, ItemKind::Flat, 0));
        }
    }
    // 0x71FDF0: the tile itself
    let kind = if tl.kind == 0 && tl.street_kind < 0x38 {
        ItemKind::Street
    } else if tl.kind == 0 || (1..=13).contains(&tl.kind) {
        ItemKind::Building
    } else {
        ItemKind::Object
    };
    let (mx, my) = (x * 0x60 + 0x30, y * 0x60 + 0x30);
    let base = Item {
        kind,
        thing: Thing::Tile(tx, ty),
        depth: (mx - my) * sg,
        tx: tx * sg as i16,
        ty: ty * sg as i16,
        col,
        row,
        rail,
        class: 0,
        addr: 0,
        f24: 0,
        f40: 0,
        obj: u32::MAX,
    };
    if kind != ItemKind::Object {
        push(items, base);
    }
    // 0x71FFB0: the overlay location of tile `+6`
    if tl.b6 != -1 {
        push(items, Item { kind: ItemKind::Overlay, ..base });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Run 82 aa (Fan, more than four gangs): the red markers (type 33, animations 0, 6, 12, 16) use only
    /// [`RED_MARK`]; the colour slots 4..7 get copies with [`FAN_MARK_INDEX`] in its place; no street art uses the
    /// four indexes (so a game of up to four gangs never draws them and the street palette changes nothing there).
    #[test]
    fn fan_marks_from_the_red_ones() {
        let Ok(g) = GameDir::locate(&["--game-dir".into(), concat!(env!("CARGO_MANIFEST_DIR"), "/../../re/original").into()]) else { return };
        if !g.has_executable() {
            return;
        }
        let a = StreetArt::load(&g).unwrap();
        assert_eq!(a.fan_marks, Some(20));
        let t = &a.veh.types[33];
        assert_eq!(t.anims.len(), 36);
        let mut used = [false; 256];
        for p in a.pieces.iter().map(|t| &t.pixels).chain(a.people.sprites.iter().map(|s| &s.pixels)).chain(std::iter::once(&a.shadow.pixels)) {
            p.iter().for_each(|&v| used[usize::from(v)] = true);
        }
        let originals = a.veh.sprites.len() - t.anims[20..].iter().flat_map(|an| an.dirs.iter().flatten()).map(|f| f.sprites.len()).sum::<usize>();
        for s in &a.veh.sprites[..originals] {
            s.pixels.iter().for_each(|&v| used[usize::from(v)] = true);
        }
        for s in a.damage.iter().flatten() {
            s.pixels.iter().for_each(|&v| used[usize::from(v)] = true);
        }
        for &i in &FAN_MARK_INDEX {
            assert!(!used[usize::from(i)], "street art uses index {i}");
        }
        for (k, off) in [0usize, 6, 12, 16].into_iter().enumerate() {
            for c in 0..8 {
                let an = a.mark_anim(c, off);
                assert_eq!(an, if c < 4 { c + off } else { 20 + 4 * k + c - 4 });
                if c < 4 {
                    continue;
                }
                for (d, rd) in t.anims[an].dirs.iter().zip(&t.anims[off].dirs) {
                    for (f, rf) in d.iter().zip(rd) {
                        for (&s, &r) in f.sprites.iter().zip(&rf.sprites) {
                            let (s, r) = (&a.veh.sprites[usize::from(s)], &a.veh.sprites[usize::from(r)]);
                            assert!(r.pixels.iter().all(|&p| p == 0 || p == RED_MARK), "red marker pixels");
                            let want: Vec<u8> = r.pixels.iter().map(|&p| if p == RED_MARK { FAN_MARK_INDEX[c - 4] } else { p }).collect();
                            assert_eq!(s.pixels, want);
                        }
                    }
                }
            }
        }
        // the street palette: unchanged up to four gangs, the four indexes recoloured with more
        let rgb: [u32; 256] = std::array::from_fn(|i| if i == usize::from(RED_MARK) { 0xFF0000 } else { i as u32 });
        assert!(matches!(street_palette(&rgb, false), std::borrow::Cow::Borrowed(_)));
        let p = street_palette(&rgb, true);
        assert_eq!(p.iter().zip(&rgb).filter(|(a, b)| a != b).count(), 4);
        assert_eq!(p[usize::from(FAN_MARK_INDEX[3])], crate::gang_colour::recolour_rgb(0xFF0000, 7));
    }

    /// Emulated 0x6FE000 / 0x541860: six records with equal names end as [1,2,3,4,5,0].
    #[test]
    fn qsort_equal_names_match_original() {
        let mut rows = [0usize, 1, 2, 3, 4, 5];
        msvc_qsort(&mut rows, |_: &usize, _: &usize| 0);
        assert_eq!(rows, [1, 2, 3, 4, 5, 0]);
    }

    #[test]
    fn qsort_sorts_total_orders_like_std() {
        let mut v: Vec<i32> = (0..200).map(|i| (i * 7919 + 13) % 101).collect();
        let mut s = v.clone();
        s.sort();
        msvc_qsort(&mut v, |a, b| (a > b) as i32 - (a < b) as i32);
        assert_eq!(v, s);
        let mut v = vec![3, 1, 2];
        msvc_qsort(&mut v, |a, b| (a > b) as i32 - (a < b) as i32);
        assert_eq!(v, vec![1, 2, 3]);
    }

    /// Golden test: the draw items of a real frame (Week 25.011, 300 ticks, view on tile 148,45) sorted by the
    /// original qsort 0x6FE000 + comparator 0x720080 in the emulator (tools/ghidra_scripts/EmuSort.java).
    #[test]
    fn sort_matches_original() {
        // case 2: at the elevated railway (167,60) with tile overlays; case 3: the bridge (67,82) at 1024×768
        for (spec, order) in [
            (include_str!(concat!(env!("OUT_DIR"), "/fixtures/tests/street_sort/case1.spec")), include_str!(concat!(env!("OUT_DIR"), "/fixtures/tests/street_sort/case1.order"))),
            (include_str!(concat!(env!("OUT_DIR"), "/fixtures/tests/street_sort/case2.spec")), include_str!(concat!(env!("OUT_DIR"), "/fixtures/tests/street_sort/case2.order"))),
            (include_str!(concat!(env!("OUT_DIR"), "/fixtures/tests/street_sort/case3.spec")), include_str!(concat!(env!("OUT_DIR"), "/fixtures/tests/street_sort/case3.order"))),
        ] {
            let mut v: Vec<(usize, Item)> = spec.lines().filter(|l| !l.trim().is_empty()).map(item_from_spec).enumerate().collect();
            msvc_qsort(&mut v, |a, b| compare(&a.1, &b.1));
            let got: Vec<usize> = v.iter().map(|x| x.0).collect();
            let want: Vec<usize> = order.split_whitespace().map(|x| x.parse().unwrap()).collect();
            assert_eq!(got, want);
        }
    }

    #[test]
    fn centre_round_trip() {
        for flip in [false, true] {
            let v = StreetView { sx: 0, sy: 0, w: 792, h: 575, flip };
            let (sx, sy) = StreetView::scroll_for(1000, 2000, v.w, v.h, flip);
            let v = StreetView { sx, sy, ..v };
            let (x, y) = v.centre();
            assert!((x - 1000).abs() <= 1 && (y - 2000).abs() <= 1, "{flip}: {x},{y}");
        }
    }
}

#[cfg(test)]
mod click_tests {
    use super::*;

    /// 20 sampled pixels per client size and flip: the map point under a pixel (`StreetView::map_at`, the documented
    /// inverse of `MapView_scroll_for_centre` 0x737F20 / `MapView_centre_of_scroll` 0x737FD0) and back through
    /// `scroll_for` + `centre` gives the same point (the view keeps its scroll x as a multiple of 4, hence the 2-pixel
    /// tolerance). This pins the click mapping to the two routines the original uses for the caption and the info
    /// panel; the emulator comparison of 0x7381B0 itself is still TODO(verify) (docs/ui-parity.md).
    #[test]
    fn click_mapping_is_the_scroll_formulas_inverse() {
        let mut checked = 0;
        for &(w, h) in &[(792, 551), (632, 431)] {
            for flip in [false, true] {
                let v = StreetView { sx: 12000, sy: 4000, w, h, flip };
                for k in 0..20 {
                    let (px, py) = ((k * 37) % w, (k * 53) % h);
                    let (x, y) = v.map_at(px, py);
                    let (sx, sy) = StreetView::scroll_for(x, y, w, h, flip);
                    let v2 = StreetView { sx: sx & !3, sy, w, h, flip };
                    let (cx, cy) = v2.centre();
                    assert!((cx - x).abs() <= 2 && (cy - y).abs() <= 2, "{w}x{h} flip {flip} pixel {px},{py}: map {x},{y} -> {cx},{cy}");
                    checked += 1;
                }
            }
        }
        assert_eq!(checked, 80);
    }
}
