//! The unit tests of the cheats.

use std::sync::LazyLock;

use belt_data::symbol_tables;
use belt_protocol::Part::{InPlace, Off, Over};
use eframe::egui;

use super::panel::{FILTERS, corners};
use super::*;
use crate::link::tests::{Game, status};
use crate::shell;
use crate::shell::tests::Rest;
use crate::tables::tests::{button, frame};
use crate::void::Void;
use crate::world::tests::level;

/// The model of the US executable.
static US: LazyLock<Model> = LazyLock::new(|| Model::new(&symbol_tables()[0].symbols));
/// Why a cheat that needs Buzz in play does not apply during a level transition.
const ENDING: &str = "Buzz is dying or the level is ending";

/// A game whose memory is all zero but for what was written.
fn zeroed() -> Game {
    Game {
        zeros: 0..u32::MAX,
        status: status(1),
        ..Game::default()
    }
}

/// A cheat in a game with a copy of the level of the tests.
struct Case {
    /// For the function of a cheat: a model with the symbols of `names` alone, so that a
    /// name which the function uses and `names` lacks fails.
    model: Option<Model>,
    cheat: &'static Cheat,
    game: Game,
    level: Result<Level, String>,
    place: Option<[i32; 3]>,
    target: i32,
    clearance: u32,
    hide: bool,
}

impl Case {
    fn new(name: &str) -> Self {
        Self {
            model: None,
            cheat: find(name).unwrap(),
            game: zeroed(),
            level: Ok(level()),
            place: None,
            target: 0,
            clearance: 0,
            hide: false,
        }
    }

    fn function(name: &str) -> Self {
        let mut case = Self::new(name);
        let names = names(case.cheat);
        let mut symbols = symbol_tables()[0].symbols.clone();
        symbols.retain(|symbol, _| names.iter().any(|name| symbol_of(name) == symbol));
        case.model = Some(Model::new(&symbols));
        case
    }

    /// Puts a number into a place of the game.
    fn set(&mut self, place: &str, number: i64) -> &mut Self {
        self.game.set(&US, place, number);
        self
    }

    fn in_level(&mut self, file: i32) -> &mut Self {
        self.level.as_mut().unwrap().file = file;
        self
    }

    fn transition(&mut self, transition: i16) -> &mut Self {
        self.level.as_mut().unwrap().transition = transition;
        self
    }

    /// What the cheat sends, or why it does not apply, read as the command reads.
    fn requests(&mut self, on: bool) -> Result<Vec<Request>, String> {
        let requests = Memory::default().until(&mut self.game, |memory| {
            let state = State {
                model: self.model.as_ref().unwrap_or(&US),
                place: self.place,
                target: self.target,
                clearance: self.clearance,
                hide: self.hide,
                ..state(memory, &self.level)
            };
            self.cheat.requests(&state, on)
        });
        requests.map_err(|reason| reason.to_string())
    }

    /// The ranges of the one write of a button.
    fn ranges(&mut self) -> Ranges {
        match self.requests(true)?.pop() {
            Some(Request::Write {
                ranges,
                freeze: false,
            }) => Ok(ranges),
            other => panic!("{other:?}"),
        }
    }

    fn refused(&mut self) -> String {
        self.ranges().unwrap_err()
    }
}

/// The places that the function of a cheat names, or that the cheat of a powerup does:
/// `Case::function` holds a function to them, and `names_of_every_executable` looks them
/// up in the symbol table of every executable.
fn names(cheat: &Cheat) -> Vec<&'static str> {
    let tables = UNLOCK_TABLES.map(|(table, ..)| table);
    let powerups = [&[POWER_UPS, SCENE, PLATFORMS, MESHES, PICKUPS], &tables[..]].concat();
    let exit = vec![TRANSITION, TRANSITION_TIMER];
    match cheat.name {
        "rocket-boots" => vec![ROCKET_TIMER, ROCKET_PICKUP, SPARE_LINK.0, SPARE],
        "finish-race" => vec![CHALLENGE_PHASE, CHALLENGE_COUNTER],
        "challenge-collectibles" => vec![CHALLENGE_COLLECTIBLES],
        "all-levels" | "level-tokens" | "no-level-tokens" => vec![TOKENS],
        "empty-save" | "full-save" => [vec![TOKENS, MOVIES], powerups].concat(),
        _ if cheat.kind == Kind::Powerups => powerups,
        // The phase and the clip of the actor in slot 0, and the state of each fight.
        "defeat-boss" => {
            let actor = [
                "Toy2::g_levelActors[0].actorPhase",
                "Toy2::g_levelActors[0].primaryAnimIdx",
            ];
            [&actor[..], &FIGHTS.map(|(_, fight, _)| fight)].concat()
        }
        "tarmac-lights" => vec![LIGHTS, LIGHTS_APPROACHED, LIGHTS_TRIES],
        "paint-puzzle" => vec![PAINT],
        "token-text" => vec![TOKEN_SEQUENCE],
        "level" => [vec![TOKENS, LEVEL_INDEX, ENTRY_TOKENS], exit].concat(),
        "exit-level" => exit,
        "atb-text-storage" | "atb-text-storage-coins" => vec![
            COINS,
            DIALOGUE_STATE,
            BARN_TOKENS,
            ENTRY_TOKENS,
            SCENE,
            HAMM_TOKEN_STATE,
            HAMM_TOKEN_TIMER,
            HAMM_TOKEN_Y,
            PUZZLE_TOKEN_STATE,
            PUZZLE_TOKEN_TIMER,
            PUZZLE_TOKEN_Y,
            TOKEN_SEQUENCE,
        ],
        "to-void" => vec![HEALTH],
        _ => Vec::new(),
    }
}

/// The symbol of a place.
fn symbol_of(place: &str) -> &str {
    place.split(['.', '[']).next().unwrap()
}

/// What the cheats look at beside the US executable, without what a cheat takes from
/// the window or from the words of the command.
fn state<'a>(memory: &'a Memory, level: &'a Result<Level, String>) -> State<'a> {
    State {
        model: &US,
        memory,
        level,
        place: None,
        target: 0,
        depth: VOID,
        clearance: 0,
        hide: false,
        buffer_jump: false,
        hide_original: [false; 5],
    }
}

/// The window beside a game: the memory of its frames, the settings, the level that its
/// frames have, and the names that a frame leaves for the next one to run.
struct Window {
    game: Game,
    memory: Memory,
    kept: shell::Kept,
    level: Result<Level, String>,
    run: Vec<String>,
}

impl Window {
    /// The window at a first start, beside a game that plays no level.
    fn new() -> Self {
        Self {
            game: zeroed(),
            memory: Memory::default(),
            kept: shell::Kept::default(),
            level: Err(NOT_LOADED.into()),
            run: Vec::new(),
        }
    }

    /// The read between two frames: the game gets the requests that wait for it, and the
    /// window the bytes that it asked for.
    fn read(&mut self) {
        self.memory.read(&mut self.game).unwrap();
    }

    /// What the cheats look at in a frame of the window.
    fn state(&self) -> State<'_> {
        state(&self.memory, &self.level)
    }

    /// Whether a toggle is on.
    fn on(&self, name: &str) -> bool {
        find(name).unwrap().is_on(&self.state())
    }

    /// What a cheat sends, or why it does not apply, once a read has the bytes that it
    /// asks for.
    fn requests(&mut self, name: &str, on: bool) -> Result<Vec<Request>, String> {
        let (cheat, level) = (find(name).unwrap(), &self.level);
        let ask = |memory: &Memory| cheat.requests(&state(memory, level), on);
        let requests = self.memory.until(&mut self.game, ask);
        requests.map_err(|reason| reason.to_string())
    }

    /// A frame of the window and the read behind it: what `act` makes of what the shell
    /// hands a panel.
    fn frame<T>(&mut self, act: impl FnOnce(&mut Shared<'_>) -> T) -> T {
        let (mut rest, memory, level) = (Rest::default(), &self.memory, &self.level);
        let mut shared = rest.shared(&US, memory, level, &mut self.run, &mut self.kept);
        let done = act(&mut shared);
        self.read();
        done
    }

    /// The presses of one frame, of buttons or of keys: frames of the window, until each
    /// cheat has its bytes and the game has its requests.
    fn press(&mut self, names: &[&str]) {
        self.run.extend(names.iter().copied().map(String::from));
        while !self.run.is_empty() {
            self.frame(run).into_iter().for_each(Result::unwrap);
        }
    }
}

/// Runs the cheats that are named for a frame, as the shell does behind the panels, and
/// returns what became of each.
fn run(shared: &mut Shared<'_>) -> Vec<Result<(), String>> {
    let names = std::mem::take(shared.run);
    Vec::from_iter(names.iter().map(|name| super::run(name, shared)))
}

/// Puts the game's own bytes at calls into a game.
fn own_calls(game: &mut Game, calls: &[shadow_boxes::Call]) {
    for (function, offset, own) in shadow_boxes::own(&US, calls).unwrap() {
        game.write(US.place(function).unwrap().0 + offset, &own);
    }
}

fn number(number: i32) -> Vec<u8> {
    number.to_le_bytes().to_vec()
}

/// The writes that pass every level whose token byte is 0: all 15 but these.
fn passed(with_tokens: &[u32]) -> Vec<(u32, Vec<u8>)> {
    let bytes = (0x0052_F0D8..).take(15);
    let unpassed = bytes.filter(|address| !with_tokens.contains(address));
    unpassed.map(|address| (address, vec![0x80])).collect()
}

/// Every cheat finds its names in the symbol table of every executable: the unlock tables of
/// the powerups and the code that the two noclip cheats and the ten of Moves patch among them.
#[test]
fn names_of_every_executable() {
    for table in symbol_tables() {
        let model = Model::new(&table.symbols);
        let lacks = |names: &[&str]| names.iter().find_map(|name| model.place(name).err());
        // Each cheat that lacks a name, with the name.
        let missing = |cheat: &Cheat| {
            let missing = match cheat.form {
                Form::Write(places) => ranges(&model, places).err(),
                Form::Freeze(on, off) => ranges(&model, on).and(ranges(&model, off)).err(),
                Form::Patch(code) => code.iter().find_map(|place| model.place(place.0).err()),
                Form::Function(_) | Form::Powerup(_) => lacks(&names(cheat)),
                Form::Position => None,
                Form::ShadowBoxes => shadow_boxes::request(&model, 0, false, false).err(),
                Form::CollisionView(_) => collision_view::request(&model, [Part::Off; 6]).err(),
            };
            Some((cheat.name, missing?))
        };
        let missing = Vec::from_iter(CHEATS.iter().filter_map(missing));
        assert!(missing.is_empty(), "{}: {missing:?}", table.build.label);
    }
    assert_eq!(CHEATS.len(), 77);
    for (index, cheat) in CHEATS.iter().enumerate() {
        let twice = CHEATS[..index].iter().any(|other| other.name == cheat.name);
        assert!(!twice, "{}", cheat.name);
    }
}

/// The bytes of the writes and of the frozen values end inside their places. Bytes
/// that are written as they are from an element on end inside its array.
#[test]
fn writes_end_inside_their_places() {
    let end = |place: &str| {
        let (array, element) = place.rsplit_once('[').unwrap_or((place, ""));
        let whole = if element.ends_with(']') { array } else { place };
        let (address, size) = US.range(whole).unwrap();
        address + size
    };
    for cheat in CHEATS {
        let lists = match cheat.form {
            Form::Write(places) => vec![places],
            Form::Freeze(on, off) => vec![on, off],
            Form::Patch(..)
            | Form::Function(..)
            | Form::Powerup(_)
            | Form::Position
            | Form::ShadowBoxes
            | Form::CollisionView(_) => continue,
        };
        for places in lists {
            let written = super::ranges(&US, places).unwrap();
            for ((address, bytes), (place, _)) in written.iter().zip(places) {
                let fits = address + bytes.len() as u32 <= end(place);
                assert!(fits && !bytes.is_empty(), "{}: {place}", cheat.name);
            }
        }
    }
    // A number has the size of its place, and bytes are written as they are.
    let ranges = |name| Case::new(name).ranges().unwrap();
    assert_eq!(ranges("health"), [(0x0052_F396, vec![14, 0])]);
    assert_eq!(ranges("ghost-once"), [(0x0052_F396, vec![0xFF, 0xFF])]);
    assert_eq!(ranges("green-laser"), [(0x0053_C824, number(1200))]);
    assert_eq!(ranges("75-tokens"), [(0x0052_F0D8, vec![0x1F; 15])]);
    let full = [
        (0x0052_F0D8, [0x1F, 0x1F, 0x80].repeat(5)),
        (0x0052_F0E8, vec![1; 18]),
        (0x0052_F2D8, vec![31, 0]),
    ];
    assert_eq!(ranges("full-save"), full);
    // Its tokens and its movies are bytes from an element on.
    for ((address, bytes), place) in full.iter().zip([TOKENS, MOVIES]) {
        assert!(address + bytes.len() as u32 <= end(place), "{place}");
    }
}

/// The rules that hold for every cheat: the hook, and a played level unless the cheat
/// writes only the save data. The shadow boxes and the collision view need no level
/// either, and neither do the powerups and the two saves, which write the save data alone
/// without one.
#[test]
fn rules_of_every_cheat() {
    for cheat in CHEATS {
        let mut case = Case::new(cheat.name);
        case.game.status.hooked = false;
        assert_eq!(case.requests(true), Err(NO_HOOK.into()), "{}", cheat.name);
        if let Form::ShadowBoxes | Form::CollisionView(_) = cheat.form {
            continue;
        }

        let mut case = Case::new(cheat.name);
        case.level = Err(NOT_LOADED.into());
        let applies = case.requests(true).is_ok();
        let save_data = match cheat.form {
            Form::Write(places) => places.iter().all(|place| place.0 == TOKENS),
            _ => {
                let functions = ["all-levels", "empty-save", "full-save"];
                functions.contains(&cheat.name) || cheat.kind == Kind::Powerups
            }
        };
        assert_eq!(applies, save_data, "{}", cheat.name);
        if !applies {
            let reason = case.requests(true).unwrap_err();
            assert_eq!(reason, NOT_LOADED, "{}", cheat.name);
        }
    }
}

#[test]
fn what_the_settings_have_of_the_cheats() {
    // A first start: the tab Give in front, the first level in the list, a floor
    // clearance of 3,300 units, the box of the corners ticked, and no box
    // `Hide original models/sprites` of the collision view ticked.
    let first = serde_json::to_string(&Kept::default()).unwrap();
    let start = r#"{"positions":{},"tab":"Give","level":1,"clearance":3300,"#.to_owned()
        + r#""hide_impossible":true,"hide_original":[]}"#;
    assert_eq!(first, start);
    // The ticked boxes of the collision view, by the names of the toggles of their
    // parts.
    let file = r#"{"hide_original":["collision-scenery","collision-buzz"]}"#;
    let kept: Kept = serde_json::from_str(file).unwrap();
    let ticked = ["collision-buzz", "collision-scenery"];
    assert!(Vec::from_iter(&kept.hide_original) == ticked && kept.hide_impossible);
}

#[test]
fn toggles() {
    let health = 0x0052_F396;
    let write = |ranges, freeze| Request::Write { ranges, freeze };
    let mut ghost = Case::new("ghost");
    let frozen = vec![(health, vec![0xFF, 0xFF])];
    assert_eq!(ghost.requests(true), Ok(vec![write(frozen.clone(), true)]));
    // Off unfreezes each place and then writes the off value, also where no level is
    // played: the values stay frozen when a level ends.
    ghost.level = Err(NOT_LOADED.into());
    let off = vec![
        Request::Unfreeze { address: health },
        write(vec![(health, vec![14, 0])], false),
    ];
    assert_eq!(ghost.requests(false), Ok(off));
    assert_eq!(ghost.requests(true), Err(NOT_LOADED.into()));
    let fly = Case::new("fly").requests(false);
    assert_eq!(
        fly,
        Ok(vec![Request::Unfreeze {
            address: 0x0052_F38C
        }])
    );
    // The Rocket Boots with the spare entry of the pickup table as their pair: its
    // link, the game's pointer to it, and the timer, which off leaves to the game.
    let boots = |timer: i32| {
        vec![
            (0x0055_46BC + 111 * 16 + 12, vec![0xFF]),
            (0x0088_2924, number(0x0055_46BC + 111 * 16)),
            (0x0053_C5E0, number(timer)),
        ]
    };
    let mut rocket = Case::new("infinite-rocket-boots");
    assert_eq!(rocket.requests(true), Ok(vec![write(boots(250), true)]));
    let off = rocket.requests(false).unwrap();
    assert_eq!((off.len(), &off[3]), (4, &write(boots(1), false)));
    // The five displays of the HUD.
    let hud = Case::new("hud").requests(false).unwrap();
    let timers = (0x0052_C824..).step_by(2).take(5);
    let zeros = timers.map(|address| (address, vec![0, 0])).collect();
    assert_eq!((hud.len(), &hud[5]), (6, &write(zeros, false)));

    // A toggle is on while each of its places is frozen at its bytes.
    let mut window = Window::new();
    assert!(!window.on("ghost"));
    window.memory.frozen.extend(frozen);
    assert!(window.on("ghost") && !window.on("infinite-health"));
    assert!(!window.on("health") && !window.on("hud"));
    window.memory.frozen.insert(0x0052_C824, vec![0xD0, 7]);
    assert!(!window.on("hud"));

    // A place that is frozen at another value refuses a button and a toggle: with
    // Ghost on, Health of Give and Health of Infinite. Ghost goes off all the same.
    window.level = Ok(level());
    let frozen = Err("Health is frozen at another value".to_owned());
    assert_eq!(window.requests("health", true), frozen);
    assert_eq!(window.requests("infinite-health", true), frozen);
    assert_eq!(window.requests("ghost", false).map(|off| off.len()), Ok(2));
    // To void and Ghost of Give write the health at which Ghost has frozen it.
    assert!(window.requests("to-void", true).is_ok());
    assert!(window.requests("ghost-once", true).is_ok());
    // Frozen at the value of the cheat, the place takes it.
    window.memory.frozen.insert(health, vec![14, 0]);
    assert!(window.requests("health", true).is_ok());
    assert!(window.requests("infinite-health", true).is_ok());
    assert_eq!(window.requests("ghost", true), frozen);
    // Health of Infinite refuses To void, whose function asks for the health that it
    // writes, and Ghost of Give.
    assert_eq!(window.requests("to-void", true), frozen);
    assert_eq!(window.requests("ghost-once", true), frozen);
    // The frozen timer of a powerup refuses its button, which has another value.
    window.memory.frozen.insert(0x0052_F398, vec![10, 0]);
    let shield = "Cosmic Shield timer is frozen at another value";
    assert_eq!(window.requests("shield", true), Err(shield.to_owned()));
    // A function is asked for nothing else: Nudge down writes the jump state that Fly has
    // frozen.
    window.memory.frozen.insert(0x0052_F38C, vec![2, 0]);
    assert!(window.on("fly") && window.requests("nudge-down", true).is_ok());
}

/// The four places of `Noclip [walls]` and `Noclip [floors]` in the US executable, with
/// the bytes of the cheats.
fn code() -> [(u32, Vec<u8>); 4] {
    let safe = [
        0x85, 0xC0, 0x74, 0x04, 0x83, 0xC0, 0x20, 0xC3, 0x8D, 0x44, 0x24, 0x02, 0xC3,
    ];
    [
        (0x0048_33C3, WALL_HIT.1.to_vec()),
        (0x0048_85B1, safe.to_vec()),
        (0x0048_391A, FLOOR_HIT.1.to_vec()),
        (0x0048_6412, vec![0x90, 0xE9]),
    ]
}

/// The two noclip cheats and the ten of Moves: each place of a toggle has to hold the
/// game's own bytes, and the toggles that are on share the game's one patch.
#[test]
fn toggles_on_the_code() {
    let mut window = Window::new();
    window.level = Ok(level());
    let patch = |places: &[(u32, Vec<u8>)]| Request::Patch {
        places: places.to_vec(),
    };
    let mut patches = BTreeMap::new();
    for cheat in CHEATS {
        let Form::Patch(code) = cheat.form else {
            continue;
        };
        let (mut case, mut places) = (Case::new(cheat.name), Vec::new());
        for &(function, offset, own, bytes) in code {
            let address = US.place(function).unwrap().0 + offset;
            case.game.write(address, own);
            window.game.write(address, own);
            places.push((address, bytes.to_vec()));
        }
        // With the game's own bytes at its places: the patch of its places.
        let on = Ok(vec![patch(&places)]);
        assert_eq!(case.requests(true), on, "{}", cheat.name);
        // With another byte at the end of a place the cheat does not apply, and names
        // the place.
        for (&(function, offset, own, _), (address, _)) in code.iter().zip(&places) {
            let (last, byte) = (address + own.len() as u32 - 1, own[own.len() - 1]);
            case.game.bytes.insert(last, !byte);
            let other = format!("the code at {function} + {offset:#X} is not the game's own");
            assert_eq!(case.requests(true), Err(other), "{}", cheat.name);
            case.game.bytes.insert(last, byte);
        }
        patches.insert(cheat.name, places);
    }
    assert_eq!(patches.len(), 12);
    // The places of the two noclip cheats and of three moves in the US executable, with
    // the bytes of their cheats.
    let places = |name| patches[name].clone();
    let [walls, floors, jump] = ["no-walls", "no-floors", "no-double-jump"].map(places);
    assert_eq!((&walls[..], &floors[..]), code().split_at(2));
    assert_eq!(places("no-laser"), [(0x0043_4C71, vec![0x74, 0x09])]);
    assert_eq!(jump, [(0x0043_415F, vec![0xEB, 0x27])]);
    let ledge = (0x0043_5F40, vec![0x90, 0xE9, 0x28, 0x02, 0, 0]);
    assert_eq!(places("no-ledge-grab"), [ledge]);
    // The game's own bytes at the second place of each noclip cheat, for which the cheats
    // have no constant.
    let own = |name| match find(name).unwrap().form {
        Form::Patch(&[_, (.., own, _)]) => own,
        _ => panic!("{name} has no two places"),
    };
    let face = [
        0x83, 0xC0, 0x20, 0xC3, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90,
    ];
    assert_eq!(own("no-walls"), face);
    assert_eq!(own("no-floors"), [0x0F, 0x85, 0xD4, 0, 0, 0]);
    // Off ends the patch. It reads no code and needs no level.
    let mut no_floors = Case::new("no-floors");
    no_floors.level = Err(NOT_LOADED.into());
    assert_eq!(no_floors.requests(false), Ok(vec![patch(&[])]));
    assert!(no_floors.game.sent.is_empty());

    // The game holds one patch, which has the places of each toggle that is on: a
    // toggle adds its places to it and takes them out again, and is on while the
    // patch has them. A noclip cheat and a move share it.
    let switch = |window: &mut Window, name, on| {
        for request in window.requests(name, on).unwrap() {
            window.memory.send(request);
        }
        window.read();
    };
    assert!(!window.on("no-walls") && !window.on("no-double-jump"));
    switch(&mut window, "no-walls", true);
    assert_eq!(window.memory.patch, walls);
    assert!(window.on("no-walls") && !window.on("no-double-jump"));
    switch(&mut window, "no-double-jump", true);
    assert_eq!(window.memory.patch, [walls.clone(), jump.clone()].concat());
    assert!(window.on("no-walls") && window.on("no-double-jump"));
    // On again changes nothing but the order.
    switch(&mut window, "no-walls", true);
    assert_eq!(window.memory.patch, [jump.clone(), walls.clone()].concat());
    // Off takes the places of the toggle alone out, and off again changes nothing.
    switch(&mut window, "no-walls", false);
    assert_eq!(window.memory.patch, jump);
    assert!(!window.on("no-walls") && window.on("no-double-jump"));
    switch(&mut window, "no-walls", false);
    assert_eq!(window.memory.patch, jump);
    switch(&mut window, "no-double-jump", false);
    assert!(window.memory.patch.is_empty() && !window.on("no-double-jump"));
    // A place with other bytes than the toggle's is not the toggle's.
    window.memory.patch = vec![walls[0].clone(), (walls[1].0, vec![0x90])];
    assert!(!window.on("no-walls"));
    // Two toggles in one frame of a window that has read nothing, so that both get
    // their bytes with the same read: the second adds its places to the patch that
    // waits for the frame's read.
    (window.memory, window.game.sent) = (Memory::default(), Vec::new());
    window.press(&["no-walls", "no-floors"]);
    let both = [walls.clone(), floors].concat();
    assert_eq!(window.game.sent, [patch(&walls), patch(&both)]);
}

#[test]
fn the_toggle_of_the_shadow_boxes() {
    // With other bytes at one of its eight calls the toggle does not apply, and names
    // the call.
    let mut boxes = Case::new("shadow-boxes");
    boxes.level = Err(NOT_LOADED.into());
    let other = "the code at Toy2::RenderGame + 0x979 is not the game's own";
    assert_eq!(boxes.requests(true), Err(other.into()));
    own_calls(&mut boxes.game, &shadow_boxes::CALLS);
    // The call of Buzz's footing goes to another function, as after another mod.
    boxes.game.bytes.insert(0x0043_6A7F, 0);
    let other = "the code at Toy2::Buzz::HandleGameplay + 0x85E is not the game's own";
    assert_eq!(boxes.requests(true), Err(other.into()));
    // With the game's own calls: the request with the clearance and with `hide`, also
    // where no level is played.
    boxes.game.bytes.insert(0x0043_6A7F, 0xCD);
    boxes.clearance = 2000;
    let request = |clearance, hide, buffer_jump| {
        let request = shadow_boxes::request(&US, clearance, hide, buffer_jump).unwrap();
        Ok(vec![Request::ShadowBoxes(Some(request))])
    };
    assert_eq!(boxes.requests(true), request(2000, false, false));
    boxes.hide = true;
    assert_eq!(boxes.requests(true), request(2000, true, false));
    // Off reads no code.
    let off = Case::new("shadow-boxes").requests(false);
    assert_eq!(off, Ok(vec![Request::ShadowBoxes(None)]));

    // The toggle is on while the game marks the shadow boxes. It then gets other
    // settings without a look at its calls, of which the first goes to the agent.
    let (mut window, cheat) = (Window::new(), find("shadow-boxes").unwrap());
    window.read();
    let on = |window: &Window| {
        let state = State {
            clearance: 300,
            hide: true,
            buffer_jump: true,
            ..window.state()
        };
        let on = cheat.is_on(&state);
        (on, cheat.requests(&state, true))
    };
    assert!(!on(&window).0);
    window.memory.shadow_boxes = Some((4096, false, false));
    assert_eq!(on(&window), (true, request(300, true, true)));
}

/// The shadow boxes in the window: a click and a key switch them on with the number of
/// the slider and the state of the box below it, and while they are on they follow
/// both, with the box of the jump as the game has it.
#[test]
fn the_shadow_boxes_have_the_clearance_of_the_slider_and_the_box() {
    let mut window = Window::new();
    own_calls(&mut window.game, &shadow_boxes::CALLS);
    window.kept.cheats.clearance = 2000;
    window.press(&["shadow-boxes"]);
    assert_eq!(window.memory.shadow_boxes, Some((2000, true, false)));
    // The next press switches them off. A number above the slider's end is sent as it
    // is, and the box is unticked.
    window.press(&["shadow-boxes"]);
    let kept = &mut window.kept.cheats;
    (kept.clearance, kept.hide_impossible) = (20_000, false);
    window.press(&["shadow-boxes"]);
    let request = |clearance, hide| {
        Request::ShadowBoxes(shadow_boxes::request(&US, clearance, hide, false).ok())
    };
    let off = Request::ShadowBoxes(None);
    let pressed = [request(2000, true), off, request(20_000, false)];
    assert_eq!(window.game.sent, pressed);

    // The slider leaves a number above its end as it is. Shadow boxes that are on get
    // its number and the state of the box while the game has others.
    let ctx = egui::Context::default();
    let drawn = |window: &mut Window| {
        let state = state(&window.memory, &window.level);
        frame(&ctx, Vec::new(), |ui| {
            corners(ui, &state, &mut window.kept.cheats);
        });
        window.read();
        (window.game.sent.len(), window.game.sent.last().cloned())
    };
    assert_eq!(drawn(&mut window).0, 3);
    assert_eq!(window.kept.cheats.clearance, 20_000);
    window.kept.cheats.clearance = u32::MAX;
    assert_eq!(drawn(&mut window), (4, Some(request(u32::MAX, false))));
    assert_eq!(window.kept.cheats.clearance, u32::MAX);
    window.kept.cheats.hide_impossible = true;
    assert_eq!(drawn(&mut window), (5, Some(request(u32::MAX, true))));
    // What a button of the filters sets is one request, and none where the game has it.
    let filters = FILTERS.map(|(_, _, filters)| filters);
    assert_eq!(filters, [(3300, true), (0, false)]);
    for (count, (clearance, hide)) in [(6, filters[0]), (7, filters[1]), (7, filters[1])] {
        let kept = &mut window.kept.cheats;
        (kept.clearance, kept.hide_impossible) = (clearance, hide);
        assert_eq!(drawn(&mut window), (count, Some(request(clearance, hide))));
    }
    assert_eq!(window.memory.shadow_boxes, Some((0, false, false)));
    // While they are off the slider, the boxes and the buttons send nothing.
    window.memory.shadow_boxes = None;
    let kept = &mut window.kept.cheats;
    (kept.clearance, kept.hide_impossible) = filters[0];
    assert_eq!(drawn(&mut window).0, 7);
    // Shadow boxes that let go of Jump after a hit do so with another clearance too.
    window.memory.shadow_boxes = Some((3300, true, true));
    window.kept.cheats.clearance = 0;
    let jump = Request::ShadowBoxes(shadow_boxes::request(&US, 0, true, true).ok());
    assert_eq!(drawn(&mut window), (8, Some(jump)));
    assert_eq!(window.memory.shadow_boxes, Some((0, true, true)));
}

/// The request of the collision view with these parts, as what a toggle sends.
fn view(parts: View) -> Result<Vec<Request>, String> {
    let request = collision_view::request(&US, parts).unwrap();
    Ok(vec![Request::CollisionView(Some(request))])
}

/// The part `Level` of the collision view through a void of one frame, in frames that
/// draw no panel, as the shell runs them: the toggle that the void names runs in its
/// frame, and the part goes off again behind the void.
#[test]
fn the_level_view_follows_a_void_of_one_frame() {
    let (mut window, mut void) = (Window::new(), Void::default());
    own_calls(&mut window.game, &collision_view::calls());
    window.kept.void.level_view = true;
    // Buzz is in the void in the third frame alone.
    for y in [-3200, -3200, 12_000_000, -3200, -3200] {
        let mut level = level();
        level.buzz.position[1] = y;
        window.level = Ok(level);
        let done = window.frame(|shared| {
            void.follow(shared);
            run(shared)
        });
        done.into_iter().for_each(Result::unwrap);
    }
    let on = view([InPlace, Off, Off, Off, Off, Off]).unwrap().remove(0);
    assert_eq!(window.game.sent, [on, Request::CollisionView(None)]);
}

#[test]
fn the_toggles_of_the_collision_view() {
    // No level is played: the view needs none.
    let mut window = Window::new();
    let requests = |window: &Window, name, on, hide| {
        let state = State {
            hide_original: [hide; 5],
            ..window.state()
        };
        find(name).unwrap().requests(&state, on)
    };
    // What a toggle sends once the frame's read has the bytes that it asks for.
    let read = |window: &mut Window, name, on, hide| {
        for _ in 0..2 {
            let _ = requests(window, name, on, hide);
            window.read();
        }
        requests(window, name, on, hide)
    };
    // With other bytes at one of the 20 calls no part goes on, and the call is named.
    // Off reads no code.
    let other = "the code at Toy2::RenderGame + 0x30B is not the game's own";
    let on = read(&mut window, "collision-level", true, false);
    assert_eq!(on, Err(other.into()));
    let off = Ok(vec![Request::CollisionView(None)]);
    assert_eq!(requests(&window, "collision-level", false, false), off);
    assert_eq!(requests(&window, "collision-view", false, false), off);
    // The call that queues a coin's sprite goes to another function, as after another
    // mod, and then the last test of the game's code: no part goes on, with its
    // option or without, whichever calls it draws at.
    own_calls(&mut window.game, &collision_view::calls());
    let toggles = [
        ("collision-level", false),
        ("collision-actors", true),
        ("collision-buzz", false),
        ("collision-view", true),
    ];
    let others = [
        (0x0044_1542, 0x1A, "Toy2::RenderGame + 0x5D1"),
        (0x0042_2823, 0xD9, "Toy2::CreatureBehaviour::BBuggy + 0x1C2"),
    ];
    for (operand, own, call) in others {
        window.game.bytes.insert(operand, 0);
        for (name, hide) in toggles {
            let on = read(&mut window, name, true, hide);
            let other = format!("the code at {call} is not the game's own");
            assert_eq!(on, Err(other), "{name}");
        }
        window.game.bytes.insert(operand, own);
    }
    // With the game's own bytes at every call: the request with the part of the
    // toggle, over the game's own picture or in its place, or with all six.
    let buzz = read(&mut window, "collision-buzz", true, false);
    assert_eq!(buzz, view([Off, Off, Over, Off, Off, Off]));
    let particles = requests(&window, "collision-particles", true, true);
    assert_eq!(particles, view([Off, Off, Off, Off, InPlace, Off]));
    let all = requests(&window, "collision-view", true, true);
    assert_eq!(all, view([InPlace; 6]));
    // Two toggles of one frame: the second has the part of the first.
    let on = requests(&window, "collision-level", true, false);
    on.unwrap()
        .into_iter()
        .for_each(|request| window.memory.send(request));
    let both = requests(&window, "collision-buzz", true, false);
    assert_eq!(both, view([InPlace, Off, Over, Off, Off, Off]));
    window.read();
    let level_alone = [InPlace, Off, Off, Off, Off, Off];
    assert_eq!(window.memory.collision_view, Some(level_alone));

    // A toggle is on while the game draws each of its parts, over the game's own
    // picture or in its place. It switches them and leaves the others as they are,
    // without a look at the calls, which the agent has.
    window.game.bytes.clear();
    window.read();
    window.memory.collision_view = Some([InPlace, Off, InPlace, Off, Off, Off]);
    let names = VIEW_BOXES.map(|(name, _)| name);
    let drawn = |window: &Window| (names.map(|name| window.on(name)), window.on(VIEW_ALL));
    let boxes = [true, false, true, false, false, false];
    assert_eq!(drawn(&window), (boxes, false));
    let scenery = requests(&window, "collision-scenery", true, true);
    assert_eq!(scenery, view([InPlace, Off, InPlace, Off, Off, InPlace]));
    let buzz = requests(&window, "collision-buzz", false, false);
    assert_eq!(buzz, view(level_alone));
    // A part that is on gets the other option, as from a click on its box.
    let buzz = requests(&window, "collision-buzz", true, false);
    assert_eq!(buzz, view([InPlace, Off, Over, Off, Off, Off]));
    // The last part that goes off ends the view, and so does the toggle of all six.
    assert_eq!(requests(&window, "collision-view", false, false), off);
    window.memory.collision_view = Some([Off, Off, Off, Off, Off, Over]);
    assert_eq!(requests(&window, "collision-scenery", false, false), off);
    let boxes = [false, false, false, false, false, true];
    assert_eq!(drawn(&window), (boxes, false));
    window.memory.collision_view = Some([InPlace, Over, InPlace, Over, InPlace, Over]);
    assert_eq!(drawn(&window), (ALL_PARTS, true));
}

/// The boxes `Hide original models/sprites` in the window: the box of a part that is on
/// has what the game has, and that of a part that is off is a setting. Without a click
/// the game gets nothing.
#[test]
fn the_options_of_the_collision_view_follow_the_game() {
    let (mut window, ctx) = (Window::new(), egui::Context::default());
    window.read();
    // A frame of the controls and the read behind it: how many requests the game has got.
    let drawn = |window: &mut Window| {
        window.frame(|shared| {
            frame(&ctx, Vec::new(), |ui| {
                let state = super::state(shared);
                panel::view(ui, &state, shared);
            });
        });
        (window.game.sent.len(), window.run.len())
    };
    // While the view is off the boxes are as the settings have them.
    let ticked = ["collision-buzz", "collision-pickups"];
    window.kept.cheats.hide_original = ticked.map(String::from).into();
    assert_eq!(drawn(&mut window), (0, 0));
    assert_eq!(Vec::from_iter(&window.kept.cheats.hide_original), ticked);
    // The actors are drawn in the place of their models and Buzz over his: the two
    // boxes have that, and those of the parts that are off stay.
    window.memory.collision_view = Some([Off, InPlace, Over, Off, Off, Off]);
    assert_eq!(drawn(&mut window), (0, 0));
    let ticked = ["collision-actors", "collision-pickups"];
    assert_eq!(Vec::from_iter(&window.kept.cheats.hide_original), ticked);
}

/// No control is grey for bytes that are on their way. The frame behind the end of a
/// view has the bytes of no call: a click on `All on` that begins in the frame after
/// it counts, and the shell runs the toggle when the bytes are there.
#[test]
fn a_click_counts_while_bytes_are_on_their_way() {
    let (mut window, ctx) = (Window::new(), egui::Context::default());
    own_calls(&mut window.game, &collision_view::calls());
    window.memory.collision_view = Some([InPlace; 6]);
    // A frame of the window with these events: the controls, the actions that they
    // named, and the read. Returns where the pointer finds `All on`, the first control.
    let frame = |window: &mut Window, events: Vec<egui::Event>| {
        window.frame(|shared| {
            let mut all_on = egui::Pos2::ZERO;
            frame(&ctx, events, |ui| {
                all_on = ui.cursor().min + egui::vec2(8.0, 8.0);
                panel::view(ui, &super::state(shared), shared);
                run(shared).into_iter().for_each(Result::unwrap);
            });
            all_on
        })
    };
    let all_on = frame(&mut window, Vec::new());
    // The view ends with the read of the next frame, as by `All off` in that frame: the
    // frame behind it has no bytes of the calls.
    window.memory.send(Request::CollisionView(None));
    frame(&mut window, vec![egui::Event::PointerMoved(all_on)]);
    frame(&mut window, Vec::new());
    frame(&mut window, vec![button(all_on, true)]);
    frame(&mut window, vec![button(all_on, false)]);
    // The options have followed the game, which drew every part in the place of its
    // things.
    let all = view([InPlace; 6]).unwrap();
    let sent = [vec![Request::CollisionView(None)], all].concat();
    assert_eq!(window.game.sent, sent);
}

/// `Reset settings` beside a game: every toggle that is on goes off by the requests of
/// a click on it, and every other frozen value is unfrozen, but the frame delta.
#[test]
fn reset_settings_switches_every_toggle_off() {
    let mut window = Window::new();
    window.read();
    // What the game has for the connection: Ghost, the lives that a panel froze, the
    // frame delta of a held game, both toggles on the code, the shadow boxes, and two
    // parts of the collision view.
    let (health, lives) = (0x0052_F396, US.place(LIVES).unwrap().0);
    let frame_delta = US.place("Renderer::g_frameDelta").unwrap().0;
    let delta = (frame_delta, vec![1, 0, 0, 0]);
    window.memory.frozen = BTreeMap::from([
        (health, vec![0xFF, 0xFF]),
        (lives, vec![7, 0]),
        delta.clone(),
    ]);
    window.memory.patch = code().to_vec();
    window.memory.shadow_boxes = Some((300, true, true));
    window.memory.collision_view = Some([InPlace, Off, Over, Off, Off, Off]);
    let off = |window: &mut Window| {
        window.frame(|shared| super::off(shared, frame_delta));
        std::mem::take(&mut window.game.sent)
    };
    // The toggles in the order of their table, each as its click sends it: the second
    // of two has what the first leaves. Then the frozen values, in their order.
    let floors = code()[2..].to_vec();
    let unfreeze = |address| Request::Unfreeze { address };
    let full = vec![(health, vec![14, 0])];
    let sent = [
        Request::Patch { places: floors },
        Request::Patch { places: Vec::new() },
        unfreeze(health),
        Request::Write {
            ranges: full,
            freeze: false,
        },
        Request::ShadowBoxes(None),
        view([Off, Off, Over, Off, Off, Off]).unwrap().remove(0),
        Request::CollisionView(None),
        unfreeze(health.min(lives)),
        unfreeze(health.max(lives)),
    ];
    assert_eq!(off(&mut window), sent);
    assert_eq!(window.memory.frozen, BTreeMap::from([delta]));
    assert!(window.memory.patch.is_empty() && window.memory.shadow_boxes.is_none());
    assert_eq!(window.memory.collision_view, None);
    // With nothing on, nothing is sent.
    assert_eq!(off(&mut window), []);
}

#[test]
fn movement() {
    // A teleport puts Buzz 256 units above its place: Y points down.
    let position = |case: &mut Case| case.ranges().unwrap().swap_remove(0);
    let at = |place: [i32; 3]| (0x0052_F300, place.map(i32::to_le_bytes).concat());
    let mut teleport = Case::function("teleport");
    assert_eq!(teleport.refused(), "no saved position");
    teleport.place = Some([1000, -2000, 3000]);
    assert_eq!(teleport.ranges().unwrap().len(), 4);
    assert_eq!(position(&mut teleport), at([1000, -2256, 3000]));

    // Buzz of the level stands at 6400, -3200, 9600 and faces +X. A nudge is 4,000 units
    // along that or down, where Y is larger, and writes his position as it is given.
    let mut forward = Case::function("nudge-forward");
    assert_eq!(forward.ranges().unwrap().len(), 3);
    assert_eq!(position(&mut forward), at([10_400, -3200, 9600]));
    let mut down = Case::function("nudge-down");
    assert_eq!(position(&mut down), at([6400, 800, 9600]));
    // To void is one write: the health as -1, and the four ranges of a teleport that
    // leaves Buzz at his X and Z with the Y 12,000,000. Refused where a teleport is.
    teleport.place = Some([6400, 12_000_256, 9600]);
    let health = vec![(0x0052_F396, vec![0xFF, 0xFF])];
    let ranges = [health, teleport.ranges().unwrap()].concat();
    assert_eq!(ranges[1], at([6400, 12_000_000, 9600]));
    let mut void = Case::function("to-void");
    assert_eq!(void.ranges(), Ok(ranges));
    assert_eq!(void.transition(2).refused(), ENDING);
    // Nothing for the game.
    assert_eq!(Case::new("save-position").requests(true), Ok(Vec::new()));
}

#[test]
fn conditions_of_give() {
    // Without a collected pair the game gets the spare entry of the pickup table.
    let mut boots = Case::function("rocket-boots");
    let spare = vec![
        (0x0055_4DB8, vec![0xFF]),
        (0x0088_2924, number(0x0055_4DAC)),
        (0x0053_C5E0, number(250)),
    ];
    assert_eq!(boots.ranges(), Ok(spare));
    boots.set(ROCKET_PICKUP, 0x0055_4B8C);
    assert_eq!(boots.ranges(), Ok(vec![(0x0053_C5E0, number(250))]));

    let mut race = Case::function("finish-race");
    let none = "no race against RC is under way";
    assert_eq!(race.set(CHALLENGE_COUNTER, 1).refused(), none);
    race.set(CHALLENGE_PHASE, 2);
    assert_eq!(race.ranges(), Ok(vec![(0x0052_AD64, number(3))]));
    // The clock of a challenge, and the race of Al's Space Land.
    assert_eq!(race.set(CHALLENGE_COUNTER, 150).refused(), none);
    assert_eq!(race.set(CHALLENGE_COUNTER, 1).in_level(8).refused(), none);

    let mut challenge = Case::function("challenge-collectibles");
    challenge.set(CHALLENGE_COLLECTIBLES, -1);
    assert_eq!(challenge.refused(), "no timed challenge is under way");
    challenge.set(CHALLENGE_COLLECTIBLES, 2);
    assert_eq!(challenge.ranges(), Ok(vec![(0x0083_0D4C, number(5))]));
}

#[test]
fn tokens_of_levels() {
    // A byte that is not 0 is not written.
    let mut all = Case::function("all-levels");
    all.level = Err(NOT_LOADED.into());
    all.set("SaveManager::g_save0Data.tokens[1]", 0x03);
    all.set("SaveManager::g_save0Data.tokens[4]", 0x1F);
    assert_eq!(all.ranges(), Ok(passed(&[0x0052_F0D8, 0x0052_F0DB])));
    for level in 1..=15 {
        all.set(&format!("SaveManager::g_save0Data.tokens[{level}]"), 0x80);
    }
    assert_eq!(all.refused(), "every level is passed");

    // The byte of the level file: 1 is Andy's House, and 6 is a boss level.
    let byte = |name, file| Case::function(name).in_level(file).ranges();
    assert_eq!(byte("level-tokens", 1), Ok(vec![(0x0052_F0D8, vec![0x1F])]));
    assert_eq!(byte("level-tokens", 6), Ok(vec![(0x0052_F0DD, vec![0x80])]));
    let passed = Ok(vec![(0x0052_F0E6, vec![0x80])]);
    assert_eq!(byte("no-level-tokens", 15), passed);
    // No byte for a level file that the game does not have.
    assert!(byte("level-tokens", 16).is_err());
}

#[test]
fn loops_over_the_level() {
    // The coin, the battery and the part of the level, whose token is gone.
    let entries = |ranges: Ranges| Vec::from_iter(ranges.unwrap().iter().map(|range| range.0));
    let table = 0x0055_46BC;
    let mut collect = Case::function("collect-pickups");
    let taken = [table, table + 16, table + 5 * 16];
    assert_eq!(entries(collect.ranges()), taken);
    // Of two tokens that are out, the first.
    let level = collect.level.as_mut().unwrap();
    level.pickups[2].position = Some([0; 3]);
    level.pickups[3] = world::Pickup {
        index: 3,
        ..level.pickups[2]
    };
    let taken = [table, table + 16, table + 2 * 16, table + 5 * 16];
    assert_eq!(entries(collect.ranges()), taken);
    collect.level.as_mut().unwrap().pickups.clear();
    assert_eq!(collect.refused(), "no pickup to collect");

    // The robot in slot 2. The boss, the sheep and the removed robot stay.
    let area = |slot: u32| 0x0052_C8AC + slot * 156;
    let mut remove = Case::function("remove-enemies");
    assert_eq!(remove.ranges(), Ok(vec![(area(2), vec![0xFF])]));
    remove.level.as_mut().unwrap().actors.remove(1);
    assert_eq!(remove.refused(), "no enemy to remove");
    // The removed robot in slot 63, and no removed sheep.
    let mut back = Case::function("bring-back-enemies");
    back.level.as_mut().unwrap().actors[0].area = -1;
    assert_eq!(back.ranges(), Ok(vec![(area(63), vec![0])]));
    back.level.as_mut().unwrap().actors.pop();
    assert_eq!(back.refused(), "no enemy is removed");
}

#[test]
fn boss_fights() {
    // The tin robot of Andy's House is in slot 5, with a health of 20.
    let field = |slot: u32, first: u32| first + slot * 156;
    let (phase, clip) = (field(5, 0x0052_C8BE), field(5, 0x0052_C852));
    let mut boss = Case::function("defeat-boss");
    assert_eq!(boss.refused(), "the boss fight has not started");
    boss.set(TIN_ROBOT_FIGHT, 2);
    let defeated = vec![(phase, vec![9, 0]), (clip, vec![3, 0])];
    assert_eq!(boss.ranges(), Ok(defeated));
    // Another boss gets its health alone, and the biplane's fight needs no start.
    boss.set(DINOSAUR_FIGHT, 2).in_level(7);
    assert_eq!(boss.ranges(), Ok(vec![(phase, vec![9, 0])]));
    assert_eq!(boss.in_level(6).ranges(), Ok(vec![(phase, vec![9, 0])]));
    assert_eq!(
        boss.set(BIPLANE_FIGHT, 3).refused(),
        "the boss fight has not started"
    );
    // A boss that the cheat does not know, and one that is defeated.
    assert_eq!(boss.in_level(15).refused(), "no boss to defeat");
    boss.in_level(1).level.as_mut().unwrap().actors[2].phase = 9;
    assert_eq!(boss.refused(), "no boss to defeat");
}

#[test]
fn conditions_of_levels() {
    let mut lights = Case::function("tarmac-lights");
    assert_eq!(lights.refused(), "the level is not Tarmac Trouble");
    let solved = vec![
        (0x0052_FFD0, number(0)),
        (0x0052_FFB4, number(1)),
        (0x0052_FF70, number(3)),
    ];
    assert_eq!(lights.in_level(14).ranges(), Ok(solved));
    let mut paint = Case::function("paint-puzzle");
    assert_eq!(paint.refused(), "the level is not Construction Yard");
    assert_eq!(
        paint.in_level(4).ranges(),
        Ok(vec![(0x0052_F770, number(7))])
    );

    let mut text = Case::function("token-text");
    assert_eq!(text.ranges(), Ok(vec![(0x0083_0CC4, number(2))]));
    assert_eq!(text.in_level(9).refused(), "a boss level has no token menu");
    text.in_level(1).set(TOKEN_SEQUENCE, 9);
    assert_eq!(text.refused(), "a token sequence is under way");
    assert_eq!(text.set(TOKEN_SEQUENCE, 0).transition(2).refused(), ENDING);

    let exit = vec![(0x0052_B7DC, vec![5, 0]), (0x0052_F2DC, vec![46, 0])];
    let mut level = Case::function("exit-level");
    assert_eq!(level.ranges(), Ok(exit.clone()));
    assert_eq!(level.transition(5).refused(), ENDING);
    level.transition(0).level.as_mut().unwrap().buzz.health = -1;
    let ghost = "Buzz's health is below 0: switch Ghost off or give him Health first";
    assert_eq!(level.refused(), ghost);

    // The level by its number in the level select. Bombs Away, the third there, has
    // the level file 6: the copy is the token byte of that file.
    let mut go = Case::function("level");
    assert_eq!(go.refused(), NO_NUMBER);
    go.target = 3;
    go.set("SaveManager::g_save0Data.tokens[6]", 0x1F);
    let mut ranges = passed(&[0x0052_F0DD]);
    ranges.extend([(0x0052_AD8A, vec![2, 0]), (0x0083_0CA8, number(0x1F))]);
    ranges.extend(exit.clone());
    assert_eq!(go.ranges(), Ok(ranges));
    // Slime Time, the sixth, has the level file 3, whose byte is 0 here.
    go.target = 6;
    let mut ranges = passed(&[0x0052_F0DD]);
    ranges.extend([(0x0052_AD8A, vec![5, 0]), (0x0083_0CA8, number(0x80))]);
    ranges.extend(exit);
    assert_eq!(go.ranges(), Ok(ranges));
    for none in [0, 16, -3] {
        go.target = none;
        assert_eq!(go.refused(), NO_NUMBER);
    }
    go.target = 3;
    assert_eq!(go.transition(1).refused(), ENDING);
}

/// Where the scene of a test has its header and its links.
const IMAGE: u32 = 0x0D00_0000;
const LINKS: u32 = 0x0D10_0000;
/// The first three rows of the matrix that the model of a test has.
const ROWS: [f32; 12] = [
    0.0, 0.0015, -1.0, 0.0, -0.0, 1.0, 0.0015, 0.0, 1.0, -0.0, 0.0, 0.0,
];

fn floats(floats: &[f32]) -> Vec<u8> {
    let bytes = floats.iter().flat_map(|float| float.to_le_bytes());
    bytes.collect()
}

/// Gives a game a scene with 120 links, and each of these links a shown part with `ROWS`, at
/// the scale 1 and with the bounds centre 0. Returns the address of each part.
fn models<const N: usize>(game: &mut Game, links: [u32; N]) -> [u32; N] {
    game.write(0x00B6_2410, &number(IMAGE as i32));
    game.write(IMAGE + 76, &number(LINKS as i32));
    game.write(IMAGE + 80, &number(120));
    links.map(|link| {
        let part = 0x0D30_0000 + link * 256;
        game.write(LINKS + link * 116 + 36, &floats(&[1.0; 3]));
        game.write(LINKS + link * 116 + 48, &number(part as i32));
        game.write(part + 36, &floats(&[1.0; 3]));
        game.write(part + 48, &floats(&ROWS));
        game.write(part + 140, &number(2));
        part
    })
}

/// Gives a game the scene of `models` in which the links 49, 50 and 68 have parts with
/// these shapes and flags, and returns the address of each part.
fn scene(game: &mut Game, parts: [[i32; 2]; 3]) -> [u32; 3] {
    let addresses = models(game, [49, 50, 68]);
    for (part, [shape, flags]) in addresses.into_iter().zip(parts) {
        game.write(part + 112, &number(shape));
        game.write(part + 140, &number(flags));
    }
    addresses
}

#[test]
fn practice_in_als_toy_barn() {
    // A teleport, which has Buzz at the trainer's Y -77404, the coins, no dialogue and
    // Hamm's slot. Behind them what else puts the two tokens back, and the sequence at 1.
    let setup = |coins: u8, tokens: &[(u32, Vec<u8>)]| {
        let above = [62_360_i32, -77_404, 465_777].map(i32::to_le_bytes);
        let first = [
            (0x0052_F300, above.concat()),
            (0x0052_F368, vec![0; 20]),
            (0x0052_F38C, vec![2, 0, 0, 0]),
            (0x0052_F39C, vec![0, 0]),
            (0x0052_F39E, vec![coins, 0]),
            (0x0050_A1F8, number(0)),
            (0x0083_0CD0, number(0)),
            (0x0083_0CD8, number(0)),
            (0x0055_4A20, number(i32::MIN)),
        ];
        Ok([&first, tokens, &[(0x0083_0CC4, number(1))]].concat())
    };
    let mut storage = Case::function("atb-text-storage");
    assert_eq!(storage.refused(), "the level is not Al's Toy Barn");
    // A game without a scene, a scene with 68 links, which has no link 68, and a scene
    // whose link 68 has no part.
    let no_part = "the level's scene lacks the link of a token";
    assert_eq!(storage.in_level(7).refused(), no_part);
    let start = [[207, 3], [208, 2], [23, 3]];
    for (address, other) in [(IMAGE + 80, 68), (LINKS + 68 * 116 + 48, 0)] {
        scene(&mut storage.game, start);
        storage.game.write(address, &number(other));
        assert_eq!(storage.refused(), no_part);
    }
    // The tokens as a visit starts with them, Hamm's hidden and the one on the cabinets
    // out with its own shape, which link 68 does not have: nothing else is written.
    let [hamm, puzzle, _] = scene(&mut storage.game, start);
    storage.set(PUZZLE_TOKEN_STATE, 1);
    assert_eq!(storage.ranges(), setup(0, &[]));
    let mut coins = Case::function("atb-text-storage-coins");
    assert_eq!(coins.refused(), "the level is not Al's Toy Barn");
    scene(&mut coins.game, start);
    coins.in_level(7).set(PUZZLE_TOKEN_STATE, 1);
    assert_eq!(coins.ranges(), setup(50, &[]));

    // A visit that was entered with the token on the cabinets, which then has the shape
    // of link 68, and in which Buzz took it and Hamm gave his.
    scene(&mut storage.game, [[207, 2], [23, 3], [23, 3]]);
    storage.set(BARN_TOKENS, 0x89).set(ENTRY_TOKENS, 0x89);
    storage.set(PUZZLE_TOKEN_STATE, 2);
    // The model of Hamm's is hidden, the token byte and its copy of the level's entry
    // lose that bit alone, and the token is out with its own shape.
    let back = |tokens: u8| {
        [
            (hamm + 140, number(3)),
            (0x0052_F0DE, vec![tokens]),
            (0x0083_0CA8, number(tokens.into())),
            (puzzle + 112, number(208)),
            (0x0083_0D00, number(1)),
            (0x0083_0D08, number(0)),
            (0x0055_4A30, number(-4307)),
            (puzzle + 140, number(2)),
        ]
    };
    assert_eq!(storage.ranges(), setup(0, &back(0x81)));
    // A token sequence that is under way gets the same write: the attempt starts over.
    storage.set(TOKEN_SEQUENCE, 9);
    assert_eq!(storage.ranges(), setup(0, &back(0x81)));
    // With that bit alone, the byte and the copy become those of a passed level.
    storage.set(BARN_TOKENS, 0x08).set(ENTRY_TOKENS, 0x08);
    assert_eq!(storage.ranges(), setup(0, &back(0x80)));
    // With a copy of 0, that of a level that was not passed at its entry, the byte is 0
    // again and the copy is not written.
    storage.set(ENTRY_TOKENS, 0);
    let mut unpassed = back(0).to_vec();
    unpassed.retain(|(address, _)| *address != 0x0083_0CA8);
    assert_eq!(storage.ranges(), setup(0, &unpassed));

    // Refused where a teleport is, and for a ghost.
    assert_eq!(storage.transition(1).refused(), ENDING);
    storage.transition(0).level.as_mut().unwrap().buzz.health = -1;
    let ghost = "Buzz's health is below 0: switch Ghost off or give him Health first";
    assert_eq!(storage.refused(), ghost);
    // Coins that are frozen at 50 refuse the setup without coins alone.
    let mut window = Window::new();
    (window.game, window.level) = (storage.game, Ok(Level { file: 7, ..level() }));
    window.memory.frozen.insert(0x0052_F39E, vec![50, 0]);
    let frozen = Err("Coins is frozen at another value".to_owned());
    assert_eq!(window.requests("atb-text-storage", true), frozen);
    assert!(window.requests("atb-text-storage-coins", true).is_ok());
}

/// Where the US executable has the bits of the powerups.
const UNLOCKS: u32 = 0x0052_F2D8;

/// Gives the game of a case a platform with a collision mesh of a kind.
fn platform(case: &mut Case, platform: u32, mesh: i64, kind: i64) {
    let number = format!("Toy2::Platform::g_platformDescriptors[{platform}].meshInstanceId");
    let kind_of = format!("Toy2::Collision::g_collisionMeshInstances[{mesh}].typeFlags");
    case.set(&number, mesh).set(&kind_of, kind);
}

/// A pickup that is out, in an entry of the pickup table, with its link and its flags.
fn pickup(index: usize, link: u8, flags: u8) -> world::Pickup {
    world::Pickup {
        index,
        kind: world::Kind::Unknown,
        position: Some([0; 3]),
        radius: flags & 0x7F,
        link,
        flags,
    }
}

/// The one write of a cheat.
fn write(ranges: Vec<(u32, Vec<u8>)>) -> Request {
    Request::Write {
        ranges,
        freeze: false,
    }
}

/// The Cosmic Shield of Andy's House, with its entry of the unlock table as the US
/// executable has it: unlocked in the level that is played, and locked again.
#[test]
fn powerups_change_the_level_that_is_played() {
    let mut shield = Case::function("all-power-ups");
    // An entry of another level, the level's, and one behind the table's end. The level's: the
    // box at link 25, the model at link 49 with the drawn pickup 71, and platform 10 with mesh 57.
    let table = [2, 26, 50, 9, 1, 25, 49, 10, 0xFF, 0, 0, 0, 1, 26, 50, 9];
    shield.game.write(0x0050_3A44, &table);
    let [case, model, ..] = models(&mut shield.game, [25, 49, 26, 50]);
    platform(&mut shield, 9, 56, 8);
    platform(&mut shield, 10, 57, 8);
    let pickups = [pickup(70, 50, 0), pickup(71, 49, 0x80)];
    shield.level.as_mut().unwrap().pickups.extend(pickups);
    // Unlocked: the box hidden, the link of the model at twice its scale with the matrix
    // and the bounds centre of its part, the mesh off, and the pickup with the radius 31.
    let (scale, mesh, flags) = (LINKS + 49 * 116 + 36, 0x0072_A168, 0x0055_4B39);
    let unlocked = vec![
        (UNLOCKS, vec![0x1F, 0]),
        (case + 140, number(3)),
        (scale, floats(&[2.0; 3])),
        (model + 48, floats(&ROWS.map(|value| 2.0 * value))),
        (model + 116, floats(&[0.0; 3])),
        (mesh, vec![0, 0]),
        (flags, vec![0x9F]),
    ];
    assert_eq!(shield.ranges(), Ok(unlocked.clone()));
    // The game has the write: the level fits the bits, which alone are written again.
    shield.game.request(&write(unlocked)).unwrap();
    shield.level.as_mut().unwrap().pickups[8].flags = 0x9F;
    assert_eq!(shield.ranges(), Ok(vec![(UNLOCKS, vec![0x1F, 0])]));
    // Locked again: every place as it was, and the pickup still drawn.
    shield.cheat = find("no-power-ups").unwrap();
    let locked = vec![
        (UNLOCKS, vec![0, 0]),
        (case + 140, number(2)),
        (scale, floats(&[1.0; 3])),
        (model + 48, floats(&ROWS)),
        (model + 116, floats(&[0.0; 3])),
        (mesh, vec![8, 0]),
        (flags, vec![0x80]),
    ];
    assert_eq!(shield.ranges(), Ok(locked.clone()));
    // The game brings a collected pickup back itself: its model is left alone.
    shield.level.as_mut().unwrap().pickups[8].position = None;
    let rest = [&locked[..2], &locked[5..]].concat();
    assert_eq!(shield.ranges(), Ok(rest));
}

/// What an entry lacks is left out: the box, the model, the collision mesh or the pickup.
#[test]
fn powerups_leave_out_what_an_entry_lacks() {
    let mut disk = Case::function("all-power-ups");
    // A Disk Launcher entry: its box beyond the scene's 120 links, its platform with the mesh 0,
    // which is none, and its model hidden and without a pickup. The other bits of the value stay.
    let (table, mesh_of) = (0x0050_3AA4, 0x0072_8720 + 9 * 52 + 48);
    disk.game.write(table, &[1, 120, 49, 9, 0xFF]);
    let [model, case] = models(&mut disk.game, [49, 26]);
    let part_of = |link: u32| LINKS + link * 116 + 48;
    disk.game.write(part_of(120), &number(case as i32));
    disk.game.write(model + 140, &number(3));
    platform(&mut disk, 9, 0, 8);
    disk.set(POWER_UPS, 0xE000);
    let shown = vec![(UNLOCKS, vec![0x1F, 0xE0]), (model + 140, number(2))];
    assert_eq!(disk.ranges(), Ok(shown.clone()));
    // A box without a part, and a mesh beyond the game's 300.
    disk.game.write(table, &[1, 27, 49, 9, 0xFF]);
    for mesh in [-1_i16, 300] {
        disk.game.write(mesh_of, &mesh.to_le_bytes());
        assert_eq!(disk.ranges(), Ok(shown.clone()), "{mesh}");
    }
    // With a box, the last mesh and a pickup, the entry has every step. The Disk Launcher
    // has one scale: of its model the flags alone are written.
    disk.game.write(table, &[1, 26, 49, 9, 0xFF]);
    platform(&mut disk, 9, 299, 8);
    disk.level.as_mut().unwrap().pickups.push(pickup(20, 49, 0));
    let mut whole = vec![
        shown[0].clone(),
        (case + 140, number(3)),
        shown[1].clone(),
        (0x0072_D290, vec![0, 0]),
        (0x0055_4809, vec![0x1F]),
    ];
    assert_eq!(disk.ranges(), Ok(whole.clone()));
    // A model without a part is left out too.
    disk.game.write(part_of(49), &number(0));
    whole.remove(2);
    assert_eq!(disk.ranges(), Ok(whole));
}

/// Each toggle has the unlock table of its powerup, and the button of all five has the
/// tables in the order of the bits.
#[test]
fn each_powerup_has_its_unlock_table() {
    let tables = [
        ("unlock-cosmic-shield", 0x0050_3A44),
        ("unlock-rocket-boots", 0x0050_3A54),
        ("unlock-disk-launcher", 0x0050_3AA4),
        ("unlock-hover-boots", 0x0050_3AB8),
        ("unlock-grappling-hook", 0x0050_3AC8),
    ];
    // An entry of the level in each table, with a box alone.
    let entries = |case: &mut Case| {
        for ((_, table), link) in tables.into_iter().zip(20..) {
            case.game.write(table, &[1, link, 0, 0, 0xFF]);
        }
        models(&mut case.game, [20, 21, 22, 23, 24]).map(|case| (case + 140, number(3)))
    };
    for (bit, (name, _)) in tables.into_iter().enumerate() {
        let mut toggle = Case::new(name);
        let hidden = entries(&mut toggle);
        let on = vec![(UNLOCKS, vec![1 << bit, 0]), hidden[bit].clone()];
        assert_eq!(toggle.requests(true), Ok(vec![write(on)]), "{name}");
    }
    let mut all = Case::function("all-power-ups");
    let hidden = entries(&mut all);
    let ranges = [&[(UNLOCKS, vec![0x1F, 0])], &hidden[..]].concat();
    assert_eq!(all.ranges(), Ok(ranges));
}

/// The pack of the Grappling Hook has three quarters of its scale while the powerup is
/// locked: its toggle in Alleys and Gullies, on and off.
#[test]
fn a_locked_grappling_hook_is_smaller() {
    let mut hook = Case::new("unlock-grappling-hook");
    hook.in_level(5).set(POWER_UPS, 0x03);
    hook.game.write(0x0050_3AC8, &[5, 38, 81, 25, 0xFF]);
    let [case, model] = models(&mut hook.game, [38, 81]);
    platform(&mut hook, 25, 35, 8);
    hook.level.as_mut().unwrap().pickups.push(pickup(78, 81, 0));
    // The pack as the level's start has it: the link at 0.75 times the scale of the part.
    // The fourth column of a matrix is no part of the scale: a number there stays.
    let (scale, small) = (LINKS + 81 * 116 + 36, [0.75, 0.0, -1.5, 7.0]);
    let start = vec![
        (scale, floats(&[0.75; 3])),
        (model + 48, floats(&[small, small, small].concat())),
        (model + 116, floats(&[3.0, -6.0, 0.75])),
    ];
    hook.game.request(&write(start.clone())).unwrap();
    // On: the other powerups stay as they are, and the pack has its whole scale.
    let (whole, mesh, flags) = ([1.0, 0.0, -2.0, 7.0], 0x0072_9CF0, 0x0055_4BA9);
    let on = vec![
        (UNLOCKS, vec![0x13, 0]),
        (case + 140, number(3)),
        (scale, floats(&[1.0; 3])),
        (model + 48, floats(&[whole, whole, whole].concat())),
        (model + 116, floats(&[4.0, -8.0, 1.0])),
        (mesh, vec![0, 0]),
        (flags, vec![0x1F]),
    ];
    assert_eq!(hook.requests(true), Ok(vec![write(on.clone())]));
    // Off again, from what on has written.
    hook.game.request(&write(on)).unwrap();
    hook.level.as_mut().unwrap().pickups[7].flags = 0x1F;
    let off = [
        vec![(UNLOCKS, vec![0x03, 0]), (case + 140, number(2))],
        start,
        vec![(mesh, vec![8, 0]), (flags, vec![0])],
    ];
    assert_eq!(hook.requests(false), Ok(vec![write(off.concat())]));
}

/// Two entries of Tarmac Trouble, whose box, model and mesh are at three places: each entry
/// gets its own three, and a level that does not fit the bits is put right.
#[test]
fn powerups_take_every_entry_of_the_level() {
    let mut boots = Case::new("unlock-rocket-boots");
    boots.in_level(14);
    let table = [14, 73, 99, 5, 14, 75, 98, 10, 0xFF];
    boots.game.write(0x0050_3A54, &table);
    let [first, _, second, _] = models(&mut boots.game, [73, 99, 75, 98]);
    platform(&mut boots, 5, 13, 8);
    platform(&mut boots, 10, 18, 8);
    let pickups = [pickup(53, 99, 0), pickup(52, 98, 0)];
    boots.level.as_mut().unwrap().pickups.extend(pickups);
    // The Rocket Boots have one scale: no model is written.
    let entries = [
        (first + 140, number(3)),
        (0x0072_9878, vec![0, 0]),
        (0x0055_4A19, vec![0x1F]),
        (second + 140, number(3)),
        (0x0072_997C, vec![0, 0]),
        (0x0055_4A09, vec![0x1F]),
    ];
    let on = [&[(UNLOCKS, vec![0x02, 0])], &entries[..]].concat();
    assert_eq!(boots.requests(true), Ok(vec![write(on)]));
    // The game has the bit, and of the first entry the hidden box and the radius alone: a
    // press of another toggle writes what the level lacks of the Rocket Boots too.
    let held = [&[(UNLOCKS, vec![0x02, 0])], &entries[..1], &entries[2..3]].concat();
    boots.game.request(&write(held)).unwrap();
    boots.level.as_mut().unwrap().pickups[7].flags = 0x1F;
    boots.cheat = find("unlock-cosmic-shield").unwrap();
    let lacking = [&[(UNLOCKS, vec![0x03, 0])], &entries[1..2], &entries[3..]].concat();
    assert_eq!(boots.requests(true), Ok(vec![write(lacking)]));
}

/// Without a played level the bits alone are written. A level that has not started, a
/// level transition and bits that are frozen at another value refuse a powerup.
#[test]
fn powerups_outside_a_played_level() {
    let mut all = Case::function("all-power-ups");
    all.level = Err(NOT_LOADED.into());
    all.set(POWER_UPS, 0x00E2);
    assert_eq!(all.ranges(), Ok(vec![(UNLOCKS, vec![0xFF, 0])]));
    all.cheat = find("no-power-ups").unwrap();
    assert_eq!(all.ranges(), Ok(vec![(UNLOCKS, vec![0xE0, 0])]));
    all.level = Err("The level has not started".into());
    assert_eq!(all.refused(), "The level has not started");
    let mut none = Case::function("no-power-ups");
    assert_eq!(none.transition(2).refused(), ENDING);
    let mut toggle = Case::new("unlock-hover-boots");
    assert_eq!(toggle.transition(5).requests(true), Err(ENDING.into()));

    // The bits are frozen with every powerup, as a values panel freezes them.
    let mut window = Window::new();
    window.game.bytes.insert(UNLOCKS, 0x1F);
    window.memory.frozen.insert(UNLOCKS, vec![0x1F, 0]);
    let frozen = Err("Unlocked powerups is frozen at another value".to_owned());
    assert_eq!(window.requests("no-power-ups", true), frozen);
    assert_eq!(window.requests("unlock-rocket-boots", false), frozen);
    // The button that writes the frozen bits applies.
    let all = vec![write(vec![(UNLOCKS, vec![0x1F, 0])])];
    assert_eq!(window.requests("all-power-ups", true), Ok(all));
}

/// `Full save` and `Empty save` write the tokens and the movies, and the powerups as the
/// buttons of the powerups do: with the level that is played, and alone without one.
#[test]
fn the_saves_change_the_level_that_is_played() {
    let (tokens, movies) = (0x0052_F0D8, 0x0052_F0E8);
    let mut save = Case::function("full-save");
    // A Cosmic Shield entry of the level with a box alone.
    save.game.write(0x0050_3A44, &[1, 25, 0, 0, 0xFF]);
    let [case] = models(&mut save.game, [25]);
    let full = vec![
        (tokens, [0x1F, 0x1F, 0x80].repeat(5)),
        (movies, vec![1; 18]),
        (UNLOCKS, vec![0x1F, 0]),
        (case + 140, number(3)),
    ];
    assert_eq!(save.ranges(), Ok(full.clone()));
    // Empty save, from what Full save has written: the box is shown again.
    save.game.request(&write(full)).unwrap();
    save.cheat = find("empty-save").unwrap();
    let empty = vec![
        (tokens, vec![0; 15]),
        (movies, vec![0; 18]),
        (UNLOCKS, vec![0, 0]),
        (case + 140, number(2)),
    ];
    assert_eq!(save.ranges(), Ok(empty.clone()));
    // A level transition refuses a save as it refuses a powerup. Without a level the save
    // data alone is written.
    assert_eq!(save.transition(2).refused(), ENDING);
    save.level = Err(NOT_LOADED.into());
    assert_eq!(save.ranges(), Ok(empty[..3].to_vec()));

    // A place that is frozen at another value refuses a save: the bits of all five powerups
    // refuse Empty save, and the bytes of no movie refuse Full save.
    let mut window = Window::new();
    window.memory.frozen.insert(UNLOCKS, vec![0x1F, 0]);
    window.memory.frozen.insert(movies, vec![0; 18]);
    let mut refused = |name| window.requests(name, true).unwrap_err();
    let frozen = |place: &str| format!("{place} is frozen at another value");
    assert_eq!(refused("empty-save"), frozen("Unlocked powerups"));
    assert_eq!(refused("full-save"), frozen(MOVIES));
}

/// The toggle of a powerup shows a state of the game: it is on while the game has the bit
/// of the powerup, a press switches that bit, and `Reset settings` leaves it alone.
#[test]
fn the_toggles_of_the_powerups_follow_the_game() {
    let mut window = Window::new();
    // The game has the Rocket Boots and the Grappling Hook.
    window.game.bytes.insert(UNLOCKS, 0x12);
    let on = |window: &Window| {
        let on = of(Kind::Powerups).map(|cheat| window.on(cheat.name));
        Vec::from_iter(on)
    };
    // Nothing is read yet. The two buttons are never on.
    assert_eq!(on(&window), [false; 7]);
    window.read();
    assert_eq!(on(&window), [false, false, false, true, false, false, true]);
    window.press(&["unlock-rocket-boots"]);
    window.press(&["unlock-cosmic-shield"]);
    let bits = |bits: u8| write(vec![(UNLOCKS, vec![bits, 0])]);
    assert_eq!(window.game.sent, [bits(0x10), bits(0x11)]);
    assert_eq!(on(&window), [false, false, true, false, false, false, true]);
    // Two presses of one frame: the second waits for the read behind the write of the
    // first, and builds on its bits.
    window.press(&["unlock-disk-launcher", "unlock-hover-boots"]);
    assert_eq!(window.game.sent[2..], [bits(0x15), bits(0x1D)]);
    // `Reset settings` switches off what the app keeps up, which no powerup is.
    window.frame(|shared| super::off(shared, 0));
    assert_eq!(window.game.sent.len(), 4);

    // The command takes `on` or `off` for a toggle, and the list has it as one.
    let (hook, off) = ("unlock-grappling-hook", ["off".to_owned()]);
    let game = &mut window.game;
    assert!(act(game, &US, Memory::default(), hook, &off).is_ok());
    assert_eq!(game.sent[4], bits(0x0D));
    let failed = act(game, &US, Memory::default(), "unlock-hover-boots", &[]);
    let toggle = "unlock-hover-boots is a toggle: on or off";
    assert_eq!(failed.unwrap_err().to_string(), toggle);
    let line = "unlock-hover-boots\ttoggle\tHover Boots".to_owned();
    assert!(list().contains(&line));
}

/// A build that lacks a symbol: a cheat that names it is refused with the name where it
/// is used, and the others work.
#[test]
fn a_missing_symbol_refuses_its_cheats() {
    let without = |symbol: &str| {
        let mut symbols = symbol_tables()[0].symbols.clone();
        symbols.remove(symbol).unwrap();
        Model::new(&symbols)
    };
    // The function of a button, the frozen values of a toggle, and the calls of the
    // shadow boxes.
    let lacking = [
        ("rocket-boots", "Toy2::g_rocketBootsPickup"),
        ("infinite-rocket-boots", "Toy2::g_rocketBootsPickup"),
        ("hud", "Toy2::g_hudWidgetTimers"),
        ("shadow-boxes", "Toy2::Collision::SweepVertex"),
    ];
    for (name, symbol) in lacking {
        let mut case = Case::new(name);
        case.model = Some(without(symbol));
        let missing = format!("no symbol {symbol}");
        assert_eq!(case.requests(true), Err(missing), "{name}");
    }
    // The command fails with the name and writes nothing, and another cheat works.
    let (model, mut game) = (without("Toy2::g_playerUnlocks"), zeroed());
    let failed = act(&mut game, &model, Memory::default(), "all-power-ups", &[]).unwrap_err();
    let missing = "no symbol Toy2::g_playerUnlocks";
    assert_eq!((failed.to_string().as_str(), game.sent.len()), (missing, 0));
    let lines = act(&mut game, &model, Memory::default(), "75-tokens", &[]).unwrap();
    assert_eq!(
        lines,
        ["synced=true", "hooked=true", "updates=1", "mode=run"]
    );
    assert_eq!(game.sent, [write(vec![(0x0052_F0D8, vec![0x1F; 15])])]);
}

#[test]
fn words_of_the_command() {
    let mut game = zeroed();
    let mut failed = |line: &str| {
        let words = Vec::from_iter(line.split(' ').map(String::from));
        let failed = act(&mut game, &US, Memory::default(), &words[0], &words[1..]).unwrap_err();
        failed.to_string()
    };
    assert_eq!(failed("fly"), "fly is a toggle: on or off");
    assert_eq!(failed("fly up"), "fly is a toggle: on or off");
    assert_eq!(failed("no-walls"), "no-walls is a toggle: on or off");
    let toggle = "shadow-boxes is a toggle: on [CLEARANCE [hide or all [buffer]]] or off";
    assert_eq!(failed("shadow-boxes"), toggle);
    assert_eq!(failed("shadow-boxes off 2000"), toggle);
    assert_eq!(failed("shadow-boxes on hide"), NO_CLEARANCE);
    assert_eq!(failed("shadow-boxes on all"), NO_CLEARANCE);
    assert_eq!(failed("shadow-boxes on 4096 show"), toggle);
    assert_eq!(failed("shadow-boxes on 4096 hide all"), toggle);
    assert_eq!(failed("shadow-boxes on 4096 buffer"), toggle);
    assert_eq!(failed("shadow-boxes on 4096 hide buffer all"), toggle);
    assert_eq!(failed("shadow-boxes on x all buffer"), NO_CLEARANCE);
    assert_eq!(failed("shadow-boxes on 4294967296"), NO_CLEARANCE);
    assert_eq!(failed("shadow-boxes on -1"), NO_CLEARANCE);
    assert_eq!(failed("teleport 1 2 x"), "bad number: x");
    assert_eq!(failed("fli on"), "fli: no such cheat");
    // No level is played in this game.
    assert_eq!(failed("fly on"), "No level is loaded");
    assert_eq!(failed("teleport 1 2 3"), "No level is loaded");
    assert!(game.sent.is_empty());
    // Off needs no level.
    let off = ["off".to_owned()];
    assert!(act(&mut game, &US, Memory::default(), "fly", &off).is_ok());
    assert_eq!(
        game.sent,
        [Request::Unfreeze {
            address: 0x0052_F38C
        }]
    );
    // A toggle on the code takes its places out of the patch that the game has for
    // the connection, and leaves the others in it.
    let places = code();
    let mut memory = Memory::default();
    memory.patch = places.to_vec();
    assert!(act(&mut game, &US, memory, "no-walls", &off).is_ok());
    let floors = places[2..].to_vec();
    assert_eq!(game.sent[1], Request::Patch { places: floors });
    // The shadow boxes take a clearance behind `on`, any that the request holds, and
    // 3,300 units without one. They leave out the corners that Buzz cannot use, also
    // with `hide` behind the clearance, and have every corner with `all` there. They
    // let go of Jump after a hit with `buffer` behind either, and not without it.
    // Those that the game marks for the connection get the settings of the command.
    let lines = [
        "on",
        "on 20000",
        "on 4096 all",
        "on 0 hide",
        "on 4294967295 all",
        "on 3300 hide buffer",
        "on 0 all buffer",
    ];
    for line in lines {
        let words = Vec::from_iter(line.split(' ').map(String::from));
        let mut memory = Memory::default();
        memory.shadow_boxes = Some((300, true, true));
        let done = act(&mut game, &US, memory, "shadow-boxes", &words);
        assert!(done.is_ok(), "{line}");
    }
    let sent = [
        (3300, true, false),
        (20_000, true, false),
        (4096, false, false),
        (0, true, false),
        (u32::MAX, false, false),
        (3300, true, true),
        (0, false, true),
    ];
    let sent = sent.map(|(clearance, hide, buffer_jump)| {
        Request::ShadowBoxes(shadow_boxes::request(&US, clearance, hide, buffer_jump).ok())
    });
    assert_eq!(game.sent[2..], sent);

    // A toggle of the collision view takes `hide` behind `on`, for volumes in the
    // place of the game's own picture of their things. The level has no option.
    let mut game = zeroed();
    let mut failed = |line: &str| {
        let words = Vec::from_iter(line.split(' ').map(String::from));
        let failed = act(&mut game, &US, Memory::default(), &words[0], &words[1..]);
        failed.unwrap_err().to_string()
    };
    let toggle = "collision-actors is a toggle: on [hide] or off";
    assert_eq!(failed("collision-actors"), toggle);
    assert_eq!(failed("collision-actors hide"), toggle);
    assert_eq!(failed("collision-actors off hide"), toggle);
    assert_eq!(failed("collision-actors on keep"), toggle);
    assert_eq!(failed("collision-actors on hide hide"), toggle);
    assert_eq!(
        failed("collision-view hide"),
        "collision-view is a toggle: on [hide] or off"
    );
    let toggle = "collision-level is a toggle: on or off";
    assert_eq!(failed("collision-level"), toggle);
    assert_eq!(failed("collision-level on hide"), toggle);
    let other = "the code at Toy2::RenderGame + 0x30B is not the game's own";
    assert_eq!(failed("collision-view on"), other);
    // The parts of a toggle that goes on get the option of the command, and the
    // others stay as the game draws them for the connection, also with `off`.
    own_calls(&mut game, &collision_view::calls());
    let level = [InPlace, Off, Off, Off, Off, Off];
    let lines = [
        (None, "collision-level on"),
        (Some(level), "collision-buzz on hide"),
        (
            Some([InPlace, Off, InPlace, Off, Off, Off]),
            "collision-view on",
        ),
        (
            Some([InPlace, Over, Off, Off, Off, Off]),
            "collision-view on hide",
        ),
        (
            Some([InPlace, Over, InPlace, Over, InPlace, Off]),
            "collision-actors off",
        ),
        (
            Some([InPlace, Off, InPlace, Off, Over, Off]),
            "collision-particles on hide",
        ),
        (Some(level), "collision-scenery on"),
        (
            Some([Off, Off, Off, Off, Off, Over]),
            "collision-scenery on hide",
        ),
        (
            Some([InPlace, Off, Over, Over, Off, Over]),
            "collision-view off",
        ),
    ];
    for (drawn, line) in lines {
        let words = Vec::from_iter(line.split(' ').map(String::from));
        let mut memory = Memory::default();
        memory.collision_view = drawn;
        let done = act(&mut game, &US, memory, &words[0], &words[1..]);
        assert!(done.is_ok(), "{line}");
    }
    let sent = [
        view(level),
        view([InPlace, Off, InPlace, Off, Off, Off]),
        view([InPlace, Over, Over, Over, Over, Over]),
        view([InPlace; 6]),
        view([InPlace, Off, InPlace, Over, InPlace, Off]),
        view([InPlace, Off, InPlace, Off, InPlace, Off]),
        view([InPlace, Off, Off, Off, Off, Over]),
        view([Off, Off, Off, Off, Off, InPlace]),
        Ok(vec![Request::CollisionView(None)]),
    ];
    assert_eq!(game.sent, sent.map(|sent| sent.unwrap().remove(0)));
}

#[test]
fn saved_positions() {
    let mut saved = Positions::default();
    saved.save([1, 2, 3], false);
    saved.save([4, 5, 6], false);
    assert_eq!((&saved.places, saved.selected), (&vec![[4, 5, 6]], 0));
    saved.save([7, 8, 9], true);
    saved.selected = 0;
    saved.save([1, 1, 1], false);
    assert_eq!(saved.places, [[1, 1, 1], [7, 8, 9]]);
    saved.save([2, 2, 2], true);
    assert_eq!((saved.places.len(), saved.selected), (3, 2));
}

/// A cheat in the window: the frame's read has its bytes one frame after they were
/// asked for, and the top bar gets the line of a cheat that does not apply.
#[test]
fn runs_in_the_window() {
    let mut window = Window::new();
    window.level = Ok(level());
    // Nothing is read yet: the cheats are named again for the next frame.
    let names = ["token-text", "teleport", "save-position"];
    window.run.extend(names.map(String::from));
    assert_eq!(window.frame(run), [Ok(()), Ok(()), Ok(())]);
    assert_eq!(window.run, names);
    // The status is there, and the token sequence was asked for in this frame.
    let no_position = Err("Teleport: no saved position".to_owned());
    assert_eq!(window.frame(run), [Ok(()), no_position, Ok(())]);
    assert_eq!(window.run, ["token-text"]);
    let saved = &window.kept.cheats.positions[&1];
    assert_eq!(
        (&saved.places, saved.selected),
        (&vec![[6400, -3200, 9600]], 0)
    );
    window.run.push("teleport".into());
    assert_eq!(window.frame(run), [Ok(()), Ok(())]);
    assert!(window.run.is_empty());
    let [
        Request::Write { ranges: text, .. },
        Request::Write {
            ranges: teleport, ..
        },
    ] = &window.game.sent[..]
    else {
        panic!("{:?}", window.game.sent);
    };
    assert_eq!((text.len(), teleport.len()), (1, 4));
    assert_eq!(
        teleport[0].1,
        [6400_i32, -3456, 9600].map(i32::to_le_bytes).concat()
    );
}
