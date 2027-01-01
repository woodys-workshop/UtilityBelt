//! The shell: the app's window with its top bar and the panels of its two modes, what the app
//! keeps between runs, and its connection to the game.

use std::error::Error;
use std::mem;
use std::ops::RangeInclusive;
use std::thread;
use std::time::{Duration, Instant};

use belt_data::symbol_table;
use belt_protocol::{About, BUILD, Identity, Reply, Request};
use eframe::egui;
use egui_tiles::{Container, EditAction, Linear, LinearDir, SimplificationOptions};
use egui_tiles::{Tile, TileId, Tiles, Tree, UiResponse};
use serde::{Deserialize, Serialize};
use serde_json::{Map as Parts, Value};

use crate::about;
use crate::actions;
use crate::actors::{self, ActorTable};
use crate::cheats;
use crate::common::{self, Common};
use crate::dot;
use crate::editing;
use crate::editor::Editor;
use crate::frames::{self, FrameControl, MAIN_LOOP};
use crate::hex;
use crate::hotkeys::{self, Hotkeys};
use crate::inspector::{self, Inspector};
use crate::install::{self, Connection, Fix, Install, Watch};
use crate::link::{Link, NO_LISTENER, Source};
use crate::macros::{MACROS, Macros};
use crate::map::{self, Map};
use crate::memory::Memory;
use crate::model::Model;
use crate::replay::{Input, Replay};
use crate::rng::{self, Rng};
use crate::settings::Settings;
use crate::states::{self, Line, SaveStates};
use crate::values::{self, Values};
use crate::void::{self, Void};
use crate::world::{Level, READING, Selection, World};

const FRAME_INTERVAL: Duration = Duration::from_millis(33);
const RETRY_INTERVAL: Duration = Duration::from_secs(1);
/// The first label of the top bar.
const CREDIT: &str = "Made by: cheeseandcereal";
/// The first size of the window, which the wide first layouts are made for, and the least
/// size that it opens with.
const FIRST_SIZE: [f32; 2] = [1260.0, 850.0];
const LEAST_SIZE: f32 = 200.0;
/// How high the areas below the map are in a first layout, with their tabs, in points:
/// where the room of the panels is higher than wide, and where it is not. Both hold the Cheats
/// panel with Unlocks in front at a first start, a high room above simple mode's 8 rows of Actors
/// and with a point to spare, for the rounding at display scales such as 125%.
const BELOW: [f32; 2] = [617.0, 354.0];
/// The share of the height that the map has at the least in a first layout.
const MAP_SHARE: f32 = 1.0 / 3.0;
/// How far a window at its kept place has to reach into the screen, in points.
const REACH: f32 = 100.0;
/// The zoom that the keys of `egui` allow.
const ZOOM: RangeInclusive<f32> = 0.2..=5.0;
/// The shares that an area can have of its row or column, whatever the settings file says.
const SHARES: RangeInclusive<f32> = 0.01..=100.0;
/// The reset buttons of the top bar, from left to right: what a button resets, its label,
/// and what the pointer shows on it.
const RESETS: [(Reset, &str, &str); 3] = [
    (
        Reset::Layout,
        "Reset layout",
        "Puts the panels of this mode back into their first layout. The tabs in front stay \
         in front",
    ),
    (
        Reset::Hotkeys,
        "Reset hotkeys",
        "Removes every key and controller button, and sets the two keys of a first start: F7 \
         for Save state and F8 for Restore state. The custom actions stay",
    ),
    (
        Reset::Settings,
        "Reset settings",
        "Sets the box Map and every box, number, field and list of the panels back to what \
         a first start has: the favorites go, and the lines that were removed from Common \
         values are back. Switches off every cheat and every macro that is on, the shadow \
         boxes and the collision view among them, and unfreezes every frozen value. The \
         mode, the layout, the hotkeys, the custom actions, the saved positions, the save \
         states, the recording and the RNG log stay",
    ),
];
/// What the pointer shows on the box `Map` of the top bar.
const MAP: &str = "Unticked, the window has no Map panel: the map reads nothing from the game \
    and draws nothing";
/// What a reset button shows above that text while it waits for its second click, and how
/// long it waits.
const CONFIRM: &str = "Click again to confirm";
const WAIT: Duration = Duration::from_secs(5);

/// What a button of the top bar resets.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Reset {
    Layout,
    Hotkeys,
    Settings,
}

/// Opens the window and returns when it is closed.
pub fn run(source: Source) -> eframe::Result {
    let (settings, kept) = Settings::load(Settings::beside_the_executable());
    let mut options = eframe::NativeOptions::default();
    // The window of the last run. Its zoom is set once the window is there.
    let size = egui::Vec2::from(kept.window.size).max(egui::Vec2::splat(LEAST_SIZE));
    options.viewport = options.viewport.with_inner_size(size);
    if let Some(position) = kept.window.position {
        options.viewport = options.viewport.with_position(position);
    }
    // For the map, which draws the level with a depth test inside the window's render pass.
    options.depth_buffer = 32;
    // Vulkan is the only wgpu backend in the build. Naming it here as well keeps another one
    // unused if a dependency ever enables it.
    let mut setup = eframe::egui_wgpu::WgpuSetupCreateNew::without_display_handle();
    setup.instance_descriptor.backends = wgpu::Backends::VULKAN;
    options.wgpu_options.wgpu_setup = setup.into();
    eframe::run_native(
        "UtilityBelt",
        options,
        Box::new(|context| {
            // egui reads the system theme as light under Wine.
            context.egui_ctx.set_theme(egui::Theme::Dark);
            // The pointer on a link shows where the link leads.
            let ctx = &context.egui_ctx;
            ctx.all_styles_mut(|style| {
                style.url_in_tooltip = true;
                crate::tables::style(style);
            });
            let zoom = kept.window.zoom.clamp(*ZOOM.start(), *ZOOM.end());
            context.egui_ctx.set_zoom_factor(zoom);
            crate::render::register(context);
            let app = Shell::new(source, settings, kept);
            // Keep stderr attached for window and renderer startup errors.
            #[cfg(windows)]
            #[expect(unsafe_code)]
            unsafe {
                windows_sys::Win32::System::Console::FreeConsole();
            }
            Ok(Box::new(app))
        }),
    )
}

/// What the shell hands the panel of a tool while it draws: the `ui` of such a panel takes
/// it beside the `egui::Ui`.
pub struct Shared<'a> {
    pub model: &'a Model,
    /// The frame's read, the requests of the tools and the status.
    pub memory: &'a Memory,
    /// The level as this frame's read has it, or the reason why there is none.
    pub level: &'a Result<Level, String>,
    /// What is selected for the whole window. The shell clears it when the app connects,
    /// when another visit of a level begins, and when the actor or the pickup is gone.
    pub selection: &'a mut Selection,
    /// Whether the window is in advanced mode.
    pub advanced: bool,
    /// A panel for the shell to bring to the front of its area, where it is behind another
    /// tab. Nothing happens if the mode does not have the panel.
    pub front: &'a mut Option<Panel>,
    /// Names of actions, which the shell runs before the next read: `hold`, `run`, `step`,
    /// `fast-forward`, `slow-motion`, `save-state`, `new-state`, `restore-state`,
    /// `next-state`, `previous-state`, `replay`, `record`, `go-to-end`, `new-recording`,
    /// `undo`, `redo`, `recording-on`, `recording-off`, the name of a macro, and any other
    /// name as a cheat.
    pub run: &'a mut Vec<String>,
    /// What the app keeps between runs.
    pub kept: &'a mut Kept,
}

/// What the app keeps between runs: what the user sets in the window and what outlives the
/// moment. The settings file has it, each part under the name of its field, and the window
/// writes the file when a part has changed. A module has its part as a type of its own. To
/// keep something more, a module adds a field to its part, or its part to this struct. A
/// part is a struct with `#[serde(default)]`, so that a file without one of its fields is
/// read.
#[derive(Default, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Kept {
    /// The mode.
    advanced: bool,
    window: Window,
    /// What the shell keeps of simple mode and of advanced mode.
    layouts: [Layout; 2],
    pub common: common::Kept,
    pub values: values::Kept,
    pub inspector: inspector::Kept,
    pub hex: hex::Kept,
    pub actors: actors::Kept,
    pub cheats: cheats::Kept,
    pub hotkeys: hotkeys::Kept,
    pub frames: frames::Kept,
    pub map: map::Kept,
    pub void: void::Kept,
    pub rng: rng::Kept,
    pub about: about::Kept,
}

impl Kept {
    /// What a settings file holds, and whether the app could read all of it. A part that it
    /// cannot read, as one of another version of the app, is as at the first start, and
    /// the other parts stay.
    pub fn parse(file: &[u8]) -> (Self, bool) {
        let Ok(mut parts) = serde_json::from_slice::<Parts<String, Value>>(file) else {
            return (Self::default(), false);
        };
        // The version is for `Settings::load`, and the app writes its own.
        parts.remove("version");
        // A tab that is no panel of the app is out of the layouts before they are read.
        if let Some(layouts) = parts.get_mut("layouts") {
            without_unknown(layouts);
        }
        // A part can be read if the settings with it alone can.
        let alone = |(name, part): &(String, Value)| {
            let alone = Parts::from_iter([(name.clone(), part.clone())]);
            serde_json::from_value::<Self>(alone.into()).is_ok()
        };
        let (parts, others): (Parts<_, _>, Parts<_, _>) = parts.into_iter().partition(alone);
        let mut whole = others.is_empty();
        let mut kept: Self = serde_json::from_value(parts.into()).unwrap_or_default();
        // An arrangement without exactly the panels of its mode is of another version of
        // the app, or it is a mistake.
        for (layout, advanced) in kept.layouts.iter_mut().zip([false, true]) {
            let first = Area::first(advanced, FIRST_SIZE.into());
            // An arrangement that lacks a panel of the mode gets the panel.
            if let Some(area) = &mut layout.arrangement {
                area.complete(&first);
            }
            let panels = first.panels();
            let other = layout.arrangement.take_if(|area| area.panels() != panels);
            whole &= other.is_none();
        }
        (kept, whole)
    }

    /// `Reset settings`: every part is as at a first start, but for what is no setting. The
    /// mode, the window and the arrangements stay, and so do the keys, the controller
    /// buttons and the custom actions of the hotkeys, the saved positions, and the releases
    /// that the app installed.
    fn reset(&mut self) {
        let kept = mem::take(self);
        *self = Self {
            advanced: kept.advanced,
            window: kept.window,
            layouts: kept.layouts,
            cheats: kept.cheats.reset(),
            hotkeys: kept.hotkeys.reset(),
            about: kept.about.reset(),
            ..Self::default()
        };
    }
}

/// Takes the tabs that are no panels of the app out of what a settings file has of the
/// layouts: out of the arrangements and out of the tabs in front.
fn without_unknown(layouts: &mut Value) {
    match layouts {
        Value::Array(parts) => {
            parts.retain(|part| !part.is_string() || Panel::deserialize(part).is_ok());
            parts.iter_mut().for_each(without_unknown);
        }
        Value::Object(fields) => fields.values_mut().for_each(without_unknown),
        _ => {}
    }
}

/// The window of the last run.
#[derive(Serialize, Deserialize)]
#[serde(default)]
struct Window {
    /// The size of what the window shows, in points at a zoom of 1.
    size: [f32; 2],
    /// Where the window is on the screen, in the same points, if the system says so.
    position: Option<[f32; 2]>,
    /// How much larger than at first the window draws everything, which Ctrl with + and
    /// with - change.
    zoom: f32,
}

impl Default for Window {
    fn default() -> Self {
        Self {
            size: FIRST_SIZE,
            position: None,
            zoom: 1.0,
        }
    }
}

/// What the shell keeps of a mode.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
struct Layout {
    /// The user's arrangement of the panels. Without one the mode has a first layout.
    arrangement: Option<Area>,
    /// The panels that are in front of other tabs.
    front: Vec<Panel>,
}

/// A panel of the window, which the settings file names by its title. Simple mode has the
/// first ten, and advanced mode has all.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
pub enum Panel {
    Map,
    #[serde(rename = "Common values")]
    Common,
    #[serde(rename = "All values")]
    Values,
    Actors,
    Cheats,
    Practice,
    Macros,
    Collision,
    Hotkeys,
    About,
    Void,
    #[serde(rename = "Struct inspector")]
    Inspector,
    #[serde(rename = "Hex view")]
    Hex,
    Recording,
    #[serde(rename = "RNG")]
    Rng,
    #[serde(rename = "Frame control")]
    Frames,
    #[serde(rename = "Memory editing")]
    Editing,
}

impl Panel {
    fn title(self) -> &'static str {
        match self {
            Panel::Map => "Map",
            Panel::Common => "Common values",
            Panel::Values => "All values",
            Panel::Actors => "Actors",
            Panel::Cheats => "Cheats",
            Panel::Practice => "Practice",
            Panel::Macros => "Macros",
            Panel::Collision => "Collision",
            Panel::Hotkeys => "Hotkeys",
            Panel::About => "About",
            Panel::Void => "Void",
            Panel::Inspector => "Struct inspector",
            Panel::Hex => "Hex view",
            Panel::Recording => "Recording",
            Panel::Rng => "RNG",
            Panel::Frames => "Frame control",
            Panel::Editing => "Memory editing",
        }
    }
}

/// An area of the window: a panel, areas behind one another as tabs, or a row or a column
/// of areas, each with the share that it has of the space. The first layouts are written in
/// this form, and the settings file has the user's arrangements in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
enum Area {
    Tabs(Vec<Area>),
    Row(Vec<(f32, Area)>),
    Column(Vec<(f32, Area)>),
    #[serde(untagged)]
    Panel(Panel),
}

impl Area {
    /// The first layout of a mode for the room that a window has for its panels, below
    /// its top bar.
    fn first(advanced: bool, room: egui::Vec2) -> Self {
        use Area::{Column, Row};
        use Panel::{About, Actors, Cheats, Collision, Common, Editing, Frames, Hex, Hotkeys};
        use Panel::{Inspector, Macros, Map, Practice, Recording, Rng, Values, Void};
        // Panels behind one another, the first of them in front.
        let tabs = |panels: &[Panel]| Area::Tabs(panels.iter().copied().map(Area::Panel).collect());
        let map = tabs(&[Map]);
        let wide = room.x >= room.y;
        // The values, and the other panels as one area: a row below the map in a wide
        // window, a column beside the values in a high one. Cheats has Practice, Macros,
        // Collision and Hotkeys behind it, and stands before Actors: left of it in the row,
        // above it in the column. Advanced mode has the five behind Actors, with Void behind
        // Collision, and Frame control over Memory editing in the place of the second area.
        // About is the last tab behind Actors in both modes.
        let (values, others) = if advanced {
            let actors = tabs(&[
                Actors, Cheats, Practice, Macros, Collision, Void, Hotkeys, About,
            ]);
            let (frames, editing) = (tabs(&[Frames]), tabs(&[Editing]));
            let others = if wide {
                let column = Column(vec![(8.0, frames), (5.0, editing)]);
                // Wide enough for the eight tabs in a window of the first size.
                Row(vec![(3.1, actors), (2.0, column)])
            } else {
                // Tens of points with the tabs, at the least (a share is 100 at most): 12 rows of
                // Actors, Frame control's five lines, Memory editing's line and two frozen values.
                Column(vec![(34.8, actors), (14.4, frames), (9.6, editing)])
            };
            let values = tabs(&[Common, Values, Inspector, Hex, Recording, Rng]);
            (values, others)
        } else {
            let cheats = tabs(&[Cheats, Practice, Macros, Collision, Hotkeys]);
            let actors = tabs(&[Actors, About]);
            let others = if wide {
                Row(vec![(11.0, cheats), (9.0, actors)])
            } else {
                // The Cheats panel with its Unlocks tab in front at a first start, and the
                // Actors panel with 8 rows.
                Column(vec![(35.1, cheats), (26.4, actors)])
            };
            (tabs(&[Common, Values]), others)
        };
        // The map and the values have the same areas in both modes: the areas below the map
        // have their height at every size of the window, as a share of the room, and the
        // map has the rest.
        let below = (BELOW[usize::from(wide)] / room.y).min(1.0 - MAP_SHARE);
        if wide {
            let left = Column(vec![(1.0 - below, map), (below, others)]);
            Row(vec![(5.0, left), (3.0, values)])
        } else {
            let rest = Row(vec![(9.0, values), (8.0, others)]);
            Column(vec![(1.0 - below, map), (below, rest)])
        }
    }

    /// The panels of the area, in the order of `Panel`.
    fn panels(&self) -> Vec<Panel> {
        let mut panels = match self {
            Area::Panel(panel) => vec![*panel],
            Area::Tabs(areas) => Vec::from_iter(areas.iter().flat_map(Area::panels)),
            Area::Row(parts) | Area::Column(parts) => {
                Vec::from_iter(parts.iter().flat_map(|(_, area)| area.panels()))
            }
        };
        panels.sort();
        panels
    }

    /// Gives the area each panel of a first layout that it lacks, as the tab behind the
    /// panel that it follows there, in the order of that layout: for an arrangement of the
    /// settings file that lacks the panel.
    fn complete(&mut self, first: &Area) {
        match first {
            Area::Panel(_) => {}
            Area::Tabs(tabs) => {
                for pair in tabs.windows(2) {
                    if let [Area::Panel(before), Area::Panel(panel)] = pair
                        && !self.panels().contains(panel)
                    {
                        self.add(*before, *panel);
                    }
                }
            }
            Area::Row(parts) | Area::Column(parts) => {
                parts.iter().for_each(|(_, area)| self.complete(area));
            }
        }
    }

    /// Puts a panel behind another one, as a tab of its area.
    fn add(&mut self, behind: Panel, panel: Panel) {
        match self {
            Area::Panel(_) => {}
            Area::Tabs(areas) => {
                areas.iter_mut().for_each(|area| area.add(behind, panel));
                if let Some(at) = areas.iter().position(|area| *area == Area::Panel(behind)) {
                    areas.insert(at + 1, Area::Panel(panel));
                }
            }
            Area::Row(parts) | Area::Column(parts) => {
                let areas = parts.iter_mut().map(|(_, area)| area);
                areas.for_each(|area| area.add(behind, panel));
            }
        }
    }

    /// Puts the area into the tiles of a tree. Returns its tile.
    fn tile(&self, tiles: &mut Tiles<Panel>) -> TileId {
        let (dir, parts) = match self {
            Area::Panel(panel) => return tiles.insert_pane(*panel),
            Area::Tabs(areas) => {
                let tabs = areas.iter().map(|area| area.tile(tiles)).collect();
                return tiles.insert_tab_tile(tabs);
            }
            Area::Row(parts) => (LinearDir::Horizontal, parts),
            Area::Column(parts) => (LinearDir::Vertical, parts),
        };
        let children = Vec::from_iter(parts.iter().map(|(_, area)| area.tile(tiles)));
        let mut linear = Linear::new(dir, children.clone());
        for (child, (share, _)) in children.into_iter().zip(parts) {
            let share = share.clamp(*SHARES.start(), *SHARES.end());
            linear.shares.set_share(child, share);
        }
        tiles.insert_container(linear)
    }

    /// The area of a tile. Nothing for a tile of a kind that the app does not make.
    fn of(tiles: &Tiles<Panel>, tile: TileId) -> Option<Self> {
        Some(match tiles.get(tile)? {
            Tile::Pane(panel) => Area::Panel(*panel),
            Tile::Container(Container::Tabs(tabs)) => {
                let areas = tabs.children.iter().map(|&tab| Self::of(tiles, tab));
                Area::Tabs(areas.collect::<Option<_>>()?)
            }
            Tile::Container(Container::Linear(linear)) => {
                let part = |&tile: &TileId| Some((linear.shares[tile], Self::of(tiles, tile)?));
                let parts = linear.children.iter().map(part).collect::<Option<_>>()?;
                match linear.dir {
                    LinearDir::Horizontal => Area::Row(parts),
                    LinearDir::Vertical => Area::Column(parts),
                }
            }
            Tile::Container(Container::Grid(_)) => return None,
        })
    }
}

/// How the panels of a mode are arranged.
struct Arrangement {
    tree: Tree<Panel>,
    /// For a first layout: the room that it is made for. `None` for the user's arrangement,
    /// which stays as it is at every size and is kept between runs.
    first: Option<egui::Vec2>,
    /// Whether the Map panel was in front of other tabs when it left the window.
    map_in_front: bool,
}

impl Arrangement {
    fn new(area: &Area, first: Option<egui::Vec2>) -> Self {
        let mut tiles = Tiles::default();
        let root = area.tile(&mut tiles);
        let tree = Tree::new(egui::Id::unique("panels"), root, tiles);
        Self {
            tree,
            first,
            map_in_front: false,
        }
    }

    /// The first layout of a mode for the room that a window has for its panels.
    fn first(advanced: bool, room: egui::Vec2) -> Self {
        Self::new(&Area::first(advanced, room), Some(room))
    }

    /// The arrangement of a mode as the last run left it: the user's, or else a first
    /// layout, with the same tabs in front. The first frame of the window makes a first
    /// layout anew, for the room that the window has then.
    fn kept(layout: &Layout, advanced: bool) -> Self {
        let mut kept = match &layout.arrangement {
            Some(area) => Self::new(area, None),
            None => Self::first(advanced, FIRST_SIZE.into()),
        };
        kept.bring(&layout.front);
        kept
    }

    /// What the settings file gets of the arrangement. A first layout is not kept: it
    /// follows the size of the window.
    fn layout(&self) -> Layout {
        let arrangement = match (self.first, self.tree.root) {
            (None, Some(root)) => Area::of(&self.tree.tiles, root),
            _ => None,
        };
        let front = self.front();
        Layout { arrangement, front }
    }

    /// The panels that are in front of other tabs, in the order of `Panel`.
    fn front(&self) -> Vec<Panel> {
        let tiles = &self.tree.tiles;
        let front = tiles.tiles().filter_map(|tile| match tile {
            Tile::Container(Container::Tabs(tabs)) if tabs.children.len() > 1 => {
                tiles.get_pane(&tabs.active?).copied()
            }
            _ => None,
        });
        let mut front = Vec::from_iter(front);
        front.sort();
        front
    }

    /// Brings panels to the front of their tabs. A panel that the mode lacks stays out.
    fn bring(&mut self, panels: &[Panel]) {
        for &panel in panels {
            let named = |_, tile: &Tile<Panel>| *tile == Tile::Pane(panel);
            self.tree.make_active(named);
        }
    }

    /// Takes the Map panel out of the window, or puts it back. Out of the window it keeps its
    /// place in the arrangement, and the areas beside one that it had alone take the room.
    /// It comes back in front of the tabs of its area if it was in front of them.
    fn show_map(&mut self, shown: bool) {
        let Some(map) = self.tree.tiles.find_pane(&Panel::Map) else {
            return;
        };
        if shown == self.tree.is_visible(map) {
            return;
        }
        if shown {
            self.tree.set_visible(map, true);
            if self.map_in_front {
                self.bring(&[Panel::Map]);
            }
        } else {
            self.map_in_front = self.front().contains(&Panel::Map);
            self.tree.set_visible(map, false);
        }
    }
}

struct Shell {
    source: Source,
    /// The connected game, or why there is none.
    game: Result<Game, Box<dyn Error>>,
    /// When to try to connect again.
    retry_at: Instant,
    last_frame: Instant,
    kept: Kept,
    settings: Settings,
    /// Where the window was asked to open, if it has a kept place, until its first frame.
    asked: Option<egui::Rect>,
    /// The reset button of the top bar that waits for its second click, and since when.
    armed: Option<(Reset, Instant)>,
    /// How the panels of simple mode and of advanced mode are arranged.
    arrangements: [Arrangement; 2],
    /// The recording tool, whose recording outlives a connection and a game, and the input
    /// editor of its panel.
    replay: Replay,
    editor: Editor,
    /// The log of the random reads, which outlives a connection as the recording does.
    rng: Rng,
    /// The line of the save states, while the window has no game.
    line: Line,
    /// The view of the folder of the window's game. A memory dump has none.
    watch: Option<Watch>,
    /// Whether nothing listens at the port of a game that the folder has, as of its news.
    silent: bool,
    /// Whether the About panel was in view in the frame before.
    viewed: bool,
    /// The box `Reset its options` of its block, which no window starts with ticked.
    reset: bool,
}

struct Game {
    link: Box<dyn Link>,
    identity: Identity,
    /// What the agent says of itself and of the process. A memory dump has none.
    about: Option<About>,
    /// The label of the game's build, which is empty for an unsupported one.
    build: String,
    /// The count of the symbols of the build's table, and the commit of the decompilation
    /// that the table is made from.
    table: Option<(usize, String)>,
    memory: Memory,
    /// The tables of the game's build and the tools, which need them, or why the build has
    /// none.
    tools: Result<(Model, Tools), String>,
    /// The level as the last read has it, or the reason why there is none.
    level: Result<Level, String>,
    selection: Selection,
    /// The visit of the level that the selection is of.
    visit: u32,
    /// The names of the actions that the next frame runs.
    run: Vec<String>,
    /// For the top bar: why the last action did not apply.
    notice: Option<String>,
}

/// The tools of a supported build.
struct Tools {
    world: World,
    actors: ActorTable,
    hotkeys: Hotkeys,
    frames: FrameControl,
    macros: Macros,
    map: Map,
    states: SaveStates,
    void: Void,
    inspector: Inspector,
    values: Values,
    common: Common,
}

impl Tools {
    /// Creates the tools for a game whose executable is loaded at `image`, or names the
    /// first name that the tables of its build lack.
    fn new(model: &Model, image: u32) -> Result<Self, String> {
        Ok(Self {
            world: World::new(model)?,
            actors: ActorTable::default(),
            hotkeys: Hotkeys::new(model)?,
            frames: FrameControl::new(model)?,
            macros: Macros::new(model)?,
            map: Map::new(model)?,
            states: SaveStates::new(model, image)?,
            void: Void::default(),
            inspector: Inspector::default(),
            values: Values::default(),
            common: Common::default(),
        })
    }

    /// Runs the actions that the panels and the keys named, in their order: an action of
    /// a tool, or else a cheat. Returns what became of the last one. An error is the line
    /// for the top bar.
    fn act(&mut self, shared: &mut Shared<'_>, replay: &mut Replay) -> Option<Result<(), String>> {
        let memory = shared.memory;
        // A save during a level transition would put a moment of no use over a save state.
        let playing = shared.level.as_ref().map_or(Ok(()), actions::playing);
        let playing = playing.map_err(|reason| format!("Cannot save: {reason}"));
        // On every frame, so that the collision view follows the void where no panel
        // shows the tool.
        self.void.follow(shared);
        let mut last = None;
        for name in mem::take(shared.run) {
            let done = match name.as_str() {
                // While the recording tool holds the game, the game stays held after it.
                "hold" if replay.hold() => Ok(()),
                "hold" => {
                    self.frames.hold(memory);
                    Ok(())
                }
                "run" => {
                    self.frames.run(memory);
                    Ok(())
                }
                "step" => {
                    self.frames.step(memory, 1);
                    Ok(())
                }
                "fast-forward" => self.frames.switch_fast_forward(memory, &shared.kept.frames),
                "slow-motion" => self.frames.switch_slow_motion(memory, replay.goes_on()),
                "save-state" | "new-state" if playing.is_err() => playing.clone(),
                "save-state" => self.states.save_state(memory, false),
                "new-state" => self.states.save_state(memory, true),
                "restore-state" => self.states.restore_state(memory),
                "next-state" => {
                    self.states.select(1);
                    Ok(())
                }
                "previous-state" => {
                    self.states.select(-1);
                    Ok(())
                }
                // A replay overwrites the player's input, and simple mode has no panel
                // that says so.
                "replay" | "record" | "go-to-end" | "step-back" | "undo" | "redo"
                    if !shared.advanced =>
                {
                    let label = hotkeys::tool_label(&name);
                    Err(format!("{label}: only in advanced mode"))
                }
                // The control of the Recording panel. A level that is played has passed its
                // start.
                "recording-on" => {
                    replay.turn_on(shared.level.is_ok());
                    Ok(())
                }
                "recording-off" => {
                    replay.turn_off();
                    Ok(())
                }
                "replay" => replay.replay(),
                "record" => replay.record(),
                "go-to-end" => replay.go_to_end(),
                "step-back" => replay.step_back(),
                "new-recording" => replay.new_recording(),
                "undo" if replay.undo() => Ok(()),
                "undo" => Err("Undo: no change of the rows is left".into()),
                "redo" if replay.redo() => Ok(()),
                "redo" => Err("Redo: no change of the rows is left".into()),
                name if MACROS.iter().any(|entry| entry.name == name) => {
                    self.macros.switch(memory, name)
                }
                cheat => cheats::run(cheat, shared),
            };
            // A save has no reason while its bytes are on their way: the next frame runs it
            // again, as it runs a cheat.
            if done.as_ref().is_err_and(String::is_empty) {
                shared.run.push(name);
            } else {
                last = Some(done);
            }
        }
        // On every frame, so that slow motion also steps where no panel shows the tool.
        self.frames
            .frame(memory, &shared.kept.frames, shared.advanced, replay.busy());
        // A save or a restore waits for the game only while a level is played.
        if shared.level.is_err() {
            self.states.wait_no_more();
        }
        last
    }
}

/// The scroll area of a panel's list, which scrolls up and down. Where the area of its
/// panel leaves it less than a line of 20 points, it keeps that line, and the panel
/// scrolls. By itself `egui` keeps 64 points, with which both would scroll sooner.
pub fn scroll() -> egui::ScrollArea {
    egui::ScrollArea::vertical().min_scrolled_height(20.0)
}

/// What the pointer shows on a control: its text, and below it, in the color of a warning,
/// the reason why a click on the control does not apply.
pub fn about(ui: &mut egui::Ui, text: &str, reason: Option<&str>) {
    ui.set_max_width(ui.spacing().tooltip_width);
    ui.label(text);
    if let Some(reason) = reason {
        ui.colored_label(ui.visuals().warn_fg_color, reason);
    }
}

/// Draws a button or a box, grey while there is a reason why a click on it does not apply,
/// and says whether it was clicked. The pointer shows its text with that reason.
pub fn clicked(
    ui: &mut egui::Ui,
    widget: impl egui::Widget,
    text: &str,
    reason: Option<&str>,
) -> bool {
    let shown = |ui: &mut egui::Ui| about(ui, text, reason);
    let widget = ui.add_enabled(reason.is_none(), widget);
    widget
        .on_hover_ui(shown)
        .on_disabled_hover_ui(shown)
        .clicked()
}

/// What stays selected in a level: nothing of another visit, no actor whose slot is no
/// longer in use and no pickup that is gone.
fn selected(selection: Selection, level: &Level, visit: u32) -> Selection {
    let stays = match selection {
        _ if level.visit != visit => false,
        Selection::Actor(slot) => level.actors.iter().any(|actor| actor.slot == slot),
        Selection::Pickup(index) => {
            let pickup = level.pickups.get(index);
            pickup.is_some_and(|pickup| pickup.position.is_some())
        }
        Selection::Nothing | Selection::Place(_) => true,
    };
    if stays { selection } else { Selection::Nothing }
}

impl Shell {
    /// The shell with what the last run kept.
    fn new(source: Source, settings: Settings, kept: Kept) -> Self {
        let [simple, advanced] = &kept.layouts;
        let size = kept.window.size.into();
        let asked = kept.window.position;
        let watch = match source {
            Source::Agent(port) => Some(Watch::new(port)),
            Source::Dump(_) => None,
        };
        Self {
            asked: asked.map(|place| egui::Rect::from_min_size(place.into(), size)),
            armed: None,
            watch,
            silent: false,
            viewed: false,
            reset: false,
            source,
            game: Err("not connected yet".into()),
            retry_at: Instant::now(),
            last_frame: Instant::now(),
            arrangements: [
                Arrangement::kept(simple, false),
                Arrangement::kept(advanced, true),
            ],
            kept,
            settings,
            replay: Replay::default(),
            editor: Editor::default(),
            rng: Rng::default(),
            line: Line::default(),
        }
    }

    /// Writes the settings file if it does not hold what the app keeps.
    fn keep(&mut self) {
        let arrangements = self.arrangements.each_ref();
        self.kept.layouts = arrangements.map(Arrangement::layout);
        self.settings.write(&self.kept);
    }

    fn connect(&mut self) -> Result<(), Box<dyn Error>> {
        let (mut link, identity) = self.source.connect()?;
        // A memory dump has no agent, and answers with an error.
        let about = match link.request(&Request::About)? {
            Reply::About(about) => Some(about),
            _ => None,
        };
        self.kept.hex.start_at(identity.image_base);
        let memory = Memory::default();
        let mut tools = Model::load(&identity).and_then(|model| {
            self.replay.connect(&model, &identity);
            self.rng.connect(&model, &identity);
            let tools = Tools::new(&model, identity.image_base)?;
            Ok((model, tools))
        });
        // Frozen values, the cheats and the actions need the hook, and simple mode has no
        // panel that could ask for it. A memory dump has no game to hook.
        if let (Source::Agent(_), Ok((model, tools))) = (&self.source, &mut tools)
            && let Ok(main_loop) = model.address(MAIN_LOOP)
        {
            memory.send(Request::SetHook { main_loop });
            // The game draws the dot from the hook, while this window is connected.
            if let Ok(dot) = dot::request(model) {
                memory.send(dot);
            }
            // The line of the save states is that of this game, or empty for another one.
            let line = mem::take(&mut self.line);
            tools.states.connect(line, identity.pid, &memory);
        }
        // What an install said of itself is of the game before this connection.
        if let Some(watch) = &mut self.watch {
            watch.installed = None;
        }
        let table = symbol_table(&identity.exe_sha256);
        let build = table.map(|table| table.build.label.clone());
        self.game = Ok(Game {
            link,
            identity,
            about,
            build: build.unwrap_or_default(),
            table: table.map(|table| (table.symbols.len(), table.source.decomp_commit.clone())),
            memory,
            tools,
            level: Err(READING.into()),
            selection: Selection::Nothing,
            visit: 0,
            run: Vec::new(),
            notice: None,
        });
        Ok(())
    }

    /// Takes what the threads of the folder's view have sent since the frame before, and
    /// notes the release that an install has brought.
    fn news(&mut self) {
        let Some(watch) = self.watch.as_mut() else {
            return;
        };
        let game = self.game.as_ref();
        let refuses = game.is_err_and(|error| error.to_string().starts_with(NO_LISTENER));
        self.silent = watch.follow(refuses, Instant::now());
        if let Some(release) = watch.noted.take() {
            self.kept.about.note(release);
        }
    }

    /// The lines of the block of the About panel, on the agent and on ToyStory2Fix in the
    /// folder of the window's game, and on a newer release of the app.
    fn lines(&mut self) -> Vec<install::Line> {
        let Some(watch) = self.watch.as_mut() else {
            return Vec::new();
        };
        if watch.updated {
            return vec![install::restart_line()];
        }
        let reason = self.game.as_ref().err().map(|error| error.to_string());
        let reason = reason.unwrap_or_default();
        let about = self.game.as_ref().ok().and_then(|game| game.about.as_ref());
        let connection = match &self.game {
            Ok(_) => about.map(|about| Connection::Connected {
                same: about.build == BUILD,
            }),
            Err(_) if self.silent => Some(Connection::Silent),
            Err(_) => Connection::refused(&reason),
        };
        let (survey, carried) = (watch.target(), install::AGENT.is_some());
        let agent = connection.and_then(|connection| install::line(connection, survey, carried));
        // ToyStory2Fix as the folder has it, or as the game has loaded it where the app
        // has no folder.
        let installed = &self.kept.about.installed;
        let (fix, loader) = match (survey, about) {
            (Some(survey), _) => (Fix::of(survey.fix.as_ref(), installed), survey.loader()),
            (None, Some(about)) => (Fix::loaded(&about.modules, installed), false),
            (None, None) => (Fix::Unknown, false),
        };
        let changed = survey.is_some_and(|survey| survey.changed);
        let mut lines = Vec::from_iter(agent);
        if let Err(reason) = &watch.survey {
            lines.push(install::Line {
                text: reason.clone(),
                label: Some("Multiple games"),
                link: None,
                install: None,
            });
        }
        let check = self.kept.about.check_for_updates;
        lines.extend(install::app_line(watch.latest_app(check)));
        let latest = watch.latest(fix, check, self.viewed);
        lines.extend(install::fix_lines(fix, latest, loader, changed));
        lines
    }

    /// Draws the top bar, with the label of a line of the About panel's block while the
    /// window is connected. Returns whether that label was clicked, and what the second
    /// click on a reset button confirms. The first click makes the button wait for it, so
    /// that a click by accident resets nothing.
    fn bar(&mut self, ui: &mut egui::Ui, label: Option<&str>) -> (bool, Option<Reset>) {
        let advanced = self.kept.advanced;
        let state = |ui: &mut egui::Ui| {
            // Where the game is and which release it is stand in the About panel.
            ui.label(CREDIT);
            // The About panel has the line with what to do about the agent.
            let mut about = false;
            if let (Ok(_), Some(label)) = (&self.game, label) {
                let label = egui::RichText::new(label).color(ui.visuals().warn_fg_color);
                let label = ui.add(egui::Label::new(label).sense(egui::Sense::click()));
                about = label
                    .on_hover_cursor(egui::CursorIcon::PointingHand)
                    .clicked();
            }
            // What the bar has in the color of a warning.
            let mut warning = None;
            match &mut self.game {
                Ok(game) => {
                    // Simple mode has no frame control panel, and a key can hold the game.
                    // In slow motion the game is held between its steps, which is no hold,
                    // and neither is a hold of the recording tool's own, as before a level
                    // start.
                    let frames = game.tools.as_ref().ok().map(|(_, tools)| &tools.frames);
                    let slow = frames.is_some_and(FrameControl::slow);
                    let onward = self.replay.goes_on();
                    if slow || frames.is_some_and(|frames| frames.held(&game.memory, onward)) {
                        ui.label(if slow { "Slow motion" } else { "Held" });
                        if ui.button("Run").clicked() {
                            game.run.push("run".into());
                        }
                    }
                    // The newer of the two: a refused request, or an action that did not apply.
                    // A save or a restore that waits for the game has a line of its own.
                    let states = game.tools.as_ref().ok().map(|(_, tools)| &tools.states);
                    let refused = game.memory.refused.as_deref();
                    let refused = refused.map(|reason| states::refused(reason, states));
                    if refused.is_some() {
                        game.notice = None;
                    }
                    warning = refused.or(game.notice.clone());
                }
                // The window has the reason below, in its line `Not connected`.
                Err(_) => {
                    ui.label("Disconnected");
                }
            }
            // While neither is there: why the settings file cannot be written.
            let unkept = self.settings.failure.as_ref();
            let unkept = unkept.map(|reason| format!("Settings are not kept: {reason}"));
            if let Some(line) = warning.or(unkept) {
                ui.colored_label(ui.visuals().warn_fg_color, line);
            }
            // What the recording tool does, whose panel can be behind another tab: the first
            // sentence of its status line, in advanced mode, and in simple mode, which does
            // not have the panel, while a replay has the game's input or waits for a level
            // start. While recording is off the line is empty. It stands last, where a
            // narrow bar is cut short before a warning is.
            let replay = &self.replay;
            let replays = replay.input() == Some(Input::Rows) || replay.waits_for_a_level_start();
            let line = match self.game {
                Ok(_) if advanced || replays => replay.headline(),
                _ => "",
            };
            if !line.is_empty() {
                let line = egui::RichText::new(line);
                if self.replay.warns() {
                    ui.label(line.color(ui.visuals().warn_fg_color));
                } else {
                    ui.label(line);
                }
            }
            about
        };
        let controls = |ui: &mut egui::Ui| {
            ui.checkbox(&mut self.kept.advanced, "Advanced");
            let map = ui.checkbox(&mut self.kept.map.on, "Map");
            map.on_hover_text(MAP);
            // The side fills from the right, so the last button comes first.
            let mut confirmed = None;
            for (reset, label, about) in RESETS.into_iter().rev() {
                let waits =
                    |(armed, since): (Reset, Instant)| armed == reset && since.elapsed() < WAIT;
                let waits = self.armed.is_some_and(waits);
                let button = ui.add(egui::Button::new(label).selected(waits));
                let about = |ui: &mut egui::Ui| {
                    ui.set_max_width(ui.spacing().tooltip_width);
                    if waits {
                        ui.strong(CONFIRM);
                    }
                    ui.label(about);
                };
                // A button that waits shows its text without the pointer on it.
                let button = if waits {
                    button.show_tooltip_ui(about);
                    button
                } else {
                    button.on_hover_ui(about)
                };
                // A click of the pointer, and of quick clicks in a row the first alone: Enter
                // and Space click a button that has the keyboard.
                let quick = button.double_clicked() || button.triple_clicked();
                if button.clicked_by(egui::PointerButton::Primary) && !quick {
                    self.armed = (!waits).then(|| (reset, Instant::now()));
                    confirmed = waits.then_some(reset);
                } else if waits && button.clicked_elsewhere() {
                    self.armed = None;
                }
            }
            confirmed
        };
        // The controls keep their place, and the rest is cut short where it is too long.
        let sides = egui::Sides::new().shrink_left().truncate();
        let bar = egui::Panel::top("bar").show(ui, |ui| sides.show(ui, state, controls));
        bar.inner
    }
}

impl eframe::App for Shell {
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // A window that ends without its close leaves the backup of its recording. Its write
        // takes from the sleep below, where the frame has one, and so does that of the
        // settings file.
        if self.replay.backup_due(Instant::now()) {
            self.replay.backup();
        }
        if self.settings.due() {
            self.keep();
        }
        // The event loop must never wait, because that wait spins under Proton. So every
        // frame requests the next one, and this sleep sets the frame rate. When egui lays a
        // frame out twice it calls this twice, as for two frames.
        thread::sleep(FRAME_INTERVAL.saturating_sub(self.last_frame.elapsed()));
        self.last_frame = Instant::now();
        ctx.request_repaint();

        // `eframe` draws no window that is minimized or wholly covered, and calls `logic`
        // alone for it. So what a frame does beside drawing is done here.
        self.news();
        let result = match &mut self.game {
            Ok(game) => {
                game.act(&mut self.kept, &mut self.replay);
                let (replay, rng) = (&mut self.replay, &mut self.rng);
                game.exchange(&self.source, &mut self.kept, replay, rng)
            }
            Err(_) if Instant::now() < self.retry_at => return,
            Err(_) => self.connect(),
        };
        if let Err(error) = result {
            // The save states of the window stay for when the game is back.
            if let Ok(game) = &mut self.game
                && let Ok((_, tools)) = &mut game.tools
            {
                self.line = tools.states.disconnect();
            }
            self.game = Err(error);
            self.retry_at = Instant::now() + RETRY_INTERVAL;
        }
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let (size, zoom) = (ui.available_size(), ui.ctx().zoom_factor());
        let (outer, screen, maximized) = ui.input(|input| {
            let info = input.viewport();
            (info.outer_rect, info.monitor_size, info.maximized)
        });
        // The window has opened at its kept place. If that is off the screen, as after a
        // change of screens, some systems leave the window out of sight, so it goes to the
        // middle. The app knows the size of the screen and not its place among several: a
        // place on a second screen counts as off the screen.
        if let (Some(asked), Some(screen)) = (self.asked.take(), screen) {
            let screen = egui::Rect::from_min_size(egui::Pos2::ZERO, screen * zoom);
            if !screen.shrink(REACH).intersects(asked)
                && let Some(middle) = egui::ViewportCommand::center_on_screen(ui.ctx())
            {
                ui.ctx().send_viewport_cmd(middle);
            }
        }
        // The window as the next run opens it. Its size and its place are kept in points
        // at a zoom of 1 and rounded, because a zoom leaves fractions of a pixel in them. A
        // maximized window keeps those that it had before.
        let window = &mut self.kept.window;
        window.zoom = zoom;
        if maximized != Some(true) {
            window.size = (size * zoom).round().into();
            if let Some(outer) = outer {
                window.position = Some((outer.min * zoom).round().into());
            }
        }

        let lines = self.lines();
        // The label of a line, or that of a newer release of the app.
        let update = lines.iter().any(|line| line.install == Some(Install::App));
        let label = lines.iter().find_map(|line| line.label);
        let label = label.or(update.then_some(install::UPDATE_AVAILABLE));
        let (about, reset) = self.bar(ui, label);
        if reset == Some(Reset::Hotkeys) {
            self.kept.hotkeys.reset_keys();
        }
        let advanced = self.kept.advanced;
        let arrangement = &mut self.arrangements[usize::from(advanced)];
        // A first layout follows the room that the bar leaves the panels, with the same
        // tabs in front. The user's arrangement stays.
        let room = ui.available_size();
        if reset == Some(Reset::Layout) || arrangement.first.is_some_and(|first| first != room) {
            let front = arrangement.front();
            *arrangement = Arrangement::first(advanced, room);
            arrangement.bring(&front);
        }
        // The window has the Map panel while its box in the top bar is ticked.
        arrangement.show_map(self.kept.map.on);
        let watch = self.watch.as_ref();
        let installed = watch.and_then(|watch| watch.installed.as_ref());
        let survey = watch.and_then(Watch::target);
        // The ToyStory2Fix of the folder, where it changed after the game started.
        let changed = survey.and_then(|survey| survey.fix.filter(|_| survey.changed));
        let mut block = about::Block {
            lines: &lines,
            folder: survey.map(|survey| survey.folder.as_path()),
            installed,
            keeps: survey.and_then(|survey| survey.keeps(&self.kept.about.installed)),
            reset: &mut self.reset,
        };
        let game = match &mut self.game {
            Ok(game) => game,
            Err(error) => {
                // The block of the About panel, and its lines that need no game.
                let (reason, kept) = (error.to_string(), &mut self.kept.about);
                let panel = egui::CentralPanel::default().show(ui, |ui| {
                    let game = Err(reason.as_str());
                    about::ui(ui, &self.source, &self.settings, game, &mut block, kept)
                });
                self.viewed = true;
                if let (Some(click), Some(watch)) = (panel.inner, &mut self.watch) {
                    watch.install(click, self.reset, &self.kept.about.installed);
                }
                // Without a game no cheat is on.
                if reset == Some(Reset::Settings) {
                    self.kept.reset();
                }
                return;
            }
        };

        let mut front = None;
        // The keys that the user types into a text field are no keys of actions.
        let typing = ui.ctx().text_edit_focused();
        let memory = &game.memory;
        let tools = match &mut game.tools {
            Ok((model, tools)) => {
                let shared = Shared {
                    model,
                    memory,
                    level: &game.level,
                    selection: &mut game.selection,
                    advanced,
                    front: &mut front,
                    run: &mut game.run,
                    kept: &mut self.kept,
                };
                Ok((tools, shared))
            }
            Err(unsupported) => Err((unsupported.as_str(), &mut self.kept)),
        };
        let mut panels = Panels {
            source: &self.source,
            settings: &self.settings,
            identity: &game.identity,
            about: game.about.as_ref(),
            changed,
            build: &game.build,
            table: game.table.as_ref(),
            memory,
            tools,
            replay: &mut self.replay,
            editor: &mut self.editor,
            rng: &mut self.rng,
            block,
            click: None,
            viewed: false,
            arranged: false,
        };
        // The panels have a margin of their own.
        let fill = egui::Frame::central_panel(ui.style()).inner_margin(0.0);
        egui::CentralPanel::default()
            .frame(fill)
            .show(ui, |ui| arrangement.tree.ui(&mut panels, ui));
        if panels.arranged {
            arrangement.first = None;
        }
        let (click, viewed) = (panels.click, panels.viewed);

        if let Ok((tools, shared)) = panels.tools {
            // The keys of the tools in this window, where the agent sees no press.
            let typed = tools.hotkeys.typed(ui.ctx(), &shared.kept.hotkeys);
            if !typing && matches!(panels.source, Source::Agent(_)) {
                shared.run.extend(typed);
            }
            // Behind the requests of the panels, which follow what the game has.
            if reset == Some(Reset::Settings) {
                cheats::off(&shared, tools.frames.frame_delta());
                if memory.asked_macros().is_some() {
                    memory.send(Request::Macros(None));
                }
            }
        }
        self.viewed = viewed;
        if let (Some(click), Some(watch)) = (click, &mut self.watch) {
            watch.install(click, self.reset, &self.kept.about.installed);
        }
        if about {
            front = Some(Panel::About);
        }
        if let Some(panel) = front {
            arrangement.bring(&[panel]);
        }
        // When the panels have drawn: a box of the collision view follows what the game has.
        if reset == Some(Reset::Settings) {
            self.kept.reset();
            self.kept.hex.start_at(game.identity.image_base);
        }
    }

    /// What changed in the last moment of the window is kept as well: in the settings file,
    /// and in the backup of a recording with changes.
    fn on_exit(&mut self) {
        self.keep();
        self.replay.backup();
    }
}

impl Game {
    /// What a frame does beside drawing, before its exchange: the actions that the panels
    /// and the keys have named run, slow motion steps and the collision view follows the
    /// void. The top bar has the reason of the last action if it did not apply, until the
    /// next action or refused request.
    fn act(&mut self, kept: &mut Kept, replay: &mut Replay) {
        let Ok((model, tools)) = &mut self.tools else {
            return;
        };
        let mut shared = Shared {
            model,
            memory: &self.memory,
            level: &self.level,
            selection: &mut self.selection,
            advanced: kept.advanced,
            front: &mut None,
            run: &mut self.run,
            kept,
        };
        if let Some(done) = tools.act(&mut shared, replay) {
            self.notice = done.err();
            if self.notice.is_some() {
                self.memory.refused = None;
            }
        }
    }

    /// The exchange of one frame: the requests of the tools and one read of everything that
    /// the panels asked for in the last frame, after which the recording tool sends what it
    /// has to, the log of the random reads takes its events, the hotkeys ask for the keys
    /// and the controller buttons that were pressed, the save states follow what the game
    /// answered, and the selection follows the level of the read. The recording tool, the
    /// log and the hotkeys are of a game and not of a memory dump.
    fn exchange(
        &mut self,
        source: &Source,
        kept: &mut Kept,
        replay: &mut Replay,
        rng: &mut Rng,
    ) -> Result<(), Box<dyn Error>> {
        let link = self.link.as_mut();
        self.memory.read(link)?;
        if let (Source::Agent(_), Ok((_, tools))) = (source, &mut self.tools) {
            let (states, frames) = (&tools.states, &tools.frames);
            replay.exchange(link, &self.memory, states, frames, kept.advanced)?;
            rng.exchange(link, &self.memory, replay, kept.advanced)?;
            let (memory, keys) = (&self.memory, &mut kept.hotkeys);
            self.run.extend(tools.hotkeys.pressed(link, memory, keys)?);
        }
        if let Ok((_, tools)) = &mut self.tools {
            tools.states.follow(&self.memory);
            // Read once per frame, for its panels and for the actions of the next one.
            self.level = tools.world.read(&self.memory);
            if let Ok(level) = &self.level {
                self.selection = selected(self.selection, level, self.visit);
                self.visit = level.visit;
            }
        }
        Ok(())
    }
}

/// What the panels show, borrowed from the shell while the tiles are drawn.
struct Panels<'a> {
    source: &'a Source,
    settings: &'a Settings,
    identity: &'a Identity,
    about: Option<&'a About>,
    /// The SHA-256 of a loaded file that changed in the game's folder since.
    changed: Option<[u8; 32]>,
    /// The label of the game's build, and what the About panel shows of its table.
    build: &'a str,
    table: Option<&'a (usize, String)>,
    memory: &'a Memory,
    /// The tools with what the shell hands their panels. For a build that has none: why,
    /// and what the app keeps, for the hex view and the About panel, which work with
    /// every executable.
    tools: Result<(&'a mut Tools, Shared<'a>), (&'a str, &'a mut Kept)>,
    replay: &'a mut Replay,
    editor: &'a mut Editor,
    rng: &'a mut Rng,
    /// The block of the About panel, what its button that was clicked in this frame
    /// starts, and whether the panel was drawn in it.
    block: about::Block<'a>,
    click: Option<Install>,
    viewed: bool,
    /// Whether the user has changed the arrangement in this frame.
    arranged: bool,
}

impl Panels<'_> {
    /// Draws a panel. This is where a panel is registered: its line here calls its `ui`,
    /// with `shared` for the panel of a tool. A new panel also has its name and title in
    /// `Panel` and its place in the first layouts of `Arrangement::first`. By that name
    /// another panel brings it to the front: `*shared.front = Some(Panel::Actors)`.
    fn panel(&mut self, ui: &mut egui::Ui, panel: Panel) {
        let memory = self.memory;
        match (panel, &mut self.tools) {
            // These three need no names and work with every executable.
            (Panel::About, tools) => {
                let (tools, kept) = match tools {
                    Ok((_, shared)) => (Ok(shared.model), &mut shared.kept.about),
                    Err((unsupported, kept)) => (Err(*unsupported), &mut kept.about),
                };
                let game = about::Game {
                    identity: self.identity,
                    about: self.about,
                    memory,
                    build: self.build,
                    table: self.table,
                    tools,
                    changed: self.changed,
                };
                let (source, settings, block) = (self.source, self.settings, &mut self.block);
                self.click = about::ui(ui, source, settings, Ok(&game), block, kept);
                self.viewed = true;
            }
            (Panel::Hex, Ok((_, shared))) => hex::ui(ui, &mut shared.kept.hex, memory),
            (Panel::Hex, Err((_, kept))) => hex::ui(ui, &mut kept.hex, memory),
            (Panel::Editing, _) => editing::ui(ui, memory),
            (Panel::Map, Ok((tools, shared))) => tools.map.ui(ui, shared),
            (Panel::Common, Ok((tools, shared))) => tools.common.ui(ui, shared),
            (Panel::Values, Ok((tools, shared))) => tools.values.ui(ui, shared),
            (Panel::Inspector, Ok((tools, shared))) => tools.inspector.ui(ui, shared),
            (Panel::Actors, Ok((tools, shared))) => tools.actors.ui(ui, shared),
            (Panel::Cheats, Ok((tools, shared))) => cheats::ui(ui, shared, &mut tools.states),
            (Panel::Practice, Ok((_, shared))) => cheats::practice(ui, shared),
            (Panel::Macros, Ok((tools, shared))) => tools.macros.ui(ui, shared),
            (Panel::Collision, Ok((_, shared))) => cheats::collision(ui, shared),
            (Panel::Hotkeys, Ok((tools, shared))) => tools.hotkeys.ui(ui, shared),
            (Panel::Void, Ok((tools, shared))) => tools.void.ui(ui, shared),
            (Panel::Frames, Ok((tools, shared))) => {
                tools.frames.ui(ui, shared, self.replay.goes_on());
            }
            // The recording tool works with the save states and the frame control.
            (Panel::Recording, Ok((tools, shared))) => match &self.replay.disabled {
                None => {
                    let (replay, editor) = (&mut *self.replay, &mut *self.editor);
                    replay.ui(ui, shared, &tools.states, &tools.frames, self.build, editor);
                }
                Some(missing) => {
                    ui.label(format!("Disabled: {missing}"));
                }
            },
            // The log has its rows from the recording tool.
            (Panel::Rng, Ok((_, shared))) => self.rng.ui(ui, shared, self.replay),
            (_, Err((unsupported, _))) => {
                ui.label(format!("Disabled: {unsupported}"));
            }
        }
    }
}

impl egui_tiles::Behavior<Panel> for Panels<'_> {
    fn tab_title_for_pane(&mut self, panel: &Panel) -> egui::WidgetText {
        panel.title().into()
    }

    fn pane_ui(&mut self, ui: &mut egui::Ui, _tile: TileId, panel: &mut Panel) -> UiResponse {
        // What egui remembers of a panel, such as where its list is scrolled to, goes by the
        // panel: its tile has another number in another layout, and the panel is drawn
        // with a scroll area around it or without.
        let id = egui::Id::unique(("panel", *panel));
        let scope = egui::UiBuilder::new().scope_id(id);
        // A panel scrolls up and down in an area that was lower than what it showed in the
        // frame before: its scroll area takes the area as it is, with the margin of the
        // panel inside it. A panel that fits is drawn without one, which would put what
        // it shows at whole pixels, where a tile can begin between two. The scroll area
        // has the panel no wider than it is without, so that its rows wrap no later there.
        let (low, room) = (id.with("low"), ui.available_height().ceil());
        let scrolls = ui.data(|data| data.get_temp(low)) == Some(true);
        let width = ui.available_width() - 8.0;
        let shown = |ui: &mut egui::Ui| {
            ui.set_max_width(width);
            ui.scope_builder(scope, |ui| self.panel(ui, *panel));
        };
        let needs = if scrolls {
            let area = egui::ScrollArea::vertical().min_scrolled_height(0.0);
            let area = area.auto_shrink(false).content_margin(4.0);
            area.show(ui, shown).content_size.y
        } else {
            let frame = egui::Frame::new().inner_margin(4.0);
            frame.show(ui, shown).response.rect.height()
        };
        if (room < needs) != scrolls {
            ui.data_mut(|data| data.insert_temp(low, !scrolls));
            ui.ctx().request_repaint();
        }
        UiResponse::None
    }

    /// Every panel has a tab with its title, also when it is alone in its tile.
    fn simplification_options(&self) -> SimplificationOptions {
        SimplificationOptions {
            all_panes_must_have_tabs: true,
            ..Default::default()
        }
    }

    /// A dragged divider and a dropped panel make the arrangement the user's.
    fn on_edit(&mut self, action: EditAction) {
        self.arranged |= matches!(action, EditAction::TileResized | EditAction::TileDropped);
    }
}

#[cfg(test)]
pub mod tests {
    use std::io;

    use eframe::App;

    use super::*;
    use crate::install::tests::note;
    use crate::link::tests::{identity, status};
    use crate::model::tests::us;
    use crate::tables::tests::frame;
    use crate::world::tests::level;

    /// For a test of a tool, the rest of a `Shared`: the selection and the panel for the
    /// front, which such a test does not look at.
    pub struct Rest {
        selection: Selection,
        front: Option<Panel>,
    }

    impl Default for Rest {
        fn default() -> Self {
            Self {
                selection: Selection::Nothing,
                front: None,
            }
        }
    }

    impl Rest {
        /// What the shell hands a panel in a frame of simple mode.
        pub fn shared<'a>(
            &'a mut self,
            model: &'a Model,
            memory: &'a Memory,
            level: &'a Result<Level, String>,
            run: &'a mut Vec<String>,
            kept: &'a mut Kept,
        ) -> Shared<'a> {
            Shared {
                model,
                memory,
                level,
                selection: &mut self.selection,
                advanced: false,
                front: &mut self.front,
                run,
                kept,
            }
        }
    }

    /// Every tool finds its names in the symbol table of every executable.
    #[test]
    fn tools_of_every_executable() {
        for table in belt_data::symbol_tables() {
            let label = &table.build.label;
            let tools = Tools::new(&Model::new(&table.symbols), table.build.image_base);
            assert_eq!(tools.err(), None, "{label}");
        }
    }

    /// The panels of simple mode, and with the others those of advanced mode.
    const SIMPLE: [Panel; 10] = [
        Panel::Map,
        Panel::Common,
        Panel::Values,
        Panel::Actors,
        Panel::Cheats,
        Panel::Practice,
        Panel::Macros,
        Panel::Collision,
        Panel::Hotkeys,
        Panel::About,
    ];
    const OTHERS: [Panel; 7] = [
        Panel::Void,
        Panel::Inspector,
        Panel::Hex,
        Panel::Recording,
        Panel::Rng,
        Panel::Frames,
        Panel::Editing,
    ];

    /// Available panel space in the default 1260 by 850 window and a tall 851 by 1405 window.
    const WIDE: egui::Vec2 = egui::vec2(1260.0, 825.0);
    const HIGH: egui::Vec2 = egui::vec2(851.0, 1380.0);

    #[test]
    fn first_layouts_hold_the_panels_of_their_mode() {
        for room in [WIDE, HIGH] {
            assert_eq!(Area::first(false, room).panels(), SIMPLE);
            assert_eq!(
                Area::first(true, room).panels(),
                [&SIMPLE[..], &OTHERS].concat()
            );
        }
        // The settings file names a panel by its title.
        for panel in [&SIMPLE[..], &OTHERS].concat() {
            assert_eq!(serde_json::to_value(panel).unwrap(), panel.title());
        }
    }

    #[test]
    fn the_map_has_the_height_that_the_areas_below_it_leave() {
        // The heights of the map and of what is below it in a first layout, in points.
        let heights = |advanced, room: egui::Vec2| {
            let column = match Area::first(advanced, room) {
                Area::Row(mut parts) => parts.swap_remove(0).1,
                column => column,
            };
            let Area::Column(parts) = column else {
                panic!("no column");
            };
            let [(map, top), (below, _)] = &parts[..] else {
                panic!("not two areas");
            };
            assert_eq!(top.panels(), [Panel::Map]);
            [map, below].map(|share| (share * room.y).round())
        };
        for advanced in [false, true] {
            // The area below the map has a fixed height for each orientation.
            assert_eq!(heights(advanced, WIDE), [471.0, 354.0]);
            assert_eq!(heights(advanced, HIGH), [763.0, 617.0]);
            assert_eq!(
                heights(advanced, egui::vec2(1095.0, 1179.0)),
                [562.0, 617.0]
            );
            assert_eq!(
                heights(advanced, egui::vec2(2560.0, 1380.0)),
                [1026.0, 354.0]
            );
            // A room that is too low for both: the map keeps a third of its height.
            assert_eq!(heights(advanced, egui::vec2(600.0, 870.0)), [290.0, 580.0]);
            assert_eq!(heights(advanced, egui::vec2(600.0, 300.0)), [100.0, 200.0]);
        }
    }

    #[test]
    fn tall_first_layout_fits_actor_rows_and_controls_beside_values() {
        // In a 1095 by 1204 window, egui_tiles uses one point between areas and
        // 32 points per area for tabs and margins.
        let heights = |advanced| {
            let Area::Column(parts) = Area::first(advanced, egui::vec2(1095.0, 1179.0)) else {
                panic!("no column");
            };
            let (below, Area::Row(rest)) = &parts[1] else {
                panic!("no row");
            };
            let Area::Column(areas) = &rest[1].1 else {
                panic!("no column");
            };
            let room = below * 1178.0 - (areas.len() - 1) as f32;
            let shares: f32 = areas.iter().map(|(share, _)| share).sum();
            Vec::from_iter(areas.iter().map(|(share, _)| room * share / shares - 32.0))
        };
        // The Actors panel shows a row for every 21 points below its first 64. Advanced
        // mode has 12 rows of it, the 106 points of the five lines of Frame control, and
        // the 61 of the line and of two values of Memory editing.
        let [actors, frames, editing] = heights(true)[..] else {
            panic!("not three areas");
        };
        assert_eq!(((actors - 64.0) / 21.0).floor(), 12.0);
        assert!(frames >= 106.0 && editing >= 61.0, "{frames} {editing}");
        // Simple mode has the same height for the 319 points of the Cheats panel with its
        // Unlocks tab in front at a first start, and for the rows of the Actors panel.
        let [cheats, actors] = heights(false)[..] else {
            panic!("not two areas");
        };
        assert!(cheats >= 319.0, "{cheats}");
        assert_eq!(((actors - 64.0) / 21.0).floor(), 8.0);
    }

    /// What the next run reads of the file that a run with these settings writes, and
    /// whether that is all of the file.
    fn next(kept: &Kept) -> (Kept, bool) {
        Kept::parse(&serde_json::to_vec_pretty(kept).unwrap())
    }

    #[test]
    fn kept_between_runs() {
        // A first start: simple mode, with a first layout.
        let (mut kept, whole) = next(&Kept::default());
        assert!(whole && !kept.advanced && kept.window.size == FIRST_SIZE);
        let mut simple = Arrangement::kept(&kept.layouts[0], false);
        assert!(simple.first.is_some());
        assert_eq!(
            simple.front(),
            [Panel::Common, Panel::Actors, Panel::Cheats]
        );

        // The mode, a favorite, a tab in front and the user's arrangement of advanced mode
        // are kept. The first layout of simple mode is not.
        kept.advanced = true;
        let favorites = &mut kept.common.favorites;
        favorites.push("Toy2::g_buzzActor.health".into());
        simple.bring(&[Panel::Values]);
        let mut advanced = Arrangement::new(&Area::first(true, HIGH), None);
        advanced.bring(&[Panel::Hex, Panel::About, Panel::Map]);
        kept.layouts = [simple.layout(), advanced.layout()];
        let (kept, whole) = next(&kept);
        assert!(whole && kept.advanced);
        assert_eq!(kept.common.favorites, ["Toy2::g_buzzActor.health"]);
        let [simple, again] = [false, true].map(|mode| {
            let layout = &kept.layouts[usize::from(mode)];
            Arrangement::kept(layout, mode)
        });
        assert!(simple.first.is_some());
        assert_eq!(
            simple.front(),
            [Panel::Values, Panel::Actors, Panel::Cheats]
        );
        assert!(again.first.is_none());
        assert!(again.tree == advanced.tree);
        assert_eq!(again.front(), [Panel::About, Panel::Hex]);
    }

    #[test]
    fn a_settings_file_that_a_person_wrote() {
        // The window and the two layouts. Simple mode has the user's arrangement: the map
        // over Actors with the other panels behind it, beside the values, and Collision and
        // All values in front.
        let file = br#"{
            "advanced": true,
            "window": { "size": [900, 700], "position": [40, 10], "zoom": 1.5 },
            "layouts": [
                {
                    "arrangement": { "row": [
                        [5, { "column": [
                            [2, { "tabs": ["Map"] }],
                            [1, { "tabs": [
                                "Actors", "Cheats", "Practice", "Macros", "Collision", "Hotkeys",
                                "About"
                            ] }]
                        ] }],
                        [3, { "tabs": ["All values", "Common values"] }]
                    ] },
                    "front": ["Collision"]
                },
                { "front": ["Hex view"] }
            ],
            "frames": { "rate": 30 }
        }"#;
        let (kept, whole) = Kept::parse(file);
        assert!(whole && kept.advanced);
        let window = &kept.window;
        assert_eq!(window.size, [900.0, 700.0]);
        assert_eq!((window.position, window.zoom), (Some([40.0, 10.0]), 1.5));
        let simple = Arrangement::kept(&kept.layouts[0], false);
        assert!(simple.first.is_none());
        assert_eq!(simple.front(), [Panel::Values, Panel::Collision]);
        let advanced = Arrangement::kept(&kept.layouts[1], true);
        assert!(advanced.first.is_some());
        assert_eq!(advanced.front(), [Panel::Actors, Panel::Hex]);
        // What the app writes of it is the same to the app.
        let (again, whole) = next(&kept);
        assert!(whole && again.layouts[0].arrangement == kept.layouts[0].arrangement);
        let text = serde_json::to_string(&again).unwrap();
        assert!(text.contains(r#""rate":30"#), "{text}");
    }

    #[test]
    fn settings_that_the_app_cannot_read_are_dropped() {
        let read = |file: &str| Kept::parse(file.as_bytes());
        // A file that is cut off, files that are no settings, and one that is no text.
        for file in [r#"{"advanced": true, "#, "[true]", "7"] {
            let (kept, whole) = read(file);
            assert!(!whole && !kept.advanced, "{file}");
        }
        assert!(!Kept::parse(&[0xFF, 0xFE, 0x00]).1);

        // A part of another kind, a part that the app does not know, and a part with a
        // field of another kind, as the keys of the hotkeys: each is as at the first start,
        // and the other parts stay.
        let removed = r#""advanced": true, "common": { "removed": ["Speed"] }"#;
        for part in [
            r#""hex": 7"#,
            r#""colors": "dark""#,
            r#""hotkeys": { "keys": null }"#,
            r#""frames": { "rate": "fast" }"#,
            r#""layouts": [{}, {}, {}]"#,
            r#""layouts": [{ "arrangement": { "tabs": ["Map", "Save states"] } }, {}]"#,
        ] {
            let (kept, whole) = read(&format!("{{ {removed}, {part} }}"));
            assert!(!whole && kept.advanced, "{part}");
            assert_eq!(kept.common.removed, ["Speed"]);
            assert!(next(&kept).1 && next(&kept).0.layouts[0].arrangement.is_none());
        }
        // A part that the file does not have is as at the first start too.
        assert!(read(&format!("{{ {removed} }}")).1);

        // An arrangement that does not hold exactly the panels of its mode: those of the
        // other mode, one panel twice, and without a panel that follows no other one in
        // the first layouts of simple mode, Map or Cheats. The tabs in front stay.
        let other = serde_json::to_string(&Area::first(true, WIDE)).unwrap();
        let panels = r#""Common values", "All values", "Actors", "Cheats", "Collision""#;
        for area in [
            other.as_str(),
            &format!(r#"{{ "tabs": ["Map", {panels}, "Hotkeys", "Map"] }}"#),
            &format!(r#"{{ "tabs": [{panels}] }}"#),
            r#"{ "tabs": ["Map", "Common values", "All values", "Actors"] }"#,
        ] {
            let layout = format!(r#"{{ "arrangement": {area}, "front": ["All values"] }}"#);
            let (kept, whole) = read(&format!(r#"{{ "layouts": [{layout}, {{}}] }}"#));
            assert!(!whole && kept.layouts[0].arrangement.is_none(), "{area}");
            let simple = Arrangement::kept(&kept.layouts[0], false);
            assert!(simple.first.is_some());
            assert_eq!(
                simple.front(),
                [Panel::Values, Panel::Actors, Panel::Cheats]
            );
        }
    }

    #[test]
    fn an_arrangement_that_lacks_a_panel_gets_it() {
        let first = serde_json::to_string(&Area::first(false, WIDE)).unwrap();
        // What the app reads of an arrangement of simple mode and of its tabs in front.
        let read = |arrangement: &str, front: &str| {
            let layout = format!(r#"{{ "arrangement": {arrangement}, "front": {front} }}"#);
            let file = format!(r#"{{ "layouts": [{layout}, {{}}] }}"#);
            let (kept, whole) = Kept::parse(file.as_bytes());
            assert!(whole, "{file}");
            let [simple, _] = kept.layouts;
            let area = serde_json::to_string(&simple.arrangement).unwrap();
            (area, simple.front)
        };
        // A panel that the arrangement lacks is behind the panel that it follows in a first
        // layout.
        let lacks = first.replace(r#","Macros""#, "");
        assert!(lacks != first);
        assert_eq!(read(&lacks, "[]").0, first);
        // A tab that is no panel of the app is gone, also from the tabs in front.
        let unknown = first.replace(r#""Macros""#, r#""Macros","Game""#);
        let (area, front) = read(&unknown, r#"["Game", "Cheats"]"#);
        assert!(area == first && front == [Panel::Cheats]);
        // An arrangement that has every panel stays as it is, wherever the panels are.
        let moved = lacks.replace(r#""Map""#, r#""Map","Macros""#);
        assert_eq!(read(&moved, "[]").0, moved);
    }

    #[test]
    fn a_part_without_its_fields_is_read() {
        // Each part that is a struct, in a file that has none of its fields: the part is as
        // at the first start, and the file is read in full.
        let first = serde_json::to_value(Kept::default()).unwrap();
        for (name, part) in first.as_object().unwrap() {
            if part.is_object() {
                let (kept, whole) = Kept::parse(format!(r#"{{ "{name}": {{}} }}"#).as_bytes());
                assert!(whole, "{name} lacks #[serde(default)]");
                assert_eq!(serde_json::to_value(kept).unwrap(), first, "{name}");
                // A field that the part does not have is ignored.
                let unknown = format!(r#"{{ "{name}": {{ "no_such_field": 1 }} }}"#);
                let (kept, whole) = Kept::parse(unknown.as_bytes());
                assert!(whole, "{name}");
                assert_eq!(serde_json::to_value(kept).unwrap(), first, "{name}");
            }
        }
    }

    /// The places of the values that settings hold, as JSON pointers. A part with fields is
    /// its fields.
    fn places(at: String, value: &Value, found: &mut Vec<String>) {
        match value.as_object().filter(|fields| !fields.is_empty()) {
            Some(fields) => {
                let fields = fields.iter();
                fields.for_each(|(name, field)| places(format!("{at}/{name}"), field, found));
            }
            None => found.push(at),
        }
    }

    #[test]
    fn reset_settings_takes_the_first_values() {
        // Settings in which no value is that of a first start.
        let file = br#"{
            "advanced": true,
            "window": { "size": [900, 700], "position": [40, 10], "zoom": 1.5 },
            "layouts": [{ "front": ["All values"] }, { "front": ["Hex view"] }],
            "common": {
                "favorites": ["Toy2::g_buzzActor.health"], "removed": ["Speed"],
                "search": "tim", "editing": true, "open": ["Toy2::g_buzzActor.actorFlags"],
                "closed": [["Buzz"], ["Engine"]]
            },
            "values": { "filter": "x", "groups": ["Camera"], "open": ["Toy2::g_playerUnlocks"] },
            "inspector": { "place": "Toy2::g_buzzActor", "open": ["Toy2::g_buzzActor.transform"] },
            "hex": { "address": "0x0052F300", "length": "64" },
            "actors": { "show_inactive": [true, false] },
            "cheats": {
                "positions": { "1": { "places": [[1, 2, 3]], "selected": 0 } },
                "tab": "Level", "level": 3, "clearance": 100, "hide_impossible": false,
                "hide_original": ["collision-actors", "collision-pickups"]
            },
            "hotkeys": {
                "keys": { "hold": "H", "freeze Toy2::g_buzzActor.lives 7": "K" },
                "buttons": { "hold": 5 },
                "custom": [{ "place": "Toy2::g_buzzActor.lives", "value": "7", "freeze": true }],
                "open": ["Custom"]
            },
            "frames": { "step": 5, "rate": 3, "per_frame": 8, "delta_1": true },
            "map": {
                "on": false, "actors": false, "pickups": false, "hidden": ["Bosses"],
                "activation": true, "hidden_parts": ["Near distance"],
                "levels": { "1": { "cut": false, "above": 5 } }
            },
            "void": {
                "view": false, "markers": false, "pickup_distance": false, "walls": false,
                "level_view": true
            },
            "rng": { "filter": "sway" },
            "about": {
                "check_for_updates": false,
                "installed": [{
                    "sha256": "4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c4c",
                    "repository": "cheeseandcereal/ToyStory2Fix", "release": "v1.4.0",
                    "defaults": {}
                }]
            }
        }"#;
        let (mut kept, whole) = Kept::parse(file);
        assert!(whole);
        let value = |kept: &Kept| serde_json::to_value(kept).unwrap();
        let (first, other) = (value(&Kept::default()), value(&kept));
        kept.reset();
        let reset = value(&kept);
        // What is no setting stays: the mode, the window, the arrangements, the keys and the
        // controller buttons with the custom actions, the saved positions, and the releases
        // that the app installed.
        let stays = [
            "/advanced",
            "/window",
            "/layouts",
            "/hotkeys/keys",
            "/hotkeys/buttons",
            "/hotkeys/custom",
            "/cheats/positions",
            "/about/installed",
        ];
        for place in stays {
            assert_ne!(other.pointer(place), first.pointer(place), "{place}");
            assert_eq!(reset.pointer(place), other.pointer(place), "{place}");
        }
        // Every other value is that of a first start. The test fails for a kept value that
        // the file above gives no other value.
        let mut values = Vec::new();
        places(String::new(), &first, &mut values);
        values.retain(|place| !stays.iter().any(|stays| place.starts_with(stays)));
        for place in values {
            let changed = other.pointer(&place) != first.pointer(&place);
            assert!(changed, "the file above has the first value of {place}");
            assert_eq!(reset.pointer(&place), first.pointer(&place), "{place}");
        }
        // `Reset hotkeys` takes the keys of a first start and leaves no controller button,
        // and the custom actions stay.
        kept.hotkeys.reset_keys();
        let reset = value(&kept);
        let [keys, buttons, custom] = ["/hotkeys/keys", "/hotkeys/buttons", "/hotkeys/custom"];
        assert_eq!(reset.pointer(keys), first.pointer(keys));
        assert_eq!(reset.pointer(buttons), first.pointer(buttons));
        assert_eq!(reset.pointer(custom), other.pointer(custom));
    }

    #[test]
    fn shares_that_a_person_wrote_stay_in_their_range() {
        let tabs = |panel| Area::Tabs(vec![Area::Panel(panel)]);
        let [map, actors, cheats] = [Panel::Map, Panel::Actors, Panel::Cheats].map(tabs);
        let written = Area::Row(vec![(0.0, map), (-3.0, actors), (f32::INFINITY, cheats)]);
        let arrangement = Arrangement::new(&written, None);
        let Some(Area::Row(parts)) = arrangement.layout().arrangement else {
            panic!("no row");
        };
        let shares = Vec::from_iter(parts.iter().map(|part| part.0));
        assert_eq!(shares, [0.01, 0.01, 100.0]);
    }

    /// Draws no panel, for an arrangement that is laid out without a window.
    struct Blank;

    impl egui_tiles::Behavior<Panel> for Blank {
        fn tab_title_for_pane(&mut self, panel: &Panel) -> egui::WidgetText {
            panel.title().into()
        }

        fn pane_ui(&mut self, _: &mut egui::Ui, _: TileId, _: &mut Panel) -> UiResponse {
            UiResponse::None
        }

        fn simplification_options(&self) -> SimplificationOptions {
            SimplificationOptions {
                all_panes_must_have_tabs: true,
                ..Default::default()
            }
        }
    }

    /// A tab row that is too narrow for its tabs scrolls, and then cuts the title of its
    /// last tab or leaves it out.
    #[test]
    fn wide_first_layout_fits_the_tabs_of_every_row() {
        // The titles that a shape draws, but for those that its clip cuts at the right.
        fn whole(shape: &egui::Shape, clip: egui::Rect, titles: &mut Vec<String>) {
            match shape {
                egui::Shape::Vec(shapes) => {
                    shapes.iter().for_each(|shape| whole(shape, clip, titles));
                }
                egui::Shape::Text(text) if text.pos.x + text.galley.size().x <= clip.right() => {
                    titles.push(text.galley.text().to_owned());
                }
                _ => {}
            }
        }
        for advanced in [false, true] {
            let mut arrangement = Arrangement::first(advanced, WIDE);
            let (ctx, mut titles) = (egui::Context::default(), Vec::new());
            // A row scrolls from its second frame on, by what its tabs took in the first.
            for _ in 0..2 {
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(egui::Pos2::ZERO, WIDE)),
                    ..Default::default()
                };
                let frame = ctx.run_ui(input, |ui| arrangement.tree.ui(&mut Blank, ui));
                titles.clear();
                for shape in &frame.shapes {
                    whole(&shape.shape, shape.clip_rect, &mut titles);
                }
                frame.drop_without_applying_deltas();
            }
            // The window of the first size shows the whole title of every panel of the mode.
            let panels = Area::first(advanced, WIDE).panels();
            let mut panels = Vec::from_iter(panels.into_iter().map(Panel::title));
            panels.sort();
            titles.sort();
            assert_eq!(titles, panels, "advanced: {advanced}");
        }
    }

    #[test]
    fn the_map_leaves_the_window_and_comes_back() {
        // A frame of the window: the tiles put another tab in front of one that is gone.
        let frame = |arrangement: &mut Arrangement| {
            let draw = |ui: &mut egui::Ui| arrangement.tree.ui(&mut Blank, ui);
            frame(&egui::Context::default(), Vec::new(), draw);
        };
        // The user's arrangement: the map and the Actors panel in one area, beside the
        // Cheats panel. The map is in front of the Actors panel, and then behind it.
        let tabs = |panels: &[Panel]| Area::Tabs(panels.iter().copied().map(Area::Panel).collect());
        let area = Area::Row(vec![
            (2.0, tabs(&[Panel::Map, Panel::Actors])),
            (1.0, tabs(&[Panel::Cheats])),
        ]);
        for in_front in [true, false] {
            let mut arrangement = Arrangement::new(&area, None);
            if !in_front {
                arrangement.bring(&[Panel::Actors]);
            }
            let before = arrangement.front();
            assert_eq!(before.contains(&Panel::Map), in_front);
            // Out of the window: the other tab of its area is in front, and the settings
            // file has the arrangement with the panel at its place.
            arrangement.show_map(false);
            frame(&mut arrangement);
            assert_eq!(arrangement.front(), [Panel::Actors]);
            assert_eq!(arrangement.layout().arrangement, Some(area.clone()));
            // Back in the window: in front of that tab if it was in front of it.
            arrangement.show_map(true);
            frame(&mut arrangement);
            assert_eq!(arrangement.front(), before);
            assert_eq!(arrangement.layout().arrangement, Some(area.clone()));
        }
        // A settings file with the box unticked: the window starts without the panel, in a
        // first layout that has it.
        let (kept, whole) = Kept::parse(br#"{ "map": { "on": false } }"#);
        assert!(whole && !kept.map.on);
        let mut simple = Arrangement::kept(&kept.layouts[0], false);
        simple.show_map(kept.map.on);
        let map = simple.tree.tiles.find_pane(&Panel::Map).unwrap();
        assert!(!simple.tree.is_visible(map) && simple.first.is_some());
        assert_eq!(
            Area::of(&simple.tree.tiles, simple.tree.root.unwrap()),
            Some(Area::first(false, FIRST_SIZE.into()))
        );
    }

    #[test]
    fn selection_ends_with_what_is_selected() {
        // The first visit of a level with actors in the slots 0, 2, 5 and 63 and with seven
        // pickups, of which the third is gone.
        let level = level();
        let kept = [
            Selection::Nothing,
            Selection::Place([1, 2, 3]),
            Selection::Actor(2),
            Selection::Pickup(1),
        ];
        for selection in kept {
            assert_eq!(selected(selection, &level, 1), selection);
            // Another visit of a level has begun.
            assert_eq!(selected(selection, &level, 0), Selection::Nothing);
        }
        // A slot that is not in use, a pickup that is gone and one that the table lacks.
        for gone in [
            Selection::Actor(1),
            Selection::Pickup(2),
            Selection::Pickup(7),
        ] {
            assert_eq!(selected(gone, &level, 1), Selection::Nothing);
        }
    }

    /// A game outside a level, in which the key of the first action is pressed once.
    struct Pressed(bool);

    impl Link for Pressed {
        fn request(&mut self, request: &Request) -> io::Result<Reply> {
            let status = status(0);
            Ok(match request {
                Request::Keys { keys, .. } => {
                    let mut pressed = vec![false; keys.len()];
                    pressed[0] = !mem::replace(&mut self.0, true);
                    Reply::Keys {
                        focused: true,
                        down: vec![false; keys.len()],
                        pressed,
                        raised: Vec::new(),
                    }
                }
                Request::Read { ranges } => Reply::Data {
                    status,
                    ranges: vec![None; ranges.len()],
                },
                _ => Reply::Done(status),
            })
        }
    }

    #[test]
    fn a_frame_that_is_not_drawn_runs_the_actions_of_its_keys() {
        // A window of a first start, whose first key is F8, of Restore state. It starts as
        // one of a memory dump, which looks for no running game, and is then beside an
        // agent, whose keys it asks for. Its settings file has no folder, so none is written.
        let (settings, kept) = Settings::load("none/utilitybelt.json".into());
        let mut shell = Shell::new(Source::Dump("none".into()), settings, kept);
        let model = us();
        let tools = Tools::new(&model, 0x0040_0000).unwrap();
        (shell.source, shell.game) = (
            Source::Agent(0),
            Ok(Game {
                link: Box::new(Pressed(false)),
                identity: identity(),
                about: None,
                build: String::new(),
                table: None,
                memory: Memory::default(),
                tools: Ok((model, tools)),
                level: Err(READING.into()),
                selection: Selection::Nothing,
                visit: 0,
                run: Vec::new(),
                notice: None,
            }),
        );
        let notice = |shell: &Shell| shell.game.as_ref().unwrap().notice.clone();
        // `eframe` calls `logic` alone for a window that it does not draw. The first call
        // reads the press, and the next one runs its action: no save state is there.
        let (ctx, mut frame) = (egui::Context::default(), eframe::Frame::_new_kittest());
        shell.logic(&ctx, &mut frame);
        assert_eq!(notice(&shell), None);
        shell.logic(&ctx, &mut frame);
        let no_state = "Cannot restore: no save state of this level";
        assert_eq!(notice(&shell).as_deref(), Some(no_state));
    }

    #[test]
    fn a_frame_that_is_not_drawn_notes_an_install() {
        // A window without a game, whose folder's view has the release of an install that
        // the list of the known files lacks.
        let (settings, kept) = Settings::load("none/utilitybelt.json".into());
        let mut shell = Shell::new(Source::Dump("none".into()), settings, kept);
        let release = note(&"00".repeat(32), "v9.9.9", &[]);
        shell.watch = Some(Watch::noting(release.clone()));
        // `eframe` calls `logic` alone for it, which takes the news of the folder's view.
        let (ctx, mut frame) = (egui::Context::default(), eframe::Frame::_new_kittest());
        shell.logic(&ctx, &mut frame);
        assert_eq!(shell.kept.about.installed, [release]);
    }

    #[test]
    fn no_save_during_a_level_transition() {
        let (model, memory) = (us(), Memory::default());
        let mut tools = Tools::new(&model, 0x0040_0000).unwrap();
        let mut act = |transition, name: &str| {
            let level = Ok(Level {
                transition,
                ..level()
            });
            let (mut rest, mut kept) = (Rest::default(), Kept::default());
            let mut run = vec![name.to_owned()];
            let mut shared = rest.shared(&model, &memory, &level, &mut run, &mut kept);
            // What became of the action, and the actions of the next frame.
            (tools.act(&mut shared, &mut Replay::default()), run)
        };
        // The key and the button of Save state, and New.
        let ending = Err("Cannot save: Buzz is dying or the level is ending".to_owned());
        assert_eq!(act(5, "save-state"), (Some(ending.clone()), Vec::new()));
        assert_eq!(act(5, "new-state"), (Some(ending), Vec::new()));
        // A restore applies there.
        let no_state = Err("Cannot restore: no save state of this level".to_owned());
        assert_eq!(act(5, "restore-state"), (Some(no_state), Vec::new()));
        // In a played level a save goes on to its own checks. Their bytes are on their
        // way: the next frame runs the save again, and the top bar gets no line.
        for name in ["save-state", "new-state"] {
            assert_eq!(act(0, name), (None, vec![name.to_owned()]));
        }
    }
}
