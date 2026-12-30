//! The actions on the level. Each returns the ranges of one write, which its caller sends:
//! those of one thing, or those of many joined into one write. Every action is refused
//! while the hook is not installed, because its ranges would be written while an update runs.

use std::f64::consts::TAU;

use crate::world::{Actor, Kind, Level, Pickup};

/// The ranges of one `Write`, each an address and its bytes, or the reason why the action
/// does not apply.
pub type Ranges = Result<Vec<(u32, Vec<u8>)>, String>;

/// Why an action writes nothing without the hook.
pub const NO_HOOK: &str = "the hook is not installed";
/// How far above a place a teleport puts Buzz, in units. He falls and lands by a collision,
/// which gives the level's code the floor that it reads.
pub const ABOVE: i32 = 256;
/// How far in front of an actor a teleport puts Buzz, in units: one and a half times his
/// width. Nearer, RC and a duck start their dialogue and a box hurts him.
const IN_FRONT: f64 = 16_000.0;
/// How far above an actor's height that place is, in units. The floor in front of an actor
/// can be higher than the actor's own position: Buzz fell through it at two soldiers.
const RAISED: i32 = 4_000;
/// The creatures whose code collects them at a touch while their phase is 102, as numbers
/// of `Toy2::Actor::CreatureId`. The test `collectibles` has their names.
const COLLECTIBLES: [i16; 13] = [6, 13, 19, 23, 28, 38, 40, 43, 50, 51, 52, 53, 59];
const COLLECTIBLE: i16 = 102;
/// Buzz's five speeds, which are 20 bytes, and his grounded timer as 0.
const NO_SPEED: [u8; 20] = [0; 20];
const NOT_GROUNDED: [u8; 2] = [0; 2];
/// The jump state 2, in the air, and behind it no floor contact.
const IN_THE_AIR: [u8; 4] = [2, 0, 0, 0];
/// The game measures the distance to a pickup from a point this far above Buzz's position,
/// in world units.
const REACH: i32 = 230;
/// The phase of an actor that dies. With 0 it is dead and waits for its respawn.
const DYING: i16 = 999;
/// Why a teleport does nothing while Buzz's action state has `zipline`, `swing` or
/// `grappling_hook`: the game then sets his position itself in every update.
const HELD: [&str; 3] = [
    "Buzz is on a zipline",
    "Buzz is on a swing",
    "the Grappling Hook pulls Buzz",
];

/// Buzz to a place, given in units: his position 256 units above it, no speed, and in the
/// air without floor contact, so that he lands by his own collision. Refused during a level
/// transition, after which Buzz respawns or the level ends, and while the game sets his
/// position itself.
pub fn teleport(level: &Level, place: [i32; 3]) -> Ranges {
    movable(level)?;
    let [x, y, z] = place;
    let at = level.addresses;
    // Y points down.
    Ok(vec![
        (at.position, numbers([x, y.saturating_sub(ABOVE), z])),
        (at.speeds, NO_SPEED.to_vec()),
        (at.jump_state, IN_THE_AIR.to_vec()),
        (at.grounded_timer, NOT_GROUNDED.to_vec()),
    ])
}

/// Buzz at a position, given in units, exactly, for a move from where he is: his speeds
/// stay, and he is in the air without floor contact, where the game gives him a contact
/// only by a collision. A jump keeps its state. Refused where a teleport is.
pub fn nudge(level: &Level, position: [i32; 3]) -> Ranges {
    movable(level)?;
    let at = level.addresses;
    let mut in_the_air = IN_THE_AIR;
    // In the jump state 0 the game's floor query gives him a contact without a collision.
    if level.buzz.jump != 0 {
        in_the_air[..2].copy_from_slice(&level.buzz.jump.to_le_bytes());
    }
    Ok(vec![
        (at.position, numbers(position)),
        (at.jump_state, in_the_air.to_vec()),
        (at.grounded_timer, NOT_GROUNDED.to_vec()),
    ])
}

/// The place this far in front of a position with a yaw, at its height, in units.
pub fn ahead([x, y, z]: [i32; 3], yaw: i16, distance: f64) -> [i32; 3] {
    // A yaw of 0 faces +Z, and a quarter turn faces +X.
    let (sin, cos) = (f64::from(yaw) * TAU / 4096.0).sin_cos();
    let ahead = |from: i32, part: f64| (f64::from(from) + distance * part).round() as i32;
    [ahead(x, sin), y, ahead(z, cos)]
}

/// Whether an actor is a collectible, one of the five that its level asks Buzz to find. A
/// character of the same creature, as the soldier who asks for the five, has another phase.
pub fn collectible(actor: &Actor) -> bool {
    COLLECTIBLES.contains(&actor.creature) && actor.phase == COLLECTIBLE
}

/// `teleport` to an actor: to a place 16,000 units in front of it and 4,000 units above its
/// height, or to the place of a collectible itself, where Buzz touches it. Many of them
/// stand where the floor ends in front of them.
pub fn teleport_to_actor(level: &Level, actor: &Actor) -> Ranges {
    if collectible(actor) {
        return teleport(level, actor.position);
    }
    let [x, y, z] = ahead(actor.position, actor.yaw, IN_FRONT);
    // Y points down.
    teleport(level, [x, y.saturating_sub(RAISED), z])
}

/// A pickup to Buzz, where the game collects it in its next update. Refused for a pickup
/// that is gone or locked, for a hint, for a powerup and for an unknown kind.
pub fn collect(level: &Level, pickup: &Pickup) -> Ranges {
    hooked(level)?;
    if pickup.position.is_none() {
        return Err("the pickup is gone".into());
    }
    match pickup.kind {
        // The game starts the cutscene of the hint and leaves the hint where it is.
        Kind::Hint => return Err("the pickup is a hint".into()),
        Kind::Unknown => return Err("the kind of the pickup is unknown".into()),
        // The pickup of a powerup comes back, at the place where it was collected.
        Kind::CosmicShield
        | Kind::RocketBoots
        | Kind::DiskLauncher
        | Kind::HoverBoots
        | Kind::GrapplingHook => return Err("the pickup is a powerup".into()),
        _ => {}
    }
    // Nothing collects a pickup without a radius.
    if pickup.radius == 0 {
        return Err("the pickup is locked".into());
    }
    let ([x, y, z], at) = (level.buzz.position, level.addresses);
    // A world unit is 32 units.
    let mut bytes = numbers([x >> 5, (y >> 5) - REACH, z >> 5]);
    bytes.extend([pickup.link, pickup.flags | at.drawn]);
    let entry = at.pickups + pickup.index as u32 * at.pickup_size;
    Ok(vec![(entry, bytes)])
}

/// The removal timer of an actor as 1: the game kills the actor, which respawns as usual.
/// Refused for an actor that is no enemy, for a boss, for an actor that is not alive, and
/// for one that is not active: the game runs the timer in the actor's update, so the kill
/// would wait for the next one.
pub fn kill(level: &Level, actor: &Actor) -> Ranges {
    hooked(level)?;
    enemy(actor)?;
    if actor.phase == 0 || actor.phase == DYING {
        return Err("the actor is not alive".into());
    }
    if !actor.active {
        return Err("the actor is not active".into());
    }
    let timer = level.addresses.removal_timer;
    field(level, actor, timer, &1_i16.to_le_bytes())
}

/// The area index of an actor as -1, which hides the actor and stops it. Refused for an
/// actor that is no enemy, for a boss and for an actor that is removed.
pub fn remove(level: &Level, actor: &Actor) -> Ranges {
    hooked(level)?;
    enemy(actor)?;
    if actor.removed() {
        return Err("the actor is removed".into());
    }
    let area = level.addresses.area_index;
    field(level, actor, area, &(-1_i8).to_le_bytes())
}

/// The area index of a removed actor as 0.
pub fn bring_back(level: &Level, actor: &Actor) -> Ranges {
    hooked(level)?;
    if !actor.removed() {
        return Err("the actor is not removed".into());
    }
    let area = level.addresses.area_index;
    field(level, actor, area, &[0])
}

fn hooked(level: &Level) -> Result<(), String> {
    if level.hooked {
        return Ok(());
    }
    Err(NO_HOOK.into())
}

/// Whether a write of Buzz's position moves him: not during a level transition, after which
/// he respawns or the level ends, and not while the game sets his position itself.
fn movable(level: &Level) -> Result<(), String> {
    hooked(level)?;
    playing(level)?;
    let mut held = level.addresses.held.iter().zip(HELD);
    match held.find(|(bit, _)| level.buzz.action & **bit != 0) {
        Some((_, reason)) => Err(reason.into()),
        None => Ok(()),
    }
}

/// A level transition is the death of Buzz or the end of the level: nothing that needs him
/// in play applies during one.
pub fn playing(level: &Level) -> Result<(), String> {
    if level.transition != 0 {
        return Err("Buzz is dying or the level is ending".into());
    }
    Ok(())
}

/// Killing and removing are for the enemies that are no bosses.
fn enemy(actor: &Actor) -> Result<(), String> {
    if !actor.enemy {
        return Err("the actor is no enemy".into());
    }
    if actor.boss {
        return Err("the actor is a boss".into());
    }
    Ok(())
}

/// The bytes of a field of an actor as one range, given the address of the field in slot 0.
fn field(level: &Level, actor: &Actor, in_slot_0: u32, bytes: &[u8]) -> Ranges {
    let address = in_slot_0 + actor.slot as u32 * level.addresses.actor_size;
    Ok(vec![(address, bytes.to_vec())])
}

/// Three numbers as the game stores them.
fn numbers(numbers: [i32; 3]) -> Vec<u8> {
    numbers.map(i32::to_le_bytes).concat()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::us;
    use crate::world::creature_name;
    use crate::world::tests::level;

    fn refused(ranges: Ranges) -> String {
        ranges.unwrap_err()
    }

    /// The level of the tests with a change.
    fn changed(change: impl FnOnce(&mut Level)) -> Level {
        let mut level = level();
        change(&mut level);
        level
    }

    fn unhooked() -> Level {
        changed(|level| level.hooked = false)
    }

    #[test]
    fn teleports() {
        let level = level();
        // The four ranges of the safe teleport, in the US executable: the position 256
        // units above the place, the five speeds, the jump state with the floor contact,
        // and the grounded timer.
        let ranges = vec![
            (
                0x0052_F300,
                [1000_i32, -2256, 3000].map(i32::to_le_bytes).concat(),
            ),
            (0x0052_F368, vec![0; 20]),
            (0x0052_F38C, vec![2, 0, 0, 0]),
            (0x0052_F39C, vec![0, 0]),
        ];
        assert_eq!(teleport(&level, [1000, -2000, 3000]), Ok(ranges));

        // In front of the robot, which faces +Z, and of the boss, which faces -Z, and 4,000
        // units above their heights.
        let position = |ranges: Ranges| ranges.unwrap().swap_remove(0);
        let to = |actor| position(teleport_to_actor(&level, &level.actors[actor]));
        assert_eq!(to(1), position(teleport(&level, [16000, -7200, 25600])));
        assert_eq!(to(2), position(teleport(&level, [-400, -4500, -16600])));
        // A quarter turn faces +X, and its opposite -X.
        let turned = |yaw| Actor {
            yaw,
            ..level.actors[1]
        };
        let to = |yaw| position(teleport_to_actor(&level, &turned(yaw)));
        assert_eq!(to(1024), position(teleport(&level, [32000, -7200, 9600])));
        assert_eq!(to(-1024), position(teleport(&level, [0, -7200, 9600])));
        // To the place of the sheep itself, which is a collectible, and in front of an actor
        // of the same creature with another phase, which faces -X.
        let sheep = level.actors[0];
        let to = |phase| position(teleport_to_actor(&level, &Actor { phase, ..sheep }));
        assert_eq!(to(102), position(teleport(&level, [100, 200, 300])));
        assert_eq!(to(1), position(teleport(&level, [-15900, -3800, 300])));

        assert_eq!(refused(teleport(&unhooked(), [0; 3])), NO_HOOK);
        let robot = level.actors[1];
        assert_eq!(refused(teleport_to_actor(&unhooked(), &robot)), NO_HOOK);
        // A death or the end of the level.
        let ending = changed(|level| level.transition = 2);
        let transition = "Buzz is dying or the level is ending";
        assert_eq!(refused(teleport(&ending, [0; 3])), transition);
        assert_eq!(refused(teleport_to_actor(&ending, &robot)), transition);
        // The game sets Buzz's position itself: the three bits of his action state.
        for (bit, reason) in [
            (0x0008, "Buzz is on a zipline"),
            (0x0400, "Buzz is on a swing"),
            (0x2000, "the Grappling Hook pulls Buzz"),
        ] {
            let held = changed(|level| level.buzz.action |= bit);
            assert_eq!(refused(teleport(&held, [0; 3])), reason);
            assert_eq!(refused(teleport_to_actor(&held, &robot)), reason);
        }
        // A health below 0 is that of a ghost, whom a teleport takes like any Buzz.
        let ghost = changed(|level| level.buzz.health = -1);
        assert!(teleport(&ghost, [0; 3]).is_ok());
        // A place at the edge of the numbers.
        assert!(teleport(&level, [i32::MAX, i32::MIN, 0]).is_ok());
    }

    #[test]
    fn nudges() {
        let level = level();
        // The position as it is given, the jump state 2 for a Buzz in no jump, with the
        // floor contact, and the grounded timer. The speeds stay.
        let ranges = vec![
            (
                0x0052_F300,
                [1000_i32, -2000, 3000].map(i32::to_le_bytes).concat(),
            ),
            (0x0052_F38C, vec![2, 0, 0, 0]),
            (0x0052_F39C, vec![0, 0]),
        ];
        assert_eq!(nudge(&level, [1000, -2000, 3000]), Ok(ranges));
        // A jump keeps its state, here that of a rise with Jump held.
        let rising = changed(|level| level.buzz.jump = 1);
        let state = nudge(&rising, [0; 3]).unwrap().swap_remove(1);
        assert_eq!(state, (0x0052_F38C, vec![1, 0, 0, 0]));
        // Refused where a teleport is.
        assert_eq!(refused(nudge(&unhooked(), [0; 3])), NO_HOOK);
        let ending = changed(|level| level.transition = 2);
        let transition = "Buzz is dying or the level is ending";
        assert_eq!(refused(nudge(&ending, [0; 3])), transition);
        let swing = changed(|level| level.buzz.action |= 0x0400);
        assert_eq!(refused(nudge(&swing, [0; 3])), "Buzz is on a swing");

        // 4,000 units in front of a position: a yaw of 0 faces +Z, a quarter turn +X, a
        // half turn -Z and three quarters -X. The height stays.
        let to = |yaw| ahead([100, -200, 300], yaw, 4000.0);
        assert_eq!(to(0), [100, -200, 4300]);
        assert_eq!(to(1024), [4100, -200, 300]);
        assert_eq!(to(2048), [100, -200, -3700]);
        assert_eq!(to(3072), [-3900, -200, 300]);
        // An eighth of a turn is 2,828.4 units on each axis, rounded to a whole unit.
        assert_eq!(to(512), [2928, -200, 3128]);
        assert_eq!(to(1536), [2928, -200, -2528]);
        // The angle wraps: a turn more and a turn less face the same way.
        assert_eq!(to(4096 + 512), to(512));
        assert_eq!(to(-1024), to(3072));
        // A place at the edge of the numbers.
        assert_eq!(ahead([i32::MAX, 0, i32::MIN], 512, 4000.0)[0], i32::MAX);
    }

    #[test]
    fn collectibles() {
        // The creatures to which the game gives code that counts a collectible. George,
        // Mildred and Karen have that of the pilot, whose passengers they are.
        let names = "SHEEP ARMY 2_LTYKE 2_MOUSE 3_CHICK 4_MARTIAN 6_RABID 4_DUCKS 4_GEORGE \
                     4_MILDRED 4_KAREN 4_PILOT 5_LUGGAGE";
        let model = us();
        let creatures = COLLECTIBLES.map(|creature| creature_name(&model, creature));
        assert_eq!(creatures.join(" "), names);
    }

    #[test]
    fn collects() {
        let level = level();
        let [coin, battery, token, hint, shield, part, unknown] = level.pickups[..] else {
            panic!("the level has other pickups");
        };
        // The 14 bytes of the write: Buzz's position in world units, 230 above his feet,
        // then the link and the flags of the entry with `drawn`.
        let at = [200_i32, -330, 300].map(i32::to_le_bytes).concat();
        let entry = |link, flags| [at.clone(), vec![link, flags]].concat();
        let collected = |pickup: &Pickup| collect(&level, pickup);
        assert_eq!(collected(&coin), Ok(vec![(0x0055_46BC, entry(16, 0x91))]));
        assert_eq!(
            collected(&battery),
            Ok(vec![(0x0055_46CC, entry(60, 0x91))])
        );
        assert_eq!(collected(&part), Ok(vec![(0x0055_470C, entry(200, 0x91))]));
        // A position that is no multiple of 32 units, above and below 0.
        let moved = changed(|level| level.buzz.position = [33, -1, -33]);
        let at = [1_i32, -231, -2].map(i32::to_le_bytes).concat();
        let ranges = vec![(0x0055_46BC, [at, vec![16, 0x91]].concat())];
        assert_eq!(collect(&moved, &coin), Ok(ranges));

        assert_eq!(refused(collect(&unhooked(), &coin)), NO_HOOK);
        assert_eq!(refused(collected(&token)), "the pickup is gone");
        assert_eq!(refused(collected(&hint)), "the pickup is a hint");
        assert_eq!(refused(collected(&shield)), "the pickup is a powerup");
        let unknown = refused(collected(&unknown));
        assert_eq!(unknown, "the kind of the pickup is unknown");
        let locked = Pickup { radius: 0, ..coin };
        assert_eq!(refused(collected(&locked)), "the pickup is locked");
        for kind in [
            Kind::RocketBoots,
            Kind::DiskLauncher,
            Kind::HoverBoots,
            Kind::GrapplingHook,
        ] {
            let pickup = Pickup { kind, ..battery };
            assert_eq!(refused(collected(&pickup)), "the pickup is a powerup");
        }
        // Every other kind is collected.
        for kind in [
            Kind::ExtraLife,
            Kind::GreenLaser,
            Kind::Token,
            Kind::ChallengeCollectible,
        ] {
            assert!(collected(&Pickup { kind, ..battery }).is_ok());
        }
    }

    #[test]
    fn kills_and_removals() {
        let level = level();
        let [sheep, robot, boss, removed] = level.actors[..] else {
            panic!("the level has other actors");
        };
        // The removal timer of slot 2 as 1, and the area index of slots 2 and 63.
        let timer = vec![(0x0052_C8B0 + 2 * 156, vec![1, 0])];
        assert_eq!(kill(&level, &robot), Ok(timer));
        let area = vec![(0x0052_C8AC + 2 * 156, vec![0xFF])];
        assert_eq!(remove(&level, &robot), Ok(area));
        let area = vec![(0x0052_C8AC + 63 * 156, vec![0])];
        assert_eq!(bring_back(&level, &removed), Ok(area));
        // A character is brought back too.
        let hidden = Actor { area: -1, ..sheep };
        assert!(bring_back(&level, &hidden).is_ok());

        let unhooked = unhooked();
        assert_eq!(refused(kill(&unhooked, &robot)), NO_HOOK);
        assert_eq!(refused(remove(&unhooked, &robot)), NO_HOOK);
        assert_eq!(refused(bring_back(&unhooked, &removed)), NO_HOOK);
        for action in [kill, remove] {
            assert_eq!(refused(action(&level, &sheep)), "the actor is no enemy");
            assert_eq!(refused(action(&level, &boss)), "the actor is a boss");
        }
        for phase in [0, 999] {
            let dead = Actor { phase, ..robot };
            assert_eq!(refused(kill(&level, &dead)), "the actor is not alive");
        }
        // The game does not update a removed enemy, nor one that is far from Buzz.
        let far = Actor {
            active: false,
            ..robot
        };
        for idle in [removed, far] {
            assert_eq!(refused(kill(&level, &idle)), "the actor is not active");
        }
        assert_eq!(refused(remove(&level, &removed)), "the actor is removed");
        let reason = refused(bring_back(&level, &robot));
        assert_eq!(reason, "the actor is not removed");
    }

    /// The bytes of the writes fit the fields that they are for.
    #[test]
    fn layout_of_the_writes() {
        let model = us();
        // From the start of the first place to the end of the last.
        let length = |first: &str, last: &str| {
            let (first, _) = model.range(first).unwrap();
            let (last, size) = model.range(last).unwrap();
            (last + size - first) as usize
        };
        let buzz = |field: &str| format!("Toy2::g_buzzActor.{field}");
        let position = buzz("transform.pos");
        assert_eq!(length(&position, &position), numbers([0; 3]).len());
        let speeds = length(&buzz("velX"), &buzz("localStrafeSpeed"));
        assert_eq!(speeds, NO_SPEED.len());
        let jump = length(&buzz("jumpState"), &buzz("collisionFlags"));
        assert_eq!(jump, IN_THE_AIR.len());
        let timer = buzz("supportGraceTimer");
        assert_eq!(length(&timer, &timer), NOT_GROUNDED.len());
        let actor = |field: &str| format!("Toy2::g_levelActors[0].{field}");
        assert_eq!(length(&actor("killTimer"), &actor("killTimer")), 2);
        assert_eq!(length(&actor("areaIndex"), &actor("areaIndex")), 1);
        // The position, the link and the flags of a pickup follow each other.
        let pickup = |field: &str| format!("Toy2::Collectables::g_pickupTable.data[0].{field}");
        assert_eq!(length(&pickup("pos"), &pickup("props.linkId")), 13);
        assert_eq!(length(&pickup("pos"), &pickup("props.flags")), 14);
    }
}
