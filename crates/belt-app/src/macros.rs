//! The macros: inputs that the agent makes for the player before every update. A macro is
//! an entry of the table `MACROS`: a toggle of the Macros panel, an action for a key and a
//! name of the `macro` command. The agent has the macros that are on from one request,
//! `Macros`, with what it needs of the game for them, by the names of the tables.

use std::io::{self, Write};

use belt_features::macros::{
    AUTO_SPIN, CIRCLE_JUMP, DELAYED_JUMP, FAST_CLIMB, MAX_DISTANCE, MAX_HEIGHT, RAPID_FIRE,
    RE_SPIN, SPIN_CANCEL, WIGGLE, ZIPLINE_DODGE,
};
use belt_protocol::{self as protocol, Request};
use eframe::egui;

use crate::actions::NO_HOOK;
use crate::cli;
use crate::collision_view::POLES;
use crate::memory::Memory;
use crate::model::Model;
use crate::shell::{self, Shared, clicked};

/// A macro.
pub struct Macro {
    /// The name by which the command, the shell and the hotkeys switch it.
    pub name: &'static str,
    /// The caption of its toggle, which its line of the keys has too.
    pub label: &'static str,
    /// The section of the panel that has its toggle.
    section: &'static str,
    /// What the pointer shows on its toggle.
    about: &'static str,
    /// Its bit of the macros that a request has on.
    bit: u16,
}

impl Macro {
    /// Whether the macros that the game has on have this one.
    fn is_on(&self, has: Option<protocol::Macros>) -> bool {
        has.is_some_and(|request| request.on & self.bit != 0)
    }
}

/// The macros, in the order of the panel. Those of a section follow each other.
pub const MACROS: [Macro; 11] = [
    Macro {
        name: "max-height-jump",
        label: "Hold jump for max height double jump",
        section: "Jumps",
        about: "While Jump is held, lets go of Jump for the one update in which Buzz stops \
                rising in a jump. The held Jump then starts the second jump at the top of \
                the first, which is the highest double jump",
        bit: MAX_HEIGHT,
    },
    Macro {
        name: "max-distance-jump",
        label: "Hold jump for max distance extended double jump",
        section: "Jumps",
        about: "While Jump is held, lets go of Jump when Buzz stops rising in a jump, and \
                presses it again in the last update before he has fallen back to the height \
                at which the jump began, or to a floor. That is the latest second jump that \
                the game still carries to its full height, and it takes Buzz farthest. Where \
                no second jump comes, Jump stays let go until the button is released",
        bit: MAX_DISTANCE,
    },
    Macro {
        name: "delayed-jump",
        label: "Delayed auto jump walking off platforms",
        section: "Jumps",
        about: "When Buzz walks off a floor and the next floor is more than 2,048 units \
                below him, presses Jump in the last update in which the game still starts a \
                jump from the floor, and holds it while Buzz rises. A Jump that the player \
                presses meanwhile takes over",
        bit: DELAYED_JUMP,
    },
    Macro {
        name: "fast-pole-climb",
        label: "Hold jump to fast pole climb",
        section: "Climbing",
        about: "While Jump is held on a pole, climbs it about twice as fast as Up climbs: \
                Buzz jumps off the pole, brakes by a sharp turn just outside its reach, \
                double jumps and steers back to it, again and again. Hold jump to auto \
                circle jump climbs by circle jumps, without that turn, which is slower. The \
                first jump off is the game's own, toward the direction that is held, or the \
                way that Buzz faces with none, and the later ones keep that line. Where \
                something stops a round, he climbs past it. Near the top he climbs the rest \
                and hangs, and a new press of Jump there is the game's own jump off. \
                Letting go of Jump ends it at once",
        bit: FAST_CLIMB,
    },
    Macro {
        name: "circle-jump",
        label: "Hold jump to auto circle jump",
        section: "Climbing",
        about: "While Jump is held on a pole, climbs it by circle jumps: Buzz jumps off the \
                pole, flies a round path beside it, double jumps on the way and comes back \
                to it higher up, again and again. The macro steers that path as a stick \
                does, also for a keyboard, without the sharp turn of Hold jump to fast pole \
                climb: it is slower than that macro, and about twice as fast as Up climbs. \
                A round path is wider, so it needs more room around the pole, and where \
                something stops one, the next go to the other side. The first jump off is \
                the game's own, toward the direction that is held, or the way that Buzz \
                faces with none, and the later ones keep that line. Near the top he climbs \
                the rest and hangs, and a new press of Jump there is the game's own jump \
                off. Letting go of Jump ends it at once",
        bit: CIRCLE_JUMP,
    },
    Macro {
        name: "zipline-dodge",
        label: "Auto dodge hazards on ziplines",
        section: "Climbing",
        about: "On a zipline, jumps over a spark that comes up behind Buzz: he double jumps \
                off the line, the spark passes under him, and the line takes him again, which \
                costs about 1.3 seconds of the ride. The sparks are those of Alleys and \
                Gullies. A spark that starts close behind him cannot be jumped, and hits him as \
                it does without the macro. A Jump that the player presses on a zipline is the \
                player's: the game's own jump off",
        bit: ZIPLINE_DODGE,
    },
    Macro {
        name: "wiggle",
        label: "Wiggle extend movement",
        section: "Rocket Boots",
        about: "While the Rocket Boots run, steers Buzz in the player's place, once they have \
                brought him up to speed: he swings to one side of the direction that is held \
                and then to the other, about 60 degrees each way and slower at the end of \
                each swing, which takes him about 4.5% farther along that direction at 60 \
                updates a second. In the last quarter second of the boots he turns so that he \
                runs on along it behind them. With no direction held he runs where the camera \
                looks. A held direction beside Up turns his way as it does without the macro",
        bit: WIGGLE,
    },
    Macro {
        name: "rapid-fire",
        label: "Hold laser to rapid fire",
        section: "Weapons",
        about: "While Fire is held, lets go of Fire in every other update, so that each press \
                is a new one and fires the laser: as many shots as the game takes presses. A \
                held Fire then charges no shot",
        bit: RAPID_FIRE,
    },
    Macro {
        name: "auto-spin",
        label: "Auto spin before taking damage",
        section: "Weapons",
        about: "Presses Spin for one update just before the touch of an enemy or an enemy's \
                shot would hurt Buzz, while he stands free on a floor: the spin throws the \
                shot back, and the touch costs no health. It does not save him from a beam, a \
                cannon, a laser or a spark, from the shots that no spin throws back, or from \
                anything while he is in the air. A spin protects him for 28 ticks, and in the \
                20 ticks behind them no new spin can start: what touches him then hurts him. A \
                Spin that the player holds stays the player's: the macro presses nothing while \
                it is held. With Auto re-spin on, its spin goes on until Fire is pressed or \
                Buzz is in the air, so those 20 ticks do not come: in 20 runs at seven kinds \
                of enemy he lost no health, where he lost 2 with this macro alone. This \
                macro and Auto cancel spin with laser exclude each other, because the cancel \
                would end its spin behind one update: one that goes on switches the other off",
        bit: AUTO_SPIN,
    },
    Macro {
        name: "spin-cancel",
        label: "Auto cancel spin with laser",
        section: "Weapons",
        about: "Presses Fire for one update, in the update behind a press of Spin that starts \
                a spin: a new press of Fire ends a spin, so the next press of Spin starts one \
                at once, where the game takes none for 48 ticks. The spin then counts in the \
                update of its press alone, where it counts for 28 ticks: it hits the enemies \
                in reach and throws a shot back in that one update, and protects Buzz in no \
                later one. The weapon that Buzz has fires 12 ticks behind the cancel, unless \
                the next spin comes first: with the Disk Launcher that shot costs a disk. A \
                held Spin charges no charged spin while the macro is on, and a second press of \
                Spin in a jump is a stomp. Where Fire is down in the update of the press, the \
                macro lets go of it for one update, and the spin ends an update later if Fire \
                is still held then: a Fire that is let go before cancels nothing. This macro \
                excludes Auto spin before taking damage and Auto re-spin, whose spins it would \
                end: it switches both off when it goes on, and each of them switches it off",
        bit: SPIN_CANCEL,
    },
    Macro {
        name: "re-spin",
        label: "Auto re-spin",
        section: "Weapons",
        about: "Keeps a spin going. A spin protects Buzz for 28 ticks: in the update in which \
                they would end, the macro presses Fire and Spin together for that one update, \
                which starts the spin anew with no shot, so one press of Spin spins on without \
                a gap. A press of Spin in a spin that runs gets Fire beside it, which starts \
                the spin anew at once. It ends when Fire is pressed, which ends a spin, and \
                where that update finds Buzz in the air, where a press of Spin would be a \
                stomp: the spin then runs out. Whatever else ends a spin ends it too, as a hit \
                and a sharp turn do. The macro presses nothing while Fire or Visor toggle is \
                held, or while Spin stays held, which charges a spin. In the update behind its \
                press the game takes a new press for a held one: a Fire that is down in that \
                update alone is lost, and a Spin that is pressed there charges. This macro and \
                Auto cancel spin with laser exclude each other: one that goes on switches the \
                other off",
        bit: RE_SPIN,
    },
];

/// The macros that exclude each other: one of a pair that goes on switches the other off.
const CONFLICTS: [(&str, &str); 4] = [
    ("max-height-jump", "max-distance-jump"),
    ("fast-pole-climb", "circle-jump"),
    ("auto-spin", "spin-cancel"),
    ("spin-cancel", "re-spin"),
];

fn find(name: &str) -> Result<&'static Macro, String> {
    let found = MACROS.iter().find(|entry| entry.name == name);
    found.ok_or_else(|| format!("{name}: no such macro"))
}

/// The macros of the connected build.
pub struct Macros {
    /// The request with no macro on: what the agent needs of the game.
    request: protocol::Macros,
}

impl Macros {
    /// Resolves the names that the agent needs, or returns the one that the build lacks.
    pub fn new(model: &Model) -> Result<Self, String> {
        Ok(Self {
            request: protocol::Macros {
                on: 0,
                actions: model.address("InputManager::g_curButtonsPressed")?,
                gameplay_input: model.address("InputManager::g_directionInputState")?,
                frame_delta: model.address("Renderer::g_frameDelta")?,
                buzz: model.address("Toy2::g_buzzActor")?,
                action_state: model.address("Toy2::Buzz::g_buzzActionState")?,
                jump_start: model.address("Toy2::Buzz::g_jumpStartY")?,
                jump_start_valid: model.address("Toy2::Buzz::g_isJumpStartValid")?,
                demo: model.address("Toy2::g_demoMode")?,
                rocket_boots: model.address("Toy2::g_rocketBootsDuration")?,
                stick_count: model.address("InputManager::g_directionalInputCount")?,
                stick: (
                    model.address("InputManager::g_analogInputX")?,
                    model.address("InputManager::g_analogInputY")?,
                ),
                orbit_yaw: model.address("Toy2::Camera::g_gameplayCameraState.orbitYaw")?,
                pole_state: model.address("Toy2::Buzz::g_poleState")?,
                jump_cooldown: model.address("Toy2::Buzz::g_jumpOffCooldown")?,
                pole_offset: model.address("Toy2::Buzz::g_poleRecordOffset")?,
                knocked_back: model.address("Toy2::Buzz::g_isKnockedBack")?,
                // The pointer to the poles is no symbol of ten executables: the agent takes
                // its address from the instruction of the game's code that loads it.
                poles: model.address(POLES.0)? + POLES.1,
                zipline_state: model.address("Toy2::Buzz::g_ziplineState")?,
                zipline_distance: model.address("Toy2::Buzz::g_ziplineProgress")?,
                zipline_length: model.address("Toy2::Buzz::g_ziplineLength")?,
                zipline_direction: model.address("Toy2::Buzz::g_ziplineDirection")?,
                particle_table: model.address("Nu3D::Particles::g_particleInstances")?,
                spin_timer: model.address("Toy2::Buzz::g_spinTimer")?,
                spin_charge: model.address("Toy2::Buzz::g_spinCharge")?,
                actor_table: model.address("Toy2::g_levelActors")?,
            },
        })
    }

    /// The request that switches a macro on or off beside those that the game has on,
    /// which are those of `has`: nothing where none is left on. A macro that goes on
    /// switches off the macros that conflict with it.
    fn switched(
        &self,
        has: Option<protocol::Macros>,
        name: &str,
        on: bool,
    ) -> Result<Option<protocol::Macros>, String> {
        let (mut request, bit) = (has.unwrap_or(self.request), find(name)?.bit);
        request.on = request.on & !bit | if on { bit } else { 0 };
        // The other macro of each pair that names this one.
        let pairs = CONFLICTS.into_iter().filter(|_| on);
        let others = pairs.filter_map(|(first, second)| match name {
            name if name == first => Some(second),
            name if name == second => Some(first),
            _ => None,
        });
        for other in others {
            request.on &= !find(other)?.bit;
        }
        Ok((request.on != 0).then_some(request))
    }

    /// Switches the macro with this name, for a click or for a key: on where the game has
    /// it off, and off where it has it on. The error is the line that the top bar shows
    /// where it does not apply: its label, and the reason.
    pub fn switch(&self, memory: &Memory, name: &str) -> Result<(), String> {
        let (entry, has) = (find(name)?, memory.asked_macros());
        let on = !entry.is_on(has);
        if let Some(reason) = unable(memory) {
            return Err(format!("{}: {reason}", entry.label));
        }
        memory.send(Request::Macros(self.switched(has, name, on)?));
        Ok(())
    }

    /// Draws the Macros panel: the toggle of each macro, with its key behind its label,
    /// under the heading of its section. A toggle is drawn as pressed while the game has
    /// its macro on, and names its macro for the shell to switch.
    pub fn ui(&self, ui: &mut egui::Ui, shared: &mut Shared<'_>) {
        let (has, reason) = (shared.memory.asked_macros(), unable(shared.memory));
        shell::scroll().show(ui, |ui| {
            let sections = MACROS.chunk_by(|first, second| first.section == second.section);
            for (place, section) in sections.enumerate() {
                if place > 0 {
                    ui.separator();
                }
                ui.strong(section.first().map_or("", |entry| entry.section));
                ui.horizontal_wrapped(|ui| {
                    for entry in section {
                        let on = entry.is_on(has);
                        let label = shared.kept.hotkeys.label(entry.name, entry.label);
                        let toggle = egui::Button::new(label).selected(on);
                        if clicked(ui, toggle, entry.about, reason) {
                            shared.run.push(entry.name.into());
                        }
                    }
                });
            }
        });
    }
}

/// Why no macro can be switched now: without the hook nothing runs before an update.
fn unable(memory: &Memory) -> Option<&'static str> {
    let hooked = memory.status.is_some_and(|status| status.hooked);
    (!hooked).then_some(NO_HOOK)
}

/// The command `macro`: lists the macros, or switches the one that is named on or off,
/// beside those that this connection has switched on.
pub fn command(game: &mut cli::Game<'_>, args: &[String]) -> cli::Result<()> {
    let macros = Macros::new(game.model()?)?;
    let (name, on) = match args {
        [] => {
            let mut out = io::stdout();
            for entry in &MACROS {
                writeln!(out, "{}\t{}", entry.name, entry.label)?;
            }
            return Ok(());
        }
        [name, word] if word == "on" => (name, true),
        [name, word] if word == "off" => (name, false),
        [name, ..] => return Err(format!("{name} is a toggle: on or off").into()),
    };
    let request = macros.switched(game.link.memory.macros, name, on)?;
    cli::send(game.link, &Request::Macros(request))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::link::tests::status;
    use crate::model::tests::us;

    /// The macros that a request has on, by their names.
    fn on(request: Option<protocol::Macros>) -> Vec<&'static str> {
        let on = MACROS.iter().filter(|entry| entry.is_on(request));
        on.map(|entry| entry.name).collect()
    }

    #[test]
    fn the_request_of_the_us_executable() {
        let request = protocol::Macros {
            on: MAX_DISTANCE,
            actions: 0x0088_279C,
            gameplay_input: 0x0052_AD88,
            frame_delta: 0x0052_F2D4,
            buzz: 0x0052_F300,
            action_state: 0x0053_C828,
            jump_start: 0x0053_C674,
            jump_start_valid: 0x0053_C61C,
            demo: 0x0052_AD94,
            rocket_boots: 0x0053_C5E0,
            stick_count: 0x0083_0C34,
            stick: (0x0073_1CD8, 0x0073_1CDC),
            orbit_yaw: 0x0052_F3C8,
            pole_state: 0x0053_C668,
            jump_cooldown: 0x0053_C658,
            pole_offset: 0x0053_C5E4,
            knocked_back: 0x0053_C834,
            // In the first instruction of `Toy2::Buzz::HandlePoleClimb`, `mov eax, [ADDRESS]`.
            poles: 0x0043_54E1,
            zipline_state: 0x0053_C618,
            zipline_distance: 0x0053_C614,
            zipline_length: 0x0053_C5D8,
            zipline_direction: 0x0053_C638,
            particle_table: 0x0052_9E58,
            spin_timer: 0x0053_C650,
            spin_charge: 0x0053_C83C,
            actor_table: 0x0052_C840,
        };
        let macros = Macros::new(&us()).unwrap();
        let switched = macros.switched(None, "max-distance-jump", true);
        assert_eq!(switched, Ok(Some(request)));
    }

    #[test]
    fn a_macro_that_goes_on_switches_off_those_that_conflict_with_it() {
        let macros = Macros::new(&us()).unwrap();
        let switch = |has, name, to| macros.switched(has, name, to).unwrap();
        // The pairs that exclude each other: the two macros of a held Jump, the two of a
        // pole, and the cancel with the spin's macro and with the re-spin, because it ends
        // a spin behind one update, where the one has it protect Buzz and the other
        // starts it anew.
        let pairs = [
            ("max-height-jump", "max-distance-jump"),
            ("fast-pole-climb", "circle-jump"),
            ("auto-spin", "spin-cancel"),
            ("spin-cancel", "re-spin"),
        ];
        // Each macro goes on beside each other one, and switches it off where the two
        // are a pair, either way.
        let names = MACROS.each_ref().map(|entry| entry.name);
        for first in names {
            for second in names {
                let pair = pairs.contains(&(first, second)) || pairs.contains(&(second, first));
                let has = switch(switch(None, first, true), second, true);
                let stays = |name: &&str| *name == second || *name == first && !pair;
                let expected = Vec::from_iter(names.into_iter().filter(stays));
                assert_eq!(on(has), expected, "{first} and then {second}");
            }
        }
        // The cancel switches off both macros that it excludes at once.
        let both = switch(switch(None, "auto-spin", true), "re-spin", true);
        assert_eq!(on(switch(both, "spin-cancel", true)), ["spin-cancel"]);
        // A macro that goes off switches nothing else, and neither does one that is on
        // already or off already.
        let (height, delayed, fire) = ("max-height-jump", "delayed-jump", "rapid-fire");
        let has = switch(
            switch(switch(None, height, true), delayed, true),
            fire,
            true,
        );
        assert_eq!(on(switch(has, "max-distance-jump", false)), on(has));
        assert_eq!(on(switch(has, delayed, true)), [height, delayed, fire]);
        let has = switch(has, delayed, false);
        assert_eq!(on(has), [height, fire]);
        // Without a macro that is on there is no request: the agent's macros end.
        assert_eq!(switch(switch(has, fire, false), height, false), None);
        let none = macros.switched(None, "boots", true);
        assert_eq!(none, Err("boots: no such macro".into()));
    }

    #[test]
    fn a_click_switches_beside_what_the_game_has_and_what_waits_for_it() {
        let (macros, mut memory) = (Macros::new(&us()).unwrap(), Memory::default());
        let [_, _, delayed, _, _, _, _, fire, _, _, _] = MACROS.each_ref().map(|entry| entry.name);
        // Without the hook nothing runs before an update.
        let no_hook = "Hold laser to rapid fire: the hook is not installed";
        assert_eq!(macros.switch(&memory, fire), Err(no_hook.into()));
        assert_eq!(memory.asked_macros(), None);
        memory.status = Some(status(1));
        // Two keys in one frame: the second macro goes on beside the first, whose request
        // waits for the frame's read.
        macros.switch(&memory, fire).unwrap();
        macros.switch(&memory, delayed).unwrap();
        assert_eq!(on(memory.asked_macros()), [delayed, fire]);
        assert_eq!(memory.macros, None);
        // The same keys again switch both off.
        macros.switch(&memory, fire).unwrap();
        macros.switch(&memory, delayed).unwrap();
        assert_eq!(memory.asked_macros(), None);
    }

    #[test]
    fn each_macro_has_a_bit_of_its_own() {
        let macros = Macros::new(&us()).unwrap();
        for entry in &MACROS {
            let request = macros.switched(None, entry.name, true).unwrap();
            assert_eq!(on(request), [entry.name]);
            // Its name has no space, as the name of a custom action of the hotkeys has.
            assert!(!entry.name.contains(' '));
        }
        // The sections, each in one piece.
        let sections = MACROS.chunk_by(|first, second| first.section == second.section);
        let sections = Vec::from_iter(sections.map(|section| (section[0].section, section.len())));
        let expected = [
            ("Jumps", 3),
            ("Climbing", 3),
            ("Rocket Boots", 1),
            ("Weapons", 4),
        ];
        assert_eq!(sections, expected);
    }
}
