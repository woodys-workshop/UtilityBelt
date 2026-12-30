//! The cheats: built-in actions under a name, the Cheats panel with the saved positions, the
//! Practice panel and the Collision panel.
//!
//! A cheat is an entry of the table `CHEATS`: a button that writes values once, or a toggle
//! that freezes values, patches the game's code, marks the shadow boxes, draws a part of
//! the collision view or has a powerup unlocked while it is on.
//! `Cheat::requests` has the rules of when a cheat applies, for the panel, the hotkeys and
//! the `cheat` command alike.

use std::collections::{BTreeMap, BTreeSet};
use std::io::{self, Write};
use std::ops::RangeInclusive;

use belt_protocol::{Part, Reply, Request};
use serde::{Deserialize, Serialize};

use crate::actions::{self, NO_HOOK, Ranges, playing};
use crate::cli::{self, status_lines};
use crate::collision_view::{self, View};
use crate::hotkeys;
use crate::link::{Link, failure};
use crate::memory::Memory;
use crate::model::{Model, integer};
use crate::scene::bits;
use crate::shadow_boxes;
use crate::shell::Shared;
use crate::world::{self, Fields, LEVELS, Level, NOT_LOADED, READING, World};

use self::Value::{Address, Bytes, Number};

mod panel;
#[cfg(test)]
mod tests;

pub use panel::{collision, practice, to_void_button, ui};

// The places that the cheats name, under the labels that the values have in the panels.
const HEALTH: &str = "Toy2::g_buzzActor.health";
const LIVES: &str = "Toy2::g_buzzActor.lives";
const COINS: &str = "Toy2::g_buzzActor.coinsCollected";
const INVINCIBILITY_TIMER: &str = "Toy2::g_buzzActor.stunTimer";
const SHIELD_TIMER: &str = "Toy2::g_buzzActor.inhibitMovementTimer";
const JUMP_STATE: &str = "Toy2::g_buzzActor.jumpState";
const COLLECTIBLES: &str = "Toy2::g_collectionCount";
const DISKS: &str = "Toy2::g_discLauncherTimer";
const HOOKS: &str = "Toy2::g_grappleTimer";
const GREEN_LASER: &str = "Toy2::Buzz::g_greenGunCharge";
const LASER_CHARGE: &str = "Toy2::Buzz::g_fireHoldTimer";
const HOVER_TIMER: &str = "Toy2::g_gravityBootsDuration";
const ROCKET_TIMER: &str = "Toy2::g_rocketBootsDuration";
const ROCKET_PICKUP: &str = "Toy2::g_rocketBootsPickup";
const CHALLENGE_PHASE: &str = "Toy2::g_challengeState";
const CHALLENGE_COUNTER: &str = "Toy2::g_challengeCounter";
const CHALLENGE_COLLECTIBLES: &str = "Toy2::g_challengeCollectionCount";
const HUD_LIVES: &str = "Toy2::g_hudWidgetTimers[0]";
const HUD_HEALTH: &str = "Toy2::g_hudWidgetTimers[1]";
const HUD_COINS: &str = "Toy2::g_hudWidgetTimers[2]";
const HUD_SPIN: &str = "Toy2::g_hudWidgetTimers[3]";
const HUD_WEAPON: &str = "Toy2::g_hudWidgetTimers[4]";
const POWER_UPS: &str = "Toy2::g_playerUnlocks";
/// The first of the 15 token bytes, one for each level file, and of the 18 movie bytes.
const TOKENS: &str = "SaveManager::g_save0Data.tokens[1]";
const MOVIES: &str = "SaveManager::g_save0Data.moviesUnlocked[1]";
const ENTRY_TOKENS: &str = "SaveManager::g_curLevelTokenData";
const TOKEN_SEQUENCE: &str = "Toy2::g_tokenCollectState";
const DIALOGUE_STATE: &str = "Renderer::g_enableCinematicBars";
const TRANSITION: &str = "Toy2::g_levelTransition";
const TRANSITION_TIMER: &str = "Toy2::g_levelTransitionTimer";
const LEVEL_INDEX: &str = "Toy2::g_levelIndex";
const LIGHTS: &str = "Toy2::TarmacTrouble::g_puzzleLights";
const LIGHTS_APPROACHED: &str = "Toy2::TarmacTrouble::g_puzzleApproached";
const LIGHTS_TRIES: &str = "Toy2::TarmacTrouble::g_unk52FF70";
const PAINT: &str = "Toy2::ConstructionYard::g_mixedColorFlags";
// The level's state of each boss fight that `defeat-boss` knows.
const TIN_ROBOT_FIGHT: &str = "Toy2::AndysHouse::g_inTinRobotFight";
const DINOSAUR_FIGHT: &str = "Toy2::AlsToyBarn::g_bossState";
const GUNSLINGER_FIGHT: &str = "Toy2::AlsPenthouse::g_bossState";
const PROSPECTOR_FIGHT: &str = "Toy2::AirportInfiltration::g_bossState";
const BLACKSMITH_FIGHT: &str = "Toy2::TarmacTrouble::g_bossState";
const BIPLANE_FIGHT: &str = "Toy2::SlimeTime::g_slimeManState";
const ZURG_FIGHT: &str = "Toy2::EvilEmperorZurg::g_bossState";
/// The game's pointer to the scene of the level.
const SCENE: &str = "NGNLoader::g_ngnImage";
/// The token byte of Al's Toy Barn. Then Hamm's token and the token on the cabinets,
/// slots 0 and 3 of the game's token table and pickups 54 and 55 of the level's table:
/// of each the state and the timer of the slot and the Y of the pickup.
const BARN_TOKENS: &str = "SaveManager::g_save0Data.tokens[7]";
const HAMM_TOKEN_STATE: &str = "Toy2::Collectables::g_pickupSlots[0].state";
const HAMM_TOKEN_TIMER: &str = "Toy2::Collectables::g_pickupSlots[0].collectTimer";
const HAMM_TOKEN_Y: &str = "Toy2::Collectables::g_pickupTable.data[54].pos.y";
const PUZZLE_TOKEN_STATE: &str = "Toy2::Collectables::g_pickupSlots[3].state";
const PUZZLE_TOKEN_TIMER: &str = "Toy2::Collectables::g_pickupSlots[3].collectTimer";
const PUZZLE_TOKEN_Y: &str = "Toy2::Collectables::g_pickupTable.data[55].pos.y";
/// The game's platforms, each with the number of its collision mesh, its collision meshes,
/// and the entries of its pickup table.
const PLATFORMS: &str = "Toy2::Platform::g_platformDescriptors";
const MESHES: &str = "Toy2::Collision::g_collisionMeshInstances";
const PICKUPS: &str = "Toy2::Collectables::g_pickupTable.data";
/// The unlock tables of the five powerups in the order of their bits, each with the factor
/// of the authored scale that its pickup's model has while it is locked and while unlocked.
const UNLOCK_TABLES: [(&str, f32, f32); 5] = [
    ("Toy2::Gadget::g_shieldUnlockTable", 1.0, 2.0),
    ("Toy2::Gadget::g_rocketUnlockTable", 1.0, 1.0),
    ("Toy2::Gadget::g_discUnlockTable", 1.0, 1.0),
    ("Toy2::Gadget::g_hoverUnlockTable", 1.0, 1.0),
    ("Toy2::Gadget::g_grappleUnlockTable", 0.75, 1.0),
];
/// The bits of the five powerups, the radius that the game gives the pickup of an unlocked
/// one, and the kind of the collision mesh of a platform: a mesh of the kind 0 stops nothing.
const ALL_POWERUPS: u8 = 0x1F;
const UNLOCKED_RADIUS: u8 = 31;
const PLATFORM_MESH: i16 = 8;

/// The game ends the Rocket Boots through its pointer to the pair that Buzz collected: it
/// scales the model of the pair's link and writes the pair's height there. Where no pair
/// was collected the pointer is 0, and the game faults. The cheats then give the game the
/// last entry of the pickup table, which no level uses, with a link that no scene has.
const SPARE: &str = "Toy2::Collectables::g_pickupTable.data[111]";
const SPARE_LINK: (&str, Value) = (
    "Toy2::Collectables::g_pickupTable.data[111].props.linkId",
    Number(255),
);
const SPARE_PAIR: (&str, Value) = (ROCKET_PICKUP, Address(SPARE));
/// The token byte of a level that is passed without a token, and of one with its five.
const PASSED: u8 = 0x80;
const FIVE_TOKENS: u8 = 0x1F;
/// The bit of a token byte for the token that lies in its level: in Al's Toy Barn, the
/// token on the cabinets.
const PUZZLE_TOKEN: u8 = 0x08;
/// The 15 token bytes with the five tokens of each of the ten levels that have tokens: of
/// every three level files the third is a boss level.
const FIFTY_TOKENS: [u8; 15] = [
    0x1F, 0x1F, 0x80, 0x1F, 0x1F, 0x80, 0x1F, 0x1F, 0x80, 0x1F, 0x1F, 0x80, 0x1F, 0x1F, 0x80,
];
/// The level files of four levels that a cheat tells apart.
const ANDYS_HOUSE: i32 = 1;
const CONSTRUCTION_YARD: i32 = 4;
const ALS_TOY_BARN: i32 = 7;
const TARMAC_TROUBLE: i32 = 14;
/// The boss fights that `defeat-boss` knows: the level file, the level's state of the
/// fight, and the values of that state while the fight is under way, which the biplane's
/// is from the level's start.
const FIGHTS: [(i32, &str, RangeInclusive<i64>); 7] = [
    (ANDYS_HOUSE, TIN_ROBOT_FIGHT, 2..=2),
    (6, BIPLANE_FIGHT, 0..=2),
    (7, DINOSAUR_FIGHT, 2..=2),
    (11, GUNSLINGER_FIGHT, 2..=2),
    (12, ZURG_FIGHT, 2..=2),
    (13, PROSPECTOR_FIGHT, 2..=2),
    (TARMAC_TROUBLE, BLACKSMITH_FIGHT, 2..=2),
];
/// How far `nudge-forward` and `nudge-down` move Buzz, in units.
const NUDGE: i32 = 4000;
/// The place of the teleport of the text storage setups, in units: it puts Buzz above
/// Hamm at the Y -77404, where the text storage trainer has him.
const ABOVE_HAMM: [i32; 3] = [62_360, -77_148, 465_777];
/// From the scene file of Al's Toy Barn and the game's token table: the links of Hamm's
/// token, of the token on the cabinets and of the shape that a collected one gets, and
/// that token's own shape and its height in world units.
const HAMM_LINK: u32 = 49;
const PUZZLE_LINK: u32 = 50;
const COLLECTED_LINK: u32 = 68;
const PUZZLE_SHAPE: u32 = 208;
const PUZZLE_HEIGHT: i32 = -4307;
/// The Y that `to-void` gives Buzz, in units: so far below a level that the sum of squares
/// in the game's distance test of a pickup overflows, for most pickups at once. The Void
/// panel sends him to other Ys, the first of a band.
const VOID: i32 = 12_000_000;
/// The cheat of the Void panel, and the toggle of the part `Level` of the collision view,
/// which that panel switches while Buzz is in the void.
const TO_VOID: &str = "to-void";
pub const VIEW_LEVEL: &str = "collision-level";
/// Why `level` goes nowhere without the number of a level.
const NO_NUMBER: &str = "the level is its number in the level select, 1 to 15";
/// Why `shadow-boxes` marks nothing with a clearance that the request cannot hold.
const NO_CLEARANCE: &str = "the clearance is a number from 0 to 4294967295";
/// Why a cheat that needs a health of 0 or more refuses a Buzz whose health is below 0.
const GHOST: &str = "Buzz's health is below 0: switch Ghost off or give him Health first";
/// Why the setups of the text storage write nothing where the scene has no part for the
/// link of a token.
const NO_PART: &str = "the level's scene lacks the link of a token";
/// The kinds that have a tab in the lower part of the Cheats panel, in the order of the tabs.
const TABS: [Kind; 5] = [
    Kind::Give,
    Kind::Infinite,
    Kind::Unlocks,
    Kind::Level,
    Kind::Moves,
];
/// The boxes of the collision view in the Collision panel: the toggle of each part, and the
/// caption of its box.
const VIEW_BOXES: [(&str, &str); 6] = [
    ("collision-level", "Level"),
    ("collision-actors", "Actors"),
    ("collision-buzz", "Buzz"),
    ("collision-pickups", "Pickups"),
    ("collision-particles", "Particles"),
    ("collision-scenery", "Scenery"),
];
/// The toggle of all six parts.
const VIEW_ALL: &str = "collision-view";
const ALL_PARTS: [bool; 6] = [true; 6];
/// The game's answer to the nearest hit of Buzz's sweep, in `Toy2::Collision::ResolveSubstep`:
/// to a wall or a ceiling at + 0x9C3, to a floor at + 0xF1A. Each has the game's own bytes,
/// and those of a cheat, which put Buzz 256 units behind what he hit and return 3: his
/// speed stays, and the caller sweeps the rest of his move.
const WALL_HIT: ([u8; 57], [u8; 57]) = (
    [
        0x8B, 0x8C, 0x24, 0xC0, 0x00, 0x00, 0x00, 0x83, 0xF8, 0x03, 0x7E, 0x33, 0x8B, 0x79, 0x08,
        0x8B, 0x01, 0xD1, 0xFF, 0xD1, 0xF8, 0x89, 0x79, 0x08, 0x66, 0x8B, 0x7C, 0x24, 0x70, 0x89,
        0x01, 0x0F, 0xBF, 0xC7, 0x0F, 0xBF, 0xD3, 0xC1, 0xE0, 0x02, 0xC1, 0xE2, 0x02, 0xC1, 0xF8,
        0x08, 0x66, 0x01, 0x06, 0xC1, 0xFA, 0x08, 0x66, 0x01, 0x56, 0x04, 0x01,
    ],
    // Against the hit's normal in X and Z, and in Y, which grows downward, only upwards,
    // through a ceiling: a push down could take him through the floor that he stands on.
    [
        0x8B, 0x8C, 0x24, 0xBC, 0x00, 0x00, 0x00, // mov ecx, [esp + 0xBC]: his position
        0x0F, 0xBF, 0x44, 0x24, 0x70, // movsx eax, word [esp + 0x70]: the normal's X
        0xC1, 0xF8, 0x06, // sar eax, 6
        0x29, 0x01, // sub [ecx], eax
        0x0F, 0xBF, 0x44, 0x24, 0x74, // movsx eax, word [esp + 0x74]: its Z
        0xC1, 0xF8, 0x06, // sar eax, 6
        0x29, 0x41, 0x08, // sub [ecx + 8], eax
        0x0F, 0xBF, 0x44, 0x24, 0x72, // movsx eax, word [esp + 0x72]: its Y
        0xC1, 0xF8, 0x06, // sar eax, 6
        0x78, 0x03, // js + 3
        0x29, 0x41, 0x04, // sub [ecx + 4], eax
        0x5F, 0x5E, 0x5D, // pop edi, esi, ebp
        0xB8, 0x03, 0x00, 0x00, 0x00, // mov eax, 3
        0x5B, // pop ebx
        0x81, 0xC4, 0xA4, 0x00, 0x00, 0x00, // add esp, 0xA4
        0xC3, // ret
    ],
);
const FLOOR_HIT: ([u8; 30], [u8; 30]) = (
    [
        0x0F, 0xBF, 0x4C, 0x24, 0x70, 0x0F, 0xBF, 0x44, 0x24, 0x10, 0x0F, 0xBF, 0xFB, 0x0F, 0xAF,
        0xC1, 0x0F, 0xBF, 0x8C, 0x24, 0x88, 0x00, 0x00, 0x00, 0x0F, 0xBF, 0xDD, 0x0F, 0xBF, 0xD2,
    ],
    [
        0x8B, 0x8C, 0x24, 0xBC, 0x00, 0x00, 0x00, // mov ecx, [esp + 0xBC]: his position
        0x81, 0x41, 0x04, 0x00, 0x01, 0x00, 0x00, // add dword [ecx + 4], 256: down
        0x5F, 0x5E, 0x5D, // pop edi, esi, ebp
        0xB8, 0x03, 0x00, 0x00, 0x00, // mov eax, 3
        0x5B, // pop ebx
        0x81, 0xC4, 0xA4, 0x00, 0x00, 0x00, // add esp, 0xA4
        0xC3, // ret
    ],
);

/// A cheat: a line of the `cheat` command, a button of the panel and an action for a key.
pub struct Cheat {
    /// The name by which the command, the shell and the hotkeys run it.
    pub name: &'static str,
    pub label: &'static str,
    pub kind: Kind,
    /// What the pointer shows on its button.
    about: &'static str,
    form: Form,
}

/// The kind of a cheat: the part of the Cheats panel that has its button, or the panel that
/// has it, Practice, Collision or Void.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Movement,
    Give,
    Infinite,
    Unlocks,
    /// Its buttons are below those of `Unlocks`, in the same tab.
    Powerups,
    Level,
    Moves,
    Practice,
    Collision,
    Void,
}

impl Kind {
    /// Whether the cheats of the kind need a played level: all but the shadow boxes, the
    /// toggles of the collision view, and the unlocks and the powerups, which write the
    /// save data alone without one. An unlock that needs a level asks for it in its
    /// function.
    fn level(self) -> bool {
        !matches!(self, Kind::Unlocks | Kind::Powerups | Kind::Collision)
    }
}

/// What a cheat writes into a place: a number in the type of the place, bytes as they are,
/// or the address of another place, for a pointer.
#[derive(Clone, Copy)]
enum Value {
    Number(i64),
    Bytes(&'static [u8]),
    Address(&'static str),
}

/// Places with what a cheat writes there.
type Places = &'static [(&'static str, Value)];

/// Places in the game's code: a function, an offset into it, the game's own bytes there,
/// and the bytes of a cheat.
type Code = &'static [(&'static str, u32, &'static [u8], &'static [u8])];

enum Form {
    /// A button: one write of the places with their values.
    Write(Places),
    /// A toggle: the places are frozen at their values while it is on. Switching it off
    /// unfreezes them and then writes the second list.
    Freeze(Places, Places),
    /// A toggle on the game's code: while it is on, the game patches the places of the code
    /// with the cheat's bytes, beside the places of the other such toggles that are on.
    Patch(Code),
    /// A button with a loop, a condition or a value that is read first: the function that
    /// returns the ranges of its write.
    Function(fn(&State<'_>) -> Ranges),
    /// The toggle of a powerup, with its bit: on while the game has the powerup unlocked.
    /// It shows that state of the game and keeps nothing up: a switch is one write.
    Powerup(u8),
    /// A button that writes nothing to the game: the window keeps Buzz's position as a
    /// saved position, and the command prints it.
    Position,
    /// The toggle of the shadow boxes: while it is on, the game marks them in its picture,
    /// and calls of its code go to the agent.
    ShadowBoxes,
    /// A toggle of the collision view, with the parts that it switches: the level, the
    /// actors, Buzz, the pickups, the particles and the scenery. While a part is on, the
    /// game draws it in its picture, and calls of its code go to the agent. The toggle
    /// is on while all its parts are.
    CollisionView([bool; 6]),
}

impl Form {
    /// Whether the cheat is a toggle, which is on or off: every form but those of a button.
    fn toggle(&self) -> bool {
        !matches!(self, Form::Write(_) | Form::Function(..) | Form::Position)
    }
}

/// The cheats, in the order of the panel.
pub const CHEATS: &[Cheat] = &[
    Cheat {
        name: "save-position",
        label: "Save position",
        kind: Kind::Movement,
        about: "Saves where Buzz stands as the selected position of this level, or as its first",
        form: Form::Position,
    },
    Cheat {
        name: "teleport",
        label: "Teleport",
        kind: Kind::Movement,
        about: "Takes Buzz to the selected position",
        form: Form::Function(teleport),
    },
    Cheat {
        name: "nudge-forward",
        label: "Nudge forward",
        kind: Kind::Movement,
        about: "Moves Buzz 4,000 units the way he faces, at his height, also into a wall or \
                through it",
        form: Form::Function(nudge_forward),
    },
    Cheat {
        name: "nudge-down",
        label: "Nudge down",
        kind: Kind::Movement,
        about: "Moves Buzz 4,000 units down, toward the floor, also through it: under a floor \
                he falls to the next one below",
        form: Form::Function(nudge_down),
    },
    Cheat {
        name: "fly",
        label: "Jump to fly",
        kind: Kind::Movement,
        about: "Buzz rises while Jump is held, as with Hold A To Fly of the trainer",
        form: Form::Freeze(&[(JUMP_STATE, Number(2))], &[]),
    },
    Cheat {
        name: "no-walls",
        label: "Noclip [walls]",
        kind: Kind::Movement,
        about: "Noclip for everything but the floors: Buzz walks through walls, doors and the \
                sides of platforms and rises through ceilings, and floors hold him as always. \
                Where a floor ends he falls. Switched off inside a wall he stands there and can \
                walk out",
        // A hit that is no floor's does not stop Buzz. He can then be at the top of a
        // platform that he never hit, whose contact face the level's code faults on: it
        // gets a readable address, where it reads the platform's number for a normal's Y.
        form: Form::Patch(&[
            (
                "Toy2::Collision::ResolveSubstep",
                0x9C3,
                &WALL_HIT.0,
                &WALL_HIT.1,
            ),
            (
                "Toy2::Platform::GetContactFace32",
                0x11,
                &[
                    0x83, 0xC0, 0x20, 0xC3, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90, 0x90,
                ],
                &[
                    0x85, 0xC0, // test eax, eax: the contact face
                    0x74, 0x04, // jz + 4
                    0x83, 0xC0, 0x20, // add eax, 0x20
                    0xC3, // ret
                    0x8D, 0x44, 0x24, 0x02, // lea eax, [esp + 2]
                    0xC3, // ret
                ],
            ),
        ]),
    },
    Cheat {
        name: "no-floors",
        label: "Noclip [floors]",
        kind: Kind::Movement,
        about: "Noclip for the floors alone: Buzz falls through every floor and the top of \
                every platform, and walls and ceilings stop him as always. Switch it off while \
                he falls, and he lands on the next floor below. Below the level he dies, \
                returns and falls again until it is off",
        // A floor that Buzz's sweep hits does not stop him, and the floor query does
        // nothing for a platform below him: no flags, no move onto a rotating one.
        form: Form::Patch(&[
            (
                "Toy2::Collision::ResolveSubstep",
                0xF1A,
                &FLOOR_HIT.0,
                &FLOOR_HIT.1,
            ),
            (
                "Toy2::Buzz::UpdateFloorHeight",
                0x72,
                &[0x0F, 0x85, 0xD4, 0x00, 0x00, 0x00],
                &[0x90, 0xE9],
            ),
        ]),
    },
    Cheat {
        name: "health",
        label: "Health",
        kind: Kind::Give,
        about: "Full health",
        form: Form::Write(&[(HEALTH, Number(14))]),
    },
    Cheat {
        name: "ghost-once",
        label: "Ghost",
        kind: Kind::Give,
        about: "No damage, and Buzz touches no actor: health becomes -1, once. A fall below \
                the level takes him to the void. A battery or Health ends it, where Ghost of \
                Infinite keeps the health at -1",
        form: Form::Write(&[(HEALTH, Number(-1))]),
    },
    Cheat {
        name: "lives",
        label: "Lives",
        kind: Kind::Give,
        about: "9 lives",
        form: Form::Write(&[(LIVES, Number(9))]),
    },
    Cheat {
        name: "coins",
        label: "50 coins",
        kind: Kind::Give,
        about: "50 coins, for which Hamm gives the coin token",
        form: Form::Write(&[(COINS, Number(50))]),
    },
    Cheat {
        name: "collectibles",
        label: "5 collectibles",
        kind: Kind::Give,
        about: "The 5 collectibles count as found: the level's character gives its token for them",
        form: Form::Write(&[(COLLECTIBLES, Number(5))]),
    },
    Cheat {
        name: "disks",
        label: "Disks",
        kind: Kind::Give,
        about: "30 disks for the Disk Launcher",
        form: Form::Write(&[(DISKS, Number(30))]),
    },
    Cheat {
        name: "hooks",
        label: "Hooks",
        kind: Kind::Give,
        about: "10 hooks for the Grappling Hook. Fire uses one where the level has a grapple point",
        form: Form::Write(&[(HOOKS, Number(10))]),
    },
    Cheat {
        name: "green-laser",
        label: "Green laser",
        kind: Kind::Give,
        about: "A full green laser: 120 shots",
        form: Form::Write(&[(GREEN_LASER, Number(1200))]),
    },
    Cheat {
        name: "shield",
        label: "Cosmic Shield",
        kind: Kind::Give,
        about: "The Cosmic Shield for 15 seconds, in every level. It protects Buzz, and nothing \
                of it shows: the game draws a shield only for one that he collects",
        form: Form::Write(&[(SHIELD_TIMER, Number(900))]),
    },
    Cheat {
        name: "hover-boots",
        label: "Hover Boots",
        kind: Kind::Give,
        about: "The Hover Boots for 10 seconds",
        form: Form::Write(&[(HOVER_TIMER, Number(600))]),
    },
    Cheat {
        name: "rocket-boots",
        label: "Rocket Boots",
        kind: Kind::Give,
        about: "The Rocket Boots for 4 seconds, in every level. The game draws their flame only \
                behind a pair that Buzz collects",
        form: Form::Function(rocket_boots),
    },
    Cheat {
        name: "finish-race",
        label: "Finish race",
        kind: Kind::Give,
        about: "Wins the race against RC that is under way or lost. Finish Race of the trainer",
        form: Form::Function(finish_race),
    },
    Cheat {
        name: "challenge-collectibles",
        label: "Challenge collectibles",
        kind: Kind::Give,
        about: "The 5 collectibles of the timed challenge that is under way count as found: its \
                character then gives the token. All Race Collectibles of the trainer",
        form: Form::Function(challenge_collectibles),
    },
    Cheat {
        name: "infinite-health",
        label: "Health",
        kind: Kind::Infinite,
        about: "Health stays full",
        form: Form::Freeze(&[(HEALTH, Number(14))], &[]),
    },
    Cheat {
        name: "infinite-lives",
        label: "Lives",
        kind: Kind::Infinite,
        about: "Lives stay at 9",
        form: Form::Freeze(&[(LIVES, Number(9))], &[]),
    },
    Cheat {
        name: "invincible",
        label: "Invincible",
        kind: Kind::Infinite,
        about: "No health is lost, and Buzz flashes: the invincibility timer stays at 10",
        form: Form::Freeze(&[(INVINCIBILITY_TIMER, Number(10))], &[]),
    },
    Cheat {
        name: "ghost",
        label: "Ghost",
        kind: Kind::Infinite,
        about: "No damage, and Buzz touches no actor: health stays at -1. A fall below the level \
                does not end by itself: Teleport brings Buzz back. Off gives full health, with \
                which a Buzz below the level dies and returns to his respawn point",
        form: Form::Freeze(&[(HEALTH, Number(-1))], &[(HEALTH, Number(14))]),
    },
    Cheat {
        name: "infinite-shield",
        label: "Cosmic Shield",
        kind: Kind::Infinite,
        about: "The Cosmic Shield stays on, in every level. It protects Buzz, and nothing of it \
                shows: the game draws a shield only for one that he collects",
        // With 1 the game's own countdown ends the shield, which puts a collected pickup back.
        form: Form::Freeze(&[(SHIELD_TIMER, Number(10))], &[(SHIELD_TIMER, Number(1))]),
    },
    Cheat {
        name: "infinite-hover",
        label: "Hover Boots",
        kind: Kind::Infinite,
        about: "The Hover Boots stay on",
        form: Form::Freeze(&[(HOVER_TIMER, Number(130))], &[(HOVER_TIMER, Number(0))]),
    },
    Cheat {
        name: "infinite-rocket-boots",
        label: "Rocket Boots",
        kind: Kind::Infinite,
        about: "The Rocket Boots stay on, in every level and through a hit or a fall, without \
                their flame. A pair that Buzz collects meanwhile stays gone until the level is \
                loaded again",
        // With 1 the game's own countdown ends the boots. Off gives the pointer too, so
        // that it is safe where the toggle was not on.
        form: Form::Freeze(
            &[SPARE_LINK, SPARE_PAIR, (ROCKET_TIMER, Number(250))],
            &[SPARE_LINK, SPARE_PAIR, (ROCKET_TIMER, Number(1))],
        ),
    },
    Cheat {
        name: "yellow-laser",
        label: "Yellow laser",
        kind: Kind::Infinite,
        about: "Every shot is the charged yellow laser",
        form: Form::Freeze(&[(LASER_CHARGE, Number(64))], &[]),
    },
    Cheat {
        name: "infinite-green-laser",
        label: "Green laser",
        kind: Kind::Infinite,
        about: "The green laser stays full",
        form: Form::Freeze(&[(GREEN_LASER, Number(1200))], &[]),
    },
    Cheat {
        name: "infinite-disks",
        label: "Disks",
        kind: Kind::Infinite,
        about: "Disks stay at 30",
        form: Form::Freeze(&[(DISKS, Number(30))], &[]),
    },
    Cheat {
        name: "infinite-hooks",
        label: "Hooks",
        kind: Kind::Infinite,
        about: "Hooks stay at 10",
        form: Form::Freeze(&[(HOOKS, Number(10))], &[]),
    },
    Cheat {
        name: "hud",
        label: "HUD on",
        kind: Kind::Infinite,
        about: "The displays of lives, health, coins, spin and weapon stay on the screen",
        form: Form::Freeze(
            &[
                (HUD_LIVES, Number(2000)),
                (HUD_HEALTH, Number(2000)),
                (HUD_COINS, Number(2000)),
                (HUD_SPIN, Number(2000)),
                (HUD_WEAPON, Number(2000)),
            ],
            &[
                (HUD_LIVES, Number(0)),
                (HUD_HEALTH, Number(0)),
                (HUD_COINS, Number(0)),
                (HUD_SPIN, Number(0)),
                (HUD_WEAPON, Number(0)),
            ],
        ),
    },
    Cheat {
        name: "all-levels",
        label: "All levels",
        kind: Kind::Unlocks,
        about: "Every level counts as passed: the level select offers all 15. The tokens stay",
        form: Form::Function(all_levels),
    },
    Cheat {
        name: "no-tokens",
        label: "No tokens",
        kind: Kind::Unlocks,
        about: "No token and no passed level: the level select offers the first level only",
        form: Form::Write(&[(TOKENS, Bytes(&[0; 15]))]),
    },
    Cheat {
        name: "50-tokens",
        label: "50 tokens",
        kind: Kind::Unlocks,
        about: "The five tokens of each of the ten levels with tokens, and the boss levels cleared",
        form: Form::Write(&[(TOKENS, Bytes(&FIFTY_TOKENS))]),
    },
    Cheat {
        name: "75-tokens",
        label: "75 tokens",
        kind: Kind::Unlocks,
        about: "Five tokens in every level, the boss levels among them",
        form: Form::Write(&[(TOKENS, Bytes(&[FIVE_TOKENS; 15]))]),
    },
    Cheat {
        name: "empty-save",
        label: "Empty save",
        kind: Kind::Unlocks,
        about: "A new game in memory: no tokens, no powerups, no movies. The game's next save \
                keeps it. In a level the pickups of the powerups are back in their boxes at \
                once. Reset to Empty Save of the trainer",
        form: Form::Function(|state| save_data(state, &[0; 15], &[0; 18], 0)),
    },
    Cheat {
        name: "full-save",
        label: "Full save",
        kind: Kind::Unlocks,
        about: "A finished game in memory: 50 tokens, all powerups, all movies. The game's next \
                save keeps it. In a level the pickups of the powerups come out of their boxes \
                at once",
        form: Form::Function(|state| save_data(state, &FIFTY_TOKENS, &[1; 18], ALL_POWERUPS)),
    },
    Cheat {
        name: "level-tokens",
        label: "Level tokens",
        kind: Kind::Unlocks,
        about: "The five tokens of this level, or this boss level cleared",
        form: Form::Function(level_tokens),
    },
    Cheat {
        name: "no-level-tokens",
        label: "No level tokens",
        kind: Kind::Unlocks,
        about: "This level passed without a token. It shows when the level is entered again",
        form: Form::Function(|state| level_byte(state, PASSED)),
    },
    Cheat {
        name: "all-power-ups",
        label: "All powerups",
        kind: Kind::Powerups,
        about: "Unlocks the five powerups. In a level their pickups come out of their boxes at \
                once",
        form: Form::Function(|state| powerups(state, ALL_POWERUPS)),
    },
    Cheat {
        name: "no-power-ups",
        label: "No powerups",
        kind: Kind::Powerups,
        about: "Locks the five powerups. In a level their pickups are back in their boxes at once",
        form: Form::Function(|state| powerups(state, 0)),
    },
    Cheat {
        name: "unlock-cosmic-shield",
        label: "Cosmic Shield",
        kind: Kind::Powerups,
        about: "Unlocks the Cosmic Shield, or locks it. In a level its pickups come out of their \
                boxes or go back into them at once",
        form: Form::Powerup(0x01),
    },
    Cheat {
        name: "unlock-rocket-boots",
        label: "Rocket Boots",
        kind: Kind::Powerups,
        about: "Unlocks the Rocket Boots, or locks them. In a level their pickups come out of \
                their boxes or go back into them at once",
        form: Form::Powerup(0x02),
    },
    Cheat {
        name: "unlock-disk-launcher",
        label: "Disk Launcher",
        kind: Kind::Powerups,
        about: "Unlocks the Disk Launcher, or locks it. In a level its pickups come out of their \
                boxes or go back into them at once",
        form: Form::Powerup(0x04),
    },
    Cheat {
        name: "unlock-hover-boots",
        label: "Hover Boots",
        kind: Kind::Powerups,
        about: "Unlocks the Hover Boots, or locks them. In a level their pickups come out of \
                their boxes or go back into them at once",
        form: Form::Powerup(0x08),
    },
    Cheat {
        name: "unlock-grappling-hook",
        label: "Grappling Hook",
        kind: Kind::Powerups,
        about: "Unlocks the Grappling Hook, or locks it. In a level its pickups come out of their \
                boxes or go back into them at once",
        form: Form::Powerup(0x10),
    },
    Cheat {
        name: "collect-pickups",
        label: "Collect pickups",
        kind: Kind::Level,
        about: "Collects the coins, batteries, extra lives, green lasers, parts and challenge \
                collectibles that are out, and one token",
        form: Form::Function(collect_pickups),
    },
    Cheat {
        name: "remove-enemies",
        label: "Remove enemies",
        kind: Kind::Level,
        about: "Hides and stops every enemy but the boss, until they are brought back or the \
                level is loaded again",
        form: Form::Function(remove_enemies),
    },
    Cheat {
        name: "bring-back-enemies",
        label: "Bring back enemies",
        kind: Kind::Level,
        about: "Brings the removed enemies back",
        form: Form::Function(bring_back_enemies),
    },
    Cheat {
        name: "defeat-boss",
        label: "Defeat boss",
        kind: Kind::Level,
        about: "Defeats the boss whose fight is under way: the tin robot, the biplane, the \
                dinosaur, the Gunslinger of Al's Penthouse, Zurg, the Prospector of Airport \
                Infiltration and the Blacksmith of Tarmac Trouble",
        form: Form::Function(defeat_boss),
    },
    Cheat {
        name: "tarmac-lights",
        label: "Lights puzzle",
        kind: Kind::Level,
        about: "Tarmac Trouble: solves the lights puzzle. The helicopter comes down when Buzz is \
                at the puzzle",
        form: Form::Function(tarmac_lights),
    },
    Cheat {
        name: "paint-puzzle",
        label: "Paint puzzle",
        kind: Kind::Level,
        about: "Construction Yard: the three colors count as mixed, which puts the puzzle token out",
        form: Form::Function(paint_puzzle),
    },
    Cheat {
        name: "token-text",
        label: "Token text",
        kind: Kind::Level,
        about: "Shows the token menu as after a collected token: the start of the text storage \
                trick",
        form: Form::Function(token_text),
    },
    Cheat {
        name: "level",
        label: "Go to level",
        kind: Kind::Level,
        about: "Leaves the level for the level select, with the cursor on the level of the list \
                beside this button: Jump enters it. Every level counts as passed for it",
        form: Form::Function(go_to_level),
    },
    Cheat {
        name: "exit-level",
        label: "Exit level",
        kind: Kind::Level,
        about: "Leaves the level, as Exit Level of the pause menu does",
        form: Form::Function(exit_level),
    },
    // Each cheat of Moves is a gate of the Archipelago client for Toy Story 2 PC: an edit of
    // the game's code that is there for one update at a time, as the places of a patch are.
    Cheat {
        name: "no-laser",
        label: "Laser",
        kind: Kind::Moves,
        about: "Off: Fire shoots no laser, also no charged and no green one. Buzz still aims and \
                charges, and the Disk Launcher and the Grappling Hook fire as always",
        form: Form::Patch(&[(
            "Toy2::Buzz::TickGunFire",
            0x2E1,
            &[0x74, 0x11],
            &[0x74, 0x09],
        )]),
    },
    Cheat {
        name: "no-spin",
        label: "Spin",
        kind: Kind::Moves,
        about: "Off: Spin on the ground starts no spin, and holding it charges none. In the air it \
                still starts a stomp",
        form: Form::Patch(&[(
            "Toy2::Buzz::TickSpinHover",
            0x84,
            &[0x74, 0x79],
            &[0xEB, 0x79],
        )]),
    },
    Cheat {
        name: "no-stomp",
        label: "Stomp",
        kind: Kind::Moves,
        about: "Off: Spin in the air starts no stomp. On the ground it still spins",
        form: Form::Patch(&[(
            "Toy2::Buzz::TickGroundSlam",
            0x13,
            &[0x74, 0x62],
            &[0xEB, 0x62],
        )]),
    },
    Cheat {
        name: "no-visor",
        label: "Visor",
        kind: Kind::Moves,
        about: "Off: the visor view does not open. The Grappling Hook fires only from that view, \
                so it cannot be used either",
        form: Form::Patch(&[(
            "Toy2::Buzz::HandleGameplay",
            0x63E,
            &[0x74, 0x4F],
            &[0xEB, 0x4F],
        )]),
    },
    Cheat {
        name: "no-double-jump",
        label: "Double jump",
        kind: Kind::Moves,
        about: "Off: a second press of Jump in the air starts no jump, and no stomp starts after \
                it. One jump out of a long fall that began without a jump stays",
        form: Form::Patch(&[(
            "Toy2::Buzz::UpdateJumpAndGravity",
            0x8F,
            &[0x75, 0x27],
            &[0xEB, 0x27],
        )]),
    },
    Cheat {
        name: "no-pole-climb",
        label: "Pole climb",
        kind: Kind::Moves,
        about: "Off: Buzz catches no pole, to climb or to slide down. On a pole that has him he \
                moves and jumps off as always",
        form: Form::Patch(&[(
            "Toy2::Buzz::HandlePoleClimb",
            0x54,
            &[0x7E, 0x57],
            &[0xEB, 0x57],
        )]),
    },
    Cheat {
        name: "no-pole-vault",
        label: "Pole vault",
        kind: Kind::Moves,
        about: "Off: Buzz catches no swing, so no bar throws him up. A swing that has begun still \
                throws him",
        form: Form::Patch(&[(
            "Toy2::Buzz::HandleSwing",
            0x64,
            &[0x0F, 0x86, 0x65, 0x03, 0x00, 0x00],
            &[0x90, 0xE9, 0x65, 0x03, 0x00, 0x00],
        )]),
    },
    Cheat {
        name: "no-rope-sliding",
        label: "Rope sliding",
        kind: Kind::Moves,
        about: "Off: Buzz catches no zipline. A ride that has begun goes on",
        form: Form::Patch(&[(
            "Toy2::Buzz::HandleZipline",
            0x61,
            &[0x0F, 0x85, 0xA8, 0x02, 0x00, 0x00],
            &[0x90, 0xE9, 0xA8, 0x02, 0x00, 0x00],
        )]),
    },
    Cheat {
        name: "no-ledge-grab",
        label: "Ledge grab",
        kind: Kind::Moves,
        about: "Off: Buzz does not pull himself up onto a ledge that he falls past",
        form: Form::Patch(&[(
            "Toy2::Camera::HandleLedgeClimb",
            0x10,
            &[0x0F, 0x8E, 0x28, 0x02, 0x00, 0x00],
            &[0x90, 0xE9, 0x28, 0x02, 0x00, 0x00],
        )]),
    },
    Cheat {
        name: "no-push",
        label: "Push",
        kind: Kind::Moves,
        about: "Off: Buzz moves no box or other object that can be pushed, and lets go of one that \
                he pushes. He walks against it as against a wall",
        form: Form::Patch(&[(
            "Toy2::MoveableObject::Update",
            0x2E,
            &[0xA8, 0xF0],
            &[0xA8, 0x00],
        )]),
    },
    Cheat {
        name: "atb-text-storage",
        label: "Text storage (no coin token)",
        kind: Kind::Practice,
        about: "Al's Toy Barn: puts Buzz above Hamm with a token text stored and 0 coins, as \
                the text storage trainer does. He drops onto Hamm, and Hamm's text and the \
                token menu come up together. The token on the cabinets is put back as \
                uncollected. Used again before Exit level is chosen, it starts the attempt \
                over",
        form: Form::Function(|state| text_storage(state, 0)),
    },
    Cheat {
        name: "atb-text-storage-coins",
        label: "Text storage (coin token)",
        kind: Kind::Practice,
        about: "Al's Toy Barn: the same with 50 coins, for which Hamm gives his coin token \
                when his text closes",
        form: Form::Function(|state| text_storage(state, 50)),
    },
    Cheat {
        name: "shadow-boxes",
        label: "Shadow boxes",
        kind: Kind::Collision,
        about: "Draws an arrow in the game at every place to try a shadow box: a wall corner \
                that is farther than the floor clearance from every floor, also on platforms \
                that move. A corner that has just given Buzz a floor contact from beyond his \
                reach is a larger lime arrow for 45 ticks. With many corners in view, the \
                nearest to Buzz are drawn",
        form: Form::ShadowBoxes,
    },
    Cheat {
        name: "collision-level",
        label: "Collision view level",
        kind: Kind::Collision,
        about: "Draws the level's collision in place of the level's picture: every face that \
                stops Buzz, where it is in this frame. Green is a floor, blue a wall and \
                purple a face that looks down. Red hurts Buzz and dark red kills him, cyan is \
                low traction, white is slippery, and yellow is tested by the level's code, as \
                a switch for a stomp. An infinite wall stops Buzz from one side at every \
                height: it is orange from that side and gray from behind. The volumes of the \
                swings are lime, of the poles pink and of the ziplines violet: Buzz catches \
                one while the point at his feet is inside it. Below a translucent blue sheet \
                that point is in a fluid, which slows him: sand, wet cement and balls from \
                their surface on, water from 256 world units below it. A translucent orange \
                tube is a stream of air, which lifts or pushes him along its arrows while that \
                point is inside it. Level hides the level and nothing else: the actors, Buzz \
                and his arm in the visor view, the pickups, the particles and the models of \
                the scenery stay in the picture. Far from the camera a model of the scenery is \
                not in it",
        form: Form::CollisionView([true, false, false, false, false, false]),
    },
    Cheat {
        name: "collision-actors",
        label: "Collision view actors",
        kind: Kind::Collision,
        about: "Draws the body of each actor that Buzz can touch, over the models of the \
                actors: red where a touch hurts, orange otherwise. Buzz touches an actor while \
                his chest is inside its body. With Hide original models/sprites no model of \
                an actor is in the picture, so an actor that he cannot touch is not in it",
        form: Form::CollisionView([false, true, false, false, false, false]),
    },
    Cheat {
        name: "collision-buzz",
        label: "Collision view Buzz",
        kind: Kind::Collision,
        about: "Draws Buzz's sphere against the level in cyan, over his model, with two \
                white crosses, which nothing hides. The upright one is at his chest: the \
                point that the game tests against the bodies of the actors, the spheres of \
                the pickups and the volumes of the particles. The flat one is at his feet: \
                the point that the game tests against the volumes of the swings, the poles \
                and the ziplines, against the fluids and the streams of air, and against the \
                spheres of the scenery. With Hide original models/sprites his model is not in \
                the picture, and neither is his arm in the visor view",
        form: Form::CollisionView([false, false, true, false, false, false]),
    },
    Cheat {
        name: "collision-pickups",
        label: "Collision view pickups",
        kind: Kind::Collision,
        about: "Draws the sphere of each pickup that the game can collect in this frame, in \
                yellow, over the pickup. Buzz collects a pickup while his chest is inside its \
                sphere. With Hide original models/sprites no pickup is in the picture, \
                neither the sprite of a coin nor the model of any other, so a pickup that \
                the game cannot collect is not in it",
        form: Form::CollisionView([false, false, false, true, false, false]),
    },
    Cheat {
        name: "collision-particles",
        label: "Collision view particles",
        kind: Kind::Collision,
        about: "Draws the volume of each particle that Buzz can touch, over its sprite: red \
                where a touch hurts, as a shot, a flame or a cannon ball does, light red \
                where it hurts only while Buzz is on the ground, cyan where it gives the \
                ground under him low traction, as a puddle does, and yellow for the coin \
                that a killed enemy leaves. Buzz touches a particle while his chest is inside \
                its volume, which is twice as high as it is wide. Some of them have no \
                sprite. With Hide original models/sprites the sprites of these particles are \
                not in the picture",
        form: Form::CollisionView([false, false, false, false, true, false]),
    },
    Cheat {
        name: "collision-scenery",
        label: "Collision view scenery",
        kind: Kind::Collision,
        about: "Draws what the game's code tests by itself against the point at Buzz's feet, \
                over the game's picture of the thing: a sphere around the train and around \
                each cannon of Al's Penthouse, around each wheel of the airplane of Tarmac \
                Trouble, around the boss of Slime Time, before each of the six that circle \
                the boss of Toy Barn Encounter, at the sparks in the \
                garage of Andy's House, and at the end of a laser or of an enemy's beam, and \
                a thin slice of a sphere for the beam of the buggy boss of Al's Space Land. \
                Red where a touch hurts, orange where it only pushes him. With Hide original \
                models/sprites the models of the train, of the cannons, of the wheels and of \
                the lid of the garbage can are not in the picture. The sparks, the lasers \
                and the beams stay",
        form: Form::CollisionView([false, false, false, false, false, true]),
    },
    Cheat {
        name: "collision-view",
        label: "Collision view",
        kind: Kind::Collision,
        about: "Draws the six parts of the collision view, or none of them when all six are \
                drawn",
        form: Form::CollisionView(ALL_PARTS),
    },
    Cheat {
        name: "to-void",
        label: "Go to void",
        kind: Kind::Void,
        about: "Takes Buzz to the void: his health becomes -1 and his Y 12,000,000, at his X \
                and Z, and he falls. The game then collects the pickups near its camera. A \
                hint puts Buzz back in the level. A battery ends the void with a death unless \
                Ghost is on, and even then an actor's text can put Buzz back",
        form: Form::Function(to_void),
    },
];

/// What the rules and the functions of the cheats look at.
struct State<'a> {
    model: &'a Model,
    /// The last read, with its status and the frozen values.
    memory: &'a Memory,
    /// The level, or the reason why none is played.
    level: &'a Result<Level, String>,
    /// For `teleport`: the selected saved position, or the coordinates of the command.
    place: Option<[i32; 3]>,
    /// For `level`: the number that the level to go to has in the level select, 1 to 15.
    target: i32,
    /// For `to-void`: the Y that it gives Buzz, in units.
    depth: i32,
    /// For `shadow-boxes`: the clearance, in units, whether the corners that Buzz cannot
    /// use are left out, and whether Jump is let go after a hit.
    clearance: u32,
    hide: bool,
    buffer_jump: bool,
    /// For the toggles of the collision view: whether the part of the actors, that of
    /// Buzz, that of the pickups, that of the particles and that of the scenery hide the
    /// game's own picture of their things.
    hide_original: [bool; 5],
}

impl<'a> State<'a> {
    fn level(&self) -> Result<&'a Level, String> {
        self.level.as_ref().map_err(String::clone)
    }

    fn address(&self, place: &str) -> Result<u32, String> {
        self.model.address(place)
    }

    /// The bytes from a place on as of the last read. The reason is that of the level
    /// state while they are on their way.
    fn bytes(&self, place: &str, length: u32) -> Result<&'a [u8], String> {
        self.read(self.address(place)?, length)
    }

    fn read(&self, address: u32, length: u32) -> Result<&'a [u8], String> {
        let bytes = self.memory.get(address, length);
        bytes.map_err(|reason| if reason.is_empty() { READING } else { reason }.into())
    }

    /// The address of a place and the bytes of its value as of the last read.
    fn held(&self, place: &str) -> Result<(u32, &'a [u8]), String> {
        let (address, size) = self.model.range(place)?;
        Ok((address, self.read(address, size)?))
    }

    /// The number in the four bytes at an address as of the last read.
    fn word(&self, address: u32) -> Result<u32, String> {
        Ok(integer(self.read(address, 4)?, false) as u32)
    }

    /// The number at a place as of the last read. Every number that a cheat reads has a
    /// sign or is tested for 0.
    fn number(&self, place: &str) -> Result<i64, String> {
        let (_, size) = self.model.range(place)?;
        Ok(integer(self.bytes(place, size)?, true))
    }

    fn ranges(&self, places: &[(&str, Value)]) -> Ranges {
        ranges(self.model, places)
    }

    /// The places of a patch: those of the code, with the bytes of the cheat.
    fn patch(&self, code: Code) -> Ranges {
        let place = |&(function, offset, _, bytes): &(&str, u32, _, &[u8])| {
            Ok((self.address(function)? + offset, bytes.to_vec()))
        };
        code.iter().map(place).collect()
    }

    /// Fails unless each place of the code has the game's own bytes as of the last read: a
    /// cheat changes no other code than the one that it was made for. A place is a
    /// function, an offset into it and the game's own bytes there.
    fn own<'b>(
        &self,
        places: impl IntoIterator<Item = (&'b str, u32, impl AsRef<[u8]>)>,
    ) -> Result<(), String> {
        // Every place is asked for before the first is looked at: one read has them all.
        let mut read = Vec::new();
        for (function, offset, own) in places {
            let address = self.address(function)? + offset;
            let bytes = self.read(address, own.as_ref().len() as u32);
            read.push((function, offset, own, bytes));
        }
        for (function, offset, own, bytes) in read {
            if bytes? != own.as_ref() {
                return Err(format!(
                    "the code at {function} + {offset:#X} is not the game's own"
                ));
            }
        }
        Ok(())
    }

    /// The ranges of a write of places, none of which is frozen at another value.
    fn unfrozen(&self, places: &[(&str, Value)]) -> Ranges {
        let ranges = self.ranges(places)?;
        for ((address, bytes), (place, _)) in ranges.iter().zip(places) {
            hotkeys::unfrozen(self.model, self.memory, place, *address, bytes)?;
        }
        Ok(ranges)
    }
}

/// The ranges of a write of places with their values.
fn ranges(model: &Model, places: &[(&str, Value)]) -> Ranges {
    let range = |&(place, value): &(&str, Value)| {
        let (address, ty) = model.typed(place, None)?;
        let bytes = match value {
            Number(number) => model.encode(&ty, &number.to_string())?,
            Bytes(bytes) => bytes.to_vec(),
            Address(of) => model.address(of)?.to_le_bytes().to_vec(),
        };
        Ok((address, bytes))
    };
    places.iter().map(range).collect()
}

fn teleport(state: &State<'_>) -> Ranges {
    let place = state.place.ok_or("no saved position")?;
    actions::teleport(state.level()?, place)
}

fn nudge_forward(state: &State<'_>) -> Ranges {
    let level = state.level()?;
    let place = actions::ahead(level.buzz.position, level.buzz.yaw, NUDGE.into());
    actions::nudge(level, place)
}

fn nudge_down(state: &State<'_>) -> Ranges {
    let level = state.level()?;
    let [x, y, z] = level.buzz.position;
    // Y points down.
    actions::nudge(level, [x, y.saturating_add(NUDGE), z])
}

fn to_void(state: &State<'_>) -> Ranges {
    let level = state.level()?;
    let [x, _, z] = level.buzz.position;
    // Below a level the game kills a Buzz whose health is 0 or more, and a health that is
    // frozen at another value is back after one update.
    let mut ranges = state.unfrozen(&[(HEALTH, Number(-1))])?;
    // The teleport puts Buzz above its place by itself.
    let y = state.depth.saturating_add(actions::ABOVE);
    ranges.extend(actions::teleport(level, [x, y, z])?);
    Ok(ranges)
}

/// The timer alone where the game has its pointer to a collected pair, which then comes
/// back as after its own boots.
fn rocket_boots(state: &State<'_>) -> Ranges {
    let boots = (ROCKET_TIMER, Number(250));
    if state.number(ROCKET_PICKUP)? != 0 {
        return state.ranges(&[boots]);
    }
    state.ranges(&[SPARE_LINK, SPARE_PAIR, boots])
}

/// The last lap of a race against RC, which Andy's House and Andy's Neighborhood have.
/// From 100 on the counter is the clock of a challenge, which the write would end.
fn finish_race(state: &State<'_>) -> Ranges {
    let (phase, lap) = (
        state.number(CHALLENGE_PHASE),
        state.number(CHALLENGE_COUNTER),
    );
    if state.level()?.file > 2 || phase? == 0 || lap? >= 100 {
        return Err("no race against RC is under way".into());
    }
    state.ranges(&[(CHALLENGE_COUNTER, Number(3))])
}

fn challenge_collectibles(state: &State<'_>) -> Ranges {
    if state.number(CHALLENGE_COLLECTIBLES)? == -1 {
        return Err("no timed challenge is under way".into());
    }
    state.ranges(&[(CHALLENGE_COLLECTIBLES, Number(5))])
}

/// `PASSED` over each token byte that is 0, which passes every level. A byte with tokens
/// is not written, so a token that Buzz collects between the read and the write stays.
fn pass_levels(state: &State<'_>) -> Ranges {
    let (first, tokens) = (state.address(TOKENS)?, state.bytes(TOKENS, 15)?);
    let unpassed = (first..).zip(tokens).filter(|(_, tokens)| **tokens == 0);
    Ok(unpassed
        .map(|(address, _)| (address, vec![PASSED]))
        .collect())
}

fn all_levels(state: &State<'_>) -> Ranges {
    some(pass_levels(state)?.into_iter(), "every level is passed")
}

fn level_tokens(state: &State<'_>) -> Ranges {
    let boss = boss(state.level()?.file);
    level_byte(state, if boss { PASSED } else { FIVE_TOKENS })
}

/// The token byte of the level that is played as a value.
fn level_byte(state: &State<'_>, tokens: u8) -> Ranges {
    let file = state.level()?.file;
    let place = format!("SaveManager::g_save0Data.tokens[{file}]");
    state.ranges(&[(&place, Number(tokens.into()))])
}

/// Whether a level file is that of a boss level, which has no tokens: 3, 6, 9, 12 and 15.
fn boss(file: i32) -> bool {
    file % 3 == 0
}

/// The ranges of one write of the save data: the bytes of the tokens and of the movies, and
/// the unlocked powerups as `powerups` writes them.
fn save_data(
    state: &State<'_>,
    tokens: &'static [u8],
    movies: &'static [u8],
    unlocked: u8,
) -> Ranges {
    let mut ranges = state.unfrozen(&[(TOKENS, Bytes(tokens)), (MOVIES, Bytes(movies))])?;
    ranges.extend(powerups(state, unlocked)?);
    Ok(ranges)
}

/// The ranges of one write that brings the game to a set of unlocked powerups, the five low
/// bits of `target`: the bits, and in a played level what its start makes of them.
fn powerups(state: &State<'_>, target: u8) -> Ranges {
    // The bits of a press in the same frame, which this one builds on, are on their way.
    if state.memory.writing(state.address(POWER_UPS)?) {
        return Err(READING.into());
    }
    let unlocks = state.number(POWER_UPS)? & !i64::from(ALL_POWERUPS) | i64::from(target);
    let mut ranges = state.unfrozen(&[(POWER_UPS, Number(unlocks))])?;
    match state.level {
        Ok(level) => {
            playing(level)?;
            ranges.extend(unlock_geometry(state, level, target)?);
        }
        // The menus, the level select and the results screen play no level.
        Err(reason) if reason == NOT_LOADED => {}
        Err(reason) => return Err(reason.clone()),
    }
    Ok(ranges)
}

/// The level's entries of the unlock tables as its start has them for the unlocked powerups
/// of `target`, and locked for the others. A place is written only where it differs.
fn unlock_geometry(state: &State<'_>, level: &Level, target: u8) -> Ranges {
    let model = state.model;
    let part = "Nu3D::Link::DynamicScaler";
    let hidden = bits(model, part, ".flags", &["hidden"])? as u32;
    let fields = [
        ".scale.x",
        ".transformMatrix._11",
        ".boundsCenterWorld.x",
        ".flags",
    ];
    let part = Fields::new(model, part, fields)?;
    let [scale, matrix, centre, flags] = part.ranges.map(|field| field.start as u32);
    let fields = [".currentScale.x", ".dynamicScaler"];
    let link = Fields::new(model, "Nu3D::Link::Linker", fields)?;
    let [current, pointer] = link.ranges.map(|field| field.start as u32);
    let platform = "Toy2::Platform::PlatformDescriptor";
    let platform = Fields::new(model, platform, [".meshInstanceId"])?;
    let mesh = "Toy2::Collision::CollisionMeshInstance";
    let mesh = Fields::new(model, mesh, [".typeFlags"])?;
    let entry = Fields::new(model, "Toy2::Levels::Type63", [".props.flags"])?;
    let props = "Toy2::Levels::Type63Properties";
    let drawn = bits(model, props, ".flags", &["drawn"])? as u8;
    let pickups = state.address(PICKUPS)?;

    // Every table is asked for before the first is looked at, and each pointer of the
    // scene leads one read further.
    let tables = UNLOCK_TABLES.map(|(table, ..)| state.held(table));
    let links = link_table(state);
    let [platforms, meshes] = [PLATFORMS, MESHES].map(|table| state.held(table));
    let ((links, count), (_, platforms), (meshes, kinds)) = (links?, platforms?, meshes?);
    let (platforms, kinds) = (platform.rows(platforms), mesh.rows(kinds));

    // A stale pointer can lie at the end of the address space.
    let link_at = |number: u8| links.wrapping_add(u32::from(number) * link.size as u32);
    // The part of the scene that a link moves, or 0 where it moves none.
    let part_of = |number: u8| match i32::from(number) < count {
        true => state.word(link_at(number).wrapping_add(pointer)),
        false => Ok(0),
    };
    // The part of a link, shown or hidden.
    let shown = |number: u8, show: bool| -> Ranges {
        let part = part_of(number)?;
        if part == 0 {
            return Ok(Vec::new());
        }
        let at = part.wrapping_add(flags);
        let held = state.word(at)?;
        let wanted = if show { held & !hidden } else { held | hidden };
        let differs = (wanted != held).then(|| (at, wanted.to_le_bytes().to_vec()));
        Ok(Vec::from_iter(differs))
    };
    // The scale of a link as a factor of its part's authored scale, with the part's matrix
    // and bounds centre as the game makes them of it when it next turns the model.
    let scaled = |number: u8, factor: f32| -> Ranges {
        let (link, part) = (link_at(number), part_of(number)?);
        if part == 0 {
            return Ok(Vec::new());
        }
        let floats = |address: u32, field: u32, length: u32| {
            let bytes = state.read(address.wrapping_add(field), 4 * length)?;
            let floats = bytes.as_chunks().0.iter();
            let floats = floats.map(|float| f32::from_le_bytes(*float));
            Ok::<_, String>(Vec::from_iter(floats))
        };
        let (held, authored) = (floats(link, current, 3), floats(part, scale, 3));
        let (rows, middle) = (floats(part, matrix, 12), floats(part, centre, 3));
        let (held, authored, mut rows, mut middle) = (held?, authored?, rows?, middle?);
        let wanted = Vec::from_iter(authored.iter().map(|axis| factor * axis));
        if wanted == held {
            return Ok(Vec::new());
        }
        // Row i of the matrix is the i-th axis of the rotation times the scale of axis i,
        // and the bounds centre is an offset from the part's translation.
        let ratio = |axis: usize| match held[axis] == 0.0 {
            true => 1.0,
            false => f64::from(wanted[axis]) / f64::from(held[axis]),
        };
        let by = |value: &mut f32, axis: usize| *value = (f64::from(*value) * ratio(axis)) as f32;
        for (axis, row) in rows.chunks_mut(4).enumerate() {
            row[..3].iter_mut().for_each(|value| by(value, axis));
        }
        middle.iter_mut().for_each(|value| by(value, 0));
        let bytes = |floats: Vec<f32>| floats.into_iter().flat_map(f32::to_le_bytes).collect();
        Ok(vec![
            (link.wrapping_add(current), bytes(wanted)),
            (part.wrapping_add(matrix), bytes(rows)),
            (part.wrapping_add(centre), bytes(middle)),
        ])
    };
    // The collision mesh of a platform on or off, by its kind. The mesh 0 is none.
    let solid = |platform: u8, solid: bool| -> Ranges {
        let number = platforms.get(usize::from(platform));
        let number = number.map_or(0, |&[mesh]| usize::try_from(mesh).unwrap_or(0));
        let wanted = if solid { PLATFORM_MESH } else { 0 };
        Ok(match kinds.get(number) {
            Some(&[kind]) if number != 0 && kind != i32::from(wanted) => {
                let at = meshes + (number * mesh.size + mesh.ranges[0].start) as u32;
                vec![(at, wanted.to_le_bytes().to_vec())]
            }
            _ => Vec::new(),
        })
    };
    // The radius of a pickup, in its flags, whose bit `drawn` stays as it is.
    let reach = |pickup: &world::Pickup, radius: u8| -> Ranges {
        let wanted = pickup.flags & drawn | radius;
        let at = pickups + (pickup.index * entry.size + entry.ranges[0].start) as u32;
        let differs = (wanted != pickup.flags).then(|| (at, vec![wanted]));
        Ok(Vec::from_iter(differs))
    };

    // Every entry is asked for before the first that is missing ends the frame.
    let mut steps = Vec::new();
    let tables = UNLOCK_TABLES.into_iter().zip(tables).enumerate();
    for (index, ((_, locked, unlocked), table)) in tables {
        let on = target & 1 << index != 0;
        let factor = if on { unlocked } else { locked };
        let radius = if on { UNLOCKED_RADIUS } else { 0 };
        // A table ends with an entry whose level file is 0xFF.
        let (entries, _) = table?.1.as_chunks::<4>();
        let entries = entries.iter().take_while(|entry| entry[0] != 0xFF);
        let entries = entries.filter(|entry| i32::from(entry[0]) == level.file);
        // An entry has the links of a box and of a pickup's model, and a box's platform.
        for &[_, box_link, model_link, platform] in entries {
            let pickup = level.pickups.iter().find(|found| found.link == model_link);
            steps.push(shown(box_link, !on));
            // The game brings a collected pickup back itself, with its model.
            if pickup.is_none_or(|pickup| pickup.position.is_some()) {
                steps.extend([scaled(model_link, factor), shown(model_link, true)]);
            }
            steps.push(solid(platform, !on));
            steps.extend(pickup.map(|pickup| reach(pickup, radius)));
        }
    }
    let mut ranges = Vec::new();
    for step in steps {
        ranges.extend(step?);
    }
    Ok(ranges)
}

fn collect_pickups(state: &State<'_>) -> Ranges {
    let level = state.level()?;
    let mut tokens = 0;
    let collected = level.pickups.iter().filter_map(|pickup| {
        let ranges = actions::collect(level, pickup).ok()?;
        // One token at most, so that no two token menus open at once.
        let token = pickup.kind == world::Kind::Token;
        tokens += usize::from(token);
        (!token || tokens == 1).then_some(ranges)
    });
    some(collected.flatten(), "no pickup to collect")
}

fn remove_enemies(state: &State<'_>) -> Ranges {
    let level = state.level()?;
    let removed = level.actors.iter();
    let removed = removed.filter_map(|actor| actions::remove(level, actor).ok());
    some(removed.flatten(), "no enemy to remove")
}

fn bring_back_enemies(state: &State<'_>) -> Ranges {
    let level = state.level()?;
    let enemies = level.actors.iter().filter(|actor| actor.enemy);
    let back = enemies.filter_map(|actor| actions::bring_back(level, actor).ok());
    some(back.flatten(), "no enemy is removed")
}

/// The ranges of a loop, or the reason why it has none.
fn some(ranges: impl Iterator<Item = (u32, Vec<u8>)>, none: &str) -> Ranges {
    let ranges = Vec::from_iter(ranges);
    if ranges.is_empty() {
        return Err(none.into());
    }
    Ok(ranges)
}

/// The health of the level's boss as 9, with which the game takes it as defeated.
fn defeat_boss(state: &State<'_>) -> Ranges {
    let level = state.level()?;
    let fight = FIGHTS.iter().find(|fight| fight.0 == level.file);
    let mut bosses = level.actors.iter().filter(|actor| actor.boss);
    let boss = bosses.find(|boss| (10..100).contains(&boss.phase));
    let ((_, fight, under_way), boss) = fight.zip(boss).ok_or("no boss to defeat")?;
    if !under_way.contains(&state.number(fight)?) {
        return Err("the boss fight has not started".into());
    }
    let field = |field: &str| format!("Toy2::g_levelActors[{}].{field}", boss.slot);
    let (phase, clip) = (field("actorPhase"), field("primaryAnimIdx"));
    let mut places = vec![(phase.as_str(), Number(9))];
    // The tin robot looks at its health only in the clips in which it can be hit.
    if level.file == ANDYS_HOUSE {
        places.push((clip.as_str(), Number(3)));
    }
    state.ranges(&places)
}

/// The bottom row of lights as the top row, both without a light. The level makes its
/// pattern over that when Buzz first comes to the puzzle and after three wrong tries, so
/// the puzzle also counts as approached, with its three tries left.
fn tarmac_lights(state: &State<'_>) -> Ranges {
    if state.level()?.file != TARMAC_TROUBLE {
        return Err("the level is not Tarmac Trouble".into());
    }
    state.ranges(&[
        (LIGHTS, Number(0)),
        (LIGHTS_APPROACHED, Number(1)),
        (LIGHTS_TRIES, Number(3)),
    ])
}

fn paint_puzzle(state: &State<'_>) -> Ranges {
    if state.level()?.file != CONSTRUCTION_YARD {
        return Err("the level is not Construction Yard".into());
    }
    state.ranges(&[(PAINT, Number(7))])
}

/// The token sequence as after a collected token. In a boss level that sequence ends the
/// level as cleared.
fn token_text(state: &State<'_>) -> Ranges {
    let level = state.level()?;
    if boss(level.file) {
        return Err("a boss level has no token menu".into());
    }
    if state.number(TOKEN_SEQUENCE)? != 0 {
        return Err("a token sequence is under way".into());
    }
    playing(level)?;
    state.ranges(&[(TOKEN_SEQUENCE, Number(2))])
}

/// The two stores of Exit Level in the pause menu.
fn exit_level(state: &State<'_>) -> Ranges {
    let level = state.level()?;
    playing(level)?;
    // The game takes a life from a Buzz whose health is below 0 when the level ends.
    if level.buzz.health < 0 {
        return Err(GHOST.into());
    }
    state.ranges(&[(TRANSITION, Number(5)), (TRANSITION_TIMER, Number(46))])
}

/// `exit_level` with the level select set up for a level: every level passed, the cursor
/// on the level, and the copy of its token byte as that byte, with which the level select
/// stays on the level and the results screen has no new token.
fn go_to_level(state: &State<'_>) -> Ranges {
    let exit = exit_level(state)?;
    let level = usize::try_from(state.target).ok();
    let level = level.and_then(|number| LEVELS.get(number.checked_sub(1)?));
    let (_, file) = level.ok_or(NO_NUMBER)?;
    let entry = match state.bytes(TOKENS, 15)?[*file as usize - 1] {
        0 => PASSED,
        tokens => tokens,
    };
    let mut ranges = pass_levels(state)?;
    ranges.extend(state.ranges(&[
        (LEVEL_INDEX, Number((state.target - 1).into())),
        (ENTRY_TOKENS, Number(entry.into())),
    ])?);
    ranges.extend(exit);
    Ok(ranges)
}

/// The setup of the text storage in Al's Toy Barn with this many coins. It is written
/// over a token sequence that is under way too, which starts the attempt over.
fn text_storage(state: &State<'_>, coins: i64) -> Ranges {
    let level = state.level()?;
    if level.file != ALS_TOY_BARN {
        return Err("the level is not Al's Toy Barn".into());
    }
    let tokens = barn_tokens(state)?;
    // Below 0 the game tests no touch of an actor, and Hamm stays silent.
    if level.buzz.health < 0 {
        return Err(GHOST.into());
    }
    let teleport = actions::teleport(level, ABOVE_HAMM)?;
    let coins = state.unfrozen(&[(COINS, Number(coins))])?;
    // Hamm starts no dialogue while a text box is open, as an attempt leaves one.
    let dialogue = state.ranges(&[(DIALOGUE_STATE, Number(0))])?;
    // 1 is the game's own step after a collected token: its next update resets Buzz's
    // actions, locks his input, zeroes his speeds and goes on to 2. The lock keeps a held
    // direction from carrying him past Hamm, whose dialogue takes it over.
    let sequence = state.ranges(&[(TOKEN_SEQUENCE, Number(1))])?;
    Ok([teleport, coins, dialogue, tokens, sequence].concat())
}

/// Hamm's token hidden in its slot again, and the token on the cabinets out, uncollected
/// and with its own look. But for Hamm's slot, a place is written only where it differs.
fn barn_tokens(state: &State<'_>) -> Ranges {
    let part = "Nu3D::Link::DynamicScaler";
    let hidden = bits(state.model, part, ".flags", &["hidden"])? as u32;
    let part = Fields::new(state.model, part, [".shapeId", ".flags"])?;
    let [shape, flags] = part.ranges.map(|field| field.start as u32);
    // A stale pointer can lie at the end of the address space.
    let at = |part: u32, field: u32| part.wrapping_add(field);
    let read = |part: u32, field: u32| state.word(at(part, field));
    // Every place is asked for before the first is looked at, and each pointer of the
    // scene leads one read further.
    let [tokens, entry] = [BARN_TOKENS, ENTRY_TOKENS].map(|place| state.held(place));
    let slot = state.number(PUZZLE_TOKEN_STATE);
    let [hamm, puzzle, collected] = parts(state, [HAMM_LINK, PUZZLE_LINK, COLLECTED_LINK])?;
    let (hamm_flags, puzzle_flags) = (read(hamm, flags), read(puzzle, flags));
    let (look, collected_look) = (read(puzzle, shape), read(collected, shape));
    let word = |number: u32| number.to_le_bytes().to_vec();

    // Hamm says nothing once his token is out. It goes as the game takes a token away:
    // the slot's state, `i32::MIN` as the Y of the pickup, and the bit that hides the model.
    let mut ranges = state.ranges(&[
        (HAMM_TOKEN_STATE, Number(0)),
        (HAMM_TOKEN_TIMER, Number(0)),
        (HAMM_TOKEN_Y, Number(i32::MIN.into())),
    ])?;
    let hamm_flags = hamm_flags?;
    if hamm_flags & hidden == 0 {
        ranges.push((at(hamm, flags), word(hamm_flags | hidden)));
    }
    // The token's bit, in the token byte and in the game's copy of it from the level's
    // entry: the results screen shows a token whose bit the byte has and the copy lacks.
    let (tokens, entry) = (tokens?, entry?);
    // A level that was passed at its entry, where the copy is not 0, stays passed: `PASSED`
    // in place of 0 keeps the levels behind it open and the level select on it.
    let passed = integer(entry.1, false) != 0;
    for (address, bytes) in [tokens, entry] {
        if bytes[0] & PUZZLE_TOKEN != 0 {
            let mut bytes = bytes.to_vec();
            bytes[0] &= !PUZZLE_TOKEN;
            if passed && integer(&bytes, false) == 0 {
                bytes[0] = PASSED;
            }
            ranges.push((address, bytes));
        }
    }
    // The level's start gives a collected token the faint shape of another link.
    if look? == collected_look? {
        ranges.push((at(puzzle, shape), word(PUZZLE_SHAPE)));
    }
    // A token that was taken in this visit is out again, as the level's start puts it out.
    if slot? != 1 {
        ranges.extend(state.ranges(&[
            (PUZZLE_TOKEN_STATE, Number(1)),
            (PUZZLE_TOKEN_TIMER, Number(0)),
            (PUZZLE_TOKEN_Y, Number(PUZZLE_HEIGHT.into())),
        ])?);
        ranges.push((at(puzzle, flags), word(puzzle_flags? & !hidden)));
    }
    Ok(ranges)
}

/// The address of the part of the scene that each of these links moves.
fn parts<const N: usize>(state: &State<'_>, links: [u32; N]) -> Result<[u32; N], String> {
    let link = Fields::new(state.model, "Nu3D::Link::Linker", [".dynamicScaler"])?;
    let (size, part) = (link.size as u32, link.ranges[0].start as u32);
    let (table, count) = link_table(state)?;
    // The game finds the part of a link by three pointers, and none where one is 0. A
    // stale pointer can lie at the end of the address space.
    let pointer = |number: u32| match state.word(table.wrapping_add(number * size + part))? {
        0 => Err(NO_PART.to_owned()),
        pointer => Ok(pointer),
    };
    if links.iter().any(|link| *link as i32 >= count) {
        return Err(NO_PART.into());
    }
    // Every link is asked for before the first that is missing ends the frame.
    let read = links.map(pointer);
    let mut parts = [0; N];
    for (address, read) in parts.iter_mut().zip(read) {
        *address = read?;
    }
    Ok(parts)
}

/// The address of the table of the scene's links and their number, 0 without a scene. A
/// visit has its scene at an address of its own, so the pointers are followed on every use.
fn link_table(state: &State<'_>) -> Result<(u32, i32), String> {
    // The scene's header has hundreds of numbers, all of which `Fields` lists. A button
    // asks in every frame while it is drawn: the header's own fields are looked through.
    let header = "NGNLoader::NGNImage";
    let named = state.model.named(header)?;
    let offset = |name: &str| {
        let mut fields = state.model.parts(&named);
        let field = fields.find(|(field, ..)| field == name);
        let (_, bytes, _) = field.ok_or_else(|| format!("no field {header}{name}"))?;
        Ok::<_, String>(bytes.start as u32)
    };
    let (table, count) = (offset(".links")?, offset(".maxLinkId")?);
    let image = state.word(state.address(SCENE)?)?;
    if image == 0 {
        return Ok((0, 0));
    }
    // A stale pointer can lie at the end of the address space.
    let read = |field: u32| state.word(image.wrapping_add(field));
    let (table, count) = (read(table), read(count));
    let (table, count) = (table?, count? as i32);
    Ok((table, if table == 0 { 0 } else { count }))
}

/// What the cheats keep between runs. A panel has it as `shared.kept.cheats`.
#[derive(Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// The saved positions of each level, by the number of its level file.
    pub positions: BTreeMap<i32, Positions>,
    /// The title of the tab in front in the lower part of the Cheats panel. Any other text
    /// stands for the first tab.
    tab: String,
    /// The level that the list of `level` has: its number in the level select.
    pub level: i32,
    /// The floor clearance that the slider of `shadow-boxes` has, in units, and whether
    /// the box `Hide impossible` below it is ticked.
    clearance: u32,
    hide_impossible: bool,
    /// The parts of the collision view whose box `Hide original models/sprites` is
    /// ticked, by the names of their toggles.
    hide_original: BTreeSet<String>,
}

impl Default for Kept {
    fn default() -> Self {
        Self {
            positions: BTreeMap::new(),
            tab: format!("{:?}", TABS[0]),
            level: 1,
            clearance: shadow_boxes::CLEARANCE,
            hide_impossible: true,
            hide_original: BTreeSet::new(),
        }
    }
}

impl Kept {
    /// The part as `Reset settings` leaves it: as at a first start, with the saved
    /// positions, which are no setting.
    pub fn reset(self) -> Self {
        Self {
            positions: self.positions,
            ..Self::default()
        }
    }
}

/// The saved positions of a level, in units, and which of them is selected.
#[derive(Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Positions {
    pub places: Vec<[i32; 3]>,
    pub selected: usize,
}

impl Positions {
    /// Saves a place: over the selected position, or as another one, which is then selected.
    fn save(&mut self, place: [i32; 3], new: bool) {
        match self.places.get_mut(self.selected) {
            Some(selected) if !new => *selected = place,
            _ => {
                self.places.push(place);
                self.selected = self.places.len() - 1;
            }
        }
    }
}

impl Cheat {
    /// The requests that run the cheat, or the reason why it does not apply: the
    /// hook is not installed, no level is played, the build lacks one of its names, a place
    /// that it writes or freezes is frozen at another value, a place of the code that a
    /// toggle patches or a call that the agent redirects for it has other bytes than the
    /// game's own, or its own condition fails. A toggle is switched on or off.
    fn requests(&self, state: &State<'_>, on: bool) -> Result<Vec<Request>, String> {
        // Without the hook the game would get the ranges while an update runs.
        if !state.memory.status.ok_or(READING)?.hooked {
            return Err(NO_HOOK.into());
        }
        // A toggle goes off wherever it is on: its values stay frozen when a level ends.
        if self.kind.level() && on {
            state.level()?;
        }
        let write = |ranges, freeze| Request::Write { ranges, freeze };
        Ok(match self.form {
            Form::Write(places) => vec![write(state.unfrozen(places)?, false)],
            Form::Function(function) => vec![write(function(state)?, false)],
            Form::Powerup(bit) => {
                let held = state.number(POWER_UPS)? as u8 & ALL_POWERUPS;
                let target = if on { held | bit } else { held & !bit };
                vec![write(powerups(state, target)?, false)]
            }
            Form::Freeze(places, _) if on => vec![write(state.unfrozen(places)?, true)],
            Form::Freeze(places, off) => {
                let frozen = state.ranges(places)?.into_iter();
                let mut requests =
                    Vec::from_iter(frozen.map(|(address, _)| Request::Unfreeze { address }));
                if !off.is_empty() {
                    requests.push(write(state.ranges(off)?, false));
                }
                requests
            }
            // The game holds one patch: the places of the other toggles stay in it, also
            // those of a toggle of the same frame. Off reads no code.
            Form::Patch(code) => {
                if on {
                    let places = code.iter();
                    state.own(places.map(|&(function, offset, own, _)| (function, offset, own)))?;
                }
                let mine = state.patch(code)?;
                let other = |(address, _): &(u32, _)| mine.iter().all(|place| place.0 != *address);
                let mut places = state.memory.patched();
                places.retain(other);
                if on {
                    places.extend(mine);
                }
                vec![Request::Patch { places }]
            }
            Form::Position => Vec::new(),
            // The calls are tested as the places of a patch are, before the agent redirects
            // them. Shadow boxes that are on get another clearance, and off reads no code.
            Form::ShadowBoxes if on => {
                if state.memory.shadow_boxes.is_none() {
                    state.own(shadow_boxes::own(state.model, &shadow_boxes::CALLS)?)?;
                }
                let (clearance, hide) = (state.clearance, state.hide);
                let request =
                    shadow_boxes::request(state.model, clearance, hide, state.buffer_jump)?;
                vec![Request::ShadowBoxes(Some(request))]
            }
            Form::ShadowBoxes => vec![Request::ShadowBoxes(None)],
            // The parts of the other toggles stay as they are, also those of a toggle of
            // the same frame. The calls are tested before the first part goes on, as
            // those of the shadow boxes, and the last part that goes off gives them back.
            Form::CollisionView(mine) => {
                let mut parts = state.memory.viewed().unwrap_or([Part::Off; 6]);
                // The level has no option: it is in the place of its picture.
                let hide = [true].into_iter().chain(state.hide_original);
                let mine = parts.iter_mut().zip(mine).zip(hide);
                for ((part, _), hide) in mine.filter(|((_, mine), _)| *mine) {
                    *part = collision_view::part(on, hide);
                }
                if parts == [Part::Off; 6] {
                    return Ok(vec![Request::CollisionView(None)]);
                }
                if state.memory.collision_view.is_none() {
                    state.own(shadow_boxes::own(state.model, &collision_view::calls())?)?;
                }
                let request = collision_view::request(state.model, parts)?;
                vec![Request::CollisionView(Some(request))]
            }
        })
    }

    /// Whether a toggle is on: each of its places is frozen at the toggle's bytes, the
    /// game's patch has each place of its code with the toggle's bytes, the game marks
    /// the shadow boxes, it draws each part of the collision view that the toggle has, or
    /// it has the toggle's powerup unlocked as of the last read.
    fn is_on(&self, state: &State<'_>) -> bool {
        let places = match self.form {
            Form::Freeze(places, _) => places,
            Form::ShadowBoxes => return state.memory.shadow_boxes.is_some(),
            Form::CollisionView(mine) => {
                let on = |(mine, part): (&bool, Part)| part != Part::Off || !mine;
                let drawn = |parts: View| mine.iter().zip(parts).all(on);
                return state.memory.collision_view.is_some_and(drawn);
            }
            Form::Patch(code) => {
                let patch = &state.memory.patch;
                let patched = |mine: Vec<_>| mine.iter().all(|place| patch.contains(place));
                return state.patch(code).is_ok_and(patched);
            }
            Form::Powerup(bit) => {
                let unlocked = |held| held as u8 & bit != 0;
                return state.number(POWER_UPS).is_ok_and(unlocked);
            }
            _ => return false,
        };
        let frozen = &state.memory.frozen;
        let frozen = |(address, bytes): &(u32, Vec<u8>)| frozen.get(address) == Some(bytes);
        let ranges = state.ranges(places);
        ranges.is_ok_and(|ranges| ranges.iter().all(frozen))
    }
}

/// Runs the cheat or the custom action with this name, for a click or for a key. The
/// error is the line that the top bar shows for one that does not apply: its label, or
/// the custom action in words, and the reason, as in `Teleport: no saved position`.
pub fn run(name: &str, shared: &mut Shared<'_>) -> Result<(), String> {
    let (label, requests) = match shared.kept.hotkeys.custom(name) {
        Some(action) => {
            let requests = action.requests(shared.model, shared.memory);
            (action.words(shared.model), requests)
        }
        None => {
            let (cheat, state) = (find(name)?, state(shared));
            let requests = cheat.requests(&state, !cheat.is_on(&state));
            if let (Form::Position, Ok(_), Ok(level)) = (&cheat.form, &requests, shared.level) {
                let saved = shared.kept.cheats.positions.entry(level.file).or_default();
                saved.save(level.buzz.position, false);
            }
            (cheat.label.into(), requests)
        }
    };
    match requests {
        Ok(requests) => requests
            .into_iter()
            .for_each(|request| shared.memory.send(request)),
        // Bytes that the action needs are on their way: the next frame runs it again.
        Err(reason) if reason == READING => shared.run.push(name.into()),
        Err(reason) => return Err(format!("{label}: {reason}")),
    }
    Ok(())
}

/// The requests of `to-void` with another Y for Buzz than its own, in units, or the
/// reason why the cheat does not apply.
pub fn to_void_at(shared: &Shared<'_>, y: i32) -> Result<Vec<Request>, String> {
    let state = State {
        depth: y,
        ..state(shared)
    };
    find(TO_VOID)?.requests(&state, true)
}

/// Why the part `Level` of the collision view would not go on now, as its box in the
/// Collision panel has the reason. Nothing where it would, and while bytes that the
/// answer needs are on their way.
pub fn no_level_view(shared: &Shared<'_>) -> Option<String> {
    let applies = find(VIEW_LEVEL).and_then(|cheat| cheat.requests(&state(shared), true));
    grey_for(applies)
}

/// `Reset settings` in the game: switches off every toggle that is on, as a click on it
/// does, and unfreezes every other frozen value but the frame delta, which is the frame
/// control's. The toggle of a powerup stays as it is: it shows a state of the game.
pub fn off(shared: &Shared<'_>, frame_delta: u32) {
    let (state, memory) = (state(shared), shared.memory);
    let on = |cheat: &&Cheat| !matches!(cheat.form, Form::Powerup(_)) && cheat.is_on(&state);
    for cheat in CHEATS.iter().filter(on) {
        let requests = cheat.requests(&state, false);
        let requests = requests.into_iter().flatten();
        requests.for_each(|request| memory.send(request));
    }
    let frozen = memory.frozen.keys().copied();
    for address in frozen.filter(|address| *address != frame_delta) {
        memory.send(Request::Unfreeze { address });
    }
}

/// What the cheats look at in a frame of the window.
fn state<'a>(shared: &Shared<'a>) -> State<'a> {
    let level = shared.level.as_ref().ok();
    let saved = level.and_then(|level| shared.kept.cheats.positions.get(&level.file));
    // The level, the first of the boxes of the view, has no option.
    let [_, options @ ..] = VIEW_BOXES;
    let hides = &shared.kept.cheats.hide_original;
    State {
        model: shared.model,
        memory: shared.memory,
        level: shared.level,
        place: saved.and_then(|saved| saved.places.get(saved.selected).copied()),
        target: shared.kept.cheats.level,
        depth: VOID,
        clearance: shared.kept.cheats.clearance,
        hide: shared.kept.cheats.hide_impossible,
        // The box of the jump is unticked while the toggle is off.
        buffer_jump: false,
        hide_original: options.map(|(name, _)| hides.contains(name)),
    }
}

/// What the control of an action that the shell runs is grey for: why the action does not
/// apply. Bytes on their way are no reason: the shell runs the action again in the next
/// frame, and a control that is grey for one frame loses the clicks around that frame.
pub fn grey_for(applies: Result<Vec<Request>, String>) -> Option<String> {
    applies.err().filter(|reason| reason != READING)
}

/// The cheats of a kind.
fn of(kind: Kind) -> impl Iterator<Item = &'static Cheat> {
    CHEATS.iter().filter(move |cheat| cheat.kind == kind)
}

fn find(name: &str) -> Result<&'static Cheat, String> {
    let cheat = CHEATS.iter().find(|cheat| cheat.name == name);
    cheat.ok_or_else(|| format!("{name}: no such cheat"))
}

/// The command `cheat`: lists the cheats, or runs the one that is named.
pub fn command(game: &mut cli::Game<'_>, args: &[String]) -> cli::Result<()> {
    let model = game.model()?;
    let lines = match args.split_first() {
        None => list(),
        Some((name, words)) => {
            let (mut memory, accepted) = (Memory::default(), &game.link.memory);
            (memory.patch, memory.shadow_boxes) = (accepted.patch.clone(), accepted.shadow_boxes);
            memory.collision_view = accepted.collision_view;
            act(game.link, model, memory, name, words)?
        }
    };
    let mut out = io::stdout();
    for line in lines {
        writeln!(out, "{line}")?;
    }
    Ok(())
}

/// A line for each cheat: its name, `button` or `toggle`, and its label.
fn list() -> Vec<String> {
    let line = |cheat: &Cheat| {
        let kind = if cheat.form.toggle() {
            "toggle"
        } else {
            "button"
        };
        format!("{}\t{kind}\t{}", cheat.name, cheat.label)
    };
    CHEATS.iter().map(line).collect()
}

/// Runs a cheat without a window and returns what the command prints: the status of the
/// last reply, or Buzz's position for `save-position`. A toggle takes `on` or `off`, the
/// shadow boxes a clearance behind `on`, `hide` or `all` behind the clearance and `buffer`
/// behind that, a toggle of the collision view with a part that has an option `hide`
/// behind `on`, and a button numbers: the three coordinates of `teleport`, and for
/// `level` the number of the level in the level select. `memory` has what the game does
/// for the connection: the places that it patches, the settings of the shadow boxes that
/// it marks, and the parts of the collision view that it draws.
fn act(
    link: &mut dyn Link,
    model: &Model,
    mut memory: Memory,
    name: &str,
    words: &[String],
) -> cli::Result<Vec<String>> {
    let cheat = find(name)?;
    let number = |word: &String| {
        let number = word.parse::<i32>();
        number.map_err(|_| format!("bad number: {word}"))
    };
    let toggle = cheat.form.toggle();
    // The command reads no settings: without its words the shadow boxes have the clearance
    // and the boxes of a first start, and a part of the collision view draws over the
    // game's own picture of its things. `all` behind the clearance marks every corner,
    // `buffer` behind `hide` or `all` lets go of Jump after a hit, and `hide` behind the
    // `on` of a part of the view takes that picture away.
    let (mut clearance, mut hide, mut buffer_jump) = (shadow_boxes::CLEARANCE, true, false);
    let mut hide_original = false;
    // The level of the collision view has no option.
    let option =
        matches!(cheat.form, Form::CollisionView([_, options @ ..]) if options != [false; 5]);
    let texts = Vec::from_iter(words.iter().map(String::as_str));
    let (on, numbers) = match (&cheat.form, &texts[..]) {
        (_, ["on"]) if toggle => (true, Vec::new()),
        (_, ["off"]) if toggle => (false, Vec::new()),
        (Form::ShadowBoxes, ["on", units, filter @ ..])
            if matches!(filter, [] | ["hide" | "all"] | ["hide" | "all", "buffer"]) =>
        {
            clearance = units.parse().map_err(|_| NO_CLEARANCE)?;
            (hide, buffer_jump) = (filter.first() != Some(&"all"), filter.len() == 2);
            (true, Vec::new())
        }
        (Form::ShadowBoxes, _) => {
            return Err(format!(
                "{name} is a toggle: on [CLEARANCE [hide or all [buffer]]] or off"
            )
            .into());
        }
        (_, ["on", "hide"]) if option => {
            hide_original = true;
            (true, Vec::new())
        }
        _ if option => return Err(format!("{name} is a toggle: on [hide] or off").into()),
        _ if toggle => return Err(format!("{name} is a toggle: on or off").into()),
        _ => (true, words.iter().map(number).collect::<Result<_, _>>()?),
    };
    let place = <[i32; 3]>::try_from(numbers.as_slice()).ok();
    let target = <[i32; 1]>::try_from(numbers.as_slice()).map_or(0, |[target]| target);

    // Reads until the level and what the cheat reads are there, as the window's frames do.
    let mut world = World::new(model);
    let (level, requests) = memory.until(link, |memory| {
        let level = match &mut world {
            Ok(world) => world.read(memory),
            Err(missing) => Err(missing.clone()),
        };
        let state = State {
            model,
            memory,
            level: &level,
            place,
            target,
            depth: VOID,
            clearance,
            hide,
            buffer_jump,
            hide_original: [hide_original; 5],
        };
        let requests = cheat.requests(&state, on)?;
        Ok((level, requests))
    })?;
    if let Form::Position = cheat.form {
        let [x, y, z] = level?.buzz.position;
        return Ok(vec![format!("{x} {y} {z}")]);
    }
    let mut status = None;
    for request in &requests {
        status = match link.request(request)? {
            Reply::Done(status) => Some(status),
            reply => return Err(failure(reply)),
        };
    }
    let lines = status.iter().flat_map(status_lines);
    Ok(lines
        .map(|(name, value)| format!("{name}={value}"))
        .collect())
}
