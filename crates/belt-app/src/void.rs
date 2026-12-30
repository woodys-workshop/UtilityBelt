//! The Void panel: what the tool has for the void, the space far below a level, where a Buzz
//! with a health below 0 falls on and the game collects pickups of the level for him. The
//! cheat that takes him there, the boxes of the void view of the map, what he collects at his
//! depth, and the stretches of his Y, by turns without a pickup in his reach and with one.

use belt_protocol::Part;
use eframe::egui::{self, Align, Color32, Layout, RichText, Sense, Stroke, vec2};
use egui_extras::{Column, TableBuilder};
use serde::{Deserialize, Serialize};

use crate::cheats::{self, VIEW_LEVEL};
use crate::shell::{Shared, about, clicked};
use crate::world::{Kind, Level, Pickup};

/// How many times the line of what is next looks on along Buzz's way for the end of a band:
/// far down, the bands of a level's pickups leave no Y between them. And how many steps a
/// frame takes for the rows of the table that are below Buzz's Y.
const LOOKS: usize = 64;
const STEPS: usize = 480;
/// How many rows the table has at most, with the two that stand where rows are left out.
const ROWS: usize = 50;
/// The heights of the line with the titles and of a row of the table, without the space
/// below them, the width of the bar beside it, and the space between two columns.
const HEADER: f32 = 20.0;
const ROW: f32 = 18.0;
const BAR: f32 = 10.0;
const BETWEEN: f32 = 4.0;
/// How much of the color of a band the bar has in a gap.
const FAINT: f32 = 0.35;
/// The ring of the map around a pickup that ends the void or locks Buzz's input there, and
/// the mark of the table on a band with such a pickup.
pub const ENDS_VOID: Color32 = Color32::from_rgb(255, 40, 40);
/// What a cell has for an end of a band that the steps have not come to, for a time without
/// a vertical speed, and for the first Y of the first stretch, which begins in the level.
const UNKNOWN: &str = "\u{2026}";
const NEVER: &str = "\u{221E}";
const LEVEL: &str = "level";
/// What a row has, and nothing else, where rows of the table are left out, and what the
/// pointer shows on it.
const LEFT_OUT: (&str, &str) = (
    "...",
    "Rows are left out here: the table has 50 rows at most, around the row that Buzz is in.",
);
/// The boxes of the panel: the caption of each, and what the pointer shows on it.
const VIEW: (&str, &str) = (
    "Enable void view on map",
    "For the void, where Buzz falls on below the level. Only while he is there, the map \
    draws what the boxes below have ticked, and its view stays with the level: Follow Buzz, \
    Cut above Buzz and Reset go by his X and Z at the height where he last stood. Far enough \
    down Buzz collects the pickups inside the cylinder, each only at some depths: at the \
    others its marker is small. A red ring marks a pickup that ends the void or locks his \
    input. A hint puts him back in the level. A battery gives him health: he dies unless \
    Ghost is on, and even then an actor can put him back. A token locks his input until he \
    lands.",
);
const MARKERS: (&str, &str) = (
    "Show Buzz on level",
    "See-through markers of Buzz and of the game's camera on the level: each at its X and \
    Z, at the height where Buzz last stood. Buzz's is in place of his own marker, which is \
    far below the level with him. Unticked, the map has his own marker and none of the \
    camera.",
);
const DISTANCE: (&str, &str) = (
    "Pickup cylinder",
    "The white ring of 6,656 world units around the game's camera, at the height where Buzz \
    last stood, and the see-through white cylinder that stands on it and reaches far up and \
    down: the level beyond it is paler. Buzz collects a pickup only inside it, at any \
    height. It is around the game's camera, not around Buzz.",
);
const WALLS: (&str, &str) = (
    "Infinite walls",
    "The level's infinite walls as orange lines. An infinite wall stops Buzz from one side \
    at every height, also in the void.",
);
const LEVEL_VIEW: (&str, &str) = (
    "Level collision view",
    "Ticks Level of the collision view while Buzz is in the void, and unticks it when he is \
    back, unless it was ticked before. The game's picture then has the level's infinite \
    walls around him down there.",
);
/// Why the boxes of the map's marks are gray while the box `Map` of the top bar is unticked.
const MAP_OFF: &str = "The map is off";
/// What the pointer shows on the two numbers above the table and on the count of the actors.
const Y_HELP: &str = "Buzz's Y, in units. Y points down.";
const SPEED_HELP: &str = "Buzz's vertical speed, in units a tick: above 0 while he falls, \
    2,048 in a fall that has lasted half a second. Every time of the table is at this speed. \
    60 ticks are a second.";
const ACTORS_HELP: &str = "How many of the level's actors the game updates. In a band it \
    takes the actors of the whole level as near its camera, by the overflow that collects \
    the pickups. With a health below 0 none of them touches Buzz, but for the update in \
    which he collects a battery.";
/// The titles of the table's columns, and what the pointer shows on each.
const COLUMNS: [(&str, &str); 7] = [
    (
        "#",
        "The number of the row, from 0, and its symbol. A row is a stretch of Buzz's Y, for \
        his X and Z. A band is a stretch in which at least one pickup of the level is in his \
        reach: so far below the pickup that the sum in the game's distance test overflows. \
        Row 0 is the level with the void below it, down to the first band.",
    ),
    (
        "First Y",
        "The first Y of the row, in units. A click takes Buzz there, at his X and Z, with a \
        health of -1. Row 0 begins in the level.",
    ),
    ("Last Y", "The last Y of the row, in units."),
    (
        "Away",
        "How far Buzz's Y is from the row, in units: above 0 for a row below him.",
    ),
    (
        "In",
        "That distance at his vertical speed, in seconds: below 0 for a row that he moves \
        away from, and \u{221E} while he moves neither up nor down. For the row that he is \
        in: the time until he is past its last Y.",
    ),
    (
        "Through",
        "The time from the first Y of the row to its last at his vertical speed.",
    ),
    (
        "Pickups",
        "For a band: how many pickups the game collects in it for a Buzz who keeps his X and \
        Z: those in his reach somewhere in it that are inside the cylinder as it is now. A \
        red ring: one of them ends the void or locks his input.",
    ),
];
/// The symbol that a row has beside its number, by whether its stretch is a band, and what
/// the pointer on the title of that column says of each. The font of the code draws them.
const SYMBOLS: [(&str, &str); 2] = [
    ("\u{25CB}", "No band: the collision is as in the level"),
    ("\u{25CF}", "A band: the collision is bugged"),
];
/// What the pointer shows on the bar beside the table, and on the first Y of a row.
const BAR_HELP: &str = "Where Buzz is in the row that he is in: its first Y is at the top and \
    its last Y at the bottom. Bright in a band, and faint in any other row. Row 0 has the \
    first Y of the void at the top.";
const TELEPORT_HELP: &str = "Teleport here: takes Buzz to this Y, at his X and Z, with a \
    health of -1, as Go to void does.";

/// What the panel keeps between runs: its boxes. A panel has it as `shared.kept.void`.
#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// Whether the map draws the void view while Buzz is in the void.
    pub view: bool,
    /// The marks of the void view: the markers of Buzz and of the game's camera on the
    /// level, the first in place of his own, the ring of the pickup distance with its
    /// cylinder, and the lines of the infinite walls.
    pub markers: bool,
    pub pickup_distance: bool,
    pub walls: bool,
    /// Whether the part `Level` of the collision view goes on while Buzz is in the void.
    pub level_view: bool,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            view: true,
            markers: true,
            pickup_distance: true,
            walls: true,
            level_view: false,
        }
    }
}

/// A stretch of Buzz's Y, for his X and Z: a band, or what is above the first band or
/// between two bands.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Stretch {
    /// Whether it is a band: at each of its Ys at least one pickup is in his reach.
    band: bool,
    /// Its first Y, in units. Nothing for the first stretch, which begins in the level.
    first: Option<i32>,
    /// Its last Y, in units. Nothing for an end that the steps have not come to.
    last: Option<i32>,
}

/// The rows of the table: the stretches of Buzz's Y around the one that he is in.
struct Rows {
    /// The number of the first of them: a stretch has its number from the level on, which
    /// is in stretch 0.
    start: usize,
    stretches: Vec<Stretch>,
    /// The number of the stretch that Buzz is in.
    here: usize,
}

impl Rows {
    /// Whether stretches are left out above the first of the table, and behind its last:
    /// that one has a last Y, and Buzz can have a larger one.
    fn left_out(&self) -> [bool; 2] {
        let last = self.stretches.last().and_then(|last| last.last);
        [self.start > 0, last.is_some_and(|last| last < i32::MAX)]
    }
}

/// The Void panel, and what follows the void while no panel is drawn.
#[derive(Default)]
pub struct Void {
    /// Whether the last frame had Buzz in the void with the box `Level collision view`
    /// ticked, and whether the part `Level` of the collision view went on for that.
    wanted: bool,
    ours: bool,
    /// The number of the stretch that the table last came to, with its first Y.
    shown: Option<(usize, Option<i32>)>,
    stretches: Stretches,
}

impl Void {
    /// Once in every frame, before the shell runs the actions: names the toggle of the
    /// part `Level` of the collision view when Buzz comes into the void with the box of the
    /// panel ticked, unless the part is on, and when he leaves it, if the part went on for
    /// the void and is still on.
    pub fn follow(&mut self, shared: &mut Shared<'_>) {
        let kept = shared.kept.void;
        // The toggle runs in the frame that names it: its bytes are asked for in every
        // frame while the two boxes are ticked, also where no panel is drawn. One that
        // waited for them would switch the part on behind a void that has ended since.
        if kept.view && kept.level_view {
            let _ = cheats::no_level_view(shared);
        }
        let void = shared.level.as_ref().is_ok_and(Level::in_void);
        let wanted = kept.view && kept.level_view && void;
        if wanted == self.wanted {
            return;
        }
        let parts = shared.memory.viewed();
        let on = parts.is_some_and(|[level, ..]| level != Part::Off);
        if on != wanted && (wanted || self.ours) {
            shared.run.push(VIEW_LEVEL.into());
        }
        (self.wanted, self.ours) = (wanted, wanted && !on);
    }

    /// Draws the Void panel: the button of `to-void` with the boxes of the void view and of
    /// the collision view, the boxes of the marks, and for a played level Buzz's Y and
    /// vertical speed, the line of what he collects and what is next, and the table of his
    /// Y with its bar.
    pub fn ui(&mut self, ui: &mut egui::Ui, shared: &mut Shared<'_>) {
        ui.horizontal_wrapped(|ui| {
            cheats::to_void_button(ui, shared);
            let refused = cheats::no_level_view(shared);
            let kept = &mut shared.kept.void;
            tick(ui, &mut kept.view, VIEW, None);
            // The box of the collision view follows that of the void view. It says why the
            // part would not go on, in the color of a warning.
            let shown = |ui: &mut egui::Ui| about(ui, LEVEL_VIEW.1, refused.as_deref());
            let mut caption = RichText::new(LEVEL_VIEW.0);
            if kept.level_view && refused.is_some() {
                caption = caption.color(ui.visuals().warn_fg_color);
            }
            let level_view = egui::Checkbox::new(&mut kept.level_view, caption);
            let level_view = ui.add_enabled(kept.view, level_view);
            level_view.on_hover_ui(shown).on_disabled_hover_ui(shown);
        });
        // The map draws the marks.
        let off = (!shared.kept.map.on).then_some(MAP_OFF);
        let kept = &mut shared.kept.void;
        // The marks follow the box of the void view.
        ui.add_enabled_ui(kept.view, |ui| {
            ui.horizontal_wrapped(|ui| {
                tick(ui, &mut kept.markers, MARKERS, off);
                tick(ui, &mut kept.pickup_distance, DISTANCE, off);
                tick(ui, &mut kept.walls, WALLS, off);
            });
        });
        let level = match shared.level {
            Ok(level) => level,
            Err(reason) => {
                ui.label(reason);
                return;
            }
        };
        let (y, speed) = (level.buzz.position[1], level.buzz.velocity_y);
        ui.horizontal_wrapped(|ui| {
            ui.label(format!("Position Y {y}")).on_hover_text(Y_HELP);
            let speed = ui.label(format!("Velocity Y {speed}"));
            speed.on_hover_text(SPEED_HELP);
            let active = level.actors.iter().filter(|actor| actor.active).count();
            let actors = ui.label(format!("Active actors {active} of {}", level.actors.len()));
            actors.on_hover_text(ACTORS_HELP);
        });
        ui.label(line(level));
        self.table(ui, shared, level);
    }

    /// Draws the table of Buzz's Y, with the bar beside it: a row for each stretch around
    /// the one that he is in, which is marked and stays in view.
    fn table(&mut self, ui: &mut egui::Ui, shared: &Shared<'_>, level: &Level) {
        let (y, speed) = (level.buzz.position[1], level.buzz.velocity_y);
        let rows = self.stretches.rows(level);
        // A row of dots stands where stretches are left out.
        let [above, below] = rows.left_out().map(usize::from);
        let count = above + rows.stretches.len() + below;
        // The table comes to the row that Buzz is in when he comes to it, with the row
        // before it at its top.
        let own = rows.stretches[rows.here - rows.start];
        let shown = Some((rows.here, own.first));
        let before = (above + rows.here - rows.start).saturating_sub(1);
        let scroll = (shown != self.shown).then_some(before);
        self.shown = shown;
        // Why `to-void` does not apply, with which no first Y takes a click.
        let teleports = cheats::to_void_at(shared, y).err();
        // As the table of the Actors panel: no wrap in a cell, and rows of a height that
        // fit whole, one at the least. Its seven columns stand closer than those: the panel
        // is narrow.
        ui.style_mut().wrap_mode = Some(egui::TextWrapMode::Extend);
        ui.spacing_mut().item_spacing.x = BETWEEN;
        ui.visuals_mut().table.column_stroke.width = BETWEEN;
        let spacing = ui.spacing().item_spacing.y;
        let room = ((ui.available_height() - HEADER - spacing) / (ROW + spacing)).floor();
        let room = room.max(1.0);
        let body = |mut row: egui_extras::TableRow<'_, '_>| {
            let at = row.index().checked_sub(above);
            let Some((at, stretch)) = at.and_then(|at| Some((at, rows.stretches.get(at)?))) else {
                row.col(|ui| {
                    ui.weak(LEFT_OUT.0).on_hover_text(LEFT_OUT.1);
                });
                // The other cells are empty, with the stripe of the row.
                (1..COLUMNS.len()).for_each(|_| drop(row.col(|_| {})));
                return;
            };
            let number = rows.start + at;
            let own = number == rows.here;
            row.set_selected(own);
            // A stretch that Buzz is not in is gray, as an actor that is not active.
            let text = |text: String| match own {
                true => RichText::new(text),
                false => RichText::new(text).weak(),
            };
            row.col(|ui| {
                let (symbol, _) = SYMBOLS[usize::from(stretch.band)];
                ui.label(text(symbol.to_owned()).monospace());
                ui.label(text(number.to_string()));
            });
            let [first, cells @ ..] = stretch.cells(own, y, speed);
            // The first Y of a stretch takes Buzz there, where `to-void` applies.
            row.col(|ui| match (stretch.first, &teleports) {
                (Some(y), None) => {
                    if ui.link(first).on_hover_text(TELEPORT_HELP).clicked() {
                        let requests = cheats::to_void_at(shared, y).into_iter().flatten();
                        requests.for_each(|request| shared.memory.send(request));
                    }
                }
                _ => {
                    ui.label(text(first));
                }
            });
            for cell in cells {
                row.col(|ui| {
                    ui.label(text(cell));
                });
            }
            row.col(|ui| {
                let Some((drawn, ends)) = stretch.pickups(level) else {
                    return;
                };
                let number = ui.label(text(drawn.to_string()));
                // The ring of the map, behind the number.
                if ends {
                    let middle = number.rect.right_center() + vec2(9.0, 0.0);
                    let stroke = Stroke::new(1.5, ENDS_VOID);
                    ui.painter().circle_stroke(middle, 4.0, stroke);
                }
            });
        };
        ui.horizontal_top(|ui| {
            let fit = room.min(count as f32);
            bar(
                ui,
                HEADER + fit * (ROW + spacing),
                own.share(y, level.void_from()),
            );
            // The table lays its parts out below each other, and what a cell has beside
            // each other. In a panel that is narrower than its columns it scrolls sideways.
            let table = |ui: &mut egui::Ui| {
                let mut table = TableBuilder::new(ui)
                    .striped(true)
                    .cell_layout(Layout::left_to_right(Align::Center))
                    .min_scrolled_height(ROW + spacing)
                    .max_scroll_height(room * (ROW + spacing))
                    .columns(Column::auto(), COLUMNS.len() - 1)
                    .column(Column::remainder());
                if let Some(row) = scroll {
                    table = table.scroll_to_row(row, Some(Align::TOP));
                }
                let table = table.header(HEADER, |mut header| {
                    for (column, (title, help)) in COLUMNS.into_iter().enumerate() {
                        // The first column says what the two symbols of its rows mean.
                        let symbols = if column == 0 { &SYMBOLS[..] } else { &[] };
                        let about = |ui: &mut egui::Ui| {
                            ui.set_max_width(ui.spacing().tooltip_width);
                            ui.label(help);
                            for (symbol, means) in symbols {
                                ui.horizontal(|ui| {
                                    ui.monospace(*symbol);
                                    ui.label(*means);
                                });
                            }
                        };
                        header.col(|ui| {
                            ui.strong(title).on_hover_ui(about);
                        });
                    }
                });
                table.body(|table| table.rows(ROW, count, body));
            };
            egui::ScrollArea::horizontal().show(ui, |ui| ui.vertical(table));
        });
    }
}

impl Stretch {
    /// How far through the stretch a Y is, from 0 at its first Y to 1 at its last, with
    /// whether the stretch is a band. The first stretch counts from `top`, the first Y of
    /// the void. Nothing for a stretch without a known end.
    fn share(&self, y: i32, top: i32) -> Option<(bool, f32)> {
        let first = i64::from(self.first.unwrap_or(top));
        let (last, y) = (i64::from(self.last?), i64::from(y));
        Some((self.band, (y - first) as f32 / (last - first).max(1) as f32))
    }

    /// The cells of the row of the stretch behind its number, for a Buzz at a Y with a
    /// vertical speed: its first and its last Y, how far he is from it, in units, that
    /// distance at his speed, and the time through the stretch at his speed. For the
    /// stretch that he is in, `own`, the third says so and the fourth is the time until he
    /// is past its last Y.
    fn cells(&self, own: bool, y: i32, speed: i32) -> [String; 5] {
        let unknown = || UNKNOWN.to_owned();
        let from = |end: i32| i64::from(end) - i64::from(y);
        let (away, time) = match own {
            true => {
                let left = |last| format!("{} left", seconds(from(last) + 1, speed));
                ("here".to_owned(), self.last.map(left))
            }
            // A stretch below him is as far as its first Y, and one above him as its last.
            false => {
                let away = self
                    .first
                    .filter(|first| *first > y)
                    .or(self.last)
                    .map(from);
                let time = away.map(|away| seconds(away, speed));
                (away.map_or_else(unknown, |away| away.to_string()), time)
            }
        };
        let through = match (self.first, self.last) {
            (Some(first), Some(last)) => seconds(from(last) - from(first) + 1, speed),
            // The first stretch begins at no Y.
            (None, _) => String::new(),
            (_, None) => unknown(),
        };
        [
            self.first
                .map_or_else(|| LEVEL.to_owned(), |first| first.to_string()),
            self.last.map_or_else(unknown, |last| last.to_string()),
            away,
            time.unwrap_or_else(unknown),
            through,
        ]
    }

    /// For a band whose ends are known: how many of the pickups that are in Buzz's reach
    /// somewhere in it the last frame drew, and whether one of these ends the void. The
    /// game collects a pickup only once a frame has drawn it.
    fn pickups(&self, level: &Level) -> Option<(usize, bool)> {
        let (first, last) = (self.first.filter(|_| self.band)?, i64::from(self.last?));
        // In his reach at the first Y of the band, or from a Y of the band on.
        let collected = |pickup: &&Pickup| {
            let band = level.band(pickup, first);
            let within = band.is_some_and(|(reached, [_, end])| reached || end < last);
            within && level.drawn(pickup)
        };
        let collected = level.pickups.iter().filter(collected);
        let count = |(count, ends), pickup| (count + 1, ends || ends_void(pickup));
        Some(collected.fold((0, false), count))
    }
}

/// A box of the panel, with what the pointer shows on it, also while it is gray: its text,
/// and below it the reason why it is `off`, with which it is gray.
fn tick(ui: &mut egui::Ui, on: &mut bool, (caption, help): (&str, &str), off: Option<&str>) {
    clicked(ui, egui::Checkbox::new(on, caption), help, off);
}

/// Draws the bar beside the table, of a height: where Buzz is in the stretch that he is in,
/// as `Stretch::share` has it, with a line across the bar there and the bar filled down to
/// it, in the color of the table's row for a band and fainter for any other stretch.
fn bar(ui: &mut egui::Ui, height: f32, share: Option<(bool, f32)>) {
    let (rect, response) = ui.allocate_exact_size(vec2(BAR, height), Sense::hover());
    let (painter, visuals) = (ui.painter(), ui.visuals());
    painter.rect_filled(rect, 2.0, visuals.extreme_bg_color);
    if let Some((band, share)) = share {
        let at = rect.top() + share.clamp(0.0, 1.0) * rect.height();
        let fill = visuals.selection.bg_fill;
        let (fill, line) = match band {
            true => (fill, visuals.strong_text_color()),
            false => (fill.gamma_multiply(FAINT), visuals.weak_text_color()),
        };
        let filled = egui::Rect::from_min_max(rect.min, egui::pos2(rect.right(), at));
        painter.rect_filled(filled, 2.0, fill);
        painter.hline(rect.x_range(), at, Stroke::new(2.0, line));
    }
    response.on_hover_text(BAR_HELP);
}

/// A distance of Buzz's Y, in units, as the seconds that he takes for it at a vertical
/// speed, in units a tick, of which 60 are a second: below 0 for a way against the speed.
fn seconds(units: i64, speed: i32) -> String {
    match speed {
        0 => NEVER.into(),
        _ => format!("{:.1} s", units as f64 / f64::from(speed) / 60.0),
    }
}

/// The stretch of Buzz's Y that a Y is in, for his X and Z, followed down or up: whether
/// it is a band, and its last Y that way, which is `end` at most. A band of the level is
/// the bands of its pickups that lie on each other, so it is followed from the last Y of
/// one of them to that of the next, with a look at the pickups for each: nothing for an
/// end that `looks` of them do not reach.
fn far(level: &Level, y: i32, down: bool, end: i32, looks: usize) -> (bool, Option<i32>) {
    // A Y as how far it is that way.
    let sign = if down { 1 } else { -1 };
    let end = sign * i64::from(end);
    let (mut at, mut band) = (i64::from(y), false);
    for _ in 0..looks {
        // The last Y that way of the band or the gap of each pickup: the furthest of the
        // bands, and the nearest of all.
        let (mut reached, mut nearest) = (None, end);
        let bands = level.pickups.iter();
        for (inside, [first, last]) in bands.filter_map(|pickup| level.band(pickup, at as i32)) {
            let last = if down { last } else { -first };
            reached = reached.max(inside.then_some(last));
            nearest = nearest.min(last);
        }
        match reached {
            // On from the band that goes furthest, unless Buzz's Y ends before it does.
            Some(last) if last < end => (at, band) = (sign * (last + 1), true),
            Some(_) => return (true, Some((sign * end) as i32)),
            None if band => return (true, Some((at - sign) as i32)),
            // A gap ends before the nearest band.
            None => return (false, Some((sign * nearest) as i32)),
        }
    }
    (band, None)
}

/// What the stretches of Buzz's Y depend on: his X and Z in world units with the first Y of
/// the void between them, and the place and the radius of each pickup.
type Of = ([i32; 3], Vec<(Option<[i32; 3]>, u8)>);

/// The stretches of Buzz's Y from the level down, as far as the frames have followed them.
/// They are kept from frame to frame and followed on where the last frame ended: the way
/// down to his Y grows with the square of his depth, and the last band of most levels is
/// thousands of steps long.
#[derive(Default)]
struct Stretches {
    /// What they are of: with another one they are followed anew.
    of: Option<Of>,
    /// The first Y of each stretch behind stretch 0, as far as the steps have come.
    firsts: Vec<i32>,
    /// The Y of the next step. Nothing behind the last Y that Buzz can have.
    next: Option<i32>,
}

impl Stretches {
    /// Takes a step down from the Y `at`, for Buzz's X and Z. In a band it goes to the Y
    /// behind the band of the first pickup that has him in reach, where `far` looks at
    /// every pickup for the band that goes furthest: through the bands of a level, which
    /// lie on each other far down, such steps take a small part of the time. In a gap it
    /// goes to the first Y of the nearest band.
    fn step(&mut self, level: &Level, at: i32) {
        let (mut band, mut last) = (false, i64::from(i32::MAX));
        let bands = level.pickups.iter();
        for (reached, [_, end]) in bands.filter_map(|pickup| level.band(pickup, at)) {
            if reached {
                (band, last) = (true, end);
                break;
            }
            last = last.min(end);
        }
        // A stretch begins where a step finds another kind than that of the stretch before
        // it: every second one is a band.
        if band != (self.firsts.len() % 2 == 1) {
            self.firsts.push(at);
        }
        self.next = i32::try_from(last + 1).ok();
    }

    /// The rows of the table: the stretch of Buzz's Y that he is in, and those around it. A
    /// stretch has its number from the level on: stretch 0 is the level with the void below
    /// it, down to the first band, and behind it a band and a stretch without one follow by
    /// turns. Of the `ROWS` rows two say where stretches are left out. Half of the others
    /// are his stretch and those below it, and half those above it, as far as he has such:
    /// so the table has half its rows while he is in stretch 0, and one more with each
    /// stretch that he falls into, until it has them all.
    fn rows(&mut self, level: &Level) -> Rows {
        let (y, top) = (level.buzz.position[1], level.void_from());
        let [x, _, z] = level.buzz.position.map(|part| part >> 5);
        let pickups = level.pickups.iter();
        let pickups = pickups.map(|pickup| (pickup.position, pickup.radius));
        let of = Some(([x, top, z], pickups.collect()));
        if self.of != of {
            (self.of, self.firsts, self.next) = (of, Vec::new(), Some(top));
        }
        // Down to his Y, without a limit of steps: the number of his stretch is the count
        // of those above it. A Buzz who has risen is above stretches that are counted.
        while let Some(at) = self.next.filter(|at| *at <= y) {
            self.step(level, at);
        }
        let here = self.firsts.partition_point(|first| *first <= y);
        let half = (ROWS - 2) / 2;
        let (start, end) = (here.saturating_sub(half), here + half);
        // Below his Y as far as the table goes, some steps in each frame.
        for _ in 0..STEPS {
            let Some(at) = self.next.filter(|_| self.firsts.len() < end) else {
                break;
            };
            self.step(level, at);
        }
        // A stretch ends before the next begins. The last one that the steps have come to
        // ends with Buzz's Y, or its end is not known yet.
        let stretch = |number: usize| Stretch {
            band: number % 2 == 1,
            first: number.checked_sub(1).map(|before| self.firsts[before]),
            last: match self.firsts.get(number) {
                Some(next) => Some(next - 1),
                None => self.next.is_none().then_some(i32::MAX),
            },
        };
        let stretches = (start..end.min(self.firsts.len() + 1)).map(stretch);
        Rows {
            start,
            stretches: stretches.collect(),
            here,
        }
    }
}

/// What Buzz collects at his depth and what is next on his way, which is down unless he
/// rises: how many of the pickups that can be collected are in his reach at his Y, as the
/// game tests it, the Y from which a pickup is in his reach, or from which none is, and the
/// seconds until then at his vertical speed.
fn line(level: &Level) -> String {
    let (y, speed) = (level.buzz.position[1], level.buzz.velocity_y);
    let (down, end, step) = match speed < 0 {
        true => (false, i32::MIN, -1),
        false => (true, i32::MAX, 1),
    };
    let (band, last) = far(level, y, down, end, LOOKS);
    // The first Y beyond the band, or beyond the gap. Nothing where his Y ends before it.
    let next = last.and_then(|last| last.checked_add(step));
    let bands = level.pickups.iter();
    let bands = bands.filter_map(|pickup| level.band(pickup, y));
    let (all, reached) = (bands.clone().count(), bands.filter(|band| band.0).count());
    let now = match band {
        true => format!("{reached} of {all} pickups inside the cylinder"),
        false => "no pickup".to_owned(),
    };
    let then = match (band, next) {
        (false, Some(next)) => format!(". The first from Y {next}"),
        (true, Some(next)) => format!(". None from Y {next}"),
        (false, None) => ", and none further on".to_owned(),
        (true, None) => ", and some for a long way on".to_owned(),
    };
    let time = next.filter(|_| speed != 0).map(|next| {
        let away = i64::from(next) - i64::from(y);
        format!(", in {}", seconds(away, speed))
    });
    let time = time.unwrap_or_default();
    format!("At this depth he collects {now}{then}{time}.")
}

/// Whether a pickup ends the void for a Buzz who collects it there, or his control of it:
/// a hint puts him back in the level, a battery gives him health, with which the death
/// plane kills him or an actor's touch can put him back, and a token locks his input.
pub fn ends_void(pickup: &Pickup) -> bool {
    let kinds = [Kind::Hint, Kind::Battery, Kind::Token];
    pickup.position.is_some() && pickup.radius != 0 && kinds.contains(&pickup.kind)
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use belt_protocol::Part::{InPlace, Off};

    use super::*;
    use crate::memory::Memory;
    use crate::model::tests::us;
    use crate::shell;
    use crate::shell::tests::Rest;
    use crate::world::tests::level;

    /// The level of the tests with Buzz at a Y, with a vertical speed. Five of its pickups
    /// can be collected: all but the token that is gone and the locked Cosmic Shield. They
    /// are 100 to 160 world units above the height 0, so a band of the lowest begins and
    /// ends 1,920 units after that of the highest. Its death plane is at 475,168 units.
    fn at(y: i32, speed: i32) -> Level {
        let mut level = level();
        (level.buzz.position[1], level.buzz.velocity_y) = (y, speed);
        level
    }

    /// The level of the tests with three pickups, each 1,470 world units below the last, and
    /// Buzz at a Y of 1,000,000,000: there each band begins before the one before it has
    /// ended, for 13,165 bands.
    fn stacked() -> Level {
        let mut level = at(1_000_000_000, 2048);
        for (index, y) in [(0, -100), (1, 1370), (3, 2840)] {
            level.pickups[index].position = Some([200, y, 300]);
        }
        level.pickups.truncate(4);
        level
    }

    /// The rows of a count that starts with this frame.
    fn rows(level: &Level) -> Rows {
        Stretches::default().rows(level)
    }

    /// The table of a level: the number of its first stretch, how many stretches it has,
    /// the number of the one that Buzz is in, whether it has a row of dots at its top and
    /// at its bottom, and the rows of some stretches, by their numbers, as texts with
    /// spaces between their cells. Every second stretch is a band.
    fn table<const N: usize>(
        level: &Level,
        shown: [usize; N],
    ) -> ((usize, usize, usize), [bool; 2], [String; N]) {
        let rows = rows(level);
        let (y, speed, left_out) = (
            level.buzz.position[1],
            level.buzz.velocity_y,
            rows.left_out(),
        );
        let Rows {
            start,
            stretches,
            here,
        } = rows;
        let dots = left_out.into_iter().filter(|dots| *dots).count();
        assert!(stretches.len() + dots <= ROWS);
        for (number, stretch) in (start..).zip(&stretches) {
            assert_eq!(stretch.band, number % 2 == 1, "{number}");
        }
        let cells = |number: usize| {
            let cells = stretches[number - start].cells(number == here, y, speed);
            format!("{number} {}", cells.join(" "))
        };
        ((start, stretches.len(), here), left_out, shown.map(cells))
    }

    /// The numbers come from an independent model of the game's arithmetic for the pickups
    /// of the level, which shares no code with the app.
    #[test]
    fn the_table_has_the_stretches_around_buzz() {
        let texts = |texts: &[&str]| Vec::from_iter(texts.iter().map(|text| (*text).to_owned()));
        // In the level, at the 64 units a tick of a fall's first tick: he is in stretch 0,
        // which has no first Y and so no time through it. The table has 25 rows: his
        // stretch, the 23 below it and a row of dots.
        let (counts, dots, rows) = table(&at(-3200, 64), [0, 1, 2, 23]);
        assert_eq!((counts, dots), ((0, 24, 0), [false, true]));
        let level = [
            "0 level 11865535 here 3090.8 s left ",
            "1 11865536 16781631 11868736 3090.8 s 1280.2 s",
            "2 16781632 20550079 16784832 4371.1 s 981.4 s",
            "23 56896704 58122303 56899904 14817.7 s 319.2 s",
        ];
        assert_eq!(rows.to_vec(), texts(&level));
        // In the void above the first band, at the 2,048 units a tick of a fall: still in
        // stretch 0.
        let (counts, _, rows) = table(&at(11_000_000, 2048), [0, 1]);
        let void = [
            "0 level 11865535 here 7.0 s left ",
            "1 11865536 16781631 865536 7.0 s 40.0 s",
        ];
        assert_eq!((counts, rows.to_vec()), ((0, 24, 0), texts(&void)));
        // In the first band: the table has a row more, and stretch 0 stays above him.
        let (counts, _, rows) = table(&at(12_000_000, 2048), [0, 1, 2, 24]);
        let first = [
            "0 level 11865535 -134465 -1.1 s ",
            "1 11865536 16781631 here 38.9 s left 40.0 s",
            "2 16781632 20550079 4781632 38.9 s 30.7 s",
            "24 58122304 59318719 46122304 375.3 s 9.7 s",
        ];
        assert_eq!((counts, rows.to_vec()), ((0, 25, 1), texts(&first)));
        // In the stretch behind it, which has no band.
        let (counts, _, rows) = table(&at(18_000_000, 2048), [0, 1, 2]);
        let gap = [
            "0 level 11865535 -6134465 -49.9 s ",
            "1 11865536 16781631 -1218369 -9.9 s 40.0 s",
            "2 16781632 20550079 here 20.8 s left 30.7 s",
        ];
        assert_eq!((counts, rows.to_vec()), ((0, 26, 2), texts(&gap)));
        // A Buzz who rises there, at half the speed: he comes to the first band, and every
        // other time is below 0.
        let (_, _, rows) = table(&at(18_000_000, -1024), [0, 1, 2]);
        let rising = [
            "0 level 11865535 -6134465 99.8 s ",
            "1 11865536 16781631 -1218369 19.8 s -80.0 s",
            "2 16781632 20550079 here -41.5 s left -61.3 s",
        ];
        assert_eq!(rows.to_vec(), texts(&rising));
        // In the second band, without a vertical speed.
        let (counts, _, rows) = table(&at(21_000_000, 0), [0, 2, 3, 4]);
        let still = [
            "0 level 11865535 -9134465 \u{221E} ",
            "2 16781632 20550079 -449921 \u{221E} \u{221E}",
            "3 20550080 23730751 here \u{221E} left \u{221E}",
            "4 23730752 26529471 2730752 \u{221E} \u{221E}",
        ];
        assert_eq!((counts, rows.to_vec()), ((0, 27, 3), texts(&still)));

        // The table has grown to 49 rows at the last Y of stretch 24. From the first Y of
        // stretch 25 on it has 50: it begins 24 stretches above his, behind a row of dots.
        // A stretch keeps its number.
        let (counts, dots, rows) = table(&at(59_318_719, 2048), [0, 47]);
        assert_eq!((counts, dots), ((0, 48, 24), [false, true]));
        let grown = [
            "0 level 11865535 -47453184 -386.2 s ",
            "47 81332928 82195519 22014209 179.2 s 7.0 s",
        ];
        assert_eq!(rows.to_vec(), texts(&grown));
        let (counts, dots, rows) = table(&at(59_318_720, 2048), [1, 48]);
        assert_eq!((counts, dots), ((1, 48, 25), [true, true]));
        let cut = [
            "1 11865536 16781631 -42537089 -346.2 s 40.0 s",
            "48 82195520 83045311 22876800 186.2 s 6.9 s",
        ];
        assert_eq!(rows.to_vec(), texts(&cut));
        let (counts, _, rows) = table(&at(83_890_496, 2048), [26, 73]);
        let further = [
            "26 60495424 61645759 -22244737 -181.0 s 9.4 s",
            "73 101362368 102055999 17471872 142.2 s 5.6 s",
        ];
        assert_eq!((counts, rows.to_vec()), ((26, 48, 50), texts(&further)));

        // Far down, where the level has thousands of stretches.
        let (counts, dots, rows) = table(&at(1_000_000_000, 2048), [7081, 7105, 7106, 7128]);
        assert_eq!((counts, dots), ((7081, 48, 7105), [true, true]));
        let far = [
            "7081 998281920 998354495 -1645505 -13.4 s 0.6 s",
            "7105 999972288 1000044607 here 0.4 s left 0.6 s",
            "7106 1000044608 1000113087 44608 0.4 s 0.6 s",
            "7128 1001591360 1001659839 1591360 13.0 s 0.6 s",
        ];
        assert_eq!(rows.to_vec(), texts(&far));
        // In the band that holds at the largest Y that he can have, which ends with it:
        // the table ends there, without a row of dots.
        let (counts, dots, rows) = table(&at(2_147_483_000, 2048), [32743, 32767]);
        assert_eq!((counts, dots), ((32743, 25, 32767), [true, false]));
        let last = [
            "32743 2146666688 2146701375 -781625 -6.4 s 0.3 s",
            "32767 2147453120 2147483647 here 0.0 s left 0.2 s",
        ];
        assert_eq!(rows.to_vec(), texts(&last));

        // In the long band of three pickups below each other: it has its first Y, and the
        // steps of one frame do not come to its last, so the table ends with it, without a
        // row of dots.
        let mut level = stacked();
        let (counts, dots, rows) = table(&level, [3970, 3971]);
        assert_eq!((counts, dots), ((3947, 25, 3971), [true, false]));
        let unknown = [
            "3970 747767488 747767615 -252232385 -2052.7 s 0.0 s",
            "3971 747767616 \u{2026} here \u{2026} \u{2026}",
        ];
        assert_eq!(rows.to_vec(), texts(&unknown));
        // A level without a pickup that can be collected has stretch 0 alone, down to
        // the largest Y that he can have.
        level.pickups.clear();
        let (counts, dots, rows) = table(&level, [0]);
        assert_eq!((counts, dots), ((0, 1, 0), [false, false]));
        assert_eq!(rows, ["0 level 2147483647 here 9338.2 s left "]);
        level.buzz.position[1] = -3200;
        let (counts, _, rows) = table(&level, [0]);
        assert_eq!(counts, (0, 1, 0));
        assert_eq!(rows, ["0 level 2147483647 here 17476.3 s left "]);
    }

    #[test]
    fn a_stretch_keeps_its_number_while_the_table_grows_and_moves() {
        // The table of a Buzz at a Y, who is in the stretch `here`, with what the tables
        // before it had for each stretch, by its number.
        let mut level = at(-3200, 2048);
        let mut table = |known: &mut BTreeMap<usize, Stretch>, y: i32, here: usize| {
            level.buzz.position[1] = y;
            let rows = rows(&level);
            assert_eq!(rows.here, here, "{y}");
            // It has his stretch with the 23 below it, and the 24 above it or all of them.
            let above = here.min(24);
            assert_eq!(
                (rows.start, rows.stretches.len()),
                (here - above, above + 24)
            );
            // A stretch has its number and its two Ys in every table that has it.
            for (number, stretch) in (rows.start..).zip(&rows.stretches) {
                assert_eq!(known.entry(number).or_insert(*stretch), stretch, "{y}");
            }
        };
        let mut known = BTreeMap::new();
        table(&mut known, -3200, 0);
        // A fall through a hundred stretches, with Buzz at the first and at the last Y of
        // each: the table grows down to stretch 24 and moves with him from there on.
        for here in 1..=100 {
            let Stretch { first, last, .. } = known[&here];
            table(&mut known, first.unwrap(), here);
            table(&mut known, last.unwrap(), here);
        }
        assert_eq!(known.len(), 124);
    }

    #[test]
    fn the_stretches_are_followed_on_from_frame_to_frame() {
        // One panel through a fall, a rise, a step of one world unit to the side and the
        // end of a pickup: each frame has the table of a panel that starts with it. With
        // the number of Buzz's stretch: how many stretches the panel has come to.
        let (mut kept, mut level) = (Stretches::default(), at(-3200, 2048));
        let frame = |kept: &mut Stretches, level: &mut Level, y: i32| {
            level.buzz.position[1] = y;
            let (rows, new) = (kept.rows(level), rows(level));
            assert_eq!(rows.stretches, new.stretches, "{y}");
            assert_eq!((rows.start, rows.here), (new.start, new.here), "{y}");
            (rows.here, kept.firsts.len())
        };
        assert_eq!(frame(&mut kept, &mut level, -3200), (0, 24));
        assert_eq!(frame(&mut kept, &mut level, 12_000_000), (1, 25));
        assert_eq!(frame(&mut kept, &mut level, 300_000_000), (639, 663));
        // Above stretches that it has come to, it has nothing to follow.
        assert_eq!(frame(&mut kept, &mut level, 18_000_000), (2, 663));
        assert_eq!(frame(&mut kept, &mut level, 1_000_000_000), (7105, 7129));
        // It follows them anew with another X of Buzz, and without a pickup.
        level.buzz.position[0] += 32;
        assert_eq!(frame(&mut kept, &mut level, 18_000_000), (2, 26));
        level.pickups[5].position = None;
        assert_eq!(frame(&mut kept, &mut level, 12_000_000), (1, 25));

        // In the long band of three pickups below each other, the steps of a frame do not
        // come to its end, and those of the frames behind it do: the table then goes on
        // below it.
        let level = stacked();
        let mut kept = Stretches::default();
        let ends = |rows: &Rows| Vec::from_iter(rows.stretches.iter().map(|stretch| stretch.last));
        let first = kept.rows(&level);
        assert_eq!((first.stretches.len(), ends(&first)[24]), (25, None));
        let frames = (2..100).find(|_| kept.rows(&level).stretches.len() == ROWS - 2);
        assert_eq!(frames, Some(28));
        // Each stretch is the one that the looks of the line find from its first Y.
        let rows = kept.rows(&level);
        assert_eq!(ends(&rows)[24], Some(1_495_060_415));
        for stretch in &rows.stretches {
            let found = far(&level, stretch.first.unwrap(), true, i32::MAX, usize::MAX);
            assert_eq!(found, (stretch.band, stretch.last));
        }
    }

    #[test]
    fn the_bar_has_buzz_where_he_is_in_his_stretch() {
        let share = |level: &Level| {
            let rows = rows(level);
            let own = rows.stretches[rows.here - rows.start];
            own.share(level.buzz.position[1], level.void_from())
        };
        // 134,464 units into the first band of 4,916,096, and a third into the stretch
        // behind it.
        assert_eq!(
            share(&at(12_000_000, 2048)),
            Some((true, 134_464.0 / 4_916_095.0))
        );
        assert_eq!(
            share(&at(18_000_000, 0)),
            Some((false, 1_218_368.0 / 3_768_447.0))
        );
        // At the two ends of a band.
        assert_eq!(share(&at(11_865_536, 2048)), Some((true, 0.0)));
        assert_eq!(share(&at(16_781_631, 2048)), Some((true, 1.0)));
        // Stretch 0 counts from the first Y of the void, 483,361: a Buzz in the level is
        // before that, where the bar has its line at the top.
        assert_eq!(
            share(&at(11_000_000, 2048)),
            Some((false, 10_516_639.0 / 11_382_174.0))
        );
        assert!(share(&at(-3200, 2048)).is_some_and(|(band, share)| !band && share < 0.0));
    }

    #[test]
    fn a_band_has_the_pickups_that_the_game_collects_in_it() {
        // The last frame drew the battery of the level, which ends the void, and no other
        // pickup that can be collected.
        let mut level = at(12_000_000, 2048);
        let [.., band, gap] = rows(&level).stretches[..3] else {
            panic!("no three stretches");
        };
        assert_eq!(band.pickups(&level), Some((1, true)));
        // A stretch without a band has none, and neither has a band without a known end.
        assert!(band.band && !gap.band && gap.pickups(&level).is_none());
        let open = Stretch { last: None, ..band };
        assert_eq!(open.pickups(&level), None);
        // With the coin and the part drawn in its place: two, and nothing ends the void.
        let drawn = level.addresses.drawn;
        level.pickups[1].flags &= !drawn;
        level.pickups[0].flags |= drawn;
        level.pickups[5].flags |= drawn;
        assert_eq!(band.pickups(&level), Some((2, false)));
        // A pickup counts whose band begins in the band of the level: that of the coin
        // does 1,920 units behind that of the highest pickup.
        let start = Stretch {
            last: Some(11_865_536 + 1919),
            ..band
        };
        assert_eq!(start.pickups(&level), Some((1, false)));
        let longer = Stretch {
            last: Some(11_865_536 + 1920),
            ..band
        };
        assert_eq!(longer.pickups(&level), Some((2, false)));
    }

    #[test]
    fn the_line_says_what_is_next_on_buzzs_way() {
        let line = |y, speed| line(&at(y, speed));
        // Above the first band, at the 2,048 units a tick of a fall: 865,536 units to go.
        assert_eq!(
            line(11_000_000, 2048),
            "At this depth he collects no pickup. The first from Y 11865536, in 7.0 s."
        );
        // In the first band of two of them, and of all five: it ends with that of the
        // lowest, which begins after the first two have theirs.
        assert_eq!(
            line(11_866_000, 2048),
            "At this depth he collects 2 of 5 pickups inside the cylinder. None from Y \
            16781632, in 40.0 s."
        );
        // The end of the line in the first band of all five.
        let ends = |y, speed, end: String| {
            let line = line(y, speed);
            assert!(line.ends_with(&end), "{line}");
        };
        let all = "5 of 5 pickups inside the cylinder. None from Y";
        ends(12_000_000, 2048, format!("{all} 16781632, in 38.9 s."));
        // Without a speed the line has no time. A Buzz who rises has the Y above him.
        ends(12_000_000, 0, format!("{all} 16781632."));
        ends(12_000_000, -2048, format!("{all} 11865535, in 1.1 s."));
        // In the gap: the second band below him, and the first above him, to which he
        // rises at half the speed.
        let none = "he collects no pickup. The first from Y";
        ends(18_000_000, 2048, format!("{none} 20550080, in 20.8 s."));
        ends(18_000_000, -1024, format!("{none} 16781631, in 19.8 s."));
        // In the second band, and in the first band above the level.
        ends(21_000_000, 2048, format!("{all} 23730752, in 22.2 s."));
        ends(-14_000_000, 2048, format!("{all} -11858880, in 17.4 s."));
        ends(-14_000_000, -2048, format!("{all} -16774977, in 22.6 s."));
        // Where his Y ends before the next band begins, and before a band ends.
        let none = "he collects no pickup, and none further on.";
        ends(-2_147_483_000, -2048, none.into());
        let on = "pickups inside the cylinder, and some for a long way on.";
        ends(2_147_483_000, 2048, format!("5 of 5 {on}"));

        // In the long band of three pickups below each other.
        let line = super::line(&stacked());
        assert!(
            line.ends_with(&format!("he collects 1 of 3 {on}")),
            "{line}"
        );
    }

    #[test]
    fn a_ring_marks_what_ends_the_void() {
        // A coin, a battery, a token that is gone, a hint, a locked Cosmic Shield, a part
        // and a pickup of an unknown kind.
        let level = level();
        let marked = Vec::from_iter(level.pickups.iter().map(ends_void));
        assert_eq!(marked, [false, true, false, true, false, false, false]);
        // A token that is out is marked, and a hint that cannot be collected is not.
        let (token, hint) = (level.pickups[2], level.pickups[3]);
        let out = Pickup {
            position: hint.position,
            ..token
        };
        let locked = Pickup { radius: 0, ..hint };
        assert!(ends_void(&out) && !ends_void(&locked));
    }

    /// The part `Level` of the collision view with the void: the names that a frame
    /// leaves for the shell to run.
    #[test]
    fn level_of_the_collision_view_follows_the_void() {
        let (model, mut memory) = (us(), Memory::default());
        let (mut void, mut kept) = (Void::default(), shell::Kept::default());
        let (inside, outside) = (Ok(at(12_000_000, 2048)), Ok(at(-3200, 0)));
        let level_on = Some([InPlace, Off, Off, Off, Off, Off]);
        let mut frame = |memory: &Memory, kept: &mut shell::Kept, level: &Result<Level, String>| {
            let (mut rest, mut run) = (Rest::default(), Vec::new());
            let mut shared = rest.shared(&model, memory, level, &mut run, kept);
            void.follow(&mut shared);
            run
        };
        let toggle = [VIEW_LEVEL.to_owned()];
        // Unticked at first: the void changes nothing.
        assert!(frame(&memory, &mut kept, &inside).is_empty());
        // Ticked: the toggle is named once as Buzz comes into the void, and once as he
        // leaves it, where it has switched the part on.
        kept.void.level_view = true;
        assert!(frame(&memory, &mut kept, &outside).is_empty());
        assert_eq!(frame(&memory, &mut kept, &inside), toggle);
        memory.collision_view = level_on;
        assert!(frame(&memory, &mut kept, &inside).is_empty());
        assert_eq!(frame(&memory, &mut kept, &outside), toggle);
        memory.collision_view = None;
        assert!(frame(&memory, &mut kept, &outside).is_empty());
        // A part that the user has on stays on, in the void and behind it.
        memory.collision_view = level_on;
        assert!(frame(&memory, &mut kept, &inside).is_empty());
        assert!(frame(&memory, &mut kept, &outside).is_empty());
        // A part that the user took off in the void stays off: so does one that did not go
        // on, as where the game refused it.
        memory.collision_view = Some([Off, Off, InPlace, Off, Off, Off]);
        assert_eq!(frame(&memory, &mut kept, &inside), toggle);
        assert!(frame(&memory, &mut kept, &inside).is_empty());
        assert!(frame(&memory, &mut kept, &outside).is_empty());
        // The part follows the two boxes at once, and a level that ends counts as the
        // void's end: so does the death of a Buzz with health.
        assert_eq!(frame(&memory, &mut kept, &inside), toggle);
        memory.collision_view = level_on;
        kept.void.view = false;
        assert_eq!(frame(&memory, &mut kept, &inside), toggle);
        memory.collision_view = None;
        kept.void.view = true;
        assert_eq!(frame(&memory, &mut kept, &inside), toggle);
        memory.collision_view = level_on;
        let ended = Err("No level is loaded".to_owned());
        assert_eq!(frame(&memory, &mut kept, &ended), toggle);
        memory.collision_view = None;
        let dying = Ok(Level {
            transition: 2,
            ..at(12_000_000, 2048)
        });
        assert!(frame(&memory, &mut kept, &dying).is_empty());
        // `Reset settings` in the void, with the part on for the void: the shell switches
        // every cheat off and gives the boxes their first values. The frames behind it name
        // nothing, and the part is no longer the panel's: one that the user then puts on
        // stays on behind the void, with the box ticked again too.
        assert_eq!(frame(&memory, &mut kept, &inside), toggle);
        memory.collision_view = level_on;
        (kept.void, memory.collision_view) = (Kept::default(), None);
        assert!(frame(&memory, &mut kept, &inside).is_empty());
        memory.collision_view = level_on;
        kept.void.level_view = true;
        assert!(frame(&memory, &mut kept, &inside).is_empty());
        assert!(frame(&memory, &mut kept, &outside).is_empty());
    }

    #[test]
    fn what_the_settings_have_of_the_panel() {
        // A first start: the void view with its marks, and no collision view with it.
        let first = serde_json::to_string(&Kept::default()).unwrap();
        let start = r#"{"view":true,"markers":true,"pickup_distance":true,"walls":true,"#
            .to_owned()
            + r#""level_view":false}"#;
        assert_eq!(first, start);
        // A file keeps what it has, and a box that it lacks is as at a first start.
        let kept: Kept = serde_json::from_str(r#"{"markers":false,"level_view":true}"#).unwrap();
        assert!(!kept.markers && kept.level_view && kept.view && kept.pickup_distance);
    }
}
