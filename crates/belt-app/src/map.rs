//! The map: the level that is played, drawn with the game's own meshes and textures and seen
//! from a camera that the user moves, with markers for Buzz, the actors, the pickups and the
//! game's camera. A click selects a place, a pickup or an actor for the whole window.

mod bodies;
mod rays;

use std::collections::{BTreeMap, BTreeSet};
use std::f32::consts::TAU;
use std::mem;
use std::rc::Rc;
use std::sync::Arc;

use belt_features::shadow_boxes::{
    self, LEVEL_DATA, LEVEL_DATA_END, LEVEL_FILE, MESH_TABLE, PLATFORM_TABLE, Point, TRANSITION,
    TRANSITION_TIMER, WALL_LISTS, nodes, records, wall_lists,
};
use eframe::egui::menu::{MenuButton, MenuConfig};
use eframe::egui::{
    self, Align2, Color32, FontId, PointerButton, PopupCloseBehavior, Pos2, Rect, RectAlign, Sense,
    Shape, SliderClamping, Stroke, TextureHandle, Vec2, pos2, vec2,
};
use eframe::egui_wgpu::Callback;
use serde::{Deserialize, Serialize};

use crate::actions;
use crate::actors;
use crate::memory::Memory;
use crate::model::{Model, integer};
use crate::render::Frame;
use crate::scene::{Fetch, IDENTITY, Matrix, TEXTURE_SIDE};
use crate::shell::{Panel, Shared};
use crate::void::{ENDS_VOID, ends_void};
use crate::world::{ACTIVE, Actor, Kind, Level, Selection, creature_name};
use rays::{Index, hit};

/// Units in a world unit. Buzz, the actors, the game's camera and a selected place are in
/// units. The scene, the pickups, the collision faces and the view are in world units.
const UNITS: f32 = 32.0;
/// The picture is 40 degrees high: the tangent of half of that.
const TANGENT: f32 = 0.363_970_23;
/// The first view looks at Buzz from behind and above. How far its camera is from him, in
/// world units, and the tilts that are tried for it, in degrees from straight down: it has
/// the first of them at which the level does not hide Buzz, or else the first of them
/// from half as far.
const DISTANCE: f32 = 12_000.0;
const TILTS: [f32; 3] = [40.0, 30.0, 20.0];
/// How near the wheel brings the camera to the place under the pointer, and how far from
/// it, in world units.
const NEAREST: f32 = 300.0;
const FARTHEST: f32 = 150_000.0;
/// Nothing nearer than this part of the distance is drawn.
const NEAR: f32 = 0.02;
/// The largest tilt: 60 degrees from straight down.
const TILT: f32 = TAU / 6.0;
/// The levels that are cut above Buzz at first: the level file, and how far above him, in
/// units. Every other level starts without the cut.
const CUTS: &[(i32, i32)] = &[
    (1, 135_000),  // Andy's House
    (10, 300_000), // Elevator Hop
    (13, 180_000), // Airport Infiltration
];
/// The number of the cut in a level that starts without it, in units.
const ABOVE: i32 = 135_000;
/// A click takes a marker within this many pixels.
const REACH: f32 = 9.0;
/// The radius of the ring around the selected marker, in pixels. The name of an actor
/// starts beyond it.
const RING: f32 = 10.0;
/// A normal has the length 16,384, and its Y is negative where it points up. A face is a
/// floor within 45 degrees of level, where the Y of its normal is below minus this.
const STEEPEST: f32 = 11_585.0;
/// What the selection line says while nothing is selected.
const NOTHING: &str = "Click a floor, a pickup or an actor to select it";
/// The groups of the actors, as the menu of `Actors` has them: an actor is in the first
/// that fits it.
const BOSSES: &str = "Bosses";
const ENEMIES: &str = "Enemies";
const OTHERS: &str = "Others";
/// The kinds of the pickups, in the order of the menu of `Pickups`.
const KINDS: [Kind; 14] = [
    Kind::Coin,
    Kind::Battery,
    Kind::ExtraLife,
    Kind::GreenLaser,
    Kind::Token,
    Kind::Hint,
    Kind::ChallengeCollectible,
    Kind::Part,
    Kind::CosmicShield,
    Kind::RocketBoots,
    Kind::DiskLauncher,
    Kind::HoverBoots,
    Kind::GrapplingHook,
    Kind::Unknown,
];

const BUZZ: Color32 = Color32::GREEN;
const CAMERA: Color32 = Color32::LIGHT_BLUE;
/// How much of its colour the marker of Buzz has in the void view, and that of the game's
/// camera, where they are on the level and not where the two are.
const COPY: f32 = 0.6;
/// In the void view: the size of the marker of a pickup that is not in Buzz's reach, as a
/// share of its size, and the radius of the ring around a pickup that ends the void or
/// locks Buzz's input there, in pixels.
const OUT_OF_REACH: f32 = 0.6;
const ENDS_VOID_RING: f32 = 8.0;
/// In the void view: the colour of the line of an infinite wall, which is that of the side
/// from which the wall stops Buzz in the collision view.
const INFINITE_WALL: Color32 = Color32::from_rgb(255, 120, 30);
const ENEMY: Color32 = Color32::from_rgb(255, 70, 70);
const ACTOR: Color32 = Color32::YELLOW;
/// An actor that is removed, and an enemy that is not alive.
const GONE: Color32 = Color32::GRAY;
const SELECTED: Color32 = Color32::WHITE;
/// How much of its colour the marker of a thing has that the level hides.
const FAINT: f32 = 0.35;
/// The radius of the ball that a thing is taken as where the map asks whether the level
/// hides it, in world units: Buzz and a robot are about twice as wide and as high.
const BODY: f32 = 200.0;
/// How far in front of what the picture shows the floor of a click can be, in world units
/// along the view.
const APART: f32 = 100.0;
/// The colours of the bodies of the activation beside the light blue of the camera's
/// marker, which the sphere of the near distance has: pale yellow for the camera's view,
/// and white for the cylinder of the pickups.
const VIEW: Color32 = Color32::from_rgb(255, 235, 115);
const PICKUPS_WITHIN: Color32 = Color32::WHITE;
/// How much of what is behind it a side of the sphere of the near distance covers, and a
/// side of the camera's view.
const COVERS: f32 = 0.16;
/// The sphere of an actor has the colour of what makes the actor active, that of the
/// sphere of the near distance or that of the camera's view, or this grey while the actor
/// is not active: a dark one, unlike those two light colours. A side of it covers this
/// much, so that it shows inside those two bodies.
const NOT_ACTIVE: Color32 = Color32::from_gray(48);
const SPHERE_COVERS: f32 = 0.3;
/// The cylinder of the pickups is a wall. It covers this much of the level at the height
/// of its middle and fades out toward its two ends, which are this many times its radius
/// above the middle and below it: the game's rule has no height.
const WALL: f32 = 0.2;
const FADE: f32 = 2.0;
/// The cylinder in the void view, which covers more, and its ends in the same measure:
/// beyond the pickups of every level, which in Elevator Hop are up to 55,000 world units
/// above each other.
const VOID_WALL: f32 = 0.3;
const VOID_FADE: f32 = 16.0;
/// The ring of the cylinder is a white hoop inside a dark one, with which it shows on a
/// light floor too: how many pixels of the picture each is across, and its colour.
const HOOPS: [(f32, [u8; 4]); 2] = [(5.0, [0, 0, 0, 90]), (2.5, [255; 4])];
/// The parts of the picture of the activation, by the words of their boxes in the menu of
/// `Activation area`.
const NEAR_DISTANCE: &str = "Near distance";
const CAMERAS_VIEW: &str = "Camera's view";
const ACTOR_SPHERES: &str = "Actor spheres";
const PICKUP_DISTANCE: &str = "Pickup distance";
/// What the pointer shows on the box of each part, in the colour of the part.
const PARTS: [(&str, Color32, &str); 4] = [
    (
        NEAR_DISTANCE,
        CAMERA,
        "The blue sphere of 3,200 world units around the game's camera. An actor whose \
        sphere reaches into it is active, whatever the camera looks at.",
    ),
    (
        CAMERAS_VIEW,
        VIEW,
        "The yellow shape is the view of the game's camera, with a round end at each \
        distance up to which it sees actors, 5,120 world units for most of them. An actor \
        that is not near is active only while the camera sees it: its sphere reaches into \
        the shape, and the actor is no farther than the end of its distance.",
    ),
    (
        ACTOR_SPHERES,
        Color32::LIGHT_GRAY,
        "The sphere of each actor, which the game tests against the blue sphere and the \
        yellow shape. It is blue while the actor is active because its sphere reaches into \
        the blue sphere, yellow while it is active because the camera sees it, and gray \
        while it is not active.",
    ),
    (
        PICKUP_DISTANCE,
        PICKUPS_WITHIN,
        "The white cylinder of 6,656 world units around the game's camera, with a ring at \
        Buzz's height. Pickups, hints among them, are drawn, spin and can be collected only \
        inside it, at any height.",
    ),
];
/// What the pointer shows on the box of the activation.
const ACTIVATION_HELP: &str = "What makes an actor active and a pickup drawn: how far the \
    game's camera is, and what it sees. The arrow beside this box opens a menu that explains \
    each part of the picture and shows or hides it. The pickup distance is hidden at first.";
/// What the pointer shows on the button that brings the view back to the level.
const RECENTER_HELP: &str = "Looks at the middle of the level, as the view of a level's \
    start looks at Buzz. Unticks Follow Buzz, which would take the view back to Buzz.";
/// What the pointer shows on the three numbers of a selected place.
const PLACE_HELP: &str = "X, Y and Z of the selected place, in units. Y points down. A typed \
    number moves the cross there, and Teleport here takes Buzz to that place.";

type Vector = [f32; 3];

fn add(a: Vector, b: Vector) -> Vector {
    [0, 1, 2].map(|axis| a[axis] + b[axis])
}

fn sub(a: Vector, b: Vector) -> Vector {
    [0, 1, 2].map(|axis| a[axis] - b[axis])
}

fn scale(a: Vector, by: f32) -> Vector {
    a.map(|part| part * by)
}

fn dot(a: Vector, b: Vector) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

/// A place or a size that the level state has in units, in world units.
fn units(parts: [i32; 3]) -> Vector {
    parts.map(|part| part as f32 / UNITS)
}

/// The camera of the map. It looks at `target` from `distance`, turned by `yaw` around the
/// vertical and tilted by `tilt` away from straight down. The target is the middle of the
/// picture at the depth of the place that the wheel last moved the camera to or from.
/// Places are in world units, angles in radians, and Y points down.
struct View {
    target: Vector,
    yaw: f32,
    tilt: f32,
    distance: f32,
}

impl View {
    /// A view of a place from the first distance, from behind and above: along a yaw in
    /// angle units, tilted by some degrees from straight down.
    fn behind(target: Vector, yaw: i16, tilt: f32) -> Self {
        Self {
            target,
            yaw: f32::from(yaw) * TAU / 4096.0,
            tilt: tilt.to_radians(),
            distance: DISTANCE,
        }
    }

    /// The directions of the picture in the level: to the right, up, and into the picture.
    fn axes(&self) -> [Vector; 3] {
        let ((sin_yaw, cos_yaw), (sin_tilt, cos_tilt)) = (self.yaw.sin_cos(), self.tilt.sin_cos());
        [
            [cos_yaw, 0.0, -sin_yaw],
            [sin_yaw * cos_tilt, -sin_tilt, cos_yaw * cos_tilt],
            [sin_yaw * sin_tilt, cos_tilt, cos_yaw * sin_tilt],
        ]
    }

    /// Where the camera is.
    fn eye(&self) -> Vector {
        let [_, _, forward] = self.axes();
        sub(self.target, scale(forward, self.distance))
    }

    /// The matrix from the level to clip space, column by column, for a picture of the
    /// shape `aspect`.
    fn matrix(&self, aspect: f32) -> [[f32; 4]; 4] {
        let ([right, up, forward], eye) = (self.axes(), self.eye());
        // The depth of a place is how far it is from the camera along `forward`. What is
        // drawn lies between these two depths, and a level is shorter than the second.
        let (near, far) = (NEAR * self.distance, 4.0 * self.distance + 100_000.0);
        let (depth, offset) = (far / (far - near), far * near / (far - near));
        // A row: how far a place is from the camera along an axis, times a factor.
        let row = |axis: Vector, factor: f32, offset: f32| {
            let [x, y, z] = scale(axis, factor);
            [x, y, z, -dot(axis, eye) * factor - offset]
        };
        let rows = [
            row(right, 1.0 / (TANGENT * aspect), 0.0),
            row(up, 1.0 / TANGENT, 0.0),
            row(forward, depth, offset),
            row(forward, 1.0, 0.0),
        ];
        [0, 1, 2, 3].map(|column| rows.map(|row| row[column]))
    }

    /// Where a place of the level is in the picture, unless it is behind the camera.
    fn project(&self, rect: Rect, place: Vector) -> Option<Pos2> {
        let [right, up, forward] = self.axes();
        let from_eye = sub(place, self.eye());
        let depth = dot(from_eye, forward);
        let pixels = rect.height() / 2.0 / (TANGENT * depth);
        let across = vec2(dot(from_eye, right), -dot(from_eye, up));
        (depth > NEAR * self.distance).then(|| rect.center() + pixels * across)
    }

    /// How large a pixel of the picture is at a place of the level, in world units.
    fn pixel(&self, rect: Rect, place: Vector) -> f32 {
        let [_, _, forward] = self.axes();
        TANGENT * dot(sub(place, self.eye()), forward) / (rect.height() / 2.0)
    }

    /// The direction of the ray from the camera through a point of the picture.
    fn ray(&self, rect: Rect, at: Pos2) -> Vector {
        let [right, up, forward] = self.axes();
        let offset = (at - rect.center()) * (TANGENT / (rect.height() / 2.0));
        add(forward, add(scale(right, offset.x), scale(up, -offset.y)))
    }

    /// That ray as far as the picture draws it: where it starts, at the nearest depth that
    /// is drawn, and its direction.
    fn sight(&self, rect: Rect, at: Pos2) -> (Vector, Vector) {
        let ray = self.ray(rect, at);
        (add(self.eye(), scale(ray, NEAR * self.distance)), ray)
    }

    /// Where that ray meets the level plane at the Y of the target. Every ray of the
    /// picture points down: at the largest tilt its top edge is 10 degrees below level.
    fn ground(&self, rect: Rect, at: Pos2) -> Vector {
        let (eye, ray) = (self.eye(), self.ray(rect, at));
        add(eye, scale(ray, (self.target[1] - eye[1]) / ray[1]))
    }

    /// Moves the level with the pointer: the place `held` comes under the point `to` of the
    /// picture. The camera keeps its height.
    fn drag(&mut self, rect: Rect, held: Vector, to: Pos2) {
        let (eye, ray) = (self.eye(), self.ray(rect, to));
        // Where the camera, at its own height, has the place at that point.
        let from = sub(held, scale(ray, (held[1] - eye[1]) / ray[1]));
        self.target = add(self.target, sub(from, eye));
    }

    /// Turns the view to a yaw and a tilt around the place `about`, which stays where it is
    /// in the picture.
    fn turn(&mut self, about: Vector, yaw: f32, tilt: f32) {
        // How far the place is from the camera to the right, up and into the picture.
        let from_eye = sub(about, self.eye());
        let [across, above, ahead] = self.axes().map(|axis| dot(from_eye, axis));
        (self.yaw, self.tilt) = (yaw, tilt.clamp(0.0, TILT));
        let [right, up, forward] = self.axes();
        let to_place = add(
            scale(right, across),
            add(scale(up, above), scale(forward, ahead)),
        );
        self.target = add(sub(about, to_place), scale(forward, self.distance));
    }

    /// Brings the camera to `share` of its distance from the place `at`, between the
    /// nearest and the farthest. The place stays where it is in the picture, and its depth
    /// is the distance of the view from then on.
    fn zoom(&mut self, at: Vector, share: f32) {
        let from_place = sub(self.eye(), at);
        let far = dot(from_place, from_place).sqrt();
        // The camera does not back away from a place that is nearer than the nearest.
        let to = (far * share).clamp(NEAREST.min(far), FARTHEST.max(far));
        let (eye, [_, _, forward]) = (add(at, scale(from_place, to / far)), self.axes());
        self.distance = dot(sub(at, eye), forward);
        self.target = add(eye, scale(forward, self.distance));
    }
}

/// What the map keeps between runs. A panel has it as `shared.kept.map`.
#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// Whether the map is on, by its box in the top bar: the window has its panel, which
    /// reads the level and draws it.
    pub on: bool,
    /// Whether the markers of the actors and of the pickups are drawn.
    actors: bool,
    pickups: bool,
    /// What the menus of the markers have unticked, by the words of their boxes: groups of
    /// actors, creatures and kinds of pickups.
    hidden: BTreeSet<String>,
    /// Whether the picture of the activation is drawn, and the parts of it that its menu
    /// has unticked, by the words of their boxes: at first the pickup distance.
    activation: bool,
    hidden_parts: BTreeSet<String>,
    /// The cut of each level where it is not that of the level's start, by its level file.
    levels: BTreeMap<i32, Settings>,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            on: true,
            actors: true,
            pickups: true,
            hidden: BTreeSet::new(),
            activation: false,
            hidden_parts: BTreeSet::from([PICKUP_DISTANCE.to_owned()]),
            levels: BTreeMap::new(),
        }
    }
}

impl Kept {
    /// Whether the marker of an actor is drawn, whose creature has this name.
    fn shows_actor(&self, actor: &Actor, creature: &str) -> bool {
        let group = match (actor.boss, actor.enemy) {
            (true, _) => BOSSES,
            (false, true) => ENEMIES,
            (false, false) => OTHERS,
        };
        self.actors && !self.hidden.contains(group) && !self.hidden.contains(creature)
    }

    /// Whether the markers of the pickups of a kind are drawn.
    fn shows_pickups(&self, kind: Kind) -> bool {
        self.pickups && !self.hidden.contains(kind.name())
    }

    /// Whether a part of the picture of the activation is drawn. That of the pickups goes
    /// with their markers.
    fn shows_part(&self, part: &str) -> bool {
        let with = part != PICKUP_DISTANCE || self.pickups;
        self.activation && with && !self.hidden_parts.contains(part)
    }
}

/// The settings of the map in a level: whether what is above Buzz is left out, and from how
/// far above him, in units.
#[derive(Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    cut: bool,
    above: i32,
}

impl Default for Settings {
    /// Those of a level that starts without the cut, for a file that lacks a field.
    fn default() -> Self {
        Self::first(0)
    }
}

impl Settings {
    /// The settings that a level starts with.
    fn first(file: i32) -> Self {
        let cut = CUTS.iter().find(|(level, _)| *level == file);
        Self {
            cut: cut.is_some(),
            above: cut.map_or(ABOVE, |(_, above)| *above),
        }
    }
}

pub struct Map {
    /// Where the game has the collision of its level, and the address and the size of its
    /// current sector.
    globals: belt_protocol::Collision,
    sector: (u32, u32),
    fetch: Fetch,
    /// The picture of a coin, for a scene with coins: the sheet of the coin as a picture
    /// of `egui`, and the tile of a coin in it.
    coin: Option<(TextureHandle, Rect)>,
    /// The collision data of the level, in which a click finds its floor, and its wall
    /// segments, which the void view draws.
    collision: Collision,
    /// The index of the scene that the map drew last.
    index: Option<Rc<Index>>,
    /// The Y of Buzz when he last stood on something, in world units, and where the view
    /// had him in the last frame.
    stood: f32,
    footing: Vector,
    /// The level file that the view is of.
    file: i32,
    view: View,
    /// Whether the view moves with Buzz. A drag with the left button unticks it, so it is
    /// of the view, which starts anew, and not kept.
    follow: bool,
    /// The place of the level that a drag holds: where its press was.
    held: Option<Vector>,
    /// The place that a click selected, with the corners of its face as they were at the
    /// click, in world units and in order around the face.
    picked: Option<([i32; 3], Vec<Vector>)>,
}

/// The collision data of one level and its wall segments. The game does not change them
/// while the level is loaded.
#[derive(Default)]
struct Collision {
    /// What they were read with: the level file, the start and the end of the data, and
    /// the address of the newest list of the wall segments.
    key: (i32, u32, u32, u32),
    /// The data, which holds the trees of the collision meshes and the lists of the wall
    /// segments.
    block: Vec<u8>,
    /// The wall segments, each with its two ends on X and Z, in world units. A segment
    /// stops Buzz at every height, from the side that `(z1 - z2, x2 - x1)` points to.
    walls: Vec<[[f32; 2]; 2]>,
}

impl Map {
    /// Resolves the names that the map needs. The error names the one that is missing.
    pub fn new(model: &Model) -> Result<Self, String> {
        Ok(Self {
            globals: crate::shadow_boxes::collision(model)?,
            sector: model.range("Toy2::g_curSector")?,
            fetch: Fetch::new(model)?,
            coin: None,
            collision: Collision::default(),
            index: None,
            stood: 0.0,
            footing: [0.0; 3],
            file: 0,
            view: View::behind([0.0; 3], 0, 0.0),
            follow: true,
            held: None,
            picked: None,
        })
    }

    pub fn ui(&mut self, ui: &mut egui::Ui, shared: &mut Shared<'_>) {
        // Taken out while the panel draws, which gets the rest of what the shell hands it.
        let mut kept = mem::take(&mut shared.kept.map);
        if let Err(reason) = self.draw(ui, shared, &mut kept) {
            ui.label(reason);
        }
        shared.kept.map = kept;
    }

    /// Draws the level that the game is playing, or says why there is nothing to draw.
    fn draw(
        &mut self,
        ui: &mut egui::Ui,
        shared: &mut Shared<'_>,
        kept: &mut Kept,
    ) -> Result<(), String> {
        let level = shared.level.as_ref().map_err(String::clone)?;
        let memory = shared.memory;
        // Asked for in every frame, so that they are there when the fetch has the scene.
        let sector = memory.get(self.sector.0, self.sector.1).ok();
        let sector = sector.map(|sector| integer(sector, true));
        let terrain = self.terrain(memory);
        let scene = self.fetch.step(memory, level);
        // The fetch has no scene in the frames between two scenes: the picture of the coin
        // goes with its scene.
        let (scene, mut matrices) = scene.inspect_err(|_| self.coin = None)?;
        // A roof is where its vertices have it, unless the game's current sector opens it.
        let roofs = scene.roofs.iter();
        matrices.extend(roofs.map(|open| (sector != Some((*open).into())).then_some(IDENTITY)));
        if let (None, Some(tile)) = (&self.coin, scene.coin) {
            let side = [TEXTURE_SIDE as usize; 2];
            let sheet = &scene.textures[tile.texture];
            let sheet = egui::ColorImage::from_rgba_unmultiplied(side, sheet);
            let sheet = ui.ctx().load_texture("coin", sheet, Default::default());
            let [[left, top], [right, bottom]] = tile.uv;
            let tile = Rect::from_min_max(pos2(left, top), pos2(right, bottom));
            self.coin = Some((sheet, tile));
        }
        let coin = self.coin.clone();

        let buzz = units(level.buzz.position);
        // The void view is drawn while Buzz is in the void, with the marks that the boxes
        // of the Void panel have ticked.
        let marks = shared.kept.void;
        let void = marks.view && level.in_void();
        let (stand, footing) = self.footing(level, void);
        // The settings of the level: the user's, or else those of its start.
        let first = Settings::first(level.file);
        let mut settings = kept.levels.get(&level.file).copied().unwrap_or(first);
        if self.follow {
            self.view.target = add(self.view.target, sub(footing, self.footing));
        }
        self.footing = footing;
        // In another level the view starts again, as `Reset` makes it.
        let (mut reset, mut top_down, mut recenter) = (level.file != self.file, false, false);
        self.file = level.file;
        ui.horizontal(|ui| {
            if ui.button("Reset").clicked() {
                (reset, settings) = (true, first);
            }
            top_down = ui.button("Top-down").clicked();
            let button = ui.button("Recenter on level");
            recenter = button.on_hover_text(RECENTER_HELP).clicked();
            // Ticking the box brings Buzz to the middle of the picture.
            if ui.checkbox(&mut self.follow, "Follow Buzz").changed() && self.follow {
                self.view.target = footing;
            }
            ui.checkbox(&mut settings.cut, "Cut above Buzz");
            // A number that is typed can be above the slider's range, and a negative one
            // is 0, also while its digits are typed.
            let typed = |text: &str| Some(text.trim().parse::<f64>().ok()?.max(0.0));
            let above = egui::Slider::new(&mut settings.above, 0..=800_000);
            let above = above.clamping(SliderClamping::Never).suffix(" units");
            ui.add_enabled(settings.cut, above.custom_parser(typed));
            // A drag of the number can take it below 0.
            settings.above = settings.above.max(0);
        });
        ui.horizontal(|ui| shows(ui, shared.model, level, kept));
        ui.horizontal(|ui| {
            // As high as a button, so that the picture keeps its place.
            ui.set_min_height(ui.spacing().interact_size.y);
            selection_line(ui, shared, level);
        });
        let rect = ui.available_rect_before_wrap();
        let response = ui.allocate_rect(rect, Sense::click_and_drag());

        // Y points down, so what is above the cut has a smaller Y. Buzz is never above it.
        let cut = match settings.cut {
            true => (stand - settings.above as f32 / UNITS).min(buzz[1]),
            false => f32::MIN,
        };
        // The index of the scene, which is made when a frame first has the scene.
        let index = match &self.index {
            Some(index) if Arc::ptr_eq(&index.scene, &scene) => index.clone(),
            _ => Rc::new(Index::new(scene.clone())),
        };
        self.index = Some(index.clone());
        if reset {
            self.view = first_view(&index, &matrices, footing, level.buzz.yaw, cut);
            self.follow = true;
        }
        // The middle of the level at the height by which the cut goes, as a first view
        // has Buzz. The view stays there: it would follow Buzz away again.
        if recenter {
            let [x, _, z] = index.middle();
            self.view = View::behind([x, stand, z], level.buzz.yaw, TILTS[0]);
            self.follow = false;
        }
        // The place of the level at a point of the picture: what the picture shows there,
        // or else the level plane through the target.
        let pointed = |view: &View, at: Pos2| {
            let (from, ray) = view.sight(rect, at);
            match index.shown(&matrices, from, ray, cut, f32::INFINITY) {
                Some(steps) => add(from, scale(ray, steps)),
                None => view.ground(rect, at),
            }
        };
        if top_down {
            // Around Buzz while the view follows him: a wall can be in front of him in the
            // middle of the picture.
            let about = match self.follow {
                true => footing,
                false => pointed(&self.view, rect.center()),
            };
            self.view.turn(about, 0.0, 0.0);
        }
        self.steer(ui, rect, &response, pointed);
        // The app keeps the settings of a level that are not those of its start.
        match settings == first {
            true => kept.levels.remove(&level.file),
            false => kept.levels.insert(level.file, settings),
        };
        let view = &self.view;
        let painter = ui.painter_at(rect);
        // The picture, which is below the markers, is made with them.
        let picture = painter.add(Shape::Noop);
        // Over it the lines of the void view: the infinite walls, which stop Buzz there too,
        // at the height where he last stood. A line has a dark edge, with which it shows on
        // a light floor too.
        if void && marks.walls {
            let walls = self.collision.walls.iter();
            let ends = walls.map(|[[x1, z1], [x2, z2]]| [[*x1, stand, *z1], [*x2, stand, *z2]]);
            let pieces = Vec::from_iter(ends.filter_map(|ends| piece(view, rect, ends)));
            let dark = Stroke::new(4.0, Color32::from_black_alpha(90));
            for stroke in [dark, Stroke::new(2.0, INFINITE_WALL)] {
                painter.extend(pieces.iter().map(|ends| Shape::line_segment(*ends, stroke)));
            }
        }
        // How far the camera sees the actors of the picture, in units, and their spheres.
        let (mut seen, mut spheres) = (BTreeSet::new(), Vec::new());

        // The markers, over the picture. A thing above the cut has none, like the level
        // there.
        let at = |place: Vector| view.project(rect, place).filter(|_| place[1] >= cut);
        let tone = |colour: Color32, faint: bool| match faint {
            true => colour.gamma_multiply(FAINT),
            false => colour,
        };
        let selection = *shared.selection;
        // The marker of a thing is faint if the level hides the thing from the camera, as a
        // ball around `middle`. That of the selected thing is not.
        let faint = |thing: Selection, middle: Vector, at: Pos2| {
            thing != selection && rect.contains(at) && hidden(&index, &matrices, view, middle, cut)
        };
        let mut markers = Vec::new();
        for pickup in &level.pickups {
            // What the boxes leave out has no marker, unless it is selected.
            if !kept.shows_pickups(pickup.kind) && selection != Selection::Pickup(pickup.index) {
                continue;
            }
            // A pickup that is gone has no position.
            let Some(place) = pickup.position else {
                continue;
            };
            let place = place.map(|part| part as f32);
            let Some(at) = at(place) else {
                continue;
            };
            let thing = Selection::Pickup(pickup.index);
            let faint = faint(thing, place, at);
            // In the void view the marker of a pickup that is not in Buzz's reach is small.
            let size = match void && !level.in_reach(pickup) {
                true => OUT_OF_REACH,
                false => 1.0,
            };
            match (pickup.kind, &coin) {
                (Kind::Coin, Some((sheet, tile))) => {
                    let rect = Rect::from_center_size(at, Vec2::splat(14.0 * size));
                    painter.image(sheet.id(), rect, *tile, tone(Color32::WHITE, faint));
                }
                (kind, _) => {
                    let outline = Stroke::new(1.0, tone(Color32::BLACK, faint));
                    painter.circle(at, 5.0 * size, tone(colour(kind), faint), outline);
                }
            }
            if void && ends_void(pickup) {
                painter.circle_stroke(at, ENDS_VOID_RING, Stroke::new(2.0, ENDS_VOID));
            }
            markers.push((at, thing));
        }
        // A dot at a place of the level, which is at the point `at` of the picture, with a
        // line where its yaw faces: 0 is +Z, and a quarter turn is +X. Returns the two
        // colours that it is drawn with.
        let facing = |place: Vector, at: Pos2, yaw: i32, colour, radius: f32, faint| {
            let (colour, black) = (tone(colour, faint), tone(Color32::BLACK, faint));
            let (sin, cos) = (yaw as f32 * TAU / 4096.0).sin_cos();
            if let Some(ahead) = view.project(rect, add(place, [100.0 * sin, 0.0, 100.0 * cos])) {
                let tip = at + (radius + 9.0) * (ahead - at).normalized();
                painter.line_segment([at, tip], Stroke::new(4.0, black));
                painter.line_segment([at, tip], Stroke::new(2.0, colour));
            }
            painter.circle(at, radius, colour, Stroke::new(1.0, black));
            (colour, black)
        };
        let mut names = Vec::new();
        for actor in &level.actors {
            let name = creature_name(shared.model, actor.creature);
            if !kept.shows_actor(actor, &name) && selection != Selection::Actor(actor.slot) {
                continue;
            }
            // An enemy with the phase 0 is not alive: it is dead and waits for its respawn,
            // or the level has not brought it in yet.
            let gone = actor.removed() || (actor.enemy && actor.phase == 0);
            let colour = match actor.enemy {
                _ if gone => GONE,
                true => ENEMY,
                false => ACTOR,
            };
            let place = units(actor.position);
            let Some(at) = at(place) else {
                continue;
            };
            // How far the camera sees it, for the picture of the activation, and its sphere
            // in the colour of what makes it active.
            if kept.activation {
                seen.extend(actor.visible_within);
            }
            if let (Some((centre, radius)), true) = (actor.sphere, kept.shows_part(ACTOR_SPHERES)) {
                let colour = match (actor.active, actor.near) {
                    (false, _) => NOT_ACTIVE,
                    (true, true) => CAMERA,
                    (true, false) => VIEW,
                };
                let colour = body(colour, SPHERE_COVERS);
                spheres.extend(bodies::ball(units(centre), radius as f32 / UNITS, colour));
            }
            let thing = Selection::Actor(actor.slot);
            // The ball of an actor stands on its place. Y points down.
            let middle = sub(place, [0.0, BODY, 0.0]);
            let faint = faint(thing, middle, at);
            let (colour, black) = facing(place, at, actor.yaw.into(), colour, 4.5, faint);
            names.push((gone, faint, at + vec2(RING + 4.0, 0.0), name, colour, black));
            markers.push((at, thing));
        }
        // The game's camera, and the bodies around it, which the level hides where it is
        // in front of them. The cylinder of the pickups: for the activation at Buzz's
        // height, and for the void view, by its box, at the height where he last stood,
        // with its ends far beyond the level.
        let camera = units(level.camera.position);
        let within = level.pickups_within as f32;
        let (height, fade, covers, cylinder) = match void {
            true => (stand, VOID_FADE, VOID_WALL, marks.pickup_distance),
            false => (buzz[1], FADE, WALL, kept.shows_part(PICKUP_DISTANCE)),
        };
        let middle = [camera[0], height, camera[2]];
        let mut bodies = Vec::new();
        if cylinder {
            let colour = body(PICKUPS_WITHIN, covers);
            bodies.extend(bodies::tube(middle, within, fade * within, colour));
        }
        // With the activation: the sphere into which an actor reaches that is near, and the
        // camera's view as far as it sees the actors of the picture.
        let far = Vec::from_iter(seen.iter().map(|within| *within as f32 / UNITS));
        if !far.is_empty() && kept.shows_part(NEAR_DISTANCE) {
            let colour = body(CAMERA, COVERS);
            bodies.extend(bodies::ball(camera, ACTIVE as f32 / UNITS, colour));
        }
        if kept.shows_part(CAMERAS_VIEW) {
            bodies.extend(bodies::sight(&level.camera, &far, body(VIEW, COVERS)));
        }
        bodies.extend(spheres);
        // The ring of the cylinder, at the height of its middle, over the other bodies: as
        // thick in the picture wherever it is.
        if cylinder {
            for (across, colour) in HOOPS {
                let thick = |place| across / 2.0 * view.pixel(rect, place);
                bodies.extend(bodies::hoop(middle, within, thick, colour));
            }
        }
        // The names of the actors: first of those that are there, and of these first of
        // those that the level does not hide. A name that would lie on another one is left
        // out: the pointer on its marker shows it.
        names.sort_by_key(|(gone, faint, ..)| (*gone, *faint));
        let mut taken: Vec<Rect> = Vec::new();
        for (.., beside, name, colour, black) in names {
            let name = painter.layout_no_wrap(name, FontId::proportional(11.0), colour);
            let rect = Align2::LEFT_CENTER.anchor_size(beside, name.size());
            if !taken.iter().any(|other| other.intersects(rect)) {
                let shadow = rect.min + vec2(1.0, 1.0);
                painter.galley_with_override_text_color(shadow, name.clone(), black);
                painter.galley(rect.min, name, colour);
                taken.push(rect);
            }
        }
        // The marker of the game's camera, and on top of everything Buzz. In the void view
        // both are far below the level, where their markers say nothing of the level: each
        // has a see-through one on the level in its place, by the box of the two, at the
        // height where Buzz last stood. The camera has none there without that box: from
        // above its own would lie on Buzz's.
        let on_level = [camera[0], stand, camera[2]];
        let (place, colour) = match void {
            true => (on_level, CAMERA.gamma_multiply(COPY)),
            false => (camera, CAMERA),
        };
        if let (true, Some(at)) = (!void || marks.markers, at(place)) {
            facing(place, at, level.camera.yaw.into(), colour, 4.0, false);
        }
        if void && marks.markers {
            if let Some(at) = at(footing) {
                let colour = BUZZ.gamma_multiply(COPY);
                facing(footing, at, level.buzz.yaw.into(), colour, 7.0, false);
            }
        } else if let Some(at) = at(buzz) {
            facing(buzz, at, level.buzz.yaw.into(), BUZZ, 7.0, false);
        }

        // A click selects the marker under the pointer, or else the floor there.
        if response.clicked()
            && let Some(pointer) = response.interact_pointer_pos()
        {
            *shared.selection = under(&markers, pointer, || {
                let (from, ray) = view.sight(rect, pointer);
                // The floor is not in front of what the picture shows there, as that below
                // an open roof is not. A collision face can lie a little off the drawn one.
                let shown = index.shown(&matrices, from, ray, cut, f32::INFINITY);
                let ahead = shown.map_or(0.0, |steps| (steps - APART).max(0.0));
                let from = add(from, scale(ray, ahead));
                let found = terrain
                    .as_ref()
                    .and_then(|terrain| floor(&self.collision.block, terrain, from, ray, cut));
                self.picked = found.map(|(place, corners)| {
                    let place = place.map(|part| (part * UNITS).round() as i32);
                    (place, corners)
                });
                let picked = self.picked.as_ref();
                picked.map_or(Selection::Nothing, |(place, _)| Selection::Place(*place))
            });
        }

        // The selection: the outline of the face with a cross at the place, or a ring. A
        // place above the cut has neither, like the level there.
        let strokes = [Stroke::new(4.0, Color32::BLACK), Stroke::new(2.0, SELECTED)];
        match *shared.selection {
            Selection::Place(place) if place[1] as f32 / UNITS >= cut => {
                let picked = self.picked.as_ref();
                let picked = picked.filter(|(picked, _)| *picked == place);
                let corners = picked.and_then(|(_, corners)| {
                    let corners = corners.iter().map(|corner| view.project(rect, *corner));
                    corners.collect::<Option<Vec<_>>>()
                });
                if let Some(corners) = corners {
                    painter.add(Shape::closed_line(corners, Stroke::new(1.0, SELECTED)));
                }
                if let Some(at) = view.project(rect, place.map(|part| part as f32 / UNITS)) {
                    for stroke in strokes {
                        for arm in [vec2(7.0, 0.0), vec2(0.0, 7.0)] {
                            painter.line_segment([at - arm, at + arm], stroke);
                        }
                    }
                }
            }
            selection => {
                let marker = markers.iter().find(|(_, marker)| *marker == selection);
                for stroke in strokes {
                    if let Some((at, _)) = marker {
                        painter.circle_stroke(*at, RING, stroke);
                    }
                }
            }
        }
        // The pointer on a marker shows what it is.
        if let Some(pointer) = response.hover_pos() {
            let marker = under(&markers, pointer, || Selection::Nothing);
            if marker != Selection::Nothing {
                response.on_hover_text_at_pointer(named(shared.model, level, marker));
            }
        }
        let frame = Frame {
            scene,
            view: view.matrix(rect.aspect_ratio()),
            cut,
            matrices,
            bodies,
        };
        painter.set(picture, Callback::new_paint_callback(rect, frame));
        Ok(())
    }

    /// Where the map has Buzz in a frame, in world units: the Y by which the cut goes, and
    /// the place by which the view goes. `void` says whether the void view is drawn.
    fn footing(&mut self, level: &Level, void: bool) -> (f32, Vector) {
        let (buzz, fallen) = (units(level.buzz.position), level.in_void());
        // The Y at which Buzz last stood. Where the map first sees him in the void, it is
        // that of his respawn point.
        if level.file != self.file || level.buzz.grounded {
            self.stood = match fallen {
                true => level.buzz.respawn_y as f32 / UNITS,
                false => buzz[1],
            };
        }
        // The cut goes by that Y, so that the picture stands still while he jumps, or by
        // his own Y where he has fallen below it and is not in the void.
        let stand = match fallen {
            true => self.stood,
            false => self.stood.max(buzz[1]),
        };
        // The view goes by the same Y. In the void it goes by Buzz himself, unless the
        // void view has his copy at that Y.
        match fallen && !void {
            true => (stand, buzz),
            false => (stand, [buzz[0], stand, buzz[2]]),
        }
    }

    /// Moves the view with the mouse, by the place of the level that the pointer is on,
    /// which `pointed` gives. A drag holds the place where its press was: with the left
    /// button the place goes with the pointer, which unticks `follow`, and with the right
    /// button the view turns and tilts around it. The wheel brings the camera nearer to the
    /// place under the pointer, or further from it.
    fn steer(
        &mut self,
        ui: &egui::Ui,
        rect: Rect,
        response: &egui::Response,
        pointed: impl Fn(&View, Pos2) -> Vector,
    ) {
        if response.drag_started() {
            let press = ui.input(|input| input.pointer.press_origin());
            self.held = press.map(|press| pointed(&self.view, press));
        }
        if let (Some(held), Some(pointer)) = (self.held, response.interact_pointer_pos()) {
            if response.dragged_by(PointerButton::Primary) {
                self.follow = false;
                // A ray from outside the picture can miss the height of the place.
                self.view.drag(rect, held, rect.clamp(pointer));
            }
            if response.dragged_by(PointerButton::Secondary) {
                let by = 0.01 * response.drag_delta();
                let (yaw, tilt) = (self.view.yaw + by.x, self.view.tilt - by.y);
                self.view.turn(held, yaw, tilt);
            }
        }
        let wheel = ui.input(|input| input.smooth_scroll_delta.y);
        if let (true, Some(pointer)) = (wheel != 0.0, response.hover_pos()) {
            let at = pointed(&self.view, pointer);
            self.view.zoom(at, (-wheel / 200.0).exp());
        }
    }

    /// What the game holds of its level in this frame, as a walk of the level's collision
    /// takes it, and once for each level the level's collision data. Nothing until the map
    /// has that data, and while it is not that of a level, as during a load.
    fn terrain<'a>(&mut self, memory: &'a Memory) -> Option<shadow_boxes::Level<'a>> {
        let at = &self.globals;
        // Every range is asked for before the first that is missing ends the frame.
        let get = |address, length: usize| memory.get(address, length as u32).ok();
        let number = |address, length| get(address, length).map(|bytes| integer(bytes, true));
        let [file, start, end, list] = [
            number(at.level_file, LEVEL_FILE),
            number(at.level_data, LEVEL_DATA),
            number(at.level_data_end, LEVEL_DATA_END),
            number(at.wall_lists, WALL_LISTS),
        ];
        let [transition, timer] = [
            number(at.transition, TRANSITION),
            number(at.transition_timer, TRANSITION_TIMER),
        ];
        let [meshes, platforms] = [
            get(at.meshes, MESH_TABLE),
            get(at.platforms, PLATFORM_TABLE),
        ];
        let terrain = shadow_boxes::Level {
            file: file? as i32,
            transition: transition? as i16,
            transition_timer: timer? as i16,
            start: start? as u32,
            end: end? as u32,
            arena: at.arena,
            wall_lists: list? as u32,
            meshes: meshes?,
            platforms: platforms?,
        };
        // A load gives the level other data, and data that was read before it is stale.
        let key = (terrain.file, terrain.start, terrain.end, terrain.wall_lists);
        if self.collision.key != key {
            self.collision = Collision::default();
            // The length is that of a level's data: the two addresses are left over from
            // the last level until a load sets them.
            let read = |address, into: &mut [u8]| {
                let bytes = memory.get(address, into.len() as u32);
                bytes.map(|bytes| into.copy_from_slice(bytes)).is_ok()
            };
            let length = terrain.length(read)?;
            let block = memory.get(terrain.start, length).ok()?.to_vec();
            let walls = walls(&block, terrain.start, terrain.wall_lists)?;
            self.collision = Collision { key, block, walls };
        }
        Some(terrain)
    }
}

/// The line of what the map shows: a box for the markers of the actors, one for those of
/// the pickups and one for the picture of the activation, each with a menu of what it
/// holds.
fn shows(ui: &mut egui::Ui, model: &Model, level: &Level, kept: &mut Kept) {
    let Kept {
        actors,
        pickups,
        hidden,
        activation,
        hidden_parts,
        ..
    } = kept;
    // The creatures of the level, by their names.
    let creatures = level.actors.iter();
    let creatures = creatures.map(|actor| creature_name(model, actor.creature));
    let creatures = Vec::from_iter(BTreeSet::from_iter(creatures));
    let groups = [ENEMIES, BOSSES, OTHERS];
    // A ticked box whose menu has a box that is not ticked has a line in place of its tick.
    let mut names = groups
        .into_iter()
        .chain(creatures.iter().map(String::as_str));
    let some = *actors && names.any(|name| hidden.contains(name));
    ui.add(egui::Checkbox::new(actors, "Actors").indeterminate(some));
    menu(ui, |ui| {
        for group in groups {
            tick(ui, hidden, group);
        }
        ui.separator();
        ticks(ui, hidden, &creatures);
    });
    let kinds = KINDS.map(|kind| kind.name().to_owned());
    let some = *pickups && kinds.iter().any(|kind| hidden.contains(kind));
    ui.add(egui::Checkbox::new(pickups, "Pickups").indeterminate(some));
    menu(ui, |ui| ticks(ui, hidden, &kinds));
    let some = *activation && PARTS.iter().any(|(part, ..)| hidden_parts.contains(*part));
    let area = egui::Checkbox::new(activation, "Activation area").indeterminate(some);
    ui.add(area).on_hover_text(ACTIVATION_HELP);
    menu(ui, |ui| {
        let boxes = PARTS.map(|(part, ..)| tick(ui, hidden_parts, part));
        // What the pointer shows on a box is beside the menu, where it lies on no other box.
        let beside = ui.min_rect();
        for (part, (_, colour, help)) in boxes.iter().zip(PARTS) {
            let mut text = egui::Tooltip::for_enabled(part).gap(12.0);
            text.popup = text.popup.anchor(beside).align(RectAlign::RIGHT_START);
            text.show(|ui| ui.colored_label(colour, help));
        }
    });
}

/// A line between two places of the level as the picture has it, with its two ends. What
/// is behind the camera of the view is cut off.
fn piece(view: &View, rect: Rect, [from, to]: [Vector; 2]) -> Option<[Pos2; 2]> {
    let (eye, [_, _, forward]) = (view.eye(), view.axes());
    // A little further than the nearest depth that a place of the picture has.
    let nearest = 1.01 * NEAR * view.distance;
    let depth = |place: Vector| dot(sub(place, eye), forward);
    // The place of the line from `behind` to `ahead` that is at the nearest depth.
    let cut = |behind: Vector, ahead: Vector| {
        let share = (nearest - depth(behind)) / (depth(ahead) - depth(behind));
        add(behind, scale(sub(ahead, behind), share))
    };
    let project = |place| view.project(rect, place);
    match (depth(from) >= nearest, depth(to) >= nearest) {
        (true, true) => Some([project(from)?, project(to)?]),
        (true, false) => Some([project(from)?, project(cut(to, from))?]),
        (false, true) => Some([project(cut(from, to))?, project(to)?]),
        (false, false) => None,
    }
}

/// The colour of a body: a colour of the picture, of which this much covers what is behind
/// a side of the body.
fn body(colour: Color32, covers: f32) -> [u8; 4] {
    let [red, green, blue, _] = colour.to_array();
    [red, green, blue, (255.0 * covers).round() as u8]
}

/// A button that opens a menu, which stays open while its boxes are clicked.
pub fn menu(ui: &mut egui::Ui, boxes: impl FnOnce(&mut egui::Ui)) {
    let open = MenuConfig::new().close_behavior(PopupCloseBehavior::CloseOnClickOutside);
    // The font of the captions has no arrow.
    let arrow = egui::RichText::new("\u{25BE}").monospace();
    MenuButton::new(arrow).config(open).ui(ui, boxes);
}

/// A box for each name, under two buttons that tick all of them and none.
fn ticks(ui: &mut egui::Ui, hidden: &mut BTreeSet<String>, names: &[String]) {
    ui.horizontal(|ui| {
        if ui.button("All").clicked() {
            hidden.retain(|name| !names.contains(name));
        }
        if ui.button("None").clicked() {
            hidden.extend(names.iter().cloned());
        }
    });
    for name in names {
        tick(ui, hidden, name);
    }
}

/// A box that is ticked while its name is not among the hidden ones.
fn tick(ui: &mut egui::Ui, hidden: &mut BTreeSet<String>, name: &str) -> egui::Response {
    let mut shown = !hidden.contains(name);
    let response = ui.checkbox(&mut shown, name);
    if response.changed() {
        match shown {
            true => hidden.remove(name),
            false => hidden.insert(name.to_owned()),
        };
    }
    response
}

/// The selection line: the buttons for what is selected, then what it is.
fn selection_line(ui: &mut egui::Ui, shared: &mut Shared<'_>, level: &Level) {
    let (memory, selection) = (shared.memory, *shared.selection);
    // Sends Buzz to a place, which is given in units: `to` says what is there.
    let teleport = |ui: &mut egui::Ui, to, place| {
        actors::teleport(ui, memory, to, actions::teleport(level, place));
    };
    match selection {
        Selection::Nothing => {
            ui.weak(NOTHING);
            return;
        }
        // The three numbers of a place can be typed over: they are the selection.
        Selection::Place(mut place) => {
            teleport(ui, "Buzz goes to this place", place);
            for (axis, name) in place.iter_mut().zip(["X", "Y", "Z"]) {
                ui.label(name);
                ui.add(egui::DragValue::new(axis)).on_hover_text(PLACE_HELP);
            }
            *shared.selection = Selection::Place(place);
            return;
        }
        Selection::Pickup(index) => {
            if let Some(pickup) = level.pickups.get(index) {
                // To where the pickup is, which is in world units.
                if let Some(place) = pickup.position {
                    let place = place.map(|part| part.saturating_mul(UNITS as i32));
                    teleport(ui, "Buzz goes to this pickup", place);
                }
                let collect = actions::collect(level, pickup);
                if let Some(ranges) = actors::button(ui, "Collect", collect) {
                    memory.write(ranges);
                }
                if shared.advanced && ui.button("Inspect").clicked() {
                    let place = format!("Toy2::Collectables::g_pickupTable.data[{index}]");
                    shared.kept.inspector.place = place;
                    *shared.front = Some(Panel::Inspector);
                }
            }
        }
        // The buttons of the Actors panel, and one that brings that panel to the front.
        Selection::Actor(slot) => {
            let actor = level.actors.iter().find(|actor| actor.slot == slot);
            actors::buttons(ui, shared, level, actor);
            if ui.button("Show in Actors").clicked() {
                *shared.front = Some(Panel::Actors);
            }
        }
    }
    ui.label(named(shared.model, level, selection));
}

/// What a selected pickup or actor is, in words.
fn named(model: &Model, level: &Level, selection: Selection) -> String {
    match selection {
        Selection::Nothing | Selection::Place(_) => String::new(),
        Selection::Pickup(index) => {
            let kind = level.pickups.get(index).map(|pickup| pickup.kind.name());
            format!("Pickup {index}: {}", kind.unwrap_or_default())
        }
        Selection::Actor(slot) => {
            let actor = level.actors.iter().find(|actor| actor.slot == slot);
            let creature = actor.map(|actor| creature_name(model, actor.creature));
            format!("Actor {slot}: {}", creature.unwrap_or_default())
        }
    }
}

/// The colour of the disc of a pickup, by its kind.
fn colour(kind: Kind) -> Color32 {
    match kind {
        Kind::Coin => Color32::GOLD,
        Kind::Battery => Color32::from_rgb(60, 150, 255),
        Kind::ExtraLife => Color32::WHITE,
        Kind::GreenLaser => Color32::from_rgb(0, 210, 0),
        Kind::Token => Color32::from_rgb(255, 140, 0),
        Kind::Hint => Color32::from_rgb(190, 120, 255),
        Kind::ChallengeCollectible => Color32::from_rgb(210, 160, 110),
        Kind::Part => Color32::from_rgb(255, 120, 170),
        Kind::CosmicShield
        | Kind::RocketBoots
        | Kind::DiskLauncher
        | Kind::HoverBoots
        | Kind::GrapplingHook => Color32::from_rgb(0, 220, 220),
        Kind::Unknown => Color32::DARK_GRAY,
    }
}

/// What is under the pointer: the nearest marker within reach, or else what `place` finds.
fn under(
    markers: &[(Pos2, Selection)],
    pointer: Pos2,
    place: impl FnOnce() -> Selection,
) -> Selection {
    let away = |marker: &&(Pos2, Selection)| marker.0.distance(pointer);
    let nearest = markers.iter().min_by(|a, b| away(a).total_cmp(&away(b)));
    match nearest {
        Some(marker) if away(&marker) <= REACH => marker.1,
        _ => place(),
    }
}

/// The floor that a ray meets in the level's collision as a frame has it, whose data is
/// `block`: the nearest point from `eye` on, at or below the cut, on a face that looks
/// toward the camera, with the corners of that face in order around it. Nothing if that
/// face is no floor, and where the data is not that of the frame's meshes.
fn floor(
    block: &[u8],
    terrain: &shadow_boxes::Level<'_>,
    eye: Vector,
    ray: Vector,
    cut: f32,
) -> Option<(Vector, Vec<Vector>)> {
    let world = |point: Point| units([point.x, point.y, point.z]);
    let mut nearest: Option<(f32, Vec<Vector>, bool)> = None;
    for mesh in terrain.meshes() {
        let mesh = mesh?;
        // A mesh without a kind is no part of the level's surface: the game has switched
        // it off, Buzz passes through it, or it is the outline of a sector.
        if mesh.kind == 0 {
            continue;
        }
        let nodes = nodes(block, terrain.start, mesh.tree)?;
        records(nodes, &mesh.rotation(rotation), mesh.origin, |record| {
            // A face looks where the normal of its first triangle points, out of the
            // surface.
            let normal = [record.normal.x, record.normal.y, record.normal.z];
            let normal = normal.map(|part| part as f32);
            if dot(normal, ray) >= 0.0 {
                return Ok(());
            }
            // The game holds a quad as two triangles that share its second and its third
            // corner: around it, the fourth corner is between these two.
            let [first, second, third] = record.corners.map(world);
            let fourth = record.second.map(|(fourth, _)| world(fourth));
            let triangles = [
                Some([first, second, third]),
                fourth.map(|fourth| [second, fourth, third]),
            ];
            for triangle in triangles.into_iter().flatten() {
                // The picture shows nothing above the cut, so a point there does not count.
                let steps = hit(triangle, eye, ray).map(|(steps, _)| steps);
                let steps = steps.filter(|steps| eye[1] + steps * ray[1] >= cut);
                if let Some(steps) = steps
                    && nearest.as_ref().is_none_or(|(least, ..)| steps < *least)
                {
                    let around = [Some(first), Some(second), fourth, Some(third)];
                    let around = around.into_iter().flatten().collect();
                    nearest = Some((steps, around, normal[1] < -STEEPEST));
                }
            }
            Ok(())
        })?;
    }
    let (steps, corners, floor) = nearest?;
    floor.then(|| (add(eye, scale(ray, steps)), corners))
}

/// The view that a level starts with and that `Reset` gives: Buzz's place from behind and
/// above, along his yaw, with the first of `TILTS` at which the level does not hide him.
/// Where it hides him at each of them, as in a shaft or below a roof, the view has the
/// first tilt from half the distance, where less of the level is in the way. Buzz is taken
/// as the ball of a thing that stands there.
fn first_view(
    index: &Index,
    matrices: &[Option<Matrix>],
    place: Vector,
    yaw: i16,
    cut: f32,
) -> View {
    let middle = sub(place, [0.0, BODY, 0.0]);
    let shows = |tilt: &f32| {
        let view = View::behind(place, yaw, *tilt);
        !hidden(index, matrices, &view, middle, cut)
    };
    match TILTS.into_iter().find(shows) {
        Some(tilt) => View::behind(place, yaw, tilt),
        None => View {
            distance: DISTANCE / 2.0,
            ..View::behind(place, yaw, TILTS[0])
        },
    }
}

/// Whether the level hides a thing from the camera of a view. The thing is taken as a ball
/// of the radius `BODY` around `middle`. It is hidden where the picture shows something in
/// front of the middle of the ball and of each of its four ends as the camera sees them.
fn hidden(
    index: &Index,
    matrices: &[Option<Matrix>],
    view: &View,
    middle: Vector,
    cut: f32,
) -> bool {
    let ([right, up, _], eye) = (view.axes(), view.eye());
    let ends = [[0.0; 3], right, scale(right, -1.0), up, scale(up, -1.0)];
    ends.iter().all(|end| {
        let ray = sub(add(middle, scale(*end, BODY)), eye);
        // What is nearer to the point than half the ball is the thing itself, or what it
        // stands on.
        let limit = 1.0 - BODY / 2.0 / dot(ray, ray).sqrt();
        index.shown(matrices, eye, ray, cut, limit).is_some()
    })
}

/// The wall segments of a level, from the block of its collision data that starts at the
/// address `base`: the newest of their lists is at the address `list`, which is 0 for a
/// level without them. Nothing if a list is not in the block, as during a load.
fn walls(block: &[u8], base: u32, list: u32) -> Option<Vec<[[f32; 2]; 2]>> {
    let mut walls = Vec::new();
    let add = |points: &[[u8; size_of::<Point>()]]| {
        // A point has its X and its Z in world units, and a number of the game's own for Y.
        let points = points.iter().filter_map(|point| Point::read(point));
        let points = Vec::from_iter(points.map(|point| [point.x as f32, point.z as f32]));
        walls.extend(points.windows(2).map(|ends| [ends[0], ends[1]]));
        Ok(())
    };
    wall_lists(block, base, list, add)?;
    Some(walls)
}

/// The matrix that turns a platform by its pitch, yaw and roll, in 4096ths of a turn, with
/// 4,096 for one. Its rows give X, Y and Z, as in the game's
/// `Nu3D::Math::EulerToRotationMatrix`.
fn rotation(angles: [i16; 3]) -> [[i16; 3]; 3] {
    let [(sp, cp), (sy, cy), (sr, cr)] =
        angles.map(|angle| (f32::from(angle) * TAU / 4096.0).sin_cos());
    let rows = [
        [cy * cr, -cy * sr, sy],
        [cp * sr + cr * sp * sy, cp * cr - sr * sp * sy, -sp * cy],
        [sp * sr - cr * cp * sy, sp * cr + sr * cp * sy, cp * cy],
    ];
    rows.map(|row| row.map(|part| (4096.0 * part).round() as i16))
}

#[cfg(test)]
mod tests {
    use super::rays::tests::{index, moved};
    use super::*;
    use crate::link::tests::Game;
    use crate::model::tests::us;
    use crate::world::Fields;
    use crate::world::tests::level;

    fn map() -> Map {
        Map::new(&us()).unwrap()
    }

    /// A node of a collision tree: its flag and the number of records that follow it.
    fn node(flag: i16, count: i16) -> Vec<u8> {
        let mut node = vec![0; 12];
        node[0..2].copy_from_slice(&flag.to_le_bytes());
        node[2..4].copy_from_slice(&count.to_le_bytes());
        node
    }

    /// A record of a collision tree: the first corner and the three edges, the normal of
    /// its first triangle, and the Y of the normal of its second.
    fn record(corners: [i16; 12], normal: [i16; 3], second: i16) -> Vec<u8> {
        let mut record = vec![0; 44];
        for (index, part) in corners.iter().chain(&normal).enumerate() {
            record[8 + 2 * index..][..2].copy_from_slice(&part.to_le_bytes());
        }
        record[40..42].copy_from_slice(&second.to_le_bytes());
        record
    }

    /// A collision tree: a node with these records behind it, and the node that ends it.
    fn tree(records: &[Vec<u8>]) -> Vec<u8> {
        [node(1, records.len() as i16), records.concat(), node(-1, 0)].concat()
    }

    /// The collision data of a level as the game holds it: half its length, then its trees
    /// and its lists of wall segments.
    fn block(parts: &[Vec<u8>]) -> Vec<u8> {
        let parts = parts.concat();
        let half = (parts.len() as i32 + 4) / 2;
        [half.to_le_bytes().to_vec(), parts].concat()
    }

    const BASE: u32 = 0x0060_0000;

    /// A list of wall segments as the game holds it: the address of the list before it,
    /// the number of its segments, and its points, each with X, a number of the game's own
    /// and Z.
    fn list(before: u32, points: &[[i32; 2]]) -> Vec<u8> {
        let segments = points.len() as u32 - 1;
        let points = points.iter().flat_map(|&[x, z]| [x, 77, z]);
        let numbers = [before as i32, segments as i32].into_iter().chain(points);
        numbers.flat_map(i32::to_le_bytes).collect()
    }

    #[test]
    fn wall_segments_of_a_level() {
        // Two lists. The newest names the one before it, which lies in front of it.
        let first = list(0, &[[100, 0], [100, 400], [300, 400]]);
        let newest = BASE + 4 + first.len() as u32 + 4;
        let block = block(&[first, list(BASE + 8, &[[0, 0], [0, -50]])]);
        // A segment from each point of a list to the next, and none from list to list.
        let segments = [
            [[0.0, 0.0], [0.0, -50.0]],
            [[100.0, 0.0], [100.0, 400.0]],
            [[100.0, 400.0], [300.0, 400.0]],
        ];
        assert_eq!(walls(&block, BASE, newest), Some(segments.to_vec()));
        assert_eq!(walls(&block, BASE, BASE + 8), Some(segments[1..].to_vec()));
        // A level without wall segments has no list.
        assert_eq!(walls(&block, BASE, 0), Some(Vec::new()));
        // A list before the block, behind it, and one whose points the block does not hold.
        assert_eq!(walls(&block, BASE, BASE - 4), None);
        assert_eq!(walls(&block, BASE, BASE + block.len() as u32 + 4), None);
        assert_eq!(walls(&block[..block.len() - 1], BASE, newest), None);
    }

    /// A picture of 800 by 500 pixels.
    const PICTURE: Rect = Rect::from_min_max(pos2(10.0, 20.0), pos2(810.0, 520.0));

    /// The view from 20,000 world units straight above a place, with +X to the right and +Z
    /// up.
    fn from_above(target: Vector) -> View {
        View {
            target,
            yaw: 0.0,
            tilt: 0.0,
            distance: 20_000.0,
        }
    }

    /// A view that is turned and tilted.
    fn turned() -> View {
        View {
            target: [100.0, 200.0, 300.0],
            yaw: 0.7,
            tilt: 0.9,
            distance: 5000.0,
        }
    }

    /// Where the matrix of a view puts a place in the picture, and the depth of the place.
    fn drawn(view: &View, place: Vector) -> (Pos2, f32) {
        let matrix = view.matrix(PICTURE.aspect_ratio());
        let [x, y, z, w] = [0, 1, 2, 3].map(|row| {
            let along = |column: usize| matrix[column][row] * place[column];
            along(0) + along(1) + along(2) + matrix[3][row]
        });
        let at = PICTURE.center() + vec2(x / w, -y / w) * PICTURE.size() / 2.0;
        (at, z / w)
    }

    fn close(first: Pos2, second: Pos2) -> bool {
        first.distance(second) < 0.01
    }

    #[test]
    fn view_from_above() {
        let view = from_above([100.0, 200.0, 300.0]);
        let at = |place| drawn(&view, place).0;
        // The target is in the middle. At its height the picture is 40 degrees high, which
        // are 7,279 world units up and down, and 1.6 times as wide: +X is right and +Z is
        // up.
        assert!(close(at([100.0, 200.0, 300.0]), PICTURE.center()));
        let corner = at([100.0 + 11_647.0, 200.0, 300.0 + 7_279.0]);
        assert!(corner.distance(PICTURE.right_top()) < 0.02, "{corner:?}");
        // Y points down, so the camera is 20,000 above the target: what is higher is nearer.
        let depths = [-10_000.0, 0.0, 10_000.0].map(|y| drawn(&view, [100.0, 200.0 + y, 300.0]).1);
        assert!(0.0 < depths[0] && depths.is_sorted() && depths[2] < 1.0);
    }

    #[test]
    fn a_place_and_the_ray_through_its_pixel_meet() {
        let view = turned();
        let [_, _, forward] = view.axes();
        for place in [
            view.target,
            [600.0, -300.0, 900.0],
            [-2000.0, 250.0, 1500.0],
        ] {
            let at = view.project(PICTURE, place).unwrap();
            // The markers are where the picture has their places.
            assert!(close(at, drawn(&view, place).0), "{place:?}");
            // A pixel of the picture is as large there as the view says.
            let beside = add(place, scale(view.axes()[0], view.pixel(PICTURE, place)));
            let beside = view.project(PICTURE, beside).unwrap();
            assert!(close(beside, at + vec2(1.0, 0.0)), "{place:?}");
            // A ray goes one unit into the picture with each step.
            let depth = dot(sub(place, view.eye()), forward);
            let reached = add(view.eye(), scale(view.ray(PICTURE, at), depth));
            let off = sub(reached, place);
            assert!(dot(off, off) < 0.01, "{place:?}: {reached:?}");
        }
        // The target is in the middle, and what is behind the camera is nowhere.
        assert!(close(
            view.project(PICTURE, view.target).unwrap(),
            PICTURE.center()
        ));
        let behind = sub(view.eye(), forward);
        assert_eq!(view.project(PICTURE, behind), None);
    }

    #[test]
    fn every_ray_of_the_picture_meets_the_plane_of_the_target() {
        let corners = [
            PICTURE.left_top(),
            PICTURE.right_top(),
            PICTURE.left_bottom(),
            PICTURE.right_bottom(),
        ];
        for yaw in [0.0, 1.0, 4.0] {
            // The view tilts as far as it goes and no further.
            let mut view = turned();
            view.turn(view.target, yaw, 10.0);
            assert_eq!(view.tilt, TILT);
            for corner in corners {
                let ground = view.ground(PICTURE, corner);
                assert!((ground[1] - view.target[1]).abs() < 0.01);
                assert!(close(view.project(PICTURE, ground).unwrap(), corner));
            }
        }
    }

    /// A place of the level far below the target of the turned view, off its middle.
    const PLACE: Vector = [900.0, 3200.0, -1500.0];

    /// How far the camera of a view is from the place, and how deep in its picture the place is.
    fn away(view: &View) -> (f32, f32) {
        let ([_, _, forward], from_eye) = (view.axes(), sub(PLACE, view.eye()));
        (dot(from_eye, from_eye).sqrt(), dot(from_eye, forward))
    }

    #[test]
    fn a_drag_takes_the_held_place_with_the_pointer() {
        let mut view = turned();
        let (height, to) = (view.eye()[1], pos2(650.0, 90.0));
        view.drag(PICTURE, PLACE, to);
        assert!(close(view.project(PICTURE, PLACE).unwrap(), to));
        // The camera has moved at its height and looks as it did.
        assert!((view.eye()[1] - height).abs() < 0.01);
        assert_eq!((view.yaw, view.tilt, view.distance), (0.7, 0.9, 5000.0));
    }

    #[test]
    fn a_turn_leaves_its_place_where_it_is_in_the_picture() {
        let mut view = turned();
        let (at, (_, depth)) = (view.project(PICTURE, PLACE).unwrap(), away(&view));
        // To other angles, as far as the view tilts, and straight down.
        for (yaw, tilt) in [(2.0, 0.3), (-1.0, 5.0), (0.0, 0.0)] {
            view.turn(PLACE, yaw, tilt);
            assert_eq!((view.yaw, view.tilt), (yaw, tilt.min(TILT)));
            assert!(close(view.project(PICTURE, PLACE).unwrap(), at), "{yaw}");
            assert!((away(&view).1 - depth).abs() < 0.01, "{yaw}");
        }
    }

    #[test]
    fn the_wheel_moves_the_camera_by_a_share_of_its_distance_from_the_place() {
        let mut view = turned();
        let (at, (first, _)) = (view.project(PICTURE, PLACE).unwrap(), away(&view));
        for step in [1, 2, 3] {
            view.zoom(PLACE, 0.8);
            let (far, depth) = away(&view);
            assert!((far / first - 0.8_f32.powi(step)).abs() < 1e-5);
            assert!(close(view.project(PICTURE, PLACE).unwrap(), at));
            // The distance of the view is the depth of the place.
            assert!((view.distance - depth).abs() < 0.01);
        }
        // The wheel ends at the nearest and at the farthest distance from the place.
        view.zoom(PLACE, 1e-6);
        assert!((away(&view).0 - NEAREST).abs() < 0.01);
        assert!(close(view.project(PICTURE, PLACE).unwrap(), at));
        view.zoom(PLACE, 1e9);
        assert!((away(&view).0 - FARTHEST).abs() < 1.0);
        // The camera does not back away from a place that is nearer than the nearest.
        let (mut view, [_, _, forward]) = (turned(), turned().axes());
        let near = add(view.eye(), scale(forward, 100.0));
        view.zoom(near, 0.5);
        assert!((view.distance - 100.0).abs() < 0.01);
        view.zoom(near, 2.0);
        assert!((view.distance - 200.0).abs() < 0.01);
    }

    #[test]
    fn a_click_finds_the_floor_under_the_pointer() {
        let model = us();
        let (mut map, mut memory) = (Map::new(&model).unwrap(), Memory::default());
        let (at, mut game) = (map.globals, Game::default());
        // A level floor of 100 by 100 world units at a height, with a normal.
        let face = |y, normal| record([0, y, 0, 100, 0, 0, 0, 0, 100, 100, 0, 100], normal, 0);
        let up = [0, -16384, 0];
        // Three floors under each other, from the lowest to the highest: Y points down. A
        // wall that looks toward -X. A slope of more than 45 degrees, and one of less. The
        // floor of a platform.
        let wall = record(
            [40, 0, 0, 0, 0, 100, 0, 300, 0, 0, 300, 100],
            [-16384, 0, 0],
            0,
        );
        let trees = [
            tree(&[300, 200, 100].map(|y| face(y, up))),
            tree(&[wall]),
            tree(&[face(50, [0, -11585, 11586])]),
            tree(&[face(50, [0, -11586, 11585])]),
            tree(&[face(50, up)]),
        ];
        // The game in a level with this data: the numbers of the level, and its two tables.
        let block = block(&trees);
        let numbers = [
            (at.level_file, 1),
            (at.level_data, BASE),
            (at.level_data_end, BASE + block.len() as u32),
            (at.wall_lists, 0),
        ];
        for (address, number) in numbers {
            game.write(address, &number.to_le_bytes());
        }
        game.write(at.transition, &[0; 2]);
        game.write(at.transition_timer, &[0; 2]);
        game.write(at.meshes, &[0; MESH_TABLE]);
        game.write(at.platforms, &[0; PLATFORM_TABLE]);
        game.write(BASE, &block);
        // A mesh for each tree, with its origin on X, in units, and the number of its
        // platform: the wall is with the floors, and the others are 1,000 world units from
        // each other. A mesh gets its kind, which is 0 while the game has it switched off,
        // as the wall is at first.
        let fields = [".origin.x", ".platformIdx", ".collisionTree", ".typeFlags"];
        let mesh = Fields::new(&model, "Toy2::Collision::CollisionMeshInstance", fields).unwrap();
        let mut tree = BASE + 4;
        let trees = trees.map(|bytes| {
            tree += bytes.len() as u32;
            (tree - bytes.len() as u32) as i32
        });
        let meshes = [(0, 0), (0, 0), (32_000, 0), (64_000, 0), (96_000, 3)];
        let put = |game: &mut Game, slot: usize, kind| {
            let (origin, platform) = meshes[slot];
            let numbers = [origin, platform, trees[slot], kind];
            game.put(at.meshes + (slot * mesh.size) as u32, &mesh, numbers);
        };
        for (slot, kind) in [6, 0, 6, 6, 8].into_iter().enumerate() {
            put(&mut game, slot, kind);
        }
        // Platform 3 turns its mesh by a quarter of yaw: its angles have 16,384 for a turn.
        let fields = [".rotAngle.y", ".flags"];
        let platform = Fields::new(&model, "Toy2::Platform::PlatformDescriptor", fields).unwrap();
        let third = at.platforms + 3 * platform.size as u32;
        game.put(third, &platform, [4096, 8]);

        // The floor that a click finds in the frame behind a read: its place, and the
        // corners of its face. Nothing is read at first.
        assert!(map.terrain(&memory).is_none());
        let mut found = |game: &mut Game, eye, ray, cut| {
            memory.read(game).unwrap();
            let terrain = map.terrain(&memory)?;
            floor(&map.collision.block, &terrain, eye, ray, cut)
        };
        let down = [0.0, 1.0, 0.0];
        // The map has the data of the level after a read each for the numbers of the
        // level, for the first number of its data and for the data.
        let waiting = [(); 2].map(|()| found(&mut game, [30.0, 0.0, 40.0], down, f32::MIN));
        assert_eq!(waiting, [None, None]);
        // From above, in each of the two triangles of a quad: the highest floor, with its
        // corners in order around it.
        let corners = [[0.0, 0.0], [100.0, 0.0], [100.0, 100.0], [0.0, 100.0]];
        let corners = corners.map(|[x, z]| [x, 100.0, z]).to_vec();
        for [x, z] in [[30.0, 40.0], [70.0, 60.0]] {
            let floor = found(&mut game, [x, 0.0, z], down, f32::MIN);
            assert_eq!(floor, Some(([x, 100.0, z], corners.clone())));
        }
        let mut place = |game: &mut Game, eye, ray, cut| Some(found(game, eye, ray, cut)?.0);
        // The highest floor is above the cut: the one below it is taken.
        let eye = [70.0, 0.0, 60.0];
        let below = Some([70.0, 200.0, 60.0]);
        assert_eq!(place(&mut game, eye, down, 150.0), below);
        // The data was read for the frames that wait for it and for the first that has
        // it, and no more.
        let data = (BASE, block.len() as u32);
        let asked = game.reads.iter().map(|read| read.contains(&data));
        assert_eq!(Vec::from_iter(asked), [false, false, true, true, false]);
        // Beside the floors, and under all of them.
        assert_eq!(place(&mut game, [170.0, 0.0, 60.0], down, f32::MIN), None);
        assert_eq!(place(&mut game, eye, down, 350.0), None);

        // A ray that meets the front of the wall has no floor, and one that meets its back
        // goes on to the floor behind it.
        let (eye, ray) = ([20.0, 50.0, 60.0], [1.0, 1.0, 0.0]);
        let behind = Some([70.0, 100.0, 60.0]);
        assert_eq!(place(&mut game, eye, ray, f32::MIN), behind);
        put(&mut game, 1, 6);
        assert_eq!(place(&mut game, eye, ray, f32::MIN), None);
        let back = place(&mut game, [45.0, 50.0, 60.0], [-0.5, 1.0, 0.0], f32::MIN);
        assert_eq!(back, Some([20.0, 100.0, 60.0]));
        // The wall above the cut is not in the picture: the floor behind it is.
        assert_eq!(place(&mut game, eye, ray, 95.0), behind);

        // A slope of more than 45 degrees is no floor, and one of less is.
        assert_eq!(place(&mut game, [1070.0, 0.0, 60.0], down, f32::MIN), None);
        let gentle = place(&mut game, [2070.0, 0.0, 60.0], down, f32::MIN);
        assert_eq!(gentle, Some([2070.0, 50.0, 60.0]));

        // The quarter turn takes +Z to +X and +X to -Z: the floor of the platform is where
        // that puts it, and not where its mesh has it.
        let turned = place(&mut game, [3030.0, 0.0, -40.0], down, f32::MIN);
        assert_eq!(turned, Some([3030.0, 50.0, -40.0]));
        let unturned = [3030.0, 0.0, 40.0];
        assert_eq!(place(&mut game, unturned, down, f32::MIN), None);
        // A platform without the flag does not turn its mesh.
        game.put(third, &platform, [4096, 0]);
        assert!(place(&mut game, unturned, down, f32::MIN).is_some());

        // No floor of a mesh that the game has switched off.
        put(&mut game, 0, 0);
        assert_eq!(place(&mut game, [70.0, 0.0, 60.0], down, f32::MIN), None);
        put(&mut game, 0, 6);
        // The data of another level is read anew. It is none of a level while it does not
        // start with half its length.
        game.write(at.level_file, &2_i32.to_le_bytes());
        game.write(BASE, &[0; 4]);
        let mut frames = |game: &mut Game| {
            [(); 4].map(|()| place(game, [70.0, 0.0, 60.0], down, f32::MIN).is_some())
        };
        assert_eq!(frames(&mut game), [false; 4]);
        game.write(BASE, &block[..4]);
        assert_eq!(frames(&mut game), [false, true, true, true]);
        // The map sent the game nothing but its reads.
        assert!(game.sent.is_empty());
    }

    #[test]
    fn the_matrix_of_a_turned_platform() {
        // A quarter turn of yaw takes +Z to +X, as it does for the facing of an actor.
        let yaw = [[0, 0, 4096], [0, 4096, 0], [-4096, 0, 0]];
        assert_eq!(rotation([0, 1024, 0]), yaw);
        // Pitch takes +Z up and roll takes +X down. Y points down.
        let pitch = [[4096, 0, 0], [0, 0, -4096], [0, 4096, 0]];
        assert_eq!(rotation([1024, 0, 0]), pitch);
        let roll = [[0, -4096, 0], [4096, 0, 0], [0, 0, 4096]];
        assert_eq!(rotation([0, 0, 1024]), roll);
    }

    /// A floor, a roof 1,000 world units above a part of it, and a platform, which is a
    /// linked instance. Y points down.
    fn roofed() -> Index {
        // A level square of two triangles, which has two sides.
        let square = |[x, z]: [[f32; 2]; 2], y: f32| {
            let corners = [[x[0], z[0]], [x[1], z[0]], [x[1], z[1]], [x[0], z[1]]];
            let [first, second, third, fourth] = corners.map(|[x, z]| [x, y, z]);
            [([first, second, third], 1), ([first, third, fourth], 1)]
        };
        let floor = square([[-5000.0, 5000.0], [-5000.0, 5000.0]], 0.0);
        let roof = square([[0.0, 2000.0], [-1000.0, 1000.0]], -1000.0);
        let platform = square([[-500.0, 500.0], [-500.0, 500.0]], 0.0);
        index(&[floor, roof].concat(), &platform)
    }

    #[test]
    fn a_thing_that_the_level_hides() {
        let index = roofed();
        let above = moved([-3000.0, -1000.0, 0.0]);
        // From straight above the middle of the floor: a thing that stands on the floor.
        let view = from_above([0.0; 3]);
        let hides = |x: f32, matrix, cut| hidden(&index, &[matrix], &view, [x, -BODY, 0.0], cut);
        // Under the middle of the roof, and under its edge, where a part of the thing
        // shows. The floor that a thing stands on does not hide it.
        assert!(hides(1000.0, Some(above), f32::MIN));
        assert!(!hides(2150.0, Some(above), f32::MIN));
        assert!(!hides(-1000.0, Some(above), f32::MIN));
        // Under the platform where its matrix puts it, unless the game hides the platform.
        assert!(hides(-3000.0, Some(above), f32::MIN));
        assert!(!hides(-3000.0, None, f32::MIN));
        // The picture has no roof above the cut.
        assert!(!hides(1000.0, Some(above), -500.0));
        // From the side a thing shows below the roof that hides it from above.
        let under = [1000.0, -BODY, -700.0];
        assert!(hidden(&index, &[None], &view, under, f32::MIN));
        let mut tilted = from_above([1000.0, 0.0, 0.0]);
        tilted.turn([1000.0, 0.0, 0.0], 0.0, TILT);
        assert!(!hidden(&index, &[None], &tilted, under, f32::MIN));
    }

    #[test]
    fn the_first_view_is_from_behind_buzz_and_above() {
        let index = roofed();
        let first = |place, yaw| first_view(&index, &[None], place, yaw, f32::MIN);
        // On the open floor, where Buzz faces +X: the camera is 12,000 world units from him,
        // behind him and above, tilted by 40 degrees. What is ahead of him is above him in
        // the picture, and what is on his left is left of him.
        let view = first([-3000.0, 0.0, 0.0], 1024);
        let (sin, cos) = 40_f32.to_radians().sin_cos();
        let eye = [-3000.0 - DISTANCE * sin, -DISTANCE * cos, 0.0];
        assert!(sub(view.eye(), eye).iter().all(|part| part.abs() < 0.1));
        let at = |place| view.project(PICTURE, place).unwrap();
        assert!(close(at([-3000.0, 0.0, 0.0]), PICTURE.center()));
        assert!(at([-2000.0, 0.0, 0.0]).y < PICTURE.center().y);
        assert!(at([-3000.0, 0.0, 1000.0]).x < PICTURE.center().x);
        // Below the roof, near its edge: the roof is between Buzz and the camera at 40
        // degrees and no longer at 30. From the other side that place is not below it.
        let tilt = |place, yaw| first(place, yaw).tilt.to_degrees().round();
        assert_eq!(tilt([1000.0, 0.0, 1300.0], 0), 30.0);
        assert_eq!(tilt([1000.0, 0.0, 1300.0], 2048), 40.0);
        // Under its middle no tilt shows him: the view keeps the 40 degrees, from half as
        // far, and Buzz is in its middle.
        let view = first([1000.0, 0.0, 0.0], 0);
        assert_eq!(view.tilt.to_degrees().round(), 40.0);
        assert_eq!((view.distance, view.target), (6000.0, [1000.0, 0.0, 0.0]));
    }

    #[test]
    fn in_the_void_the_map_has_buzz_where_he_last_stood() {
        // A level whose death plane is at 475,168 units: Buzz is in the void from the Y
        // 483,361 on.
        let (mut map, mut level) = (map(), level());
        let mut frame = |map: &mut Map, y, grounded, void| {
            (level.buzz.position[1], level.buzz.grounded) = (y, grounded);
            let found = map.footing(&level, void);
            map.file = level.file;
            found
        };
        // He stands, jumps, and falls to the lowest Y that is not in the void: the cut and
        // the view go by the Y at which he stood, or by his own below that.
        assert_eq!(
            frame(&mut map, -3200, true, true),
            (-100.0, [200.0, -100.0, 300.0])
        );
        assert_eq!(frame(&mut map, -6400, false, true).0, -100.0);
        let lowest = (15_105.0, [200.0, 15_105.0, 300.0]);
        assert_eq!(frame(&mut map, 483_360, false, true), lowest);
        // In the void the cut is back at the Y at which he stood. The view goes down with
        // him, and with the void view it has his copy at that Y.
        let fallen = [200.0, 375_000.0, 300.0];
        assert_eq!(frame(&mut map, 12_000_000, false, false), (-100.0, fallen));
        let copy = (-100.0, [200.0, -100.0, 300.0]);
        assert_eq!(frame(&mut map, 12_000_000, false, true), copy);
        // A map that first sees him there takes the Y of his respawn point, -3,264 units.
        let mut map = self::map();
        let copy = (-102.0, [200.0, -102.0, 300.0]);
        assert_eq!(frame(&mut map, 12_000_000, false, true), copy);
        assert_eq!(frame(&mut map, 12_000_000, false, false).0, -102.0);
        // Back in the level, on the floor.
        assert_eq!(
            frame(&mut map, 3200, true, true),
            (100.0, [200.0, 100.0, 300.0])
        );
    }

    #[test]
    fn a_line_is_cut_off_behind_the_camera_of_the_view() {
        // From straight above: the camera is 20,000 world units over the target.
        let view = from_above([0.0; 3]);
        let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(800.0, 600.0));
        let piece = |ends: [Vector; 2]| piece(&view, rect, ends);
        // On the ground: from place to place.
        let ground = [[-100.0, 0.0, 0.0], [100.0, 0.0, 0.0]];
        let ends = ground.map(|place| view.project(rect, place).unwrap());
        assert_eq!(piece(ground), Some(ends));
        // A line from the ground to a place above the camera, beside its axis: from the
        // place on the ground to far outside the picture. Y points down.
        let up = [[1000.0, 0.0, 0.0], [1000.0, -30_000.0, 0.0]];
        let [from, to] = piece(up).unwrap();
        assert!(from == view.project(rect, up[0]).unwrap() && to.x > rect.right());
        // The same line the other way round has the same piece, and one that is wholly
        // above the camera has none.
        assert_eq!(piece([up[1], up[0]]), Some([to, from]));
        assert_eq!(piece([up[1], [0.0, -25_000.0, 0.0]]), None);
    }

    #[test]
    fn what_the_map_keeps_is_read_back() {
        // A settings file without the part of the map: the map is on, with every marker
        // and without the picture of the activation, whose menu has the pickup distance
        // unticked, and each level has the cut of its start.
        let first: Kept = serde_json::from_str("{}").unwrap();
        assert!(first.on && first.actors && first.pickups && first.hidden.is_empty());
        assert!(!first.activation && first.levels.is_empty());
        assert_eq!(Vec::from_iter(&first.hidden_parts), [PICKUP_DISTANCE]);
        // The part as the file has it, and read back: a kind of pickup and a part of the
        // activation are unticked in their menus.
        let kept = Kept {
            on: false,
            hidden: BTreeSet::from(["coin".into()]),
            hidden_parts: BTreeSet::from([NEAR_DISTANCE.into()]),
            levels: BTreeMap::from([(
                1,
                Settings {
                    cut: false,
                    above: 200_000,
                },
            )]),
            ..Kept::default()
        };
        let file = serde_json::to_string(&kept).unwrap();
        let part = r#"{"on":false,"actors":true,"pickups":true,"hidden":["coin"],"#.to_owned()
            + r#""activation":false,"hidden_parts":["Near distance"],"#
            + r#""levels":{"1":{"cut":false,"above":200000}}}"#;
        assert_eq!(file, part);
        let back: Kept = serde_json::from_str(&file).unwrap();
        assert_eq!(serde_json::to_string(&back).unwrap(), file);
        // The settings of a level in a file that has only one of the two.
        let only_cut: Kept = serde_json::from_str(r#"{"levels":{"10":{"cut":true}}}"#).unwrap();
        let settings = Settings {
            cut: true,
            above: ABOVE,
        };
        assert!(only_cut.levels[&10] == settings);
    }

    #[test]
    fn the_boxes_and_their_menus_say_which_markers_are_drawn() {
        // A sheep, a robot, the boss of Andy's House and a removed robot.
        let level = level();
        let [sheep, robot, boss, removed] = &level.actors[..] else {
            panic!()
        };
        let drawn = |kept: &Kept| {
            let actors = [(sheep, "SHEEP"), (robot, "ZURG1"), (boss, "TINMAN")];
            let actors = actors.map(|(actor, creature)| kept.shows_actor(actor, creature));
            let pickups = [Kind::Coin, Kind::Battery].map(|kind| kept.shows_pickups(kind));
            (actors, pickups)
        };
        let mut kept = Kept::default();
        assert_eq!(drawn(&kept), ([true; 3], [true; 2]));
        // A group: the boss is not among the enemies, and the sheep is one of the others.
        kept.hidden = BTreeSet::from([ENEMIES.into()]);
        assert_eq!(drawn(&kept), ([true, false, true], [true; 2]));
        assert!(!kept.shows_actor(removed, "ZURG3"));
        kept.hidden = BTreeSet::from([BOSSES.into(), OTHERS.into()]);
        assert_eq!(drawn(&kept), ([false, true, false], [true; 2]));
        // A creature and a kind, by the words of their boxes.
        kept.hidden = BTreeSet::from(["ZURG1".into(), "battery".into()]);
        assert_eq!(drawn(&kept), ([true, false, true], [true, false]));
        assert!(kept.shows_actor(removed, "ZURG3"));
        // The two boxes, whatever their menus have.
        (kept.actors, kept.hidden) = (false, BTreeSet::new());
        assert_eq!(drawn(&kept), ([false; 3], [true; 2]));
        (kept.actors, kept.pickups) = (true, false);
        assert_eq!(drawn(&kept), ([true; 3], [false; 2]));
    }

    #[test]
    fn the_menu_of_the_activation_says_which_parts_are_drawn() {
        let drawn = |kept: &Kept| PARTS.map(|(part, ..)| kept.shows_part(part));
        // No part without the box. With it, at first, every part but the pickup distance.
        let mut kept = Kept::default();
        assert_eq!(drawn(&kept), [false; 4]);
        kept.activation = true;
        assert_eq!(drawn(&kept), [true, true, true, false]);
        // A part by the word of its box.
        kept.hidden_parts = BTreeSet::from([CAMERAS_VIEW.into()]);
        assert_eq!(drawn(&kept), [true, false, true, true]);
        // The cylinder of the pickups goes with their markers.
        (kept.pickups, kept.hidden_parts) = (false, BTreeSet::new());
        assert_eq!(drawn(&kept), [true, true, true, false]);
    }

    #[test]
    fn a_marker_within_reach_goes_before_a_place() {
        let markers = [
            (pos2(100.0, 100.0), Selection::Pickup(3)),
            (pos2(112.0, 100.0), Selection::Actor(2)),
        ];
        let place = || Selection::Place([1, 2, 3]);
        // The nearer of two markers, a marker 9 pixels away, and none within 9 pixels.
        let clicked = |x| under(&markers, pos2(x, 100.0), place);
        assert_eq!(clicked(105.0), Selection::Pickup(3));
        assert_eq!(clicked(107.0), Selection::Actor(2));
        assert_eq!(clicked(121.0), Selection::Actor(2));
        assert_eq!(clicked(121.5), Selection::Place([1, 2, 3]));
        assert_eq!(
            under(&[], pos2(0.0, 0.0), place),
            Selection::Place([1, 2, 3])
        );
    }
}
