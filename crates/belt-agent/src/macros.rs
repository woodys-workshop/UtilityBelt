//! The macros: a feature that runs in the hook. While a client has asked for it, the agent
//! presses and lets go of buttons and of directions for the player in the actions of every
//! update, and holds the stick for the circle jump. The app sends every address.

#![deny(
    clippy::indexing_slicing,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::panic
)]

pub use belt_features::macros::Memory;
use belt_features::macros::{
    ACTION_STATE, ACTIONS, ACTOR_TABLE, AUTO_SPIN, BODY, BUZZ, BUZZ_FACING, Buzz, DEMO,
    FRAME_DELTA, GAMEPLAY_INPUT, JUMP_COOLDOWN, JUMP_START, JUMP_START_VALID, KNOCKED_BACK, Now,
    ORBIT_YAW, PARTICLE_TABLE, POLE_OFFSET, POLE_SIZE, POLE_STATE, Pole, RECORD, RIDING,
    ROCKET_BOOTS, Ride, SPIN_CHARGE, SPIN_TIMER, STICK_AXIS, STICK_COUNT, ZIPLINE_DIRECTION,
    ZIPLINE_DISTANCE, ZIPLINE_DODGE, ZIPLINE_LENGTH, ZIPLINE_STATE,
};
use belt_protocol as protocol;

use crate::code;
use crate::memory::{self, number};

/// The feature while it is on, which the hook keeps behind its lock.
pub struct Macros {
    request: protocol::Macros,
    /// Where the game has its pointer to the record of the level's poles: what the
    /// instruction of the request loads it from.
    poles: u32,
    /// What the macros keep between updates. A snapshot's slot keeps it as it is at the
    /// save, and a restore puts it back: the macros go on as they did from the save.
    pub memory: Memory,
    /// The stick's count that the circle jump found before the update that runs.
    count: Option<i32>,
}

impl Drop for Macros {
    /// The end of the macros while an update of the circle jump runs.
    fn drop(&mut self) {
        self.after_update();
    }
}

impl Macros {
    /// The macros of a request, which have nothing kept, or none for no request.
    pub fn new(request: Option<protocol::Macros>) -> Result<Option<Self>, String> {
        let Some(request) = request else {
            return Ok(None);
        };
        let poles = code::loaded(request.poles)?;
        Ok(Some(Self {
            request,
            poles,
            memory: Memory::default(),
            count: None,
        }))
    }

    /// Runs before an update. `written` says that the update's input is not the player's:
    /// the tape's player has written it, or the shadow boxes have it for the Jump after a
    /// hit. The macros stay out of such an update and forget. In every other one they
    /// write the actions where a macro changes them, and the stick where a macro has it:
    /// a count of 0 where the wiggle or the fast climb has the directions, and a count of
    /// 1 and the two axes of the circle jump. Where an input lock ends a swing of the
    /// wiggle, they put Buzz's facing angle on his line. A place that cannot be read
    /// leaves the input as it is.
    pub fn before_update(&mut self, written: bool) {
        if written {
            self.memory = Memory::default();
            return;
        }
        let Some(now) = self.now() else {
            return;
        };
        let at = &self.request;
        // In a locked update no direction counts, and the boots turn Buzz to his facing angle.
        if let Some(line) = self.memory.facing(at.on, &now) {
            let facing = at.buzz.wrapping_add(BUZZ_FACING as u32);
            memory::write(facing, &line.to_le_bytes());
        }
        let actions = self.memory.actions(at.on, &now);
        if actions != now.actions {
            memory::write(at.actions, &actions.to_le_bytes());
        }
        // With a count of 1 the game reads the stick's axes in the place of the directions.
        if let Some((count, axes)) = self.memory.stick(&now) {
            if count != now.stick_count {
                memory::write(at.stick_count, &count.to_le_bytes());
                // Without a joystick nothing but a write changes the count: the circle
                // jump's 1 is for this update alone.
                self.count = axes.map(|_| now.stick_count);
            }
            if let Some((x, y)) = axes {
                memory::write(at.stick.0, &x.to_le_bytes());
                memory::write(at.stick.1, &y.to_le_bytes());
            }
        }
    }

    /// Runs when an update has run: the stick's count is the one that the circle jump
    /// found before it.
    pub fn after_update(&mut self) {
        if let Some(count) = self.count.take() {
            memory::write(self.request.stick_count, &count.to_le_bytes());
        }
    }

    /// What the game holds for the update that follows, or nothing where a part of it
    /// cannot be read.
    fn now(&self) -> Option<Now> {
        let at = &self.request;
        let pole_state = i32::from_le_bytes(number::<POLE_STATE>(at.pole_state)?);
        let pole_offset = i32::from_le_bytes(number::<POLE_OFFSET>(at.pole_offset)?);
        // A level without poles has no record of them.
        let record = number::<RECORD>(self.poles).map(u32::from_le_bytes);
        let pole = record.and_then(|record| {
            let pole = record.wrapping_add(self.memory.pole(pole_state, pole_offset));
            Pole::read(&number::<POLE_SIZE>(pole)?)
        });
        let buzz = Buzz::read(&number::<BUZZ>(at.buzz)?)?;
        let now = Now {
            actions: u16::from_le_bytes(number::<ACTIONS>(at.actions)?),
            input: u16::from_le_bytes(number::<GAMEPLAY_INPUT>(at.gameplay_input)?),
            delta: u32::from_le_bytes(number::<FRAME_DELTA>(at.frame_delta)?),
            buzz,
            action: u32::from_le_bytes(number::<ACTION_STATE>(at.action_state)?),
            start_y: i32::from_le_bytes(number::<JUMP_START>(at.jump_start)?),
            start_valid: number::<JUMP_START_VALID>(at.jump_start_valid)? != [0; JUMP_START_VALID],
            demo: number::<DEMO>(at.demo)? != [0; DEMO],
            boots: i32::from_le_bytes(number::<ROCKET_BOOTS>(at.rocket_boots)?),
            stick_count: i32::from_le_bytes(number::<STICK_COUNT>(at.stick_count)?),
            stick: (
                i32::from_le_bytes(number::<STICK_AXIS>(at.stick.0)?),
                i32::from_le_bytes(number::<STICK_AXIS>(at.stick.1)?),
            ),
            orbit: i16::from_le_bytes(number::<ORBIT_YAW>(at.orbit_yaw)?),
            pole_state,
            cooldown: i32::from_le_bytes(number::<JUMP_COOLDOWN>(at.jump_cooldown)?),
            pole_offset,
            knocked_back: number::<KNOCKED_BACK>(at.knocked_back)? != [0; KNOCKED_BACK],
            pole,
            ride: self.ride(&buzz),
            spin_timer: i32::from_le_bytes(number::<SPIN_TIMER>(at.spin_timer)?),
            spin_charge: i32::from_le_bytes(number::<SPIN_CHARGE>(at.spin_charge)?),
            hurt: false,
        };
        // The two tables are read only for an update in which a press starts a spin.
        let hurt = at.on & AUTO_SPIN != 0 && now.spins() && self.hurts(&now);
        Some(Now { hurt, ..now })
    }

    /// What the dodge reads of a ride on a zipline, while it is on and Buzz is on one:
    /// nothing of the line and of the particles is read for a Buzz who rides none.
    fn ride(&self, buzz: &Buzz) -> Option<Ride> {
        let at = &self.request;
        let on = at.on & ZIPLINE_DODGE != 0;
        if !on || number::<ZIPLINE_STATE>(at.zipline_state)? != RIDING.to_le_bytes() {
            return None;
        }
        Ride::read(
            buzz,
            i32::from_le_bytes(number::<ZIPLINE_DISTANCE>(at.zipline_distance)?),
            i32::from_le_bytes(number::<ZIPLINE_LENGTH>(at.zipline_length)?),
            &number::<ZIPLINE_DIRECTION>(at.zipline_direction)?,
            &number::<PARTICLE_TABLE>(at.particle_table)?,
        )
    }

    /// Whether the game's tables of the actors and of the particles have what would hurt
    /// Buzz in the update that follows. A table that cannot be read has nothing.
    fn hurts(&self, now: &Now) -> bool {
        let (mut actors, mut particles) = ([0; ACTOR_TABLE], [0; PARTICLE_TABLE]);
        memory::read_into(self.request.actor_table, &mut actors)
            && memory::read_into(self.request.particle_table, &mut particles)
            && now.hurts(&actors, &particles, number::<BODY>)
    }
}
