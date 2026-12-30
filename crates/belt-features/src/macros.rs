//! The macros: inputs that the agent makes for the player. Each is a table of states: what
//! the hook finds before an update, what the macro decides, and what it writes into the
//! actions of that update, which is the bit of Jump or of Fire taken out or put in, the
//! bit of Spin put in, or the four directions, and for the circle jump the stick.
//! See `docs/research/game-internals.md` for background on the game's input and movement.
//!
//! The agent's feature module calls this in its hook before every update whose input no
//! replay has written: it reads the game's numbers into a [`Now`], with the pole that
//! [`Memory::pole`] names, with the ride of a zipline as [`Ride::read`] has it and, where
//! [`Now::spins`] holds, with what [`Now::hurts`] says of the game's tables of the actors
//! and of the particles, and asks [`Memory::facing`] for a facing angle that Buzz is to
//! have, [`Memory::actions`] for the actions of the update, which it writes where they
//! differ, and [`Memory::stick`] for the stick's count and its two axes, where a macro
//! has them.

use std::f64::consts::PI;

pub use crate::collision_view::holds::RECORD;
use crate::collision_view::holds::{POINT, RECORD_POINTS};
use crate::collision_view::volumes::{
    self, CHEST, Ellipsoid, PARTICLE, PARTICLE_LIFETIME, sin_cos, world,
};
pub use crate::collision_view::volumes::{
    ACTOR_TABLE, BODY, PARTICLE_TABLE, SPIN_CHARGE, SPIN_TIMER,
};
use crate::shadow_boxes::{Point, field};

// The layouts of what the game holds. A test holds each number against the type table.

/// Buzz's actor, `Toy2::BuzzActor`: its size, and where it has his X, his Y, his Z, his
/// yaw, his flags, his facing angle, his velocity along X, his vertical velocity, his
/// velocity along Z, his speed along his heading, the floor value, his jump state, his
/// floor contact, his invincibility timer, his health and his grounded timer. The agent
/// writes his facing angle.
pub const BUZZ: usize = 0xA0;
const BUZZ_X: usize = 0x00;
const BUZZ_Y: usize = 0x04;
const BUZZ_Z: usize = 0x08;
const BUZZ_YAW: usize = 0x0E;
const BUZZ_FLAGS: usize = 0x40;
pub const BUZZ_FACING: usize = 0x48;
const BUZZ_VELOCITY_X: usize = 0x68;
const BUZZ_VELOCITY_Y: usize = 0x6C;
const BUZZ_VELOCITY_Z: usize = 0x70;
const BUZZ_ALONG: usize = 0x74;
const BUZZ_FLOOR_Y: usize = 0x84;
const BUZZ_JUMP_STATE: usize = 0x8C;
const BUZZ_CONTACT: usize = 0x8E;
const BUZZ_INVINCIBLE: usize = 0x94;
const BUZZ_HEALTH: usize = 0x96;
const BUZZ_GROUNDED: usize = 0x9C;

/// The bytes of the other numbers that the agent reads for a [`Now`]: the actions of an
/// update, the gameplay input, the frame delta, Buzz's action state, the Y of his jump
/// start, whether that Y is valid, the demo mode, the Rocket Boots timer, the stick's
/// count, each of its two axes, the camera's orbit yaw, the pole state, the jump cooldown,
/// the pole record offset, whether Buzz is knocked back, the zipline state, his distance
/// along the zipline that he rides, its length and its direction.
pub const ACTIONS: usize = 2;
pub const GAMEPLAY_INPUT: usize = 2;
pub const FRAME_DELTA: usize = 4;
pub const ACTION_STATE: usize = 4;
pub const JUMP_START: usize = 4;
pub const JUMP_START_VALID: usize = 4;
pub const DEMO: usize = 4;
pub const ROCKET_BOOTS: usize = 4;
pub const STICK_COUNT: usize = 4;
pub const STICK_AXIS: usize = 4;
pub const ORBIT_YAW: usize = 2;
pub const POLE_STATE: usize = 4;
pub const JUMP_COOLDOWN: usize = 4;
pub const POLE_OFFSET: usize = 4;
pub const KNOCKED_BACK: usize = 4;
pub const ZIPLINE_STATE: usize = 4;
pub const ZIPLINE_DISTANCE: usize = 4;
pub const ZIPLINE_LENGTH: usize = 4;
pub const ZIPLINE_DIRECTION: usize = POINT;

/// A pole is two points of the record of a level's poles. The load of a level leaves its
/// foot in the first, and its kind and its height in the X and the Y of the second. A
/// pole of the kind 2 slides Buzz down, and Up does nothing on it.
pub const POLE_SIZE: usize = 2 * POINT;
const SLIDES: i32 = 2;

/// The zipline state of a Buzz who rides.
pub const RIDING: i32 = 2;

/// A particle of the game's table, behind its position: where it has its velocity and
/// its kind.
const PARTICLE_VELOCITY: usize = 0x0C;
const PARTICLE_KIND: usize = 0x2D;

/// The bits of Fire and of Jump in the gameplay input, for the actions that the control
/// scheme makes Fire and Jump. Under the control scheme 0, the one that the macros take,
/// the actions have the two at the same bits. And the bit of Spin, which the actions
/// have there too.
const FIRE: u16 = 0x8000;
const JUMP: u16 = 0x4000;
const SPIN: u16 = 0x2000;

/// The four directions of the actions.
const UP: u16 = 0x0010;
const RIGHT: u16 = 0x0020;
const DOWN: u16 = 0x0040;
const LEFT: u16 = 0x0080;
const DIRECTIONS: u16 = UP | RIGHT | DOWN | LEFT;

/// The visor toggle of the actions, a new press of which starts the visor view.
const VISOR_TOGGLE: u16 = 0x0400;

/// The flags of a Buzz whose input the game has locked, and of one in fluid.
const INPUT_LOCKED: u16 = 0x0004;
const IN_FLUID: u16 = 0x0100;

/// The bits of Buzz's action state in which the game has no second jump: a charged spin
/// and the Cosmic Shield. And those in which its jump code does not run, or Jump does
/// something else: a ledge grab, a zipline, a pole, a stomp, a swing, the Grappling Hook
/// and the Hover Boots.
const CHARGED_SPIN: u32 = 0x0002;
const COSMIC_SHIELD: u32 = 0x0800;
const LEDGE_GRAB: u32 = 0x0004;
const ZIPLINE: u32 = 0x0008;
const POLE: u32 = 0x0010;
const STOMP: u32 = 0x0040;
const SWING: u32 = 0x0400;
const GRAPPLING_HOOK: u32 = 0x2000;
const HOVER_BOOTS: u32 = 0x4000;
const NO_SECOND_JUMP: u32 = CHARGED_SPIN | COSMIC_SHIELD;
const BUSY: u32 = LEDGE_GRAB | ZIPLINE | POLE | STOMP | SWING | GRAPPLING_HOOK | HOVER_BOOTS;

/// The bits in which the wiggle stays out: in the visor view a direction turns the view,
/// and on a slide the game turns Buzz too slowly. The game starts none of the states
/// above while the Rocket Boots run, and a collected pair ends them.
const VISOR_VIEW: u32 = 0x0100;
const SLIDING: u32 = 0x0001_0000;
const NO_WIGGLE: u32 = VISOR_VIEW | SLIDING;

/// The bits with which no pole takes Buzz, by the test of the game's own code: every bit
/// of his action state but those of the floor, of a pole and of the gun. And those with
/// which a press of Spin starts no spin: every bit but those of the floor and of the gun.
const NO_POLE: u32 = 0x000F_FF6E;
const NO_SPIN: u32 = 0x000F_FF7E;

// What the game's code has as constants.

/// What the jump code adds to Buzz's vertical velocity for each tick of an update, and the
/// most that he falls in a tick.
const GRAVITY: i64 = 64;
const FALL: i64 = 2048;

/// A second jump starts with a vertical velocity above this.
const SECOND_JUMP: i32 = -1024;

/// The floor value of a place with no floor below it.
const NO_FLOOR: i32 = i32::MIN;

/// The spin timer behind the update whose press of Spin started a spin, and the timer
/// above which a spin counts in the game's two tests, in ticks.
const SPIN_START: i32 = 48;
const SPIN_COUNTS: i32 = 20;

/// How far below a floor's Y Buzz's Y can be without a floor contact: a fall ends in the
/// update that would take him further.
const REACH: i64 = 192;

/// How far below Buzz a floor has to be for the delayed jump. A run on a level floor
/// leaves the floor for a few updates too, with the floor up to 1,371 units below him.
const DROP: i64 = 2048;

/// The angles of a turn, and those that Buzz turns in a tick on the Rocket Boots toward a
/// facing angle that is 768 to 2,047 from his heading: his full rate.
const TURN: i64 = 4096;
const RATE: i64 = 96;

/// The game's angle of the four directions with a stick's count of 0, by their bits, and
/// the actions of the eight directions that it has, from Up to the right in steps of 512.
const ANGLES: [i64; 16] = [
    0, 0, 1024, 512, 2048, 0, 1536, 0, 3072, 3584, 0, 0, 2560, 0, 0, 0,
];
const EIGHT: [u16; 8] = [
    UP,
    UP | RIGHT,
    RIGHT,
    DOWN | RIGHT,
    DOWN,
    DOWN | LEFT,
    LEFT,
    UP | LEFT,
];

/// An axis of the stick below this is 0 to the game.
const AXIS: u32 = 6144;

/// A pole takes a Buzz whose X and Z are this near to its own, in steps of 256, squared,
/// and whose Y is no further below its foot than the first of these and no nearer to its
/// top than the second, where his climb ends.
const TAKES: i64 = 512;
const BELOW_FOOT: i64 = 7680;
const BELOW_TOP: i64 = 13824;

// The numbers of the wiggle, tuned against the game.

/// The numbers of a swing, by the ticks of an update.
struct Numbers {
    /// How far Buzz's heading goes from his line: he turns back where the turn of an
    /// update would take it past this. And the same for his first turn back, which is
    /// early so that the middle of his track is the line.
    limit: i64,
    first: i64,
    /// The limit on a line with a place, for a Buzz who is on that line.
    near: i64,
    /// How far past the line his heading is when he turns slower.
    slow: i64,
    /// The ticks for which he keeps his heading at the limit before he turns back.
    hold: i64,
}

/// At one and at two ticks an update: he turns slower past the line and keeps his heading
/// at the limit, where he is fastest along his line and a turn back costs speed.
const FINE: Numbers = Numbers {
    limit: 600,
    first: 384,
    near: 576,
    slow: 288,
    hold: 1,
};

/// From three ticks on, where an update turns him by 288 or more: the full rate to a
/// wider limit, with no heading at which he turns slower, and no hold.
const COARSE: Numbers = Numbers {
    limit: 744,
    first: 432,
    near: 640,
    slow: TURN,
    hold: 0,
};

/// On a line with a place, the units beside it that take one unit of the angle off the
/// limit on the side that he turns to, and add one on the other side, by a tick's turn at
/// most. With the middle of his swing beside the line a turn back is then a tick earlier
/// or later, which brings the middle back.
const LEAN: i64 = 32;

/// Where he is to face, from his heading, to the side that he turns to: at his full
/// rate, and in the slower turn.
const AHEAD: i64 = 1280;
const TOWARD: i64 = 576;

/// The speed along his heading from which the wiggle starts: a swing loses way while the
/// boots still bring him up to speed.
const START: i32 = 1400;

/// The last ticks of the boots, in which he turns for a straight run behind them, and
/// the heading that he turns to, in the camera's angles from the line, on the other side
/// of it. The camera follows his heading, and on foot he runs where the camera looks.
/// While a held direction turns the line, the camera is beside it by that direction.
const END: i64 = 16;
const BACK: i64 = 3;

/// The line has 32 units for one of an angle, and a held direction turns it by one such
/// unit a tick for each unit of its angle, of which 768 count at most: as fast as the
/// game turns Buzz and the camera for that direction without the wiggle.
const LINE: i64 = 32;
const STEER: i64 = 768;

// The numbers of the two macros of a pole, from the game's arithmetic and tuned against
// the game.

/// The room below the top of his climb that a jump off of the fast climb needs, and that
/// one with its second jump needs: with less he would rise past the place where the pole
/// takes him. A round that nothing stops takes him more than the first of the two above
/// its jump off.
const SINGLE: i64 = 9216;
const FULL: i64 = 15616;

/// The numbers of a round that differ by the macro that flies it.
struct Flight {
    /// The room below the top of his climb that a jump off needs.
    room: i64,
    /// The vertical velocity from which Jump is let go for one update of a flight: the
    /// next update has the second jump.
    release: i32,
    /// Off the pole and inside its reach, a speed below this says that something stopped
    /// him.
    slow: i64,
}

/// The fast climb, whose flights have 18 to 20 ticks.
const FAST: Flight = Flight {
    room: SINGLE,
    release: -576,
    slow: 700,
};

/// The circle jump, whose flights have 30 to 36 ticks, and rise 18,304 units at the most
/// at a frame delta that stays.
const CIRCLE: Flight = Flight {
    room: 18_432,
    release: -256,
    slow: 512,
};

/// The length of the stick's two axes at full tilt. At half of it nothing pushes a Buzz
/// who is faster than 448 units a tick, so he turns at his full rate and his circle
/// closes.
const TILT: f64 = 32768.0;

/// How far ahead of his heading the stick of the circle jump is, on the side of the
/// round: he turns at his full rate, and never at once.
const LEAD: i64 = 1100;

/// The stick is at the pole once its axis is within this of his heading.
const NEAR: i64 = 1024;

/// A round of the circle jump that leaves him less than this above its jump off was
/// stopped outside the pole's reach: the next ones turn to the other side.
const STOPPED: i64 = 16_384;

/// How far from the pole's axis the brake of the fast climb is to end: a little past the
/// 5,888 units at which the pole lets a Buzz who jumped off be taken again.
const REST: i64 = 6100;

/// The ticks of a brake at the most, and those of a push out of the pole's reach before
/// the line turns around.
const BRAKE_TICKS: i64 = 20;
const PUSH_TICKS: i64 = 12;

/// A direction more than 1,500 units from his heading turns him at once, which is the
/// brake. The game measures a direction from the camera's angle, which is the orbit yaw
/// to a unit: two units more.
const SNAP: i64 = 1500 + 2;

/// How far his heading can be beside a direction of the eight for the direction three of
/// the eight on to turn him at once, on either side.
const BESIDE: i64 = 3 * 512 - SNAP - 1;

// The numbers of the dodge on a zipline, from the game's arithmetic and tuned against
// the game.

/// A rider's place is this far below his line.
const HANG: i128 = 15_872;

/// The kind of the sparks that the code of Alleys and Gullies runs along its ziplines,
/// and how far across his line a spark of that line can be. The game's direction of a
/// line is a little shorter than 4,096, so these sums find a spark of his line up to
/// 2,300 units across it where it is due.
const SPARK: u8 = 76;
const ACROSS: i128 = 4096;

/// The speed of a ride, in units a tick: a slower spark does not gain on a rider. And
/// how far behind a rider a spark at its greatest width touches him.
const RIDE: i128 = 1536;
const TOUCH: i128 = 7008;

/// The double jump has Buzz clear of a spark that is under him 32 to 51 ticks behind the
/// jump off. He jumps where the spark is under him 41 ticks behind it or sooner, and no
/// sooner than 33: each of the two with the units that he flies along the line in its
/// ticks, 1,024 in the first tick and 16 less in each one after it.
const LATEST: (i128, i128) = (41, 28_864);
const SOONEST: (i128, i128) = (33, 25_344);

// The number of the spin, tuned against the game.

/// The world units of reach that the tests of the spin have more than the game's: a place
/// that is led by its velocity is off by up to that.
const MARGIN: i32 = 32;

/// What the hook finds before an update: what the update before left.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Now {
    /// The actions as the device read left them, which is what the player holds.
    pub actions: u16,
    /// The gameplay input of the update before.
    pub input: u16,
    /// The frame delta of the update that follows.
    pub delta: u32,
    pub buzz: Buzz,
    /// Buzz's action state, which the game made at the start of the update before.
    pub action: u32,
    /// The Y of Buzz's jump start, and whether the game takes the speed of a second jump
    /// from his height above it.
    pub start_y: i32,
    pub start_valid: bool,
    /// Whether the game plays a demo.
    pub demo: bool,
    /// The Rocket Boots timer: the ticks that they still run.
    pub boots: i32,
    /// The stick's count, with which the game says whether it reads the stick's two axes,
    /// X and Y, or the four directions of the actions.
    pub stick_count: i32,
    pub stick: (i32, i32),
    /// The camera's orbit yaw, which the game measures the stick's angle from.
    pub orbit: i16,
    /// The pole state: above 0 on a pole, -1 from a jump off it until Buzz is out of its
    /// reach, and 0 otherwise. The jump cooldown, in ticks. And the pole record offset,
    /// by which the game names the pole that has him.
    pub pole_state: i32,
    pub cooldown: i32,
    pub pole_offset: i32,
    /// Whether a hit has knocked Buzz back: until he is grounded again, no pole takes him.
    pub knocked_back: bool,
    /// The pole that [`Memory::pole`] names, where the level has it.
    pub pole: Option<Pole>,
    /// The ride of a zipline, for a Buzz who is on one while the dodge is on.
    pub ride: Option<Ride>,
    /// The spin timer, in ticks, and the spin charge.
    pub spin_timer: i32,
    pub spin_charge: i32,
    /// What [`Now::hurts`] says, where [`Now::spins`] holds.
    pub hurt: bool,
}

/// What the macros read of Buzz's actor. Y grows downward.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Buzz {
    pub x: i32,
    pub y: i32,
    pub z: i32,
    /// His heading.
    pub yaw: i16,
    pub flags: u16,
    /// His facing angle, which the game turns his heading to.
    pub facing: i16,
    /// His velocity along X, his vertical velocity and his velocity along Z.
    pub vx: i32,
    pub vy: i32,
    pub vz: i32,
    /// His speed along his heading.
    pub along: i32,
    /// The floor value: the Y of a floor at his X and Z, or `NO_FLOOR`.
    pub floor: i32,
    pub jump_state: i16,
    pub contact: u16,
    /// His invincibility timer, in ticks: no hit takes health while it is above 0.
    pub invincible: i16,
    pub health: i16,
    pub grounded: i16,
}

impl Buzz {
    /// What the bytes of Buzz's actor hold.
    pub fn read(actor: &[u8; BUZZ]) -> Option<Self> {
        let long = |at| field(actor, at).map(i32::from_le_bytes);
        let short = |at| field(actor, at).map(i16::from_le_bytes);
        Some(Self {
            x: long(BUZZ_X)?,
            y: long(BUZZ_Y)?,
            z: long(BUZZ_Z)?,
            yaw: short(BUZZ_YAW)?,
            flags: short(BUZZ_FLAGS)? as u16,
            facing: short(BUZZ_FACING)?,
            vx: long(BUZZ_VELOCITY_X)?,
            vy: long(BUZZ_VELOCITY_Y)?,
            vz: long(BUZZ_VELOCITY_Z)?,
            along: long(BUZZ_ALONG)?,
            floor: long(BUZZ_FLOOR_Y)?,
            jump_state: short(BUZZ_JUMP_STATE)?,
            contact: short(BUZZ_CONTACT)? as u16,
            invincible: short(BUZZ_INVINCIBLE)?,
            health: short(BUZZ_HEALTH)?,
            grounded: short(BUZZ_GROUNDED)?,
        })
    }
}

/// What the macros of a pole read of one: its foot, its kind and its height.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Pole {
    pub foot: Point,
    pub kind: i32,
    pub height: i32,
}

impl Pole {
    /// What the bytes of a pole hold.
    pub fn read(pole: &[u8; POLE_SIZE]) -> Option<Self> {
        let (foot, second) = (Point::read(pole)?, Point::read(pole.get(POINT..)?)?);
        Some(Self {
            foot,
            kind: second.x,
            height: second.y,
        })
    }

    /// How far Buzz is above the pole's foot, and how far below the end of a climb.
    fn climb(&self, buzz: &Buzz) -> (i64, i64) {
        let up = i64::from(self.foot.y) - i64::from(buzz.y);
        (up, i64::from(self.height) - BELOW_TOP - up)
    }
}

/// What the dodge reads of a ride on a zipline: the nearest spark that counts, as how far
/// it is behind him along the line, in units, and its speed along the line, in units a
/// tick.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ride {
    pub spark: Option<(i128, i128)>,
}

impl Ride {
    /// What the game holds of a ride: Buzz's distance along his line and its length, in
    /// world units, the bytes of its direction, a vector of the length 4,096, and those
    /// of the game's table of the particles. A spark counts where it is behind him on
    /// his line, faster than a ride, and would touch him before the line ends. The sums
    /// are of numbers of 32 bits and of their products, in 128 bits: none overflows.
    pub fn read(
        buzz: &Buzz,
        distance: i32,
        length: i32,
        direction: &[u8],
        particles: &[u8],
    ) -> Option<Self> {
        let direction = Point::read(direction)?;
        let left = i64::from(length) - i64::from(distance);
        let along = |x: i128, y: i128, z: i128| {
            let [dx, dy, dz] = [direction.x, direction.y, direction.z].map(i128::from);
            (x * dx + y * dy + z * dz) >> 12
        };
        let (particles, _) = particles.as_chunks::<PARTICLE>();
        let sparks = particles.iter().filter_map(|particle| {
            let long = |at| field(particle, at).map(|bytes| i128::from(i32::from_le_bytes(bytes)));
            let life = i16::from_le_bytes(field(particle, PARTICLE_LIFETIME)?);
            if life <= 0 || field(particle, PARTICLE_KIND)? != [SPARK] {
                return None;
            }
            // The way to it from the point of the line above him.
            let x = long(0)? - i128::from(buzz.x);
            let y = long(4)? - i128::from(buzz.y) + HANG;
            let z = long(8)? - i128::from(buzz.z);
            let gap = -along(x, y, z);
            let across = x * x + y * y + z * z - gap * gap;
            let [vx, vy, vz] = [0, 4, 8].map(|part| long(PARTICLE_VELOCITY + part));
            let speed = along(vx?, vy?, vz?);
            let touches = (gap - TOUCH) * RIDE <= (speed - RIDE) * 32 * i128::from(left);
            let counts = gap > 0 && across <= ACROSS * ACROSS && speed > RIDE && touches;
            counts.then_some((gap, speed))
        });
        Some(Self {
            spark: sparks.min(),
        })
    }
}

// The sums below are of numbers of 32 bits, in 64 bits: none of them overflows.
impl Now {
    /// Whether the player holds the button of these bits.
    fn holds(&self, button: u16) -> bool {
        self.actions & button != 0
    }

    /// Whether Buzz moves freely, so that the game's jump code runs and takes Jump from
    /// the actions. In fluid a Jump that is down again starts a first jump, so the macros
    /// of the jump stay out there.
    fn free(&self) -> bool {
        self.buzz.flags & (INPUT_LOCKED | IN_FLUID) == 0 && self.action & BUSY == 0
    }

    /// Whether Buzz moves freely and the game has a second jump for him.
    fn second_jump(&self) -> bool {
        self.free() && self.action & NO_SECOND_JUMP == 0
    }

    /// Whether the game lets a pole take Buzz, and Jump and the directions are his: no
    /// hit has knocked him back, his action state has no bit with which no pole takes
    /// him, his input is not locked, and he is not in fluid, where the macros of the jump
    /// stay out.
    fn pole_takes(&self) -> bool {
        !self.knocked_back
            && self.buzz.flags & (INPUT_LOCKED | IN_FLUID) == 0
            && self.action & NO_POLE == 0
    }

    /// Buzz's vertical velocity after the gravity of the update that follows.
    fn velocity(&self) -> i64 {
        i64::from(self.buzz.vy) + GRAVITY * i64::from(self.delta)
    }

    /// Whether the rise of a first jump with Jump held ends in the update that follows:
    /// from here on a release costs no height. A Buzz with a floor contact has landed.
    fn rise_ends(&self) -> bool {
        self.buzz.jump_state == 1 && self.buzz.contact == 0 && self.velocity() >= 0
    }

    /// Buzz's Y after the update that follows, for a Buzz who falls freely in it.
    fn after(&self) -> i64 {
        i64::from(self.buzz.y) + self.velocity().min(FALL) * i64::from(self.delta)
    }

    /// Whether the floor value is a floor below Buzz. Where the nearest surface above him
    /// is a floor, the game's floor query gives that one.
    fn floor_below(&self) -> bool {
        let floor = self.buzz.floor;
        floor != NO_FLOOR && i64::from(floor) + REACH >= i64::from(self.buzz.y)
    }

    /// Whether the update that follows is the last that the game takes for a second jump
    /// with its speed from the height: Buzz is above the Y of his jump start, and after
    /// this update he is not, or is down at the Y of the floor below him. Without such a
    /// speed to wait for, every update is the last.
    fn last_chance(&self) -> bool {
        let (start, after) = (i64::from(self.start_y), self.after());
        !self.start_valid
            || start <= i64::from(self.buzz.y)
            || start <= after
            || self.floor_below() && after >= i64::from(self.buzz.floor)
    }

    /// The angle that the player holds, to the right of Up, or nothing without a
    /// direction. With a stick's count of 1 or 2 the game takes it from the stick's two
    /// axes, and else from the four directions.
    fn held(&self) -> Option<i64> {
        let directions = (self.actions & DIRECTIONS) >> 4;
        if directions == 0 {
            return None;
        }
        if !matches!(self.stick_count, 1 | 2) {
            return ANGLES.get(usize::from(directions)).copied();
        }
        // An axis below 6,144 is 0 to the game.
        let axis = |axis: i32| f64::from(if axis.unsigned_abs() < AXIS { 0 } else { axis });
        Some(fixed_angle(axis(self.stick.0), axis(self.stick.1)).rem_euclid(TURN))
    }

    /// `Auto spin before taking damage`: whether a press of Spin in the update that
    /// follows starts a spin, in an update that can take health from Buzz. Spin is up and
    /// was up in the update before, so the press is a new one, and the game takes it. The
    /// update counts his invincibility timer down to 0, and his health is not negative,
    /// with which nothing hurts him. He stands free on a floor: the update makes the bit
    /// of the floor from his grounded timer. And no spin runs: the update counts the spin
    /// timer down before it tests the press.
    pub fn spins(&self) -> bool {
        let (buzz, delta) = (&self.buzz, i64::from(self.delta));
        !self.holds(SPIN)
            && self.input & SPIN == 0
            && buzz.flags & INPUT_LOCKED == 0
            && i64::from(buzz.invincible) <= delta
            && buzz.health >= 0
            && self.action & NO_SPIN == 0
            && buzz.grounded != 0
            && i64::from(self.spin_timer) <= delta
            && self.spin_charge == 0
    }

    /// `Auto spin before taking damage`: whether the touch of an actor or a shot would
    /// cost Buzz health in the update that follows. It is the game's two tests of his
    /// chest with 32 world units more reach: against the body of each actor of the game's
    /// table whose touch costs health, with both an update later, by the velocity that
    /// the game has for each, and against each particle of its table that a spin throws
    /// back, where the update finds it. `clip` reads the body of a clip at its address.
    pub fn hurts(
        &self,
        actors: &[u8],
        particles: &[u8],
        clip: impl Fn(u32) -> Option<[u8; BODY]>,
    ) -> bool {
        let (buzz, delta) = (&self.buzz, self.delta as i32);
        // As the game adds them: without a check.
        let led = |place: i32, velocity: i32| place.wrapping_add(velocity.wrapping_mul(delta));
        let chest = [
            led(buzz.x, buzz.vx),
            led(buzz.y, buzz.vy).wrapping_sub(CHEST),
            led(buzz.z, buzz.vz),
        ];
        let hurting = volumes::actors(actors).filter(|actor| actor.hurts);
        let bodies = hurting.filter_map(|actor| {
            let ([x, y, z], [vx, vy, vz]) = (actor.position, actor.velocity);
            let place = [led(x, vx), led(y, vy), led(z, vz)];
            let reach = volumes::TOUCH + MARGIN;
            Ellipsoid::body(&clip(actor.body)?, place, actor.yaw, reach)
        });
        let mut volumes = bodies.chain(volumes::thrown(particles, MARGIN));
        volumes.any(|volume| volume.contains(world(chest)))
    }
}

/// How far a place is to the right of the line of an angle through another place, in
/// units, cut toward 0. A place is its X and its Z.
fn beside(line: i64, through: (i32, i32), place: (i32, i32)) -> i64 {
    let (sine, cosine) = sin_cos(line as i16);
    let x = f64::from(place.0) - f64::from(through.0);
    let z = f64::from(place.1) - f64::from(through.1);
    (x * cosine - z * sine) as i64
}

/// An angle as -2,048 to 2,047.
fn signed(angle: i64) -> i64 {
    (angle + TURN / 2).rem_euclid(TURN) - TURN / 2
}

/// The direction of the eight that is nearest to an angle, from Up to the right.
fn nearest(angle: i64, orbit: i64) -> i64 {
    (angle - orbit + 256).rem_euclid(TURN) / 512
}

/// The angle of a way, cut toward 0, in the arithmetic of the game's
/// `Nu3D::Math::CartesianToFixedAngle`.
fn fixed_angle(x: f64, y: f64) -> i64 {
    let scaled = |axis: f64| axis * 6.283185308 * 0.000244140625;
    (libm::atan2(scaled(x), scaled(y)) * 4096.0 * 0.15915494307111402) as i64
}

/// The angle of a way on the level, to the nearest unit.
fn toward(x: f64, z: f64) -> i64 {
    libm::rint(libm::atan2(x, z) * 2048.0 / PI) as i64
}

/// The two axes of a stick of this length at an angle to the right of the camera's Up.
fn axes(angle: i64, length: f64) -> (i32, i32) {
    let (sine, cosine) = sin_cos(angle as i16);
    (
        libm::rint(length * sine) as i32,
        libm::rint(length * cosine) as i32,
    )
}

/// The macros, each as its bit of those that are on.
pub const MAX_HEIGHT: u16 = 0x0001;
pub const MAX_DISTANCE: u16 = 0x0002;
pub const DELAYED_JUMP: u16 = 0x0004;
pub const RAPID_FIRE: u16 = 0x0008;
pub const WIGGLE: u16 = 0x0010;
pub const FAST_CLIMB: u16 = 0x0020;
pub const CIRCLE_JUMP: u16 = 0x0040;
pub const ZIPLINE_DODGE: u16 = 0x0080;
pub const AUTO_SPIN: u16 = 0x0100;
pub const SPIN_CANCEL: u16 = 0x0200;
pub const RE_SPIN: u16 = 0x0400;

/// What the macros keep from one update to the next.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Memory {
    /// `MAX_DISTANCE` has let go of Jump and waits for the last chance of a second jump.
    waiting: bool,
    /// Buzz was not free while it waited: it presses no more.
    spent: bool,
    /// `DELAYED_JUMP` holds Jump for Buzz's rise.
    holding: bool,
    /// `WIGGLE` acts: the swing that it has Buzz in.
    swing: Option<Swing>,
    /// `FAST_CLIMB` or `CIRCLE_JUMP` acts: what it keeps while the player holds Jump.
    climb: Option<Climb>,
    /// Where `ZIPLINE_DODGE` has Buzz.
    dodge: Dodge,
    /// `RE_SPIN` had Fire down in the update before: the game takes a Fire there for held.
    restarted: bool,
}

/// What `WIGGLE` keeps while it acts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Swing {
    /// The line that Buzz runs along, as an angle of the level in 32nds of a unit.
    line: i64,
    /// The X and the Z of a place that the line goes through, while it has one.
    place: Option<(i32, i32)>,
    /// The side that he turns to: 1 for the right, -1 for the left, 0 for none yet.
    side: i64,
    /// Whether he has turned back yet.
    turned: bool,
    /// The ticks for which he has kept his heading at the limit.
    held: i64,
    /// The facing angle that the game gives him for the direction of the update before.
    facing: i64,
}

/// What `FAST_CLIMB` or `CIRCLE_JUMP` keeps while the player holds Jump.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct Climb {
    phase: Phase,
    /// The line of every jump off but the first, as an angle of the level: none until
    /// the first round of a hold has its turn, or its first update in the air.
    line: Option<i64>,
    /// The side of the brake's turn, or of the round: 1 for the right, -1 for the left.
    side: i64,
    /// The direction that the fast climb holds, of the eight, from Up to the right.
    way: i64,
    /// The stick's two axes that the circle jump holds, X and Y.
    stick: Option<(i32, i32)>,
    /// The pole that Buzz jumped off, by its pole record offset.
    pole: i32,
    /// Whether the round has its second jump.
    second: bool,
    /// The ticks of a brake or of a push.
    ticks: i64,
    /// His Y at the last jump off of the hold.
    from: Option<i32>,
}

/// Where Buzz is in a round.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Phase {
    /// On the pole. Off it: no round, and no Jump until the player lets go.
    Done,
    /// Off the pole: straight off in the fast climb, and on the round path of the circle
    /// jump, a hook to one side and back to the pole.
    Out,
    /// Through the pole's axis to its other side, where something was in the way.
    Across,
    /// The turn that brakes him.
    Brake,
    /// Outward again, where the brake ended inside the pole's reach.
    Push,
    /// Back to the pole.
    Home,
}

/// Where Buzz is in a dodge of `ZIPLINE_DODGE`.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
enum Dodge {
    /// In none: on a ride, or off a zipline.
    #[default]
    Ride,
    /// Off the line, rising with Jump held.
    Rise,
    /// The update in which the rise ends has Jump up.
    Gap,
    /// From the second jump until the line has him again, or he is past it.
    Fall,
}

impl Memory {
    /// The actions of the update that follows: those that the player holds, with Jump,
    /// Fire, Spin and the four directions as the macros that are on have them. Each macro
    /// reads what the player holds, and not what another macro has written.
    pub fn actions(&mut self, on: u16, now: &Now) -> u16 {
        // A demo ends at an action that is not its own.
        if now.demo {
            *self = Self::default();
            return now.actions;
        }
        let on = |macros: u16| on & macros != 0;
        let mut actions = now.actions;
        let climb = if on(FAST_CLIMB | CIRCLE_JUMP) {
            self.pole_climb(now, on(CIRCLE_JUMP))
        } else {
            self.climb = None;
            None
        };
        let dodge = if on(ZIPLINE_DODGE) {
            self.zipline_dodge(now)
        } else {
            None
        };
        if let Some(written) = climb.or(dodge) {
            // A round or a dodge has the update: the macros of the height and of the
            // distance stay out, and keep nothing.
            (self.waiting, self.spent) = (false, false);
            actions = written;
        } else {
            if on(MAX_HEIGHT) && max_height(now) {
                actions &= !JUMP;
            }
            if on(MAX_DISTANCE) && self.max_distance(now) {
                actions &= !JUMP;
            }
        }
        if on(DELAYED_JUMP) && self.delayed_jump(now) {
            actions |= JUMP;
        }
        if on(RAPID_FIRE) && rapid_fire(now) {
            actions &= !FIRE;
        }
        if !on(WIGGLE) {
            self.swing = None;
        } else if let Some(directions) = self.wiggle(now) {
            actions = actions & !DIRECTIONS | directions;
        }
        // `Auto spin before taking damage`: Spin, for the one update in which a press
        // starts a spin and something would hurt Buzz. It keeps nothing.
        if on(AUTO_SPIN) && now.spins() && now.hurt {
            actions |= SPIN;
        }
        // `Auto cancel spin with laser`: Fire as a new press, which ends the spin. With Fire
        // in the update before, it is up, and a Fire still held is the new press of the next.
        if on(SPIN_CANCEL) && spin_cancel(now) {
            if now.input & FIRE == 0 {
                actions |= FIRE;
            } else {
                actions &= !FIRE;
            }
        }
        // `Auto re-spin`: Fire and Spin as new presses, which start a running spin anew. The
        // update behind them is without Fire: one that is held is the new press of the next.
        if on(RE_SPIN) && self.restarted {
            actions &= !FIRE;
        }
        self.restarted = on(RE_SPIN) && re_spin(now);
        if self.restarted {
            actions |= FIRE | SPIN;
        }
        actions
    }

    /// Whether the wiggle has the directions of the update that follows. The game takes
    /// them for the stick's direction only with a stick's count of 0.
    fn wiggles(&self) -> bool {
        self.swing.is_some()
    }

    /// Whether the fast climb has the directions of the update that follows, which the
    /// game takes with a stick's count of 0 too: in a flight, and at a jump off the pole
    /// but the first of a hold, which is the game's own. In a climb the pole's code
    /// takes the four directions themselves.
    fn fast_climbs(&self, now: &Now) -> bool {
        let steers = |climb: Climb| {
            climb.phase != Phase::Done && (now.pole_state <= 0 || climb.line.is_some())
        };
        self.climb.is_some_and(steers)
    }

    /// The stick of the update that follows, where a macro has it, which is asked behind
    /// `actions`: its count, and its two axes where the circle jump holds them. The game
    /// takes the two axes with a count of 1, and the directions of the wiggle and of the
    /// fast climb with a count of 0.
    pub fn stick(&self, now: &Now) -> Option<(i32, Option<(i32, i32)>)> {
        match self.climb.and_then(|climb| climb.stick) {
            Some(axes) => Some((1, Some(axes))),
            None => (self.wiggles() || self.fast_climbs(now)).then_some((0, None)),
        }
    }

    /// Where the record of the level's poles has the pole of the two macros of a pole
    /// before the update that follows, in bytes from the record's start: the pole that
    /// has Buzz, by the game's pole state and its pole record offset, or the one that he
    /// jumped off. The game counts the offset in numbers of four bytes.
    pub fn pole(&self, state: i32, offset: i32) -> u32 {
        let offset = match self.climb {
            Some(climb) if state <= 0 => climb.pole,
            _ => offset,
        };
        RECORD_POINTS.wrapping_add((offset as u32).wrapping_mul(4))
    }

    /// The facing angle that Buzz is to have before the update that follows, which is
    /// asked before `actions`: his line, where the update finds the input locked while
    /// the wiggle has him in a swing. A locked update takes no direction, so the boots
    /// would turn him to the facing angle of the wiggle's last direction, up to half a
    /// turn from the line. Another facing angle is the game's own, and stays.
    pub fn facing(&self, on: u16, now: &Now) -> Option<i16> {
        let locked = now.boots != 0 && now.buzz.flags & INPUT_LOCKED != 0;
        let wiggles = on & WIGGLE != 0 && locked && !now.demo;
        let swing = self.swing.filter(|_| wiggles)?;
        // The game's facing angle is up to a unit beside the angle of the direction.
        let still = (i64::from(now.buzz.facing) - swing.facing + 1).rem_euclid(TURN) <= 2;
        still.then_some((swing.line / LINE) as i16)
    }

    /// `Hold jump for max distance extended double jump`: whether Jump is let go in the
    /// update that follows. It is from the update in which the rise of a first jump ends
    /// to the one before the last chance, in which the held Jump is the press of the
    /// second jump. Where no second jump starts, and behind a state in which Buzz was not
    /// free, Jump stays out until the player lets go: given back, it would start a first
    /// jump at the landing, or a second jump that the player did not ask for.
    fn max_distance(&mut self, now: &Now) -> bool {
        // The Jump is the player's again, or that of the Hover Boots, which it raises.
        if !now.holds(JUMP) || now.action & HOVER_BOOTS != 0 {
            (self.waiting, self.spent) = (false, false);
            return false;
        }
        // It waits from the end of the rise until a second jump has started or a hit has
        // ended the jump, which both make the jump state 4 or more.
        let rise_ends = now.second_jump() && now.rise_ends();
        self.waiting = (self.waiting || rise_ends) && now.buzz.jump_state < 4;
        // A Buzz who was not free while it waited, as in a ledge grab, gets no press: the
        // player did not ask for a jump from where that state leaves him.
        self.spent = self.waiting && (self.spent || !now.free());
        let press = !self.spent
            && now.buzz.jump_state == 2
            && now.buzz.vy > SECOND_JUMP
            && now.second_jump()
            && now.last_chance();
        self.waiting && !press
    }

    /// `Delayed auto jump walking off platforms`: whether Jump is pressed in the update
    /// that follows. It is in the last update in which the game starts a first jump for a
    /// Buzz who left the floor without one, where no floor is near below him, and then
    /// while he rises. The player's own Jump ends it.
    fn delayed_jump(&mut self, now: &Now) -> bool {
        let buzz = &now.buzz;
        self.holding = !now.holds(JUMP)
            && now.free()
            && if self.holding {
                buzz.jump_state == 1 && buzz.vy < 0
            } else {
                // The update after which the grounded timer is 0.
                buzz.jump_state == 0
                    && buzz.contact == 0
                    && buzz.grounded > 0
                    && i64::from(buzz.grounded) <= i64::from(now.delta)
                    && (buzz.floor == NO_FLOOR
                        || now.floor_below() && i64::from(buzz.floor) > now.after() + DROP)
            };
        self.holding
    }

    /// `Wiggle extend movement`: the four directions of the update that follows, while
    /// the Rocket Boots run and once they have brought Buzz up to speed. He turns to one
    /// side of his line, at his full rate and slower past the line, until the turn of an
    /// update would take his heading past the limit, keeps his heading there, and then
    /// turns to the other side. The line starts as the direction that the player holds,
    /// and a held direction turns it. While the player does not turn it, it goes through
    /// the place where Buzz was when it started or was last turned, and the limit leans
    /// by how far he is beside it: the middle of his swing stays on the line where the
    /// frame deltas change, and over the last ticks of the boots he turns so that he
    /// runs on along the line behind them. A direction is one of the eight that the game
    /// has with a stick's count of 0, which it measures from the camera's orbit yaw.
    fn wiggle(&mut self, now: &Now) -> Option<u16> {
        // The boots are off, or the game does not turn Buzz by a direction as they do.
        if now.boots == 0 || now.buzz.flags & INPUT_LOCKED != 0 || now.action & NO_WIGGLE != 0 {
            self.swing = None;
            return None;
        }
        let (yaw, orbit) = (i64::from(now.buzz.yaw), i64::from(now.orbit));
        let (delta, held) = (i64::from(now.delta), now.held());
        let here = (now.buzz.x, now.buzz.z);
        let mut swing = match self.swing {
            Some(swing) => {
                // Half a turn counts as one to the right, the way that the game turns him.
                let held = held.map_or(0, |held| held - if held > TURN / 2 { TURN } else { 0 });
                let turn = held.clamp(-STEER, STEER) * delta;
                // A line that the player turns has no place: its next one is where he stops.
                let place = if turn == 0 {
                    swing.place.or(Some(here))
                } else {
                    None
                };
                let line = swing.line + turn;
                Swing {
                    line,
                    place,
                    ..swing
                }
            }
            // It starts when the boots have brought him up to speed.
            None if now.buzz.along < START => return None,
            // With the stick at rest the line is the camera's angle. It goes through Buzz.
            None => Swing {
                line: LINE * (orbit + held.unwrap_or(0)),
                place: Some(here),
                side: 0,
                turned: false,
                held: 0,
                facing: 0,
            },
        };
        swing.line = swing.line.rem_euclid(LINE * TURN);
        let line = swing.line / LINE;
        // How far his heading is from the line.
        let off = signed(yaw - line);
        // The first side is the one toward the line, and the right one on the line.
        if swing.side == 0 {
            swing.side = if off > 0 { -1 } else { 1 };
        }
        let numbers = if matches!(delta, 1 | 2) {
            &FINE
        } else {
            &COARSE
        };
        // On a line with a place the limit leans by how far he is beside it on the side
        // that he turns to.
        let limit = match swing.place {
            _ if !swing.turned => numbers.first,
            None => numbers.limit,
            Some(place) => {
                let ahead = swing.side * beside(line, place, here);
                (numbers.near - ahead / LEAN).clamp(numbers.limit - RATE, numbers.limit + RATE)
            }
        };
        // The direction for a side: the one nearest to where he is to face.
        let toward = |side: i64| {
            let slow = off * side >= numbers.slow;
            nearest(yaw + side * if slow { TOWARD } else { AHEAD }, orbit)
        };
        let mut direction = toward(swing.side);
        // The game turns him by an eighth of the angle to it in a tick, of 768 at most.
        let turn = signed(orbit + 512 * direction - yaw).abs().min(8 * RATE) * delta / 8;
        // Where that turn would take his heading past the limit, he turns back. Behind
        // his first turn back he keeps his heading first, with the direction nearest to it.
        if off * swing.side + turn > limit {
            if swing.turned && swing.held < numbers.hold {
                swing.held += delta;
                direction = nearest(yaw, orbit);
            } else {
                (swing.side, swing.turned, swing.held) = (-swing.side, true, 0);
                direction = toward(swing.side);
            }
        }
        let boots = i64::from(now.boots);
        if boots <= delta {
            // In the last update of the boots he turns to the line: his facing angle stays.
            direction = nearest(line, orbit);
        } else if boots <= END && swing.place.is_some() {
            // Before it, on a line that the player does not turn, he turns at his full rate
            // to the heading from which the camera comes to the line.
            let goal = line - BACK * signed(orbit - line);
            let to = signed(goal - yaw);
            let full = yaw + if to > 0 { AHEAD } else { -AHEAD };
            direction = nearest(if to.abs() < RATE * delta { goal } else { full }, orbit);
        }
        swing.facing = orbit + 512 * direction;
        self.swing = Some(swing);
        EIGHT.get(direction as usize).copied()
    }

    /// `Hold jump to fast pole climb` and `Hold jump to auto circle jump`: the actions of
    /// the update that follows, while the player holds Jump on a pole and in the rounds
    /// from it. A round is a jump off the pole and the way back to it, higher up, with
    /// the second jump on the way. The fast climb flies straight off, turns at once where
    /// that brake will end just past the pole's reach, and comes back. The circle jump
    /// flies a round path by the stick: a hook to one side, and to the pole once that
    /// is ahead. On the pole he climbs through the jump cooldown, without Jump, so that
    /// the Jump behind it is a new press, and on, where the round took him less than a
    /// jump off's room above its jump off: past what stopped it. Nothing without a pole,
    /// with Jump up, and for a Buzz whom no pole takes: it keeps nothing then.
    fn pole_climb(&mut self, now: &Now, circle: bool) -> Option<u16> {
        let pole = now.pole.filter(|_| now.holds(JUMP) && now.pole_takes());
        let Some(pole) = pole else {
            self.climb = None;
            return None;
        };
        // It begins on a pole, with a Jump that was down before or where it has a jump
        // off for it. Off a pole a held Jump is the player's, and so is a new press near
        // the top, where it would only climb: that is the game's own jump off.
        let (_, room) = pole.climb(&now.buzz);
        let begins = now.pole_state > 0 && (now.input & JUMP != 0 || room >= SINGLE);
        let mut climb = match self.climb {
            Some(climb) => climb,
            None if begins => Climb {
                phase: Phase::Done,
                line: None,
                side: 1,
                way: 0,
                stick: None,
                pole: 0,
                second: false,
                ticks: 0,
                from: None,
            },
            None => return None,
        };
        let actions = climb.round(now, pole, circle);
        self.climb = Some(climb);
        Some(actions)
    }

    /// `Auto dodge hazards on ziplines`: the actions of the update that follows, where the
    /// macro has them. On a ride it waits until a spark that comes up behind Buzz is due.
    /// Then he double jumps over it, without a direction: a new press of Jump takes him
    /// off the line, Jump stays down to the end of his rise, is up for one update and
    /// down again, which is the second jump, and he falls until the line has him again.
    /// Nothing with the input locked, and from where something else ends the dodge, or
    /// he falls past the line.
    fn zipline_dodge(&mut self, now: &Now) -> Option<u16> {
        let buzz = &now.buzz;
        let clear = now.actions & !DIRECTIONS;
        if buzz.flags & INPUT_LOCKED != 0 {
            self.dodge = Dodge::Ride;
            return None;
        }
        if self.dodge == Dodge::Ride {
            // A jump off needs the jump cooldown run out.
            if i64::from(now.cooldown) > i64::from(now.delta) {
                return None;
            }
            let (gap, speed) = now.ride?.spark?;
            // How far behind him a spark is that is under him this long after a jump off.
            let under = |(ticks, flown): (i128, i128)| ticks * speed - flown;
            if !(under(SOONEST)..=under(LATEST)).contains(&gap) {
                return None;
            }
            // A new press needs Jump up in the update before it.
            if now.input & JUMP != 0 {
                return Some(now.actions & !JUMP);
            }
            self.dodge = Dodge::Rise;
            return Some(clear | JUMP);
        }
        // The line has him again, he has landed, a hit has knocked him back, his jump is
        // no more the one of the dodge, or he falls as fast as the game lets him, which is
        // past the line.
        let over = now.ride.is_some()
            || buzz.contact != 0
            || now.knocked_back
            || !matches!(buzz.jump_state, 1 | 2 | 5 | 6)
            || i64::from(buzz.vy) >= FALL
            || self.dodge == Dodge::Rise && buzz.jump_state != 1;
        if over {
            self.dodge = Dodge::Ride;
            return None;
        }
        Some(match self.dodge {
            Dodge::Rise if now.rise_ends() => {
                self.dodge = Dodge::Gap;
                clear & !JUMP
            }
            Dodge::Rise => clear | JUMP,
            Dodge::Gap => {
                self.dodge = Dodge::Fall;
                clear | JUMP
            }
            // He falls: Jump is the player's.
            _ => clear,
        })
    }
}

impl Climb {
    /// The actions of the update that follows, by the table of states, with the flight
    /// of the circle jump or with that of the fast climb.
    fn round(&mut self, now: &Now, pole: Pole, circle: bool) -> u16 {
        let flight = if circle { &CIRCLE } else { &FAST };
        let (buzz, delta) = (&now.buzz, i64::from(now.delta));
        let (yaw, orbit) = (i64::from(buzz.yaw), i64::from(now.orbit));
        let (up, room) = pole.climb(buzz);
        self.stick = None;
        if now.pole_state > 0 {
            // A round that leaves him less than a jump off's room above its jump off
            // was stopped: he climbs past what stopped it. The kind 2 has no climb.
            let above = self.from.map(|from| i64::from(from) - i64::from(buzz.y));
            let past = pole.kind == SLIDES || above.is_none_or(|above| above >= SINGLE);
            // A round path that ends lower than one that nothing stops was stopped
            // outside the pole's reach: the next ones turn to the other side.
            if circle && self.phase == Phase::Out && above.is_some_and(|above| above < STOPPED) {
                self.side = -self.side;
            }
            // He climbs: through the jump cooldown, in the update behind one with Jump,
            // where a jump off would take him past the top, and past what stopped a round.
            let short = room < flight.room || !past;
            if i64::from(now.cooldown) > delta || now.input & JUMP != 0 || short {
                self.phase = Phase::Done;
                return now.actions & !(JUMP | DIRECTIONS) | UP;
            }
            (self.phase, self.pole, self.second) = (Phase::Out, now.pole_offset, room >= FULL);
            self.from = Some(buzz.y);
            // The first jump off of a hold is the game's own, with what the player holds.
            let Some(line) = self.line else {
                return now.actions;
            };
            if circle {
                self.stick = Some(axes(line - orbit, TILT));
                return now.actions & !DIRECTIONS | UP;
            }
            self.aim(line, orbit);
            return now.actions & !DIRECTIONS | self.direction();
        }
        // Off the pole without a jump off of the macro's, or landed: no Jump until the
        // player lets go.
        if self.phase == Phase::Done || buzz.contact != 0 {
            self.phase = Phase::Done;
            return now.actions & !JUMP;
        }
        let mut actions = now.actions & !DIRECTIONS;
        // Jump stays down up to the release, is up for one update, and is down again.
        if buzz.jump_state == 1 && self.second && buzz.vy >= flight.release {
            actions &= !JUMP;
        }
        // His place from the pole and his velocity, on the level. The sums are of floats,
        // which do not overflow.
        let (dx, dz) = (
            i64::from(buzz.x) - i64::from(pole.foot.x),
            i64::from(buzz.z) - i64::from(pole.foot.z),
        );
        let (x, z, vx, vz) = (dx as f64, dz as f64, f64::from(buzz.vx), f64::from(buzz.vz));
        let away = x * vx + z * vz > 0.0;
        let far = (x * x + z * z).sqrt() as i64;
        let speed = (vx * vx + vz * vz).sqrt() as i64;
        // The pole has let go of him: it can take him again.
        let released = now.pole_state == 0;
        // In the first round of a hold the line is his heading, which the game's own jump
        // off gave him.
        let mut line = self.line.unwrap_or(yaw);
        if circle {
            // The circle jump keeps it from the first update in the air on, with its side.
            if self.line.is_none() {
                self.aim(line, orbit);
            }
            if self.phase == Phase::Out && speed < flight.slow && !released {
                // Something stopped him: the line turns around, and the side stays.
                line = (line + TURN / 2).rem_euclid(TURN);
                (self.line, self.phase) = (Some(line), Phase::Across);
            }
            // The stick is along the turned line until the pole has let go of him, at
            // the pole once that is within a quarter turn of his heading, and before
            // that ahead of his heading on the side, at half tilt: the hook.
            let home = toward(-x, -z);
            let (angle, tilt) = if self.phase == Phase::Across && !released {
                (line, TILT)
            } else if released && signed(home - yaw).abs() <= NEAR {
                (home, TILT)
            } else {
                (yaw + self.side * LEAD, TILT / 2.0)
            };
            self.stick = Some(axes(angle - orbit, tilt));
            // Up climbs at once in the update in which the pole takes him.
            return actions | UP;
        }
        if self.phase == Phase::Out && speed < flight.slow && !released {
            // Something stopped him: the line turns around.
            line += TURN / 2;
            self.aim(line, orbit);
            self.phase = Phase::Across;
        }
        if self.phase == Phase::Across && released {
            self.phase = Phase::Home;
        }
        match self.phase {
            Phase::Out | Phase::Across => {
                // How far the brake still carries him, fitted to the game's braking.
                let carries = speed * speed / (240 + 55 * delta);
                if released || away && far + carries >= REST {
                    let heading = signed(yaw - orbit);
                    if self.line.is_none() {
                        // His heading is no direction of the eight. Where it is far beside
                        // one, the direction of the turn is nearer on the other side.
                        self.aim(line, orbit);
                        let beside = signed(heading - 512 * self.way);
                        if beside.abs() > BESIDE {
                            self.side = -beside.signum();
                        }
                    }
                    (self.phase, self.ticks) = (Phase::Brake, 0);
                    // The first direction of the eight on the side that turns him at once.
                    let beyond = (heading * self.side + SNAP + 512).div_euclid(512);
                    self.way = (self.side * beyond).rem_euclid(8);
                } else if self.phase == Phase::Across {
                    self.way = nearest(line, orbit);
                } else {
                    // Straight on.
                    return actions;
                }
            }
            Phase::Brake => {
                self.ticks += delta;
                if !away || self.ticks > BRAKE_TICKS {
                    self.phase = if released { Phase::Home } else { Phase::Push };
                    self.ticks = 0;
                }
            }
            _ => {}
        }
        if self.phase == Phase::Push {
            // The brake ended inside the pole's reach: outward again, and to the other
            // side where that leads nowhere.
            self.ticks += delta;
            if released {
                self.phase = Phase::Home;
            } else if self.ticks > PUSH_TICKS {
                self.aim(line + TURN / 2, orbit);
                self.phase = Phase::Across;
            } else {
                self.way = nearest(toward(x, z), orbit);
            }
        }
        // The pole takes him in this update: Up climbs at once.
        let near = (dx >> 8).pow(2) + (dz >> 8).pow(2) < TAKES;
        if released && near && up >= -BELOW_FOOT && room >= 0 {
            return actions | UP;
        }
        if self.phase == Phase::Home {
            self.way = nearest(toward(-x, -z), orbit);
        }
        actions | self.direction()
    }

    /// Takes a line, with the direction of the eight along it and the side of the brake's
    /// turn: the one on which the camera is behind that direction. The camera follows
    /// his heading, so on that side the first direction that turns him at once stays so.
    fn aim(&mut self, line: i64, orbit: i64) {
        (self.line, self.way) = (Some(line.rem_euclid(TURN)), nearest(line, orbit));
        match self.way {
            1..=3 => self.side = 1,
            5..=7 => self.side = -1,
            _ => {}
        }
    }

    /// The direction that it holds, as actions.
    fn direction(&self) -> u16 {
        EIGHT.get(self.way as usize).copied().unwrap_or(0)
    }
}

/// `Hold jump for max height double jump`: whether Jump is let go in the update that
/// follows, in which the rise of a first jump ends. The update after it finds Jump down
/// in the jump state 2, which starts the second jump.
fn max_height(now: &Now) -> bool {
    now.second_jump() && now.rise_ends()
}

/// `Hold laser to rapid fire`: whether Fire is let go in the update that follows, which
/// is every update after one in which the game had Fire. Fire is then down in every other
/// update, each time as a new press.
fn rapid_fire(now: &Now) -> bool {
    now.input & FIRE != 0
}

/// `Auto cancel spin with laser`: whether the update that follows is the one behind a
/// press of Spin that started a spin, which finds the spin timer as that press left it.
/// Not with the input locked, where no Fire reaches the gun and a text box takes one.
fn spin_cancel(now: &Now) -> bool {
    now.spin_timer == SPIN_START && now.buzz.flags & INPUT_LOCKED == 0
}

/// `Auto re-spin`: whether new presses of Fire and of Spin in the update that follows
/// start a running spin anew. It is the first update in which the spin would count no
/// more, whose count takes the spin timer from above 20 to 20 or below, or one in which
/// the player presses Spin and whose count leaves the spin running. Neither button was
/// down in the update before, where the player fires or charges, and Fire and the visor
/// toggle are up: in the visor view that it starts, Fire ends a spin and fires a shot.
/// And Buzz stands free on a floor, as for a first press: in the air a press of Spin
/// is a stomp.
fn re_spin(now: &Now) -> bool {
    let left = i64::from(now.spin_timer) - i64::from(now.delta);
    let ends = now.spin_timer > SPIN_COUNTS && left <= i64::from(SPIN_COUNTS);
    (ends || now.holds(SPIN) && left > 0)
        && !now.holds(FIRE | VISOR_TOGGLE)
        && now.input & (FIRE | SPIN) == 0
        && now.buzz.flags & INPUT_LOCKED == 0
        && now.action & NO_SPIN == 0
        && now.buzz.grounded != 0
}

#[cfg(test)]
mod tests {
    use belt_data::{Primitive, TypeRef};

    use super::*;
    use crate::collision_view::tests::random;
    use crate::collision_view::volumes::tests::{actor, particle_table};
    use crate::shadow_boxes::tests::{field as type_field, mask};

    /// A row of a file of traces: its trace, what the hook finds before the update, the
    /// actions that the update got, the row's other numbers that the first line names, and
    /// the numbers behind the named ones.
    struct Row {
        trace: &'static str,
        now: Now,
        written: u16,
        others: Vec<(&'static str, i64)>,
        rest: Vec<i64>,
    }

    impl Row {
        /// A number of the row that `Now` has no place for, by its name.
        fn other(&self, name: &str) -> i64 {
            let found = self.others.iter().find(|(other, _)| *other == name);
            found.unwrap().1
        }
    }

    /// The rows of a file. Its first line names the numbers of a row, up to those that a
    /// row has for each of its sparks, or of its actors and particles.
    fn rows(file: &'static str) -> Vec<Row> {
        let mut lines = file.lines();
        let names = lines.next().unwrap().split(',').skip(1);
        let names = Vec::from_iter(names.take_while(|name| !name.starts_with("and for each")));
        let mut rows = Vec::new();
        for line in lines {
            let (trace, numbers) = line.split_once(',').unwrap();
            let numbers = numbers.split(',').map(|text| text.parse::<i64>().unwrap());
            let numbers = Vec::from_iter(numbers);
            let (named, rest) = numbers.split_at(names.len());
            let mut now = Now::default();
            let (buzz, mut pole) = (&mut now.buzz, Pole::default());
            let (mut written, mut others) = (None, Vec::new());
            for (name, &number) in names.iter().zip(named) {
                match *name {
                    "delta" => now.delta = number as u32,
                    "actions" => now.actions = number as u16,
                    "input" => now.input = number as u16,
                    "x" => buzz.x = number as i32,
                    "y" => buzz.y = number as i32,
                    "z" => buzz.z = number as i32,
                    "yaw" => buzz.yaw = number as i16,
                    "flags" => buzz.flags = number as u16,
                    "vx" => buzz.vx = number as i32,
                    "vy" => buzz.vy = number as i32,
                    "vz" => buzz.vz = number as i32,
                    "along" => buzz.along = number as i32,
                    "floor" => buzz.floor = number as i32,
                    "jump" | "jump_state" => buzz.jump_state = number as i16,
                    "contact" => buzz.contact = number as u16,
                    "invincible" => buzz.invincible = number as i16,
                    "health" => buzz.health = number as i16,
                    "grounded" => buzz.grounded = number as i16,
                    "action" => now.action = number as u32,
                    "start_y" => now.start_y = number as i32,
                    "start_valid" => now.start_valid = number != 0,
                    "boots" => now.boots = number as i32,
                    "count" => now.stick_count = number as i32,
                    // The stick's two axes as the hook finds them, where a row has them
                    // before its actions: behind those, they are what the update got.
                    "stick_x" if written.is_none() => now.stick.0 = number as i32,
                    "stick_y" if written.is_none() => now.stick.1 = number as i32,
                    "orbit" => now.orbit = number as i16,
                    "pole_state" => now.pole_state = number as i32,
                    "cooldown" => now.cooldown = number as i32,
                    "pole_offset" => now.pole_offset = number as i32,
                    "knocked_back" => now.knocked_back = number != 0,
                    "spin_timer" => now.spin_timer = number as i32,
                    "spin_charge" => now.spin_charge = number as i32,
                    "pole_x" => pole.foot.x = number as i32,
                    "pole_y" => pole.foot.y = number as i32,
                    "pole_z" => pole.foot.z = number as i32,
                    "pole_height" => pole.height = number as i32,
                    "written" => written = Some(number as u16),
                    name => others.push((name, number)),
                }
            }
            now.pole = names.contains(&"pole_height").then_some(pole);
            rows.push(Row {
                trace,
                now,
                written: written.unwrap(),
                others,
                rest: rest.to_vec(),
            });
        }
        rows
    }

    /// Runs the macros that are on over these rows, each trace from nothing kept, and
    /// holds the actions of each update against those of its row. `check` sees each
    /// update, with what the macros keep behind it.
    fn replay(rows: &[Row], on: u16, mut check: impl FnMut(&Row, &Memory)) {
        for trace in rows.chunk_by(|first, second| first.trace == second.trace) {
            let mut memory = Memory::default();
            for (update, row) in trace.iter().enumerate() {
                let (trace, now) = (row.trace, &row.now);
                let actions = memory.actions(on, now);
                assert_eq!(actions, row.written, "{trace}, row {update}: {now:?}");
                check(row, &memory);
            }
        }
    }

    /// The first of these rows whose update got other actions than the player holds.
    fn first_write(rows: Vec<Row>) -> Row {
        let mut rows = rows.into_iter();
        rows.find(|row| row.now.actions != row.written).unwrap()
    }

    /// An update with other numbers of Buzz.
    fn with(mut now: Now, change: impl FnOnce(&mut Buzz)) -> Now {
        change(&mut now.buzz);
        now
    }

    /// Rows of traces from a game, in which a script ran a reference implementation of
    /// the tables between single updates, with real keys: what the hook found before an
    /// update, and the actions that the update got. The first line names the numbers of
    /// a row. A row has no flags of Buzz, so they are 0, and the traces of a pole and of
    /// the Hover Boots have no floor value and no jump start of the game.
    const ROWS: &str = include_str!("../testdata/macros.csv");

    /// The traces of those rows, each with the macros that ran in it: each macro alone,
    /// at one tick an update and at two, `MAX_DISTANCE` with Jump let go and pressed
    /// again while it waits, `DELAYED_JUMP` with Jump pressed during its jump beside each
    /// of the two others, and the two states in which a held Jump is not Buzz's jump.
    const TRACES: [(&str, u16); 11] = [
        ("height-1", MAX_HEIGHT),
        ("distance-1", MAX_DISTANCE),
        ("distance-again-1", MAX_DISTANCE),
        ("ledge-1", DELAYED_JUMP),
        ("ledge-space-distance-1", MAX_DISTANCE | DELAYED_JUMP),
        ("laser-1", RAPID_FIRE),
        ("distance-2", MAX_DISTANCE),
        ("ledge-space-height-2", MAX_HEIGHT | DELAYED_JUMP),
        ("laser-2", RAPID_FIRE),
        ("pole-distance", MAX_DISTANCE),
        ("hover-height", MAX_HEIGHT),
    ];

    /// The four macros of those rows.
    const FOUR: u16 = MAX_HEIGHT | MAX_DISTANCE | DELAYED_JUMP | RAPID_FIRE;

    #[test]
    fn buzz_is_read_from_the_places_of_his_actor() {
        // Another number at each place, the longs beyond 16 bits.
        let buzz = Buzz {
            x: 70_009,
            y: -70_001,
            z: -70_010,
            yaw: -1002,
            flags: 0x8003,
            facing: 1011,
            vx: -70_013,
            vy: 70_004,
            vz: 70_014,
            along: -70_012,
            floor: i32::MIN,
            jump_state: 5,
            contact: 0x8007,
            invincible: -15,
            health: 16,
            grounded: -8,
        };
        let mut actor = [0; BUZZ];
        let mut put =
            |at: usize, number: &[u8]| actor[at..at + number.len()].copy_from_slice(number);
        put(BUZZ_X, &buzz.x.to_le_bytes());
        put(BUZZ_Y, &buzz.y.to_le_bytes());
        put(BUZZ_Z, &buzz.z.to_le_bytes());
        put(BUZZ_YAW, &buzz.yaw.to_le_bytes());
        put(BUZZ_FLAGS, &buzz.flags.to_le_bytes());
        put(BUZZ_FACING, &buzz.facing.to_le_bytes());
        put(BUZZ_VELOCITY_X, &buzz.vx.to_le_bytes());
        put(BUZZ_VELOCITY_Y, &buzz.vy.to_le_bytes());
        put(BUZZ_VELOCITY_Z, &buzz.vz.to_le_bytes());
        put(BUZZ_ALONG, &buzz.along.to_le_bytes());
        put(BUZZ_FLOOR_Y, &buzz.floor.to_le_bytes());
        put(BUZZ_JUMP_STATE, &buzz.jump_state.to_le_bytes());
        put(BUZZ_CONTACT, &buzz.contact.to_le_bytes());
        put(BUZZ_INVINCIBLE, &buzz.invincible.to_le_bytes());
        put(BUZZ_HEALTH, &buzz.health.to_le_bytes());
        put(BUZZ_GROUNDED, &buzz.grounded.to_le_bytes());
        assert_eq!(Buzz::read(&actor), Some(buzz));
    }

    #[test]
    fn the_tables_write_what_the_reference_tables_wrote() {
        let rows = rows(ROWS);
        assert_eq!(rows.len(), 1118);
        // The trace of each update in which a macro writes.
        let mut written = Vec::new();
        for rows in rows.chunk_by(|first, second| first.trace == second.trace) {
            let found = TRACES.iter().find(|(trace, _)| *trace == rows[0].trace);
            replay(rows, found.unwrap().1, |row, _| {
                written.extend((row.written != row.now.actions).then_some(row.trace));
            });
        }
        // Each trace of the rows is one of the table, and has such an update.
        written.dedup();
        assert_eq!(written, TRACES.map(|(trace, _)| trace));
    }

    /// The update of the first trace in which the rise ends: Jump is held in a first jump,
    /// 27,072 units above its start, and the update's gravity brings Buzz's rise to 0.
    fn top() -> Now {
        let top = first_write(rows(ROWS));
        let buzz = top.now.buzz;
        assert_eq!((top.trace, buzz.jump_state, buzz.vy), ("height-1", 1, -64));
        top.now
    }

    #[test]
    fn a_macro_stays_out_where_a_held_jump_is_not_a_jump() {
        let top = top();
        let both = MAX_HEIGHT | MAX_DISTANCE;
        let written = |now: &Now| Memory::default().actions(both, now);
        assert_eq!(written(&top), 0);
        // Each state alone: the input is locked, Buzz is in fluid, he does something
        // else, or the game has no second jump for him.
        let flags = [INPUT_LOCKED, IN_FLUID].map(|flags| with(top, |buzz| buzz.flags = flags));
        let states = [
            CHARGED_SPIN,
            COSMIC_SHIELD,
            LEDGE_GRAB,
            ZIPLINE,
            POLE,
            STOMP,
            SWING,
            GRAPPLING_HOOK,
            HOVER_BOOTS,
        ];
        let states = states.map(|action| Now { action, ..top });
        for now in flags.iter().chain(&states) {
            assert_eq!(written(now), JUMP, "{now:?}");
        }
        // A Buzz who has landed in a held first jump, as after a ledge grab: a release
        // would have the held Jump start a first jump in the update after it.
        let landed = with(top, |buzz| (buzz.contact, buzz.vy) = (0x0101, 0));
        assert_eq!(written(&landed), JUMP);
        // The other bits of the two values keep no macro out.
        let other = Now {
            action: !(BUSY | NO_SECOND_JUMP),
            ..with(top, |buzz| buzz.flags = !(INPUT_LOCKED | IN_FLUID))
        };
        assert_eq!(written(&other), 0);
    }

    #[test]
    fn the_macro_of_the_distance_presses_no_more_once_buzz_was_not_free() {
        let top = top();
        let far = MAX_DISTANCE;
        // Buzz falls in the jump state 2 with nothing to wait for: the last chance.
        let falls = Now {
            start_valid: false,
            ..with(top, |buzz| (buzz.jump_state, buzz.vy) = (2, 64))
        };
        // The macro lets go of Jump at the end of the rise, and its press is the held Jump.
        let mut memory = Memory::default();
        assert_eq!(memory.actions(far, &top), 0);
        assert_eq!(memory.actions(far, &falls), JUMP);
        // With an update between the two that finds Buzz not free, as in a ledge grab, it
        // keeps Jump out when he is free again, until the player lets go.
        let flags = [INPUT_LOCKED, IN_FLUID].map(|flags| with(falls, |buzz| buzz.flags = flags));
        let states = [LEDGE_GRAB, ZIPLINE, POLE, STOMP, SWING, GRAPPLING_HOOK];
        let states = states.map(|action| Now { action, ..falls });
        let let_go = Now {
            actions: 0,
            ..falls
        };
        for busy in flags.iter().chain(&states) {
            let mut memory = Memory::default();
            let rows = [&top, busy, &falls, &falls, &let_go, &falls];
            let written = rows.map(|now| memory.actions(far, now));
            assert_eq!(written, [0, 0, 0, 0, 0, JUMP], "{busy:?}");
            // Not free before the wait began, with Jump held since: that costs no press.
            let mut memory = Memory::default();
            let written = [busy, &top, &falls].map(|now| memory.actions(far, now));
            assert_eq!(written, [JUMP, 0, JUMP], "{busy:?}");
        }
        // The Hover Boots end the wait: their Jump is the player's.
        let boots = Now {
            action: HOVER_BOOTS,
            ..falls
        };
        let mut memory = Memory::default();
        let written = [&top, &boots, &falls].map(|now| memory.actions(far, now));
        assert_eq!(written, [0, JUMP, JUMP]);
    }

    #[test]
    fn the_macro_of_the_distance_presses_at_the_last_chance_of_a_second_jump() {
        let top = top();
        let far = MAX_DISTANCE;
        // Whether the macro presses in an update behind the one in which it let go of Jump.
        let pressed = |now: &Now| {
            let mut memory = Memory::default();
            assert_eq!(memory.actions(far, &top), 0);
            memory.actions(far, now) == JUMP
        };
        // Buzz falls in the jump state 2 with his jump start at 60,029: the update that
        // follows takes him 704 units down.
        let falls = |y, floor| Now {
            buzz: Buzz {
                y,
                vy: 640,
                floor,
                jump_state: 2,
                ..top.buzz
            },
            ..top
        };
        for (y, floor, press) in [
            // Down to the Y of his jump start, and to a unit above it.
            (59_325, 70_000, true),
            (59_324, 70_000, false),
            // Down to the Y of a floor that is higher than his jump start, and to a unit
            // above it.
            (50_000, 50_704, true),
            (50_000, 50_705, false),
            // A floor is below him while its Y is up to 192 units above his.
            (50_000, 49_808, true),
            (50_000, 49_807, false),
            // The game's floor value over no floor.
            (50_000, i32::MIN, false),
        ] {
            assert_eq!(pressed(&falls(y, floor)), press, "{y} over {floor}");
        }
        // Where every update is the last chance, the press needs a state with a second
        // jump and a vertical velocity above -1,024, from which the game starts one.
        let last = |vy, action| Now {
            action,
            start_valid: false,
            ..with(falls(50_000, i32::MIN), |buzz| buzz.vy = vy)
        };
        for (vy, action, press) in [
            (640, 0, true),
            (640, CHARGED_SPIN, false),
            (640, COSMIC_SHIELD, false),
            (-1023, 0, true),
            (-1024, 0, false),
        ] {
            assert_eq!(pressed(&last(vy, action)), press, "{vy} in {action:#X}");
        }
    }

    #[test]
    fn the_delayed_jump_needs_a_drop() {
        // The last update of the grounded timer of a Buzz who walks, 600 units below the
        // Y at which he stood: over no floor, over floors below him, and under a floor.
        let walked = |floor, delta| Now {
            actions: UP,
            delta,
            buzz: Buzz {
                y: 10_600,
                vy: 300,
                floor,
                grounded: delta as i16,
                ..Buzz::default()
            },
            ..Now::default()
        };
        let pressed = |now: &Now| Memory::default().actions(FOUR, now) == UP | JUMP;
        // After the update he is at 10,964, and at 11,456 at two ticks an update. The
        // first row has the game's floor value over no floor.
        for (floor, delta, press) in [
            (i32::MIN, 1, true),
            (13_013, 1, true),
            (13_012, 1, false),
            (13_505, 2, true),
            (13_504, 2, false),
            (10_408, 1, false),
            (-40_000, 1, false),
        ] {
            assert_eq!(pressed(&walked(floor, delta)), press, "{floor} at {delta}");
        }
        // Not before the last update of the timer, and not once it has run out.
        let earlier = |grounded| with(walked(NO_FLOOR, 2), |buzz| buzz.grounded = grounded);
        assert_eq!(
            [0, 1, 2, 3].map(|timer| pressed(&earlier(timer))),
            [false, true, true, false]
        );
        // And not in a state of Buzz in which a Jump is not his jump.
        let locked = with(walked(NO_FLOOR, 1), |buzz| buzz.flags = INPUT_LOCKED);
        assert!(!pressed(&locked));
    }

    #[test]
    fn no_macro_acts_in_a_demo_and_what_it_kept_is_gone() {
        let top = top();
        let mut memory = Memory::default();
        assert_eq!(memory.actions(FOUR, &top), 0);
        assert!(memory.waiting);
        let demo = Now { demo: true, ..top };
        assert_eq!(memory.actions(FOUR, &demo), JUMP);
        assert_eq!(memory, Memory::default());
        // Fire that the game had in the update before stays down too.
        let fire = Now {
            actions: FIRE,
            input: FIRE,
            ..demo
        };
        assert_eq!(memory.actions(FOUR, &fire), FIRE);
    }

    #[test]
    fn no_number_of_the_game_overflows() {
        // Every corner of the numbers that a sum takes, with every macro on.
        let (longs, shorts) = ([i32::MIN, -1, 0, i32::MAX], [i16::MIN, 0, 1, i16::MAX]);
        let mut memory = Memory {
            waiting: true,
            spent: false,
            holding: true,
            ..Memory::default()
        };
        for (y, vy, floor, start_y) in fours(longs) {
            for delta in [0, 1, u32::MAX] {
                for (jump_state, grounded) in shorts.iter().zip(shorts.iter().rev()) {
                    let buzz = Buzz {
                        y,
                        vy,
                        floor,
                        jump_state: *jump_state,
                        grounded: *grounded,
                        ..Buzz::default()
                    };
                    let now = Now {
                        actions: JUMP | FIRE,
                        input: FIRE,
                        delta,
                        buzz,
                        start_y,
                        start_valid: true,
                        ..Now::default()
                    };
                    memory.actions(FOUR, &now);
                    let released = Now { actions: 0, ..now };
                    memory.actions(FOUR, &released);
                }
            }
        }
    }

    /// Every four of these numbers.
    fn fours(numbers: [i32; 4]) -> impl Iterator<Item = (i32, i32, i32, i32)> {
        let pairs = move || {
            numbers
                .into_iter()
                .flat_map(move |a| numbers.map(|b| (a, b)))
        };
        pairs().flat_map(move |(a, b)| pairs().map(move |(c, d)| (a, b, c, d)))
    }

    /// Rows of traces of the wiggle, in each of which a script ran a reference
    /// implementation beside a game, between single updates: what the hook would have
    /// found before an update, the actions that the update got, and whether they were
    /// the reference implementation's, which go with a stick's count of 0. The first line
    /// names the numbers of a row.
    const WIGGLES: &str = include_str!("../testdata/wiggle.csv");

    /// The traces of those rows, each one pair of Rocket Boots on a level line, with the
    /// ticks of its straight start and the updates in which Buzz keeps his heading at
    /// the limit. From a reference implementation of the rule, with Up: from rest at one
    /// tick an update and at two, and from a walk at one. From the table itself: from
    /// rest at three ticks, from a walk at two, three and four, at frame deltas that
    /// change, which are made ones, those of a game at its own pace with ToyStory2Fix and
    /// those of one without it, with the stick let go, with a stick 30 degrees beside Up,
    /// with Up and Left, with Left in the place of Up for a while, with a jump, and with
    /// the camera 24 units beside his heading at the start.
    const SWINGS: [(&str, u32, u32); 16] = [
        ("rest-1", 9, 14),
        ("rest-2", 10, 15),
        ("walk-1", 3, 14),
        ("rest-3", 9, 0),
        ("walk-2", 4, 15),
        ("walk-3", 3, 0),
        ("walk-4", 4, 0),
        ("mixed", 4, 15),
        ("pace-fix", 3, 15),
        ("pace-no-fix", 3, 12),
        ("let-go", 3, 14),
        ("stick-30", 3, 16),
        ("up-left", 3, 16),
        ("turn", 3, 14),
        ("jump", 3, 14),
        ("beside-24", 3, 14),
    ];

    #[test]
    fn the_wiggle_writes_what_the_reference_implementations_wrote() {
        let rows = rows(WIGGLES);
        assert_eq!(rows.len(), 3880);
        for (trace, start, holds) in SWINGS {
            let (mut memory, mut beside) = (Memory::default(), Memory::default());
            let rows = rows.iter().filter(|row| row.trace == trace);
            let (mut waited, mut ticks, mut held) = (0, 0, 0);
            for (update, row) in rows.enumerate() {
                // The last number of a row: whether the reference implementation wrote
                // its actions.
                let (now, written, wiggles) = (&row.now, row.written, row.other("wiggles") != 0);
                let before = memory.swing.map_or(0, |swing| swing.held);
                let actions = memory.actions(WIGGLE, now);
                let found = (actions, memory.wiggles());
                assert_eq!(found, (written, wiggles), "{trace}, row {update}: {now:?}");
                // The four other macros change no direction beside it.
                let directions = beside.actions(FOUR | WIGGLE, now) & DIRECTIONS;
                assert_eq!(directions, written & DIRECTIONS, "{trace}, row {update}");
                match now.boots {
                    0 => {}
                    _ if wiggles => ticks += now.delta,
                    _ => waited += now.delta,
                }
                held += u32::from(memory.swing.is_some_and(|swing| swing.held > before));
            }
            // One pair of boots: the ticks behind the update of the pickup, of which the
            // first are the straight start.
            assert_eq!((waited, held), (start, holds), "{trace}");
            assert!((248..253).contains(&(waited + ticks)), "{trace}: {ticks}");
        }
        // Each trace of the rows is one of the table.
        let named = |row: &Row| SWINGS.iter().any(|swing| swing.0 == row.trace);
        assert!(rows.iter().all(named));
    }

    #[test]
    fn the_wiggle_stays_out_and_starts_anew() {
        // The first update of the first trace in which what the wiggle kept decides: a
        // new start turns Buzz the other way.
        let mut memory = Memory::default();
        let mut found = None;
        for Row { now, .. } in rows(WIGGLES) {
            let kept = memory;
            let actions = memory.actions(WIGGLE, &now);
            if actions != Memory::default().actions(WIGGLE, &now) {
                found = Some((kept, now, actions));
                break;
            }
        }
        let (kept, now, actions) = found.unwrap();
        assert!(kept.wiggles() && now.boots > 16);

        // Each state alone in which it is off: no boots, the input locked, the visor
        // view, a slide, and a demo.
        let off = [
            Now { boots: 0, ..now },
            with(now, |buzz| buzz.flags = INPUT_LOCKED),
            Now {
                action: VISOR_VIEW,
                ..now
            },
            Now {
                action: SLIDING,
                ..now
            },
            Now { demo: true, ..now },
        ];
        for out in &off {
            let mut memory = kept;
            assert_eq!(memory.actions(WIGGLE, out), now.actions, "{out:?}");
            // It has forgotten its swing, and starts anew in the update after.
            assert_eq!(memory, Memory::default(), "{out:?}");
            assert_ne!(memory.actions(WIGGLE, &now), actions, "{out:?}");
            assert!(memory.wiggles());
        }
        // The other bits of the two values keep it not out.
        let other = Now {
            action: !NO_WIGGLE,
            ..with(now, |buzz| buzz.flags = !INPUT_LOCKED)
        };
        let mut memory = kept;
        assert_eq!(memory.actions(WIGGLE, &other), actions);
        // Off, it writes nothing and keeps nothing.
        assert_eq!(memory.actions(0, &now), now.actions);
        assert_eq!(memory, Memory::default());
    }

    #[test]
    fn the_wiggle_starts_when_the_boots_have_brought_buzz_up_to_speed() {
        let at = |along| Now {
            actions: UP,
            ..with(fast(), |buzz| buzz.along = along)
        };
        // Below 1,400 units a tick along his heading it writes nothing and keeps nothing.
        let mut memory = Memory::default();
        for along in [0, 160, 1280, START - 1, -2048] {
            assert_eq!(memory.actions(WIGGLE, &at(along)), UP, "{along}");
            assert_eq!(memory, Memory::default(), "{along}");
        }
        // From there on it has the directions, also where a wall takes his speed.
        for along in [START, 2048, 0, START - 1] {
            assert_eq!(memory.actions(WIGGLE, &at(along)), DOWN | RIGHT, "{along}");
            assert!(memory.wiggles());
        }
        // Each new start waits for his speed again.
        let locked = with(at(2048), |buzz| buzz.flags = INPUT_LOCKED);
        assert_eq!(memory.actions(WIGGLE, &locked), UP);
        assert_eq!(memory.actions(WIGGLE, &at(START - 1)), UP);
        assert_eq!(memory, Memory::default());
        assert_eq!(memory.actions(WIGGLE, &at(START)), DOWN | RIGHT);
    }

    /// Buzz on the boots at their top speed, in an update of one tick, with his heading
    /// and the camera along the angle 0.
    fn fast() -> Now {
        Now {
            delta: 1,
            buzz: Buzz {
                along: 2048,
                ..Buzz::default()
            },
            boots: 250,
            ..Now::default()
        }
    }

    #[test]
    fn the_line_is_the_direction_that_the_player_holds() {
        let boots = fast();
        let line = |memory: &Memory| memory.swing.unwrap().line;
        let start = |now: Now| {
            let mut memory = Memory::default();
            memory.actions(WIGGLE, &now);
            line(&memory) / LINE
        };
        // Each of the eight directions that the wiggle writes is the game's angle of the
        // four directions for it, and the line of a player who holds it.
        for (place, actions) in (0..).zip(EIGHT) {
            assert_eq!(start(Now { actions, ..boots }), 512 * place);
        }
        // With nothing held it is the camera's angle.
        assert_eq!(
            start(Now {
                orbit: 100,
                ..boots
            }),
            100
        );
        let both = Now {
            actions: UP | RIGHT,
            orbit: -100,
            ..boots
        };
        assert_eq!(start(both), 412);

        // A stick, where the game reads its axes: 30 degrees to the left of Up, 10 degrees
        // to the right, which has an axis below 6,144, at Right, and down to the left
        // with both axes at 6,144. The game's own arithmetic cuts the last two short.
        let stick = |stick_count, stick| Now {
            actions: UP,
            stick_count,
            stick,
            ..boots
        };
        assert_eq!(start(stick(1, (-16369, 28385))), 4096 - 341);
        assert_eq!(start(stick(2, (-16369, 28385))), 4096 - 341);
        assert_eq!(start(stick(1, (5690, 32269))), 0);
        assert_eq!(start(stick(1, (32767, 0))), 1023);
        assert_eq!(start(stick(1, (-6144, -6144))), 2561);
        // With another count the four directions count.
        assert_eq!(start(stick(0, (-16369, 28385))), 0);
        assert_eq!(start(stick(3, (-16369, 28385))), 0);
        // A stick that the player has let go of: the device read leaves the axes of its
        // last tilt, with no direction in the actions. The line is the camera's angle,
        // and it stays.
        let released = Now {
            actions: 0,
            orbit: 100,
            ..stick(1, (-16369, 28385))
        };
        let mut memory = Memory::default();
        for _ in 0..2 {
            memory.actions(WIGGLE, &released);
            assert_eq!(line(&memory), LINE * 100);
        }

        // A held direction turns the line by a 32nd of its angle in a tick, of which 768
        // count at most. Half a turn counts as one to the right.
        let turns = [
            (0, 1, 0),
            (UP, 3, 0),
            (UP | RIGHT, 1, 512),
            (UP | LEFT, 3, -3 * 512),
            (RIGHT, 2, 2 * 768),
            (LEFT, 1, -768),
            (DOWN | LEFT, 4, -4 * 768),
            (DOWN, 1, 768),
        ];
        for (actions, delta, turn) in turns {
            let mut memory = Memory::default();
            memory.actions(WIGGLE, &boots);
            let now = Now {
                actions,
                delta,
                ..boots
            };
            memory.actions(WIGGLE, &now);
            let turned = (line(&memory) + LINE * TURN / 2) % (LINE * TURN) - LINE * TURN / 2;
            assert_eq!(turned, turn, "{actions:#06X} for {delta}");
            // The line stays within one turn, also to the left of the angle 0.
            assert_eq!(line(&memory), turn.rem_euclid(LINE * TURN));
        }
    }

    /// The directions that the wiggle writes for these headings, one after the other, in
    /// updates of this many ticks, with Up held and the camera along his line, the angle
    /// 0, at a place on that line.
    fn swings(memory: &mut Memory, delta: u32, headings: &[i16]) -> Vec<u16> {
        let written = headings.iter().map(|yaw| {
            let now = Now {
                actions: UP,
                delta,
                ..with(fast(), |buzz| buzz.yaw = *yaw)
            };
            memory.actions(WIGGLE, &now)
        });
        written.collect()
    }

    /// What the wiggle keeps in a swing along a line through the place 0, 0: the line, the
    /// side that Buzz turns to, whether he has turned back yet, and the ticks for which
    /// he has kept his heading at the limit.
    fn swinging(line: i64, side: i64, turned: bool, held: i64) -> Memory {
        let swing = Swing {
            line,
            place: Some((0, 0)),
            side,
            turned,
            held,
            facing: 0,
        };
        Memory {
            swing: Some(swing),
            ..Memory::default()
        }
    }

    #[test]
    fn buzz_turns_slower_past_the_line_and_keeps_his_heading_at_the_limit() {
        // To the right from the line. Down with Right is 1,536 units from the line: his
        // full rate. From a heading of 288 on he is to face 576 from it, to which Right,
        // 1,024 from the line, is nearest: an eighth of 736 units in a tick, and then of
        // 644, which would take him past his first limit of 384. He turns back at once.
        let mut memory = Memory::default();
        let written = swings(&mut memory, 1, &[0, 96, 192, 288, 380]);
        let full = DOWN | RIGHT;
        assert_eq!(written, [full, full, full, RIGHT, LEFT]);
        // Through the line at his full rate, with Left and then with Down with Left, and
        // slower from 288 past it, where Left is 732, 641, 561 and 491 units from his
        // heading. From 533 an eighth of 491 would take him past the limit of 576: he
        // keeps his heading for a tick, with Up with Left, which is nearest to it, and
        // then turns back.
        let headings = [284, 188, 92, -4, -100, -196, -292, -383, -463, -533, -531];
        let written = swings(&mut memory, 1, &headings);
        let back = DOWN | LEFT;
        let through = [LEFT, LEFT, LEFT, back, back, back, LEFT, LEFT, LEFT];
        assert_eq!(
            written,
            [through.as_slice(), &[UP | LEFT, UP | RIGHT]].concat()
        );

        // What he has held is kept: without it he would keep his heading again.
        let kept = |held| swinging(0, -1, true, held);
        assert_eq!(swings(&mut kept(0), 1, &[-533]), [UP | LEFT]);
        assert_eq!(swings(&mut kept(1), 1, &[-533]), [UP | RIGHT]);
        // An update of two ticks is all that he holds for, also behind one of one tick.
        let mut memory = kept(0);
        let written = swings(&mut memory, 2, &[-533, -529]);
        assert_eq!(written, [UP | LEFT, UP | RIGHT]);
        assert_eq!(swings(&mut kept(2), 1, &[-533]), [UP | RIGHT]);
        // From three ticks on he turns at his full rate, 288 units in an update, to a
        // limit of 648 on his line, and back at once.
        let mut memory = kept(0);
        assert_eq!(swings(&mut memory, 3, &[-360, -361]), [DOWN | LEFT, RIGHT]);
        assert_eq!(memory.swing.map(|swing| swing.held), Some(0));
        // His first limit is 432 there.
        assert_eq!(swings(&mut Memory::default(), 3, &[0, 144]), [full, full]);
        assert_eq!(swings(&mut Memory::default(), 3, &[0, 145]), [full, LEFT]);

        // The direction of the slower turn is the one nearest to 576 units from his
        // heading, to the unit. With the camera 404 units to the right of his line, Left
        // is 620 units to the left of it and Down with Left 1,132: 876, which he is to
        // face from a heading of 300, is as near to the first, and 877 nearer to the other.
        let slower = |yaw| {
            let now = Now {
                orbit: 404,
                ..with(fast(), |buzz| buzz.yaw = yaw)
            };
            kept(0).actions(WIGGLE, &now)
        };
        assert_eq!([-300, -301].map(slower), [LEFT, DOWN | LEFT]);
    }

    #[test]
    fn a_turn_to_the_limit_is_not_one_past_it() {
        // The camera is 432 units to the right of his line, the angle 0: Up with Right
        // is 944 units from it. From a heading of 304 he is to face 880, an eighth of the
        // 640 units to that direction takes him to his first limit of 384, and from 306 an
        // eighth of 638 takes him past it.
        let mut written = [304, 305, 306].map(|yaw| {
            let mut memory = swinging(0, 1, false, 0);
            let now = Now {
                orbit: 432,
                ..with(fast(), |buzz| buzz.yaw = yaw)
            };
            memory.actions(WIGGLE, &now);
            memory.swing.unwrap().side
        });
        written.reverse();
        assert_eq!(written, [-1, 1, 1]);
    }

    /// Whether a Buzz who has turned back before is at the limit in the update that
    /// follows, of this many ticks, with Up held on a line of this angle through the place
    /// 0, 0: he turns to this side, is at this X and Z, and his heading is this far from
    /// the line on that side. At the limit he keeps his heading, or turns back.
    fn at_the_limit(delta: u32, line: i64, side: i64, (x, z): (i32, i32), off: i64) -> bool {
        let mut memory = swinging(LINE * line, side, true, 0);
        let now = Now {
            actions: UP,
            delta,
            buzz: Buzz {
                x,
                z,
                yaw: (line + side * off) as i16,
                ..fast().buzz
            },
            boots: 100,
            orbit: line as i16,
            ..fast()
        };
        memory.actions(WIGGLE, &now);
        let swing = memory.swing.unwrap();
        swing.held > 0 || swing.side != side
    }

    #[test]
    fn the_limit_leans_by_how_far_buzz_is_beside_the_line() {
        // He turns to the right of a line along +Z, whose right is +X, with Right, which
        // is 1,024 units from the line: from a heading of 500 the game turns him to 565,
        // from 520 to 583, from 640 to 688, and from 420 to 495. On the line the limit is
        // 576.
        let right = |x, off| at_the_limit(1, 0, 1, (x, 777_777), off);
        assert!(!right(0, 500) && right(0, 520));
        // It leans by a unit for 32 units that he is beside the line: up on the side that
        // he comes from, to 583 at 224 units, and down on the side that he turns to, to
        // 564 at 384.
        assert!(right(-223, 520) && !right(-224, 520));
        assert!(!right(383, 500) && right(384, 500));
        // By 96 units at most, however far he is: to 696 and to 504.
        assert!(!right(i32::MIN, 640) && right(i32::MIN, 660));
        assert!(!right(i32::MAX, 420) && right(i32::MAX, 440));
        // From three ticks on, where an update turns him by 288 units, the limit is 640 on
        // the line, between 648 and 840: 740 with him 3,200 units on the side that he
        // comes from.
        let coarse = |x, off| at_the_limit(3, 0, 1, (x, 777_777), off);
        assert!(!coarse(0, 360) && coarse(0, 361));
        assert!(!coarse(-3200, 452) && coarse(-3200, 453));

        // The same to each side of the lines along +Z, +X, -Z and -X, whose right is +X,
        // -Z, -X and +Z.
        let lines = [
            (0, (1, 0)),
            (1024, (0, -1)),
            (2048, (-1, 0)),
            (3072, (0, 1)),
        ];
        for (line, (x, z)) in lines {
            for side in [1, -1] {
                let ahead = |ahead: i32, off| {
                    let beside = side as i32 * ahead;
                    at_the_limit(1, line, side, (beside * x, beside * z), off)
                };
                assert!(!ahead(0, 500) && ahead(0, 520), "{line}, {side}");
                assert!(ahead(-223, 520) && !ahead(-224, 520), "{line}, {side}");
                assert!(!ahead(383, 500) && ahead(384, 500), "{line}, {side}");
            }
        }
    }

    #[test]
    fn the_line_has_a_place_while_the_player_does_not_turn_it() {
        let at = |x, z, yaw, actions| Now {
            actions,
            buzz: Buzz {
                x,
                z,
                yaw,
                ..fast().buzz
            },
            ..fast()
        };
        let place = |memory: &Memory| memory.swing.unwrap().place;
        let mut memory = Memory::default();
        // The place is where Buzz is at the start, with Up held and with nothing held.
        memory.actions(WIGGLE, &at(10, 20, 0, UP));
        memory.actions(WIGGLE, &at(30, 40, 0, UP));
        memory.actions(WIGGLE, &at(50, 60, 0, 0));
        assert_eq!(place(&memory), Some((10, 20)));
        // A direction beside Up turns the line, which then has no place. Its next place
        // is where Buzz is when the player holds Up again.
        memory.actions(WIGGLE, &at(70, 80, 0, UP | LEFT));
        assert_eq!(place(&memory), None);
        memory.actions(WIGGLE, &at(90, 100, 0, UP));
        memory.actions(WIGGLE, &at(110, 120, 0, UP));
        assert_eq!(place(&memory), Some((90, 100)));

        // On a line without a place the limit is 600, wherever Buzz is. Up with Left
        // turns the line along +Z by 16 units in this update: with Right he is at the
        // limit from a heading of 540 from it, to which the game adds 60, and not from
        // 520, where the limit that leans has the other of the two.
        for (x, off, back) in [(5000, 520, false), (-5000, 540, true)] {
            let mut memory = swinging(0, 1, true, 0);
            assert_eq!(at_the_limit(1, 0, 1, (x, 0), off), !back);
            memory.actions(WIGGLE, &at(x, 0, off as i16 - 16, UP | LEFT));
            let swing = memory.swing.unwrap();
            assert_eq!((swing.place, swing.held == 1), (None, back), "{x}");
        }

        // His first turn back has its own limit, wherever he is: from a heading of 292
        // the game turns him to 383, and from 294 to 385.
        for (x, off, back) in [(5000, 292, false), (-5000, 294, true)] {
            let mut memory = swinging(0, 1, false, 0);
            memory.actions(WIGGLE, &at(x, 0, off, UP));
            assert_eq!(memory.swing.unwrap().side == -1, back, "{x}");
        }
    }

    #[test]
    fn buzz_turns_for_a_straight_run_over_the_last_ticks_of_the_boots() {
        // The camera is 100 units to the right of his line, the angle 0: he is to head
        // 300 units to the left of it, which brings the camera to the line.
        let swing = swinging(0, 1, true, 0);
        let written = |mut memory: Memory, actions, boots, yaw| {
            let now = Now {
                actions,
                boots,
                orbit: 100,
                ..with(fast(), |buzz| buzz.yaw = yaw)
            };
            memory.actions(WIGGLE, &now) & DIRECTIONS
        };
        let up = |boots, yaw| written(swing, UP, boots, yaw);
        // Before the last 16 ticks he swings on to the right.
        assert_eq!(up(17, 300), RIGHT);
        // In them he turns there at his full rate, from either side, with the direction
        // nearest to 1,280 units from his heading.
        assert_eq!(up(16, 300), LEFT);
        assert_eq!(up(9, -204), DOWN | LEFT);
        assert_eq!(up(9, -396), RIGHT);
        // Within a tick's turn of that heading: the direction nearest to it, Up with
        // Left, 412 units to the left of the line.
        assert_eq!(up(2, -205), UP | LEFT);
        assert_eq!(up(2, -395), UP | LEFT);
        // In the last update he turns to the line, wherever he heads: Up, 100 units from it.
        assert_eq!([300, -205, -395].map(|yaw| up(1, yaw)), [UP; 3]);
        assert_eq!(written(swing, 0, 1, 300), UP);
        // On a line that the player turns, as with Up with Left, he swings on, and turns
        // to the line in the last update alone.
        assert_eq!(written(swing, UP | LEFT, 16, 300), RIGHT);
        assert_eq!(written(swing, UP | LEFT, 1, 300), UP);
        // The line has a place again in the update in which the player holds Up.
        let mut turned = swing;
        turned.swing.as_mut().unwrap().place = None;
        assert_eq!(written(turned, UP | LEFT, 16, 300), RIGHT);
        assert_eq!(written(turned, UP, 16, 300), LEFT);
    }

    #[test]
    fn an_input_lock_in_a_swing_puts_the_facing_angle_on_the_line() {
        // Buzz on the boots, with Up held and the camera along the angle 100: his first
        // direction is Down with Right, whose angle is 1,536 from the camera's.
        let boots = Now {
            actions: UP,
            boots: 200,
            orbit: 100,
            ..with(fast(), |buzz| buzz.yaw = 100)
        };
        let mut memory = Memory::default();
        assert_eq!(memory.actions(WIGGLE, &boots), DOWN | RIGHT);
        let locked = |facing| Now {
            buzz: Buzz {
                yaw: 196,
                flags: INPUT_LOCKED,
                facing,
                ..boots.buzz
            },
            ..boots
        };
        // The update after it finds the input locked and the facing angle of that
        // direction, to a unit: he is to face along his line.
        for facing in [1635, 1636, 1637, 1636 - 4096] {
            assert_eq!(memory.facing(WIGGLE, &locked(facing)), Some(100));
        }
        // Another facing angle is the game's own.
        for facing in [1634, 1638, 100, -412] {
            assert_eq!(memory.facing(WIGGLE, &locked(facing)), None, "{facing}");
        }
        // Nothing without the lock, behind the boots, in a demo, with the wiggle off, and
        // without a swing.
        let free = with(locked(1636), |buzz| buzz.flags = 0);
        let over = Now {
            boots: 0,
            ..locked(1636)
        };
        let demo = Now {
            demo: true,
            ..locked(1636)
        };
        for now in [free, over, demo] {
            assert_eq!(memory.facing(WIGGLE, &now), None, "{now:?}");
        }
        assert_eq!(memory.facing(0, &locked(1636)), None);
        assert_eq!(Memory::default().facing(WIGGLE, &locked(1636)), None);
        // The locked update ends the swing: the update after it gets nothing.
        assert_eq!(memory.actions(WIGGLE, &locked(1636)), UP);
        assert_eq!(memory.facing(WIGGLE, &locked(1636)), None);

        // The line is the one that the player holds and has turned, within one turn: Up
        // with Left, 512 units to the left of the camera's angle, and 16 more in a tick.
        let mut memory = Memory::default();
        let left = Now {
            actions: UP | LEFT,
            orbit: 0,
            ..boots
        };
        memory.actions(WIGGLE, &left);
        let written = memory.actions(WIGGLE, &left);
        let facing = ANGLES[usize::from(written >> 4)] as i16;
        let lock = Now {
            actions: UP | LEFT,
            orbit: 0,
            ..locked(facing)
        };
        assert_eq!(memory.facing(WIGGLE, &lock), Some(4096 - 512 - 16));
    }

    #[test]
    fn no_number_of_the_wiggle_overflows() {
        // Every corner of the numbers that the wiggle reads, for a Buzz who is up to
        // speed. His X and Z are those of the stick's two axes.
        let (longs, shorts) = ([i32::MIN, -1, 1, i32::MAX], [i16::MIN, -1, 0, i16::MAX]);
        let mut memory = Memory::default();
        for (boots, x, y, stick_count) in fours(longs) {
            for delta in [0, 1, 2, u32::MAX] {
                for (yaw, orbit) in shorts.iter().zip(shorts.iter().rev()) {
                    for actions in [0, UP, DOWN | RIGHT, u16::MAX] {
                        let now = Now {
                            actions,
                            delta,
                            buzz: Buzz {
                                x,
                                z: y,
                                yaw: *yaw,
                                along: i32::MAX,
                                ..Buzz::default()
                            },
                            boots,
                            stick_count,
                            stick: (x, y),
                            orbit: *orbit,
                            ..Now::default()
                        };
                        let directions = memory.actions(WIGGLE, &now) & DIRECTIONS;
                        assert!(EIGHT.contains(&directions), "{now:?}");
                    }
                }
            }
        }
    }

    /// Rows of traces of the fast climb, in each of which a script ran a rule beside a
    /// game, between single updates: what the hook would have found before an update,
    /// with the pole of the trace, the actions that the update got, and whether they go
    /// with a stick's count of 0. The first line names the numbers of a row. Each of the
    /// six traces is a climb from one press of Jump on the rope of Tarmac Trouble, with
    /// its jumps off the pole and the updates of a flight in which Jump is let go. Two
    /// are from a reference implementation of the rule, with a direction held: Up at
    /// three ticks an update, and Left. Four are from the table itself, with nothing
    /// held, where the line is Buzz's heading: with updates that are longer than those
    /// before them, where a brake ends inside the pole's reach, also with a push from
    /// there that gets nowhere, with the camera 700 units to the left of his heading,
    /// and near the top with a Jump that was down before.
    const CLIMBS: &str = include_str!("../testdata/fast-climb.csv");

    #[test]
    fn the_fast_climb_writes_what_the_rules_wrote() {
        let rows = rows(CLIMBS);
        assert_eq!(rows.len(), 721);
        replay(&rows, FAST_CLIMB, |row, memory| {
            // The last number of a row: whether its actions go with a stick's count of 0.
            let (trace, now, climbs) = (row.trace, &row.now, row.other("circles") != 0);
            assert_eq!(memory.fast_climbs(now), climbs, "{trace}: {now:?}");
        });
    }

    /// Buzz on a pole with a new press of Jump: 20,000 units above the foot of a pole of
    /// 100,000 units at the origin, with the jump cooldown run out, and his heading and
    /// the camera along +Z, the angle 0.
    fn on_the_pole() -> Now {
        Now {
            actions: JUMP,
            delta: 1,
            buzz: Buzz {
                y: -20_000,
                jump_state: 2,
                ..Buzz::default()
            },
            action: POLE,
            pole_state: 1,
            pole: Some(Pole {
                height: 100_000,
                ..Pole::default()
            }),
            ..Now::default()
        }
    }

    /// Buzz in a flight off that pole, rising at 1,024 units a tick with Jump held: at
    /// this X and Z, with this velocity along them, and with this pole state.
    fn in_flight((x, z): (i32, i32), (vx, vz): (i32, i32), pole_state: i32) -> Now {
        Now {
            input: JUMP,
            buzz: Buzz {
                x,
                z,
                vx,
                vz,
                vy: -1024,
                jump_state: 1,
                ..on_the_pole().buzz
            },
            action: 0,
            pole_state,
            ..on_the_pole()
        }
    }

    /// Buzz on that pole this far above the place of `on_the_pole`, with Jump down and
    /// with the pole of this kind.
    fn higher(up: i32, kind: i32) -> Now {
        let pole = Pole {
            kind,
            height: 100_000,
            ..Pole::default()
        };
        Now {
            pole: Some(pole),
            ..with(on_the_pole(), |buzz| buzz.y -= up)
        }
    }

    /// What the fast climb keeps behind the first jump off of a hold.
    fn jumped_off() -> Memory {
        let mut memory = Memory::default();
        assert_eq!(memory.actions(FAST_CLIMB, &on_the_pole()), JUMP);
        memory
    }

    #[test]
    fn the_first_jump_off_is_the_game_s_own_and_its_way_is_the_line() {
        // The update of the jump off gets what the player holds, with nothing held and
        // with a direction held, and the stick's count stays. The update behind it gets
        // no direction, with a stick's count of 0.
        for held in [0, UP | RIGHT, LEFT] {
            let mut memory = Memory::default();
            let pole = Now {
                actions: JUMP | held,
                ..on_the_pole()
            };
            assert_eq!(memory.actions(FAST_CLIMB, &pole), JUMP | held);
            assert!(!memory.fast_climbs(&pole));
            let out = Now {
                actions: JUMP | held,
                ..in_flight((0, 1024), (0, 1024), -1)
            };
            assert_eq!(memory.actions(FAST_CLIMB, &out), JUMP);
            assert!(memory.fast_climbs(&out));
        }

        // The turn of the first round, where the pole has let go of him 6,000 units out:
        // the first direction that is more than 1,502 units from his heading, to the
        // right. His heading is no direction of the eight: where it is more than 33
        // units beside one, that direction is four of the eight on, and the turn goes
        // to the other side, where it is three.
        let turn = |yaw: i16| {
            let mut memory = jumped_off();
            let now = with(in_flight((0, 6000), (0, 992), 0), |buzz| buzz.yaw = yaw);
            let actions = memory.actions(FAST_CLIMB, &now);
            assert!(memory.fast_climbs(&now));
            (actions, memory)
        };
        assert_eq!(turn(0).0, JUMP | DOWN | RIGHT);
        assert_eq!(turn(33).0, JUMP | DOWN | RIGHT);
        assert_eq!(turn(34).0, JUMP | DOWN | LEFT);
        assert_eq!(turn(-33).0, JUMP | DOWN | RIGHT);
        // Beside Left, to which the camera is ahead on the left: the turn goes to the
        // left, and to the right from 34 units on.
        assert_eq!(turn(3072 - 33).0, JUMP | DOWN | RIGHT);
        assert_eq!(turn(3072 - 34).0, JUMP | UP | RIGHT);

        // His heading of that turn is the line: the jump off of the next round, higher
        // up, has the direction of the eight that is nearest to it, in the place of the
        // player's, with a stick's count of 0.
        for (orbit, direction) in [(300, UP), (600, UP | LEFT), (-200, UP | RIGHT)] {
            let (_, mut memory) = turn(100);
            let pole = Now {
                actions: JUMP | DOWN,
                input: 0,
                orbit,
                ..higher(9216, 0)
            };
            assert_eq!(memory.actions(FAST_CLIMB, &pole), JUMP | direction);
            assert!(memory.fast_climbs(&pole));
        }
    }

    #[test]
    fn buzz_climbs_past_what_stopped_a_round() {
        // A round that nothing stops takes him 9,216 units or more above its jump off.
        // Where the pole has him below that, he climbs up to there.
        for up in [-5000, 0, 9215] {
            assert_eq!(jumped_off().actions(FAST_CLIMB, &higher(up, 0)), UP);
        }
        assert_eq!(jumped_off().actions(FAST_CLIMB, &higher(9216, 0)), JUMP);
        // A pole of the kind 2 only slides him down: the next jump off is from where
        // he is.
        assert_eq!(jumped_off().actions(FAST_CLIMB, &higher(-5000, 2)), JUMP);
    }

    #[test]
    fn buzz_climbs_through_the_jump_cooldown_and_near_the_top() {
        let written = |now: &Now| Memory::default().actions(FAST_CLIMB, now);
        // While the jump cooldown is above the frame delta, and behind an update with
        // Jump, the player's Jump is out and Up stands in the place of the directions:
        // the Jump behind it is a new press.
        let held = Now {
            actions: JUMP | LEFT | FIRE,
            ..on_the_pole()
        };
        let cooldown = |cooldown, delta| Now {
            cooldown,
            delta,
            ..held
        };
        assert_eq!(written(&cooldown(2, 1)), UP | FIRE);
        assert_eq!(written(&cooldown(2, 2)), JUMP | LEFT | FIRE);
        assert_eq!(
            written(&Now {
                input: JUMP,
                ..held
            }),
            UP | FIRE
        );
        // His climb ends 13,824 units below the top of the pole, 86,176 above its foot.
        // With less than 9,216 units to there he climbs: behind a round, and with a Jump
        // that was down before.
        let at = |up: i32| with(on_the_pole(), |buzz| buzz.y = -up);
        let (near, far) = (at(86_176 - 9215), at(86_176 - 9216));
        assert_eq!(jumped_off().actions(FAST_CLIMB, &near), UP);
        assert_eq!(jumped_off().actions(FAST_CLIMB, &far), JUMP);
        assert_eq!(
            written(&Now {
                input: JUMP,
                ..near
            }),
            UP
        );
        assert_eq!(written(&far), JUMP);
        // A new press there is the player's: the game's own jump off with what he
        // holds, and the flight behind it. Nothing is kept.
        let mut memory = Memory::default();
        let press = Now {
            actions: JUMP | LEFT,
            ..near
        };
        assert_eq!(memory.actions(FAST_CLIMB, &press), JUMP | LEFT);
        assert_eq!(memory, Memory::default());
        let flight = Now {
            actions: JUMP | LEFT,
            ..in_flight((0, 1024), (0, 1024), -1)
        };
        assert_eq!(memory.actions(FAST_CLIMB, &flight), JUMP | LEFT);
        assert_eq!(memory, Memory::default());
        // With 15,616 units and more the round has its second jump: Jump is let go for
        // the update of a flight that finds his rise at 576 units a tick or below, in
        // the jump state 1.
        let lets_go = |up: i32, vy: i32, jump_state: i16| {
            let mut memory = Memory::default();
            memory.actions(FAST_CLIMB, &at(up));
            let flight = in_flight((0, 1024), (0, 1024), -1);
            let now = with(flight, |buzz| (buzz.vy, buzz.jump_state) = (vy, jump_state));
            memory.actions(FAST_CLIMB, &now) == 0
        };
        assert!(lets_go(86_176 - 15_616, -576, 1));
        assert!(!lets_go(86_176 - 15_615, -576, 1));
        assert!(!lets_go(86_176 - 15_616, -577, 1));
        assert!(!lets_go(86_176 - 15_616, -576, 2));
    }

    #[test]
    fn something_in_the_way_turns_the_line_around() {
        let mut memory = jumped_off();
        let mut written = |now: &Now| memory.actions(FAST_CLIMB, now);
        // Straight on: at 1,024 units a tick the brake carries him 3,554 units, from
        // 1,024 units out to less than 6,100.
        assert_eq!(written(&in_flight((0, 1024), (0, 1024), -1)), JUMP);
        // Inside the pole's reach at less than 700 units a tick: something stopped him.
        // The line turns around, and he flies through the pole's axis.
        assert_eq!(written(&in_flight((0, 1100), (0, 100), -1)), JUMP | DOWN);
        assert_eq!(written(&in_flight((0, 500), (0, -600), -1)), JUMP | DOWN);
        // On the other side the brake: from 5,200 units out at 1,000 units a tick it
        // carries him past 6,100. He heads along -Z, and turns to the right.
        let heads_back = |z: i32, vz: i32, pole_state: i32| {
            let flight = in_flight((0, z), (0, vz), pole_state);
            with(flight, |buzz| buzz.yaw = 2048)
        };
        assert_eq!(written(&heads_back(-5200, -1000, -1)), JUMP | UP | LEFT);
        // The brake ended inside the pole's reach: he pushes outward, for 12 ticks.
        for _ in 0..12 {
            assert_eq!(written(&heads_back(-5500, 0, -1)), JUMP | DOWN);
        }
        // Then the line turns around again.
        assert_eq!(written(&heads_back(-5500, 0, -1)), JUMP | UP);
        // A brake of that side counts its ticks from its own turn, behind those of the push.
        let (mut braked, brake) = (memory, in_flight((0, 5200), (0, 1000), -1));
        assert!((0..10).all(|_| braked.actions(FAST_CLIMB, &brake) == JUMP | DOWN | RIGHT));
        let mut written = |now: &Now| memory.actions(FAST_CLIMB, now);
        // The pole has let go of him: back to it, and Up alone where it takes him in
        // this update, which is within 5,632 units along an axis.
        assert_eq!(written(&in_flight((-5900, 0), (0, 0), 0)), JUMP | RIGHT);
        assert_eq!(written(&in_flight((-5633, 0), (0, 0), 0)), JUMP | RIGHT);
        assert_eq!(written(&in_flight((-5632, 0), (0, 0), 0)), JUMP | UP);
        // Above the end of his climb and more than 7,680 units below the pole's foot no
        // pole takes him: he steers on at it there.
        let flight = in_flight((-5632, 0), (0, 0), 0);
        let at = |y: i32| with(flight, |buzz| buzz.y = y);
        assert_eq!(written(&at(-86_177)), JUMP | RIGHT);
        assert_eq!(
            [7680, 7681].map(|y| written(&at(y))),
            [JUMP | UP, JUMP | RIGHT]
        );
        // The way to the pole is to the nearest unit of angle: 255.6 units to the right
        // of Up are 256, which is Up with Right.
        let beside = in_flight((-41_346, -99_990), (0, 0), 0);
        assert_eq!(written(&beside), JUMP | UP | RIGHT);
        // The brake's turn is for a Buzz who moves away from the pole: with the line
        // turned around he flies on toward it at any speed.
        let mut memory = jumped_off();
        let mut written = |now: &Now| memory.actions(FAST_CLIMB, now);
        assert_eq!(written(&in_flight((0, 1100), (0, 100), -1)), JUMP | DOWN);
        assert_eq!(written(&in_flight((0, 5000), (0, -1000), -1)), JUMP | DOWN);
        // Where the pole has let go of him, a slow Buzz is not one whom something
        // stopped: the brake's turn comes at once, also without the speed for it.
        let slow = in_flight((0, 6000), (0, 100), 0);
        assert_eq!(jumped_off().actions(FAST_CLIMB, &slow), JUMP | DOWN | RIGHT);
    }

    #[test]
    fn the_brake_ends_where_buzz_comes_back_and_after_20_ticks() {
        // The brake of the first round, with the direction of its turn held.
        let brake = in_flight((0, 6000), (0, 992), 0);
        let braked = |updates: usize, delta: u32| {
            let mut memory = jumped_off();
            for _ in 0..updates {
                let now = Now { delta, ..brake };
                assert_eq!(memory.actions(FAST_CLIMB, &now), JUMP | DOWN | RIGHT);
            }
            memory
        };
        // He moves away from the pole no more: back to it, along -Z, which is Down.
        let back = in_flight((0, 6400), (100, -1), 0);
        assert_eq!(braked(5, 1).actions(FAST_CLIMB, &back), JUMP | DOWN);
        // Still away from it behind more than 20 ticks of the brake, which it counts
        // from the update behind its first: back to the pole all the same.
        assert_eq!(
            braked(20, 1).actions(FAST_CLIMB, &brake),
            JUMP | DOWN | RIGHT
        );
        assert_eq!(braked(21, 1).actions(FAST_CLIMB, &brake), JUMP | DOWN);
        assert_eq!(
            braked(10, 2).actions(FAST_CLIMB, &brake),
            JUMP | DOWN | RIGHT
        );
        assert_eq!(braked(11, 2).actions(FAST_CLIMB, &brake), JUMP | DOWN);
    }

    #[test]
    fn the_fast_climb_is_off_where_no_pole_takes_buzz_and_forgets() {
        // In the brake of a round it has the directions.
        let brake = in_flight((0, 6000), (0, 992), 0);
        let mut kept = jumped_off();
        assert_eq!(kept.actions(FAST_CLIMB, &brake), JUMP | DOWN | RIGHT);
        assert!(kept.fast_climbs(&brake));
        // Each state alone in which it is off: Jump up, the input locked, Buzz in fluid,
        // each bit of his action state but those of the floor, of a pole and of the gun,
        // a Buzz whom a hit has knocked back, a level without the pole, and a demo.
        let flags = [INPUT_LOCKED, IN_FLUID].map(|flags| with(brake, |buzz| buzz.flags = flags));
        let bits = (1..20).filter(|bit| ![4, 7].contains(bit));
        let states = Vec::from_iter(bits.map(|bit| Now {
            action: 1 << bit,
            ..brake
        }));
        let others = [
            Now {
                actions: FIRE,
                ..brake
            },
            Now {
                knocked_back: true,
                ..brake
            },
            Now {
                pole: None,
                ..brake
            },
            Now {
                demo: true,
                ..brake
            },
        ];
        for off in flags.iter().chain(&states).chain(&others) {
            let mut memory = kept;
            assert_eq!(memory.actions(FAST_CLIMB, off), off.actions, "{off:?}");
            assert_eq!(memory, Memory::default(), "{off:?}");
            // Off a pole it does not begin: the held Jump is the player's.
            assert_eq!(memory.actions(FAST_CLIMB, &brake), JUMP);
            assert_eq!(memory, Memory::default());
        }
        // The other bits of the two values keep it not out.
        let other = Now {
            action: !NO_POLE,
            ..with(brake, |buzz| buzz.flags = !(INPUT_LOCKED | IN_FLUID))
        };
        let mut memory = kept;
        assert_eq!(memory.actions(FAST_CLIMB, &other), JUMP | DOWN | RIGHT);
        // Off, it writes nothing and keeps nothing.
        assert_eq!(memory.actions(0, &brake), JUMP);
        assert_eq!(memory, Memory::default());
    }

    #[test]
    fn a_landing_and_a_pole_that_lets_go_end_the_rounds() {
        // A floor contact in a flight: Jump stays out until the player lets go, and the
        // directions are the player's.
        let flight = Now {
            actions: JUMP | LEFT,
            ..in_flight((0, 3000), (0, 0), 0)
        };
        let landed = with(flight, |buzz| buzz.contact = 0x0101);
        let mut memory = jumped_off();
        assert_eq!(memory.actions(FAST_CLIMB, &landed), LEFT);
        assert_eq!(memory.actions(FAST_CLIMB, &flight), LEFT);
        assert!(!memory.fast_climbs(&flight));
        let let_go = Now {
            actions: LEFT,
            ..flight
        };
        assert_eq!(memory.actions(FAST_CLIMB, &let_go), LEFT);
        assert_eq!(memory.actions(FAST_CLIMB, &flight), JUMP | LEFT);
        // A pole that lets go of a Buzz who climbs, as one that throws him up from its
        // top: the same.
        let climbs = Now {
            cooldown: 5,
            ..on_the_pole()
        };
        let mut memory = Memory::default();
        assert_eq!(memory.actions(FAST_CLIMB, &climbs), UP);
        assert_eq!(memory.actions(FAST_CLIMB, &flight), LEFT);
        // On a pole again, the rounds go on.
        assert_eq!(memory.actions(FAST_CLIMB, &on_the_pole()), JUMP);
    }

    #[test]
    fn the_two_other_macros_of_a_held_jump_stay_out_of_a_round() {
        // The rise of a flight ends with Jump held, in a round without its second jump:
        // the macro of the height would let go of Jump, for a second jump.
        let top = with(in_flight((0, 3000), (0, 900), -1), |buzz| buzz.vy = -64);
        let near_the_top = with(on_the_pole(), |buzz| buzz.y = -(86_176 - 9216));
        let both = MAX_HEIGHT | MAX_DISTANCE | FAST_CLIMB;
        assert_eq!(Memory::default().actions(both, &top), 0);
        let mut memory = Memory::default();
        assert_eq!(memory.actions(both, &near_the_top), JUMP);
        assert_eq!(memory.actions(both, &top), JUMP);
        // On the pole the macro of the distance waits no more, and what it kept is gone.
        let mut memory = Memory {
            waiting: true,
            spent: true,
            ..Memory::default()
        };
        assert_eq!(memory.actions(both, &on_the_pole()), JUMP);
        assert!(!memory.waiting && !memory.spent);
    }

    #[test]
    fn the_pole_of_an_update_is_the_one_that_has_buzz_or_the_one_that_he_left() {
        // A pole of the record: its two points, behind the count.
        let numbers = [9568, -45_984, 77, 1, 178_016, 0].map(i32::to_le_bytes);
        let bytes: [u8; POLE_SIZE] = numbers.as_flattened().try_into().unwrap();
        let foot = Point {
            x: 9568,
            y: -45_984,
            z: 77,
        };
        let pole = Pole {
            foot,
            kind: 1,
            height: 178_016,
        };
        assert_eq!(Pole::read(&bytes), Some(pole));
        // On a pole the game's offset names it, six numbers of four bytes for a pole.
        // The jump off keeps it: the game's own offset is 0 once the pole has let go.
        let mut memory = Memory::default();
        assert_eq!(memory.pole(1, 12), 4 + 4 * 12);
        assert_eq!(memory.pole(0, 0), 4);
        let third = Now {
            pole_offset: 12,
            ..on_the_pole()
        };
        memory.actions(FAST_CLIMB, &third);
        assert_eq!(memory.pole(-1, 12), 4 + 4 * 12);
        assert_eq!(memory.pole(0, 0), 4 + 4 * 12);
        assert_eq!(memory.pole(1, 6), 4 + 4 * 6);
    }

    /// Rows of traces of the circle jump, in each of which a script ran a reference
    /// implementation of the rule beside a game, between single updates: a row of the
    /// fast climb's file, whose last number says whether the update got the stick's two
    /// axes, with a count of 1, and behind it those axes. The first line names the
    /// numbers of a row. Each of the two traces is a climb from one press of Jump on the
    /// rope of Tarmac Trouble. With Right held, where something outside the pole's reach
    /// stops the first round, and the side turns. And with Buzz's heading at the mast
    /// beside the rope, which is inside the pole's reach.
    const ROUNDS: &str = include_str!("../testdata/circle.csv");

    /// The stick's two axes that the circle jump holds in the update that follows.
    fn held(memory: &Memory, now: &Now) -> Option<(i32, i32)> {
        memory.stick(now).and_then(|(_, axes)| axes)
    }

    #[test]
    fn the_circle_jump_writes_what_the_reference_rule_wrote() {
        let rows = rows(ROUNDS);
        assert_eq!(rows.len(), 220);
        replay(&rows, CIRCLE_JUMP, |row, memory| {
            let axes = (row.other("stick_x") as i32, row.other("stick_y") as i32);
            let axes = (row.other("steers") != 0).then_some(axes);
            let (trace, now) = (row.trace, &row.now);
            assert_eq!(held(memory, now), axes, "{trace}: {now:?}");
        });
    }

    /// What the circle jump keeps behind the first jump off of a hold and the first
    /// update of its flight: the line along +Z, and the side to the right.
    fn hooked() -> Memory {
        let mut memory = Memory::default();
        assert_eq!(memory.actions(CIRCLE_JUMP, &on_the_pole()), JUMP);
        let flight = in_flight((0, 1024), (0, 1024), -1);
        assert_eq!(memory.actions(CIRCLE_JUMP, &flight), JUMP | UP);
        memory
    }

    #[test]
    fn the_circle_jump_flies_a_hook_and_home_by_the_stick() {
        // The first jump off of a hold is the game's own: the update gets what the player
        // holds, and nothing of the stick.
        for directions in [0, UP | RIGHT, LEFT] {
            let mut memory = Memory::default();
            let pole = Now {
                actions: JUMP | directions,
                ..on_the_pole()
            };
            assert_eq!(memory.actions(CIRCLE_JUMP, &pole), JUMP | directions);
            assert_eq!(memory.stick(&pole), None);
            // In the air Up stands in the place of the player's directions, and the stick
            // is 1,100 units ahead of his heading, to the right, at half tilt.
            let flight = Now {
                actions: JUMP | directions,
                ..in_flight((0, 1024), (0, 1024), -1)
            };
            assert_eq!(memory.actions(CIRCLE_JUMP, &flight), JUMP | UP);
            assert_eq!(held(&memory, &flight), Some((16273, -1906)));
        }
        // The round is to the left where his heading of that update is nearest to one of
        // the three directions to the left of the camera's Up.
        let mut memory = Memory::default();
        memory.actions(CIRCLE_JUMP, &on_the_pole());
        let left = Now {
            orbit: 1024,
            ..in_flight((0, 1024), (0, 1024), -1)
        };
        memory.actions(CIRCLE_JUMP, &left);
        assert_eq!(held(&memory, &left), Some((1906, -16273)));

        // The stick is at the pole, at full tilt, once the pole has let go of him and
        // its axis is within 1,024 units of his heading: from 6,000 units along +X the
        // pole is along the angle 3,072.
        let back = |yaw, pole_state| {
            let flight = in_flight((6000, 0), (0, -700), pole_state);
            let now = with(flight, |buzz| buzz.yaw = yaw);
            let mut memory = hooked();
            assert_eq!(memory.actions(CIRCLE_JUMP, &now), JUMP | UP);
            held(&memory, &now)
        };
        assert_eq!(back(2048, 0), Some((-32768, 0)));
        assert_eq!(back(2047, 0), Some((-16276, 1881)));
        assert_eq!(back(2048, -1), Some((-16273, 1906)));

        // Jump is let go for the update of a flight that finds his rise at 256 units a
        // tick or below, in the jump state 1.
        let lets_go = |vy: i32, jump_state: i16| {
            let flight = in_flight((0, 3000), (0, 900), -1);
            let now = with(flight, |buzz| (buzz.vy, buzz.jump_state) = (vy, jump_state));
            hooked().actions(CIRCLE_JUMP, &now) == UP
        };
        assert!(lets_go(-256, 1) && !lets_go(-257, 1) && !lets_go(-256, 2));

        // The next jump off is along the line, by the stick at full tilt, with Up in the
        // place of the player's directions.
        let mut memory = hooked();
        let pole = Now {
            actions: JUMP | DOWN,
            orbit: 300,
            ..higher(16_384, 0)
        };
        assert_eq!(memory.actions(CIRCLE_JUMP, &pole), JUMP | UP);
        assert_eq!(held(&memory, &pole), Some((-14553, 29359)));
    }

    #[test]
    fn the_side_turns_behind_a_round_that_something_stopped() {
        let side = |memory: &Memory| memory.climb.unwrap().side;
        // The pole takes him less than 16,384 units above the jump off of a round path:
        // the next rounds are to the left. He climbs through the jump cooldown.
        let caught = |up| Now {
            cooldown: 10,
            ..higher(up, 0)
        };
        let mut memory = hooked();
        assert_eq!(memory.actions(CIRCLE_JUMP, &caught(16_383)), UP);
        assert_eq!(side(&memory), -1);
        // Once for a round: the climb behind it turns nothing.
        memory.actions(CIRCLE_JUMP, &caught(16_383));
        assert_eq!(side(&memory), -1);
        // A round that nothing stops leaves him higher.
        let mut memory = hooked();
        memory.actions(CIRCLE_JUMP, &caught(16_384));
        assert_eq!(side(&memory), 1);
        // A round that flew across the pole has turned its line, and keeps its side.
        let mut memory = hooked();
        memory.actions(CIRCLE_JUMP, &in_flight((0, 1100), (0, 100), -1));
        memory.actions(CIRCLE_JUMP, &caught(5000));
        assert_eq!(side(&memory), 1);
        // The fast climb turns no side there.
        let mut memory = jumped_off();
        memory.actions(FAST_CLIMB, &caught(5000));
        assert_eq!(side(&memory), 1);
    }

    #[test]
    fn something_inside_the_reach_turns_the_line_of_the_circle_jump_around() {
        let mut memory = hooked();
        // Inside the pole's reach at less than 512 units a tick: something stopped him.
        // The line turns around, and the stick is along it, at full tilt, until the pole
        // has let go of him.
        let stopped = in_flight((0, 1100), (0, 511), -1);
        assert_eq!(memory.actions(CIRCLE_JUMP, &stopped), JUMP | UP);
        assert_eq!(held(&memory, &stopped), Some((0, -32768)));
        let across = in_flight((0, -3000), (0, -900), -1);
        memory.actions(CIRCLE_JUMP, &across);
        assert_eq!(held(&memory, &across), Some((0, -32768)));
        // On the other side the hook goes on, to the side that it had: he heads along
        // -Z there, with the pole behind him.
        let released = with(in_flight((0, -6000), (0, -900), 0), |buzz| buzz.yaw = 2048);
        memory.actions(CIRCLE_JUMP, &released);
        assert_eq!(held(&memory, &released), Some((-16273, 1906)));
        // At 512 units a tick nothing stopped him, and where the pole has let go of him
        // a slow Buzz is not one whom something stopped.
        for free in [
            in_flight((0, 1100), (0, 512), -1),
            in_flight((0, 6000), (0, 100), 0),
        ] {
            let mut memory = hooked();
            memory.actions(CIRCLE_JUMP, &free);
            assert_eq!(held(&memory, &free), Some((16273, -1906)), "{free:?}");
        }
    }

    #[test]
    fn the_circle_jump_needs_the_room_of_a_round() {
        // His climb ends 86,176 units above the pole's foot. With less than 18,432 units
        // to there he climbs, where the fast climb jumps off.
        let at = |room: i32| with(on_the_pole(), |buzz| buzz.y = room - 86_176);
        let written = |on: u16, now: &Now| Memory::default().actions(on, now);
        assert_eq!(written(CIRCLE_JUMP, &at(18_432)), JUMP);
        assert_eq!(written(CIRCLE_JUMP, &at(18_431)), UP);
        assert_eq!(written(FAST_CLIMB, &at(18_431)), JUMP);
        // Behind a round too.
        assert_eq!(hooked().actions(CIRCLE_JUMP, &at(18_431)), UP);
        // A new press with less than 9,216 units is the player's, as for the fast climb.
        let mut memory = Memory::default();
        assert_eq!(memory.actions(CIRCLE_JUMP, &at(9216)), UP);
        assert_eq!(written(CIRCLE_JUMP, &at(9215)), JUMP);
        // With both macros on, the rounds are those of the circle jump.
        assert_eq!(written(FAST_CLIMB | CIRCLE_JUMP, &at(18_431)), UP);
    }

    #[test]
    fn a_flight_of_one_macro_of_the_pole_goes_on_as_the_flight_of_the_other() {
        // A save state from a flight of the circle jump, restored with the fast climb on:
        // the fast climb flies its own rows from there, straight on, the brake and home,
        // by the directions with a count of 0.
        let mut memory = hooked();
        let flights = [
            (in_flight((1500, 2500), (600, 700), -1), JUMP),
            (in_flight((6500, 6000), (300, -600), 0), JUMP | DOWN | RIGHT),
            (in_flight((9000, 1000), (-200, -700), 0), JUMP | LEFT),
            (in_flight((4000, -3000), (-700, -300), 0), JUMP | UP),
        ];
        for (now, written) in flights {
            assert_eq!(memory.actions(FAST_CLIMB, &now), written, "{now:?}");
            assert_eq!(memory.stick(&now), Some((0, None)), "{now:?}");
        }
        assert_eq!(memory.climb.map(|climb| climb.phase), Some(Phase::Home));
        // And the other way: from the brake of the fast climb the circle jump flies its
        // hook, by the stick with a count of 1.
        let mut memory = jumped_off();
        let brake = in_flight((0, 6000), (0, 992), 0);
        assert_eq!(memory.actions(FAST_CLIMB, &brake), JUMP | DOWN | RIGHT);
        for place in [(300, 6500), (2000, 7000), (3000, 4000)] {
            let now = in_flight(place, (300, 500), 0);
            assert_eq!(memory.actions(CIRCLE_JUMP, &now), JUMP | UP, "{now:?}");
            assert_eq!(
                memory.stick(&now),
                Some((1, Some((16273, -1906)))),
                "{now:?}"
            );
        }
    }

    #[test]
    fn the_stick_s_count_is_that_of_the_macro_that_has_the_stick() {
        let flight = in_flight((0, 1024), (0, 1024), -1);
        // A flight of the circle jump has the two axes with a count of 1, and the climb,
        // the landing and the release of Jump behind it have no stick.
        let stick = Some((1, Some((16273, -1906))));
        assert_eq!(hooked().stick(&flight), stick);
        let climbs = Now {
            cooldown: 10,
            ..higher(17_000, 0)
        };
        let let_go = Now {
            actions: 0,
            ..flight
        };
        let floor = with(flight, |buzz| buzz.contact = 0x0101);
        for now in [climbs, let_go, floor] {
            let mut memory = hooked();
            memory.actions(CIRCLE_JUMP, &now);
            assert_eq!(memory.stick(&now), None, "{now:?}");
        }
        // The fast climb and the wiggle have the directions with a count of 0.
        let mut memory = jumped_off();
        memory.actions(FAST_CLIMB, &flight);
        assert_eq!(memory.stick(&flight), Some((0, None)));
        let mut memory = Memory::default();
        memory.actions(WIGGLE, &fast());
        assert_eq!(memory.stick(&fast()), Some((0, None)));
        assert_eq!(Memory::default().stick(&flight), None);
    }

    #[test]
    fn no_number_of_the_two_macros_of_a_pole_overflows() {
        // Every corner of the numbers that the two macros read, on the pole, off it and
        // where it has let go of him, in whatever the rounds before have left.
        let longs = [i32::MIN, -1, 1, i32::MAX];
        let (mut climb, mut round) = (Memory::default(), Memory::default());
        for (x, z, vx, vz) in fours(longs) {
            for (y, vy, foot, height) in fours(longs) {
                let turns = [
                    (1, 1, 0),
                    (-1, u32::MAX, i16::MIN),
                    (0, 0, -1),
                    (-1, 1, i16::MAX),
                ];
                for (pole_state, delta, turn) in turns {
                    let now = Now {
                        delta,
                        buzz: Buzz {
                            x,
                            y,
                            z,
                            yaw: turn,
                            vx,
                            vy,
                            vz,
                            ..on_the_pole().buzz
                        },
                        orbit: i16::MAX,
                        pole_state,
                        cooldown: vy,
                        pole_offset: y,
                        stick_count: vx,
                        pole: Some(Pole {
                            foot: Point {
                                x: foot,
                                y: foot,
                                z: foot,
                            },
                            kind: 0,
                            height,
                        }),
                        ..on_the_pole()
                    };
                    let directions = climb.actions(FAST_CLIMB, &now) & DIRECTIONS;
                    assert!(directions == 0 || EIGHT.contains(&directions), "{now:?}");
                    climb.pole(pole_state, y);
                    // The circle jump has the stick: an axis is within 32,768.
                    let directions = round.actions(CIRCLE_JUMP, &now) & DIRECTIONS;
                    assert!(directions == 0 || directions == UP, "{now:?}");
                    let (x, y) = held(&round, &now).unwrap_or_default();
                    assert!(x.abs() <= 32768 && y.abs() <= 32768, "{now:?}");
                }
            }
        }
    }

    /// Rows of traces of the dodge beside a game: what the hook found before an update,
    /// or would have found, with the sparks of the game's table of the particles, and the
    /// actions that the update got. The first line names the numbers of a row. Each of
    /// the six traces is of a ride of a zipline of Alleys and Gullies with a spark of the
    /// level behind Buzz. In five, a script ran a reference implementation of the rule
    /// between single updates: a dodge on a long line with Jump held and with two
    /// directions held, a spark that starts too near to him, which hits him, on the
    /// steepest line the first spark that he can jump over, and on a short line a spark
    /// that the line's end saves him from. One is of the agent's macro beside a game
    /// that ran by itself: a dodge on the other long line at frame deltas of 1 and 2.
    const DODGE: &str = include_str!("../testdata/dodge.csv");

    /// The game's table of the particles with these: the place, the velocity, the lifetime
    /// and the kind of each.
    fn particles(sparks: &[[i32; 8]]) -> [u8; PARTICLE_TABLE] {
        let mut table = [0; PARTICLE_TABLE];
        for (particle, [x, y, z, vx, vy, vz, life, kind]) in table.chunks_mut(PARTICLE).zip(sparks)
        {
            let place = [x, y, z].map(|part| part.to_le_bytes());
            let velocity = [vx, vy, vz].map(|part| part.to_le_bytes());
            particle[..12].copy_from_slice(place.as_flattened());
            particle[PARTICLE_VELOCITY..][..12].copy_from_slice(velocity.as_flattened());
            particle[PARTICLE_LIFETIME..][..2].copy_from_slice(&(*life as i16).to_le_bytes());
            particle[PARTICLE_KIND] = *kind as u8;
        }
        table
    }

    /// The rows of the dodge, each with the ride that the agent reads for a Buzz who is
    /// on one, from the row's line and its sparks.
    fn rides() -> Vec<Row> {
        let mut rows = rows(DODGE);
        for row in &mut rows {
            let (sparks, rest) = row.rest.as_chunks::<7>();
            assert!(rest.is_empty(), "{}", row.trace);
            let sparks = Vec::from_iter(sparks.iter().map(|spark| {
                let [x, y, z, vx, vy, vz, life] = spark.map(|number| number as i32);
                [x, y, z, vx, vy, vz, life, SPARK.into()]
            }));
            let direction = ["direction_x", "direction_y", "direction_z"];
            let direction = direction.map(|part| (row.other(part) as i32).to_le_bytes());
            let (distance, length) = (row.other("distance") as i32, row.other("length") as i32);
            let read = || {
                let (direction, particles) = (direction.as_flattened(), particles(&sparks));
                Ride::read(&row.now.buzz, distance, length, direction, &particles)
            };
            let riding = row.other("zipline_state") == i64::from(RIDING);
            row.now.ride = riding.then(read).flatten();
        }
        rows
    }

    #[test]
    fn the_dodge_writes_what_the_rules_wrote() {
        let rows = rides();
        assert_eq!(rows.len(), 1665);
        replay(&rows, ZIPLINE_DODGE, |_, _| {});
    }

    #[test]
    fn a_spark_counts_behind_buzz_on_his_line_where_it_gains_on_him() {
        // A line with 3,000 world units of it before Buzz: the point of the line above him
        // is the origin.
        let buzz = Buzz {
            y: 15_872,
            ..Buzz::default()
        };
        let read = |direction: [i32; 3], sparks: &[[i32; 8]]| {
            let direction = direction.map(i32::to_le_bytes);
            let table = particles(sparks);
            let ride = Ride::read(&buzz, 1000, 4000, direction.as_flattened(), &table);
            ride.unwrap().spark
        };
        // Along +Z: a spark 90,000 units behind him on the line, at 3,200 units a tick.
        let along = |sparks: &[[i32; 8]]| read([0, 0, 4096], sparks);
        let spark = [0, 0, -90_000, 0, 0, 3200, 100, 76];
        assert_eq!(along(&[spark]), Some((90_000, 3200)));
        // Not one without a life, of another kind, or beside him and ahead.
        assert_eq!(along(&[[0, 0, -90_000, 0, 0, 3200, 0, 76]]), None);
        assert_eq!(along(&[[0, 0, -90_000, 0, 0, 3200, 100, 75]]), None);
        assert_eq!(along(&[[0, 0, -1, 0, 0, 3200, 100, 76]]), Some((1, 3200)));
        assert_eq!(along(&[[0, 0, 0, 0, 0, 3200, 100, 76]]), None);
        // On his line is up to 4,096 units across it, to the side and in height.
        let across = |x, y| along(&[[x, y, -90_000, 0, 0, 3200, 100, 76]]).is_some();
        assert!(across(4096, 0) && !across(4097, 0));
        assert!(across(0, -4096) && !across(0, -4097));
        assert!(across(-2896, 2896) && !across(-2897, 2896));
        // Faster than a ride is from 1,537 units a tick along the line. It would touch him
        // before the line ends where it gains the gap less 7,008 units while he rides
        // the 96,000 units before him at 1,536 a tick: 62 units at one unit a tick more,
        // and 104,000 at 3,200.
        let gains = |gap: i32, speed| along(&[[0, 0, -gap, 0, 0, speed, 100, 76]]).is_some();
        assert!(gains(7070, 1537) && !gains(7071, 1537) && gains(7071, 1538));
        assert!(gains(111_008, 3200) && !gains(111_009, 3200));
        assert!(!gains(7008, 1536));
        // Of several it is the nearest that counts, wherever the table has it.
        let far = [0, 0, -95_000, 0, 0, 3300, 100, 76];
        let slow = [0, 0, -80_000, 0, 0, 1500, 100, 76];
        assert_eq!(along(&[far, spark, slow]), Some((90_000, 3200)));
        assert_eq!(along(&[slow, spark, far]), Some((90_000, 3200)));
        // A line across the three axes: the way along it and the speed along it are the
        // sums of the three products, cut down to whole units. The spark is 81,911.25
        // units behind him, 771 across the line, at 3,199.3 units a tick.
        let spark = [-40_960, 40_960, -57_920, 1600, -1600, 2262, 100, 76];
        assert_eq!(read([2048, -2048, 2896], &[spark]), Some((81_912, 3199)));
        // The game's direction of the level's line 10 is 4,094.997 units long: a spark on
        // that line 102,350 units behind him, where it is due, is 2,259 across it.
        let spark = [88_125, -1675, 52_075, -2795, 53, -1652, 100, 76];
        assert_eq!(read([-3525, 67, -2083], &[spark]), Some((102_350, 3246)));
    }

    /// Buzz on a ride of a zipline with the jump cooldown run out, and with this nearest
    /// spark that counts.
    fn riding(spark: Option<(i128, i128)>) -> Now {
        Now {
            delta: 1,
            buzz: Buzz {
                jump_state: 2,
                ..Buzz::default()
            },
            action: ZIPLINE,
            ride: Some(Ride { spark }),
            ..Now::default()
        }
    }

    /// Buzz in the flight of a dodge, with this vertical velocity and this jump state.
    fn dodging(vy: i32, jump_state: i16) -> Now {
        Now {
            input: JUMP,
            buzz: Buzz {
                vy,
                jump_state,
                ..Buzz::default()
            },
            action: 0,
            ride: None,
            ..riding(None)
        }
    }

    /// What the dodge keeps in this phase.
    fn kept(dodge: Dodge) -> Memory {
        Memory {
            dodge,
            ..Memory::default()
        }
    }

    #[test]
    fn buzz_jumps_off_the_line_where_a_spark_is_due() {
        let jumps = |now: &Now| {
            let mut memory = Memory::default();
            let jumps = memory.actions(ZIPLINE_DODGE, now) == JUMP;
            assert_eq!(memory.dodge == Dodge::Rise, jumps);
            jumps
        };
        // At 3,200 units a tick a spark is under him 41 ticks behind a jump off from
        // 102,336 units behind him, and 33 ticks behind it from 80,256.
        let due = |gap| jumps(&riding(Some((gap, 3200))));
        assert!(!due(102_337) && due(102_336) && due(80_256) && !due(80_255));
        assert!(!jumps(&riding(None)));
        // Not while the jump cooldown is above the frame delta.
        let spark = riding(Some((90_000, 3200)));
        let cooldown = |cooldown, delta| Now {
            cooldown,
            delta,
            ..spark
        };
        assert!(!jumps(&cooldown(2, 1)) && jumps(&cooldown(2, 2)));
        // Nor off a ride.
        assert!(!jumps(&Now {
            ride: None,
            ..spark
        }));

        // The jump off has no direction, and the other actions are the player's.
        let held = Now {
            actions: UP | LEFT | FIRE,
            ..spark
        };
        assert_eq!(Memory::default().actions(ZIPLINE_DODGE, &held), JUMP | FIRE);
        // A Jump that the update before had is no new press: it is up for one update,
        // with the directions as they are, and the jump off is in the next.
        let down = Now {
            actions: UP | JUMP,
            input: JUMP,
            ..spark
        };
        let mut memory = Memory::default();
        assert_eq!(memory.actions(ZIPLINE_DODGE, &down), UP);
        assert_eq!(memory, Memory::default());
        assert_eq!(
            memory.actions(ZIPLINE_DODGE, &Now { input: 0, ..down }),
            JUMP
        );
    }

    #[test]
    fn a_dodge_is_a_double_jump_without_a_direction() {
        // The player holds two directions and Fire, and then Jump too.
        let held = UP | LEFT | FIRE;
        let flight = |actions, vy, jump_state| Now {
            actions,
            ..dodging(vy, jump_state)
        };
        // He rises with Jump down up to the update whose gravity ends the rise, at one
        // tick an update and at two. Jump is up for that one, also where the player
        // holds it.
        let mut memory = kept(Dodge::Rise);
        assert_eq!(
            memory.actions(ZIPLINE_DODGE, &flight(held, -65, 1)),
            JUMP | FIRE
        );
        assert_eq!(
            memory.actions(ZIPLINE_DODGE, &flight(held | JUMP, -64, 1)),
            FIRE
        );
        assert_eq!(memory, kept(Dodge::Gap));
        let two = |vy| Now {
            delta: 2,
            ..flight(held, vy, 1)
        };
        assert_eq!(
            kept(Dodge::Rise).actions(ZIPLINE_DODGE, &two(-129)),
            JUMP | FIRE
        );
        assert_eq!(kept(Dodge::Rise).actions(ZIPLINE_DODGE, &two(-128)), FIRE);
        // It is down again in the next, which is the second jump.
        assert_eq!(
            memory.actions(ZIPLINE_DODGE, &flight(held, 0, 2)),
            JUMP | FIRE
        );
        assert_eq!(memory, kept(Dodge::Fall));
        // Then he falls without a direction, and Jump is the player's, in the jump state
        // that the second jump leaves with Jump down and with Jump up.
        assert_eq!(
            memory.actions(ZIPLINE_DODGE, &flight(held | JUMP, -1088, 5)),
            JUMP | FIRE
        );
        assert_eq!(memory.actions(ZIPLINE_DODGE, &flight(held, 500, 6)), FIRE);
        assert_eq!(memory, kept(Dodge::Fall));
        // A Buzz in the air whom no dodge has there is the player's.
        assert_eq!(
            Memory::default().actions(ZIPLINE_DODGE, &flight(held, -65, 1)),
            held
        );
    }

    #[test]
    fn a_dodge_ends_where_the_line_has_buzz_again_and_where_something_else_does() {
        let flight = Now {
            actions: UP | JUMP,
            ..dodging(500, 1)
        };
        // Each alone: the line has him again, he has landed, a hit has knocked him back,
        // his input is locked, a demo runs, he falls as fast as the game lets him, and a
        // jump state that the dodge has not.
        let mut ends = vec![
            Now {
                ride: riding(None).ride,
                ..flight
            },
            with(flight, |buzz| buzz.contact = 0x0101),
            Now {
                knocked_back: true,
                ..flight
            },
            with(flight, |buzz| buzz.flags = INPUT_LOCKED),
            Now {
                demo: true,
                ..flight
            },
            with(flight, |buzz| buzz.vy = 2048),
        ];
        ends.extend([0, 3, 4, 7].map(|state| with(flight, |buzz| buzz.jump_state = state)));
        for phase in [Dodge::Rise, Dodge::Gap, Dodge::Fall] {
            for end in &ends {
                let mut memory = kept(phase);
                assert_eq!(
                    memory.actions(ZIPLINE_DODGE, end),
                    UP | JUMP,
                    "{phase:?}: {end:?}"
                );
                assert_eq!(memory, Memory::default(), "{phase:?}: {end:?}");
            }
            // The other bits of his flags end nothing, a fall of a unit less does not,
            // and neither do the jump states of a dodge behind its rise.
            let other = with(flight, |buzz| (buzz.flags, buzz.vy) = (!INPUT_LOCKED, 2047));
            assert_ne!(
                kept(phase).actions(ZIPLINE_DODGE, &other),
                UP | JUMP,
                "{phase:?}"
            );
            for state in [2, 5, 6] {
                let mut memory = kept(phase);
                let now = with(flight, |buzz| buzz.jump_state = state);
                memory.actions(ZIPLINE_DODGE, &now);
                assert_eq!(
                    memory.dodge == Dodge::Ride,
                    phase == Dodge::Rise,
                    "{phase:?}"
                );
            }
        }
        // Off, it writes nothing.
        assert_eq!(kept(Dodge::Rise).actions(0, &flight), UP | JUMP);
        let spark = riding(Some((90_000, 3200)));
        assert_eq!(Memory::default().actions(0, &spark), 0);
        // On a ride an input lock and a demo keep it out too.
        let locked = with(spark, |buzz| buzz.flags = INPUT_LOCKED);
        let demo = Now {
            demo: true,
            ..spark
        };
        assert_eq!(Memory::default().actions(ZIPLINE_DODGE, &locked), 0);
        assert_eq!(Memory::default().actions(ZIPLINE_DODGE, &demo), 0);
    }

    #[test]
    fn the_two_macros_of_a_held_jump_stay_out_of_a_dodge() {
        // Buzz came onto the line in a jump with Jump held, and holds it still: the macro
        // of the distance keeps Jump out until the player lets go, and would take the
        // Jump of the jump off with it.
        let spark = Now {
            actions: JUMP,
            ..riding(Some((90_000, 3200)))
        };
        let spent = Memory {
            waiting: true,
            spent: true,
            ..Memory::default()
        };
        let (far, both) = (MAX_DISTANCE, MAX_DISTANCE | ZIPLINE_DODGE);
        let mut alone = spent;
        assert_eq!(alone.actions(far, &spark), 0);
        let mut memory = spent;
        assert_eq!(memory.actions(both, &spark), JUMP);
        // It waits no more: what it kept is gone.
        assert_eq!(memory, kept(Dodge::Rise));
        // Where the dodge writes nothing, it acts as without the dodge.
        let no_spark = Now {
            actions: JUMP,
            ..riding(None)
        };
        let mut memory = spent;
        assert_eq!(memory.actions(both, &no_spark), 0);
        assert_eq!(memory, spent);
    }

    #[test]
    fn no_number_of_the_dodge_overflows() {
        // Every corner of the numbers that the dodge reads, on a ride and in each phase
        // of a dodge.
        let (longs, shorts) = ([i32::MIN, -1, 1, i32::MAX], [i16::MIN, 0, 1, i16::MAX]);
        for (place, speed, part, at) in fours(longs) {
            for life in shorts {
                let buzz = Buzz {
                    x: at,
                    y: at,
                    z: at,
                    vy: speed,
                    jump_state: life,
                    ..Buzz::default()
                };
                let table =
                    particles(&[[place, place, place, speed, speed, speed, life.into(), 76]]);
                let direction = [part; 3].map(i32::to_le_bytes);
                let ride = Ride::read(&buzz, at, place, direction.as_flattened(), &table);
                for delta in [0, 1, u32::MAX] {
                    for phase in [Dodge::Ride, Dodge::Rise, Dodge::Gap, Dodge::Fall] {
                        let now = Now {
                            delta,
                            buzz,
                            cooldown: part,
                            ride: ride.filter(|_| phase == Dodge::Ride),
                            ..Now::default()
                        };
                        kept(phase).actions(ZIPLINE_DODGE, &now);
                    }
                }
            }
        }
    }

    /// Rows of traces of the spin, in each of which a script ran a reference
    /// implementation of the rule beside a game, between single updates, or played the
    /// input without a rule: what the hook would have found before an update, with the
    /// actors and the particles near Buzz, and the actions that the rule gives the
    /// update. The first line names the numbers of a row.
    const SPINS: &str = include_str!("../testdata/spin.csv");

    /// The traces of those rows, each with the updates in which the macro presses Spin,
    /// and those in which something would hurt Buzz and it presses nothing. The car of
    /// Andy's Neighborhood with Up held, at one tick an update, which touches Buzz again
    /// while a spin runs and no longer counts. The shots of `4_FATBLOKE` at that pace,
    /// and a buzzard, which flies, at two ticks. And in a trace without a rule, a
    /// `3_RATTLE` that touches Buzz in the air.
    const FIGHTS: [(&str, usize, usize); 4] = [
        ("car-1", 2, 17),
        ("shot-1", 2, 4),
        ("buzzard-2", 3, 0),
        ("air-1", 1, 12),
    ];

    /// The rows of a file of the spin, each with what its actors and particles say of it.
    /// An actor has its bodies at 16 times its place in the row, and plays the clip 0.
    fn fights(file: &'static str) -> Vec<Row> {
        let mut rows = rows(file);
        for row in &mut rows {
            let rest = Vec::from_iter(row.rest.iter().map(|number| *number as i32));
            let (actors, particles) = rest.split_at(17 * row.other("actors") as usize);
            let (actors, particles) = (actors.as_chunks::<17>().0, particles.as_chunks().0);
            let table = Vec::from_iter(actors.iter().zip(0..).map(|(numbers, place)| {
                let [flags, cooldown, x, y, z, yaw, vx, vy, vz, ..] = *numbers;
                actor([x, y, z, yaw, 0, flags, cooldown, 16 * place], [vx, vy, vz])
            }));
            let clip = |address: u32| {
                let [.., a, b, c, d, e, f, g, h] = actors.get(address as usize / 16)?;
                let body = [a, b, c, d, e, f, g, h].map(|number| (*number as i16).to_le_bytes());
                body.as_flattened().try_into().ok()
            };
            let particles = particles
                .iter()
                .map(|&[x, y, z, life, width, sheet, flags]| {
                    let (life, width, sheet) = (life as i16, width as i16, sheet as u8);
                    ([x, y, z], life, width, 0, sheet, flags as u16)
                });
            let particles = particle_table(&Vec::from_iter(particles));
            row.now.hurt = row.now.hurts(table.as_flattened(), &particles, clip);
        }
        rows
    }

    #[test]
    fn the_spin_writes_what_the_reference_rule_wrote() {
        let rows = fights(SPINS);
        assert_eq!(rows.len(), 211);
        let mut counts: Vec<(&str, usize, usize)> = Vec::new();
        replay(&rows, AUTO_SPIN, |row, memory| {
            // It keeps nothing.
            assert_eq!(*memory, Memory::default());
            if counts.last().map(|count| count.0) != Some(row.trace) {
                counts.push((row.trace, 0, 0));
            }
            let (_, pressed, stayed) = counts.last_mut().unwrap();
            *pressed += usize::from(row.written != row.now.actions);
            *stayed += usize::from(row.now.hurt && row.written == row.now.actions);
        });
        assert_eq!(counts, FIGHTS);
    }

    /// The first update of the first trace in which the macro presses: Buzz runs at the
    /// car with Up held, at one tick an update.
    fn threat() -> Now {
        let press = first_write(fights(SPINS));
        let found = (press.trace, press.now.actions, press.written);
        assert_eq!(found, ("car-1", UP, UP | SPIN));
        press.now
    }

    #[test]
    fn the_spin_is_pressed_where_a_press_starts_a_spin_and_something_would_hurt_buzz() {
        let threat = threat();
        let pressed = |now: &Now| match Memory::default().actions(AUTO_SPIN, now) {
            actions if actions == now.actions => false,
            actions => {
                assert_eq!(actions, now.actions | SPIN, "{now:?}");
                true
            }
        };
        assert!(pressed(&threat));
        // Each state alone in which it presses nothing: the player's Spin is down, or
        // was down in the update before, the input is locked, his health is negative,
        // he is off the floor, a held Spin charges or a charged spin runs, nothing would
        // hurt him, and a demo.
        let out = [
            Now {
                actions: UP | SPIN,
                ..threat
            },
            Now {
                input: SPIN,
                ..threat
            },
            with(threat, |buzz| buzz.flags = INPUT_LOCKED),
            with(threat, |buzz| buzz.health = -1),
            with(threat, |buzz| buzz.grounded = 0),
            Now {
                spin_charge: 1,
                ..threat
            },
            Now {
                spin_charge: -1,
                ..threat
            },
            Now {
                hurt: false,
                ..threat
            },
            Now {
                demo: true,
                ..threat
            },
        ];
        for now in &out {
            assert!(!pressed(now), "{now:?}");
        }
        // In the first seven no press of the macro starts a spin, so the agent reads no
        // table: also with the player's Spin down, where a press would change nothing.
        assert!(out[..7].iter().all(|now| !now.spins()) && out[7].spins());
        // And each bit of his action state but those of the floor and of the gun.
        for bit in 0..20 {
            let now = Now {
                action: 1 << bit,
                ..threat
            };
            assert_eq!(pressed(&now), [0, 7].contains(&bit), "{bit}");
        }
        // The update counts his invincibility timer and the spin timer down before its
        // tests: one that it brings to 0 keeps no press out, and one that runs on does.
        // A negative invincibility timer counts up, and a hit takes health.
        for (delta, invincible, spin_timer, press) in [
            (1, 1, 1, true),
            (1, 2, 0, false),
            (1, 0, 2, false),
            (2, 2, 2, true),
            (2, 3, 0, false),
            (2, 0, 3, false),
            (1, -90, 0, true),
        ] {
            let now = Now {
                delta,
                spin_timer,
                ..with(threat, |buzz| buzz.invincible = invincible)
            };
            assert_eq!(pressed(&now), press, "{delta} {invincible} {spin_timer}");
        }
        // The other bits of his flags and of the actions keep it not out, and neither
        // does a health of 0.
        let other = with(threat, |buzz| {
            (buzz.flags, buzz.health) = (!INPUT_LOCKED, 0)
        });
        let other = Now {
            actions: !SPIN,
            input: !SPIN,
            ..other
        };
        assert!(pressed(&other));
        // Off, it writes nothing.
        assert_eq!(Memory::default().actions(0, &threat), UP);
        // An actor whose body cannot be read is passed over, and the next one counts:
        // two actors whose touch hurts, around Buzz's chest, the first with no bodies.
        let robot = |bodies| actor([0, 0, 0, 0, 0, 0x0182, 0, bodies], [0; 3]);
        let body = [0, -CHEST as i16, 0, 0, 256, 256, 256, 0].map(i16::to_le_bytes);
        let clip = |address| body.as_flattened().try_into().ok().filter(|_| address != 0);
        let robots = [robot(0), robot(16)];
        assert!(Now::default().hurts(robots.as_flattened(), &[], clip));
        assert!(!Now::default().hurts(&robots[0], &[], clip));
    }

    #[test]
    fn no_number_of_the_spin_overflows() {
        // Every corner of the numbers that the spin reads, beside tables of any bytes.
        let (longs, random) = ([i32::MIN, -1, 1, i32::MAX], random());
        let mut tables = vec![0; ACTOR_TABLE + PARTICLE_TABLE];
        for (x, vx, y, vy) in fours(longs) {
            tables.fill_with(|| random(256) as u8);
            let (actors, particles) = tables.split_at(ACTOR_TABLE);
            for delta in [0, 1, u32::MAX] {
                let now = Now {
                    delta,
                    buzz: Buzz {
                        x,
                        y,
                        z: vy,
                        vx,
                        vy,
                        vz: x,
                        invincible: vy as i16,
                        grounded: 6,
                        ..Buzz::default()
                    },
                    spin_timer: vx,
                    ..Now::default()
                };
                now.spins();
                now.hurts(actors, particles, |address| Some([address as u8; BODY]));
            }
        }
    }

    /// Rows of a trace of the cancel, in which a script ran its rule beside a game,
    /// between single updates, in the form of the rows of the spin: what the hook would
    /// have found before an update, and the actions that the rule gives the update.
    const CANCELS: &str = include_str!("../testdata/cancel.csv");

    /// The update behind the press of that trace, a tap of Spin at one tick an update:
    /// Spin is still down, and the spin timer is as the press left it.
    fn spun() -> Now {
        let cancel = first_write(fights(CANCELS));
        let (now, written) = (cancel.now, cancel.written);
        assert_eq!(
            (cancel.trace, now.actions, written),
            ("tap-1", SPIN, SPIN | FIRE)
        );
        assert_eq!((now.input, now.spin_timer), (SPIN, 48));
        now
    }

    #[test]
    fn fire_is_pressed_anew_in_the_update_behind_a_press_that_started_a_spin() {
        let spun = spun();
        let written = |now: &Now| Memory::default().actions(SPIN_CANCEL, now);
        assert_eq!(written(&spun), SPIN | FIRE);
        // A Fire of the player's own in that update is that new press, and stays.
        let fires = Now {
            actions: SPIN | FIRE,
            ..spun
        };
        assert_eq!(written(&fires), SPIN | FIRE);
        // Where the update before had Fire, a press would be no new one: Fire is up,
        // whether the player holds it or not.
        for actions in [SPIN, SPIN | FIRE] {
            let fired = Now {
                actions,
                input: SPIN | FIRE,
                ..spun
            };
            assert_eq!(written(&fired), SPIN);
        }
        // Each state alone in which it writes nothing: a spin timer that is not the one
        // of a press, the input locked, and a demo. A Fire of the player's stays too.
        let out = [
            Now {
                spin_timer: 47,
                ..spun
            },
            Now {
                spin_timer: 49,
                ..spun
            },
            Now {
                spin_timer: 0,
                ..spun
            },
            with(spun, |buzz| buzz.flags = INPUT_LOCKED),
            Now { demo: true, ..spun },
        ];
        for now in &out {
            assert_eq!(written(now), SPIN, "{now:?}");
            let fired = Now {
                actions: FIRE,
                input: FIRE,
                ..*now
            };
            assert_eq!(written(&fired), FIRE, "{now:?}");
        }
        // Off, it writes nothing.
        assert_eq!(Memory::default().actions(0, &spun), SPIN);
        // Nothing else keeps it out: the other bits of his flags and of the gameplay
        // input, his action state, the spin charge, and a Buzz who is in the air.
        let other = with(spun, |buzz| {
            (buzz.flags, buzz.grounded) = (!INPUT_LOCKED, 0)
        });
        let other = Now {
            input: !FIRE,
            action: !0,
            spin_charge: 0,
            ..other
        };
        assert_eq!(written(&other), SPIN | FIRE);
    }

    /// Rows of a trace of the re-spin, in which a script ran its rule beside a game,
    /// between single updates, in the form of the rows of the spin.
    const RESPINS: &str = include_str!("../testdata/respin.csv");

    /// The update of the restart of that trace, at one tick an update: its count takes the
    /// spin timer from 21 to 20, and no button is down.
    fn ending() -> Now {
        let restart = first_write(fights(RESPINS));
        let (now, written) = (restart.now, restart.written);
        assert_eq!(
            (restart.trace, now.actions, written),
            ("chain-1", 0, FIRE | SPIN)
        );
        assert_eq!((now.delta, now.spin_timer), (1, 21));
        now
    }

    #[test]
    fn fire_and_spin_are_pressed_where_a_spin_would_count_no_more_or_spin_is_pressed() {
        let ending = ending();
        let restarts = |now: &Now| match Memory::default().actions(RE_SPIN, now) {
            actions if actions == now.actions => false,
            actions => {
                assert_eq!(actions, now.actions | FIRE | SPIN, "{now:?}");
                true
            }
        };
        assert!(restarts(&ending));
        // It is the update whose count takes the spin timer from above 20 to 20 or below.
        for (delta, spin_timer, restart) in [
            (1, 22, false),
            (1, 20, false),
            (2, 23, false),
            (2, 22, true),
            (2, 21, true),
            (2, 20, false),
            (3, 24, false),
            (3, 23, true),
            (3, 21, true),
            (u32::MAX, 21, true),
            (u32::MAX, i32::MAX, true),
            (u32::MAX, i32::MIN, false),
        ] {
            let now = Now {
                delta,
                spin_timer,
                ..ending
            };
            assert_eq!(restarts(&now), restart, "{delta} {spin_timer}");
        }
        // And with a press of the player's Spin, each update whose count leaves the spin
        // running: Fire goes in beside it.
        for (delta, spin_timer, restart) in [
            (1, 48, true),
            (1, 2, true),
            (1, 1, false),
            (1, 0, false),
            (2, 3, true),
            (2, 2, false),
        ] {
            let now = Now {
                actions: SPIN,
                delta,
                spin_timer,
                ..ending
            };
            assert_eq!(restarts(&now), restart, "{delta} {spin_timer}");
        }
        let pressed = Now {
            actions: SPIN,
            spin_timer: 30,
            ..ending
        };
        assert!(restarts(&pressed));
        for now in [ending, pressed] {
            // Each state alone in which it writes nothing: the player's Fire or visor
            // toggle is down, Fire or Spin was down in the update before, the input is
            // locked, Buzz is off the floor, and a demo.
            let out = [
                Now {
                    actions: now.actions | FIRE,
                    ..now
                },
                Now {
                    actions: now.actions | VISOR_TOGGLE,
                    ..now
                },
                Now { input: FIRE, ..now },
                Now { input: SPIN, ..now },
                with(now, |buzz| buzz.flags = INPUT_LOCKED),
                with(now, |buzz| buzz.grounded = 0),
                Now { demo: true, ..now },
            ];
            for now in &out {
                assert!(!restarts(now), "{now:?}");
            }
            // And each bit of his action state but those of the floor and of the gun.
            for bit in 0..20 {
                let now = Now {
                    action: 1 << bit,
                    ..now
                };
                assert_eq!(restarts(&now), [0, 7].contains(&bit), "{bit}");
            }
        }
        // The other bits of his flags, of the actions and of the gameplay input keep it
        // not out, nor does the spin charge.
        let other = Now {
            actions: !(FIRE | SPIN | VISOR_TOGGLE),
            input: !(FIRE | SPIN),
            spin_charge: 1,
            ..with(ending, |buzz| buzz.flags = !INPUT_LOCKED)
        };
        assert!(restarts(&other));
        // Off, it writes nothing.
        assert_eq!(Memory::default().actions(0, &ending), 0);
    }

    #[test]
    fn the_macros_of_a_spin_write_into_what_the_macro_of_the_pole_writes() {
        // The macro of the pole writes the actions anew, and what the three macros of a
        // spin press goes into what it writes: Buzz has landed from a round with Jump
        // held. The eight other macros are on beside the spin's, then the cancel too,
        // and then the re-spin.
        let landed = |on: u16, now: Now| {
            let landed = Now {
                actions: UP | JUMP,
                pole: on_the_pole().pole,
                ..with(now, |buzz| buzz.contact = 1)
            };
            let mut memory = Memory::default();
            memory.actions(on, &on_the_pole());
            memory.actions(on, &landed)
        };
        let spin = FOUR | WIGGLE | FAST_CLIMB | CIRCLE_JUMP | ZIPLINE_DODGE | AUTO_SPIN;
        assert_eq!(landed(spin, threat()), UP | SPIN);
        assert_eq!(landed(spin | SPIN_CANCEL, spun()), UP | FIRE);
        assert_eq!(
            landed(spin | SPIN_CANCEL | RE_SPIN, ending()),
            UP | FIRE | SPIN
        );
    }

    #[test]
    fn the_cancel_and_the_re_spin_write_what_their_rules_wrote() {
        for (file, on, count) in [(CANCELS, SPIN_CANCEL, 8), (RESPINS, RE_SPIN, 6)] {
            let rows = fights(file);
            assert_eq!(rows.len(), count);
            replay(&rows, on, |_, _| {});
        }
    }

    #[test]
    fn the_update_behind_a_restart_is_without_fire() {
        // The update behind the restart of the re-spin's trace finds the macro's Fire and
        // Spin in the gameplay input of the update before: the game takes a Fire for held.
        let behind = fights(RESPINS)[4].now;
        assert_eq!((behind.input, behind.spin_timer), (FIRE | SPIN, 48));
        let fires = Now {
            actions: UP | FIRE,
            ..behind
        };
        let mut memory = Memory::default();
        assert_eq!(memory.actions(RE_SPIN, &ending()), FIRE | SPIN);
        // What it keeps is a part of what a save state has: a copy goes on as the first.
        let saved = memory;
        for mut memory in [memory, saved] {
            // That one update is without the player's Fire, and with what else he holds.
            assert_eq!(memory.actions(RE_SPIN, &fires), UP);
            // A Fire that is still held is in the next, as a new press.
            assert_eq!(memory.actions(RE_SPIN, &fires), UP | FIRE);
        }
        // Fire and Spin of the update before that are not the macro's own are as they are.
        assert_eq!(Memory::default().actions(RE_SPIN, &fires), UP | FIRE);
        // So are those of a restart with the macro off and in a demo, which forget it.
        let demo = Now {
            demo: true,
            ..fires
        };
        for (on, now) in [(0, fires), (RE_SPIN, demo)] {
            let mut memory = saved;
            assert_eq!(memory.actions(on, &now), UP | FIRE);
            assert_eq!(memory, Memory::default());
        }
    }

    #[test]
    fn layouts_of_the_type_table() {
        let table = belt_data::type_table();
        let (short, long) = (Primitive::I16, Primitive::I32);
        let buzz = "Toy2::BuzzActor";
        let fields = [
            ("transform.pos.x", BUZZ_X, long),
            ("transform.pos.y", BUZZ_Y, long),
            ("transform.pos.z", BUZZ_Z, long),
            ("transform.angles.yaw", BUZZ_YAW, short),
            ("actorFlags", BUZZ_FLAGS, short),
            ("facingAngle", BUZZ_FACING, short),
            ("velX", BUZZ_VELOCITY_X, long),
            ("gravityVel", BUZZ_VELOCITY_Y, long),
            ("velForward", BUZZ_VELOCITY_Z, long),
            ("localForwardSpeed", BUZZ_ALONG, long),
            ("floorYPos", BUZZ_FLOOR_Y, long),
            ("jumpState", BUZZ_JUMP_STATE, short),
            ("collisionFlags", BUZZ_CONTACT, short),
            ("stunTimer", BUZZ_INVINCIBLE, short),
            ("health", BUZZ_HEALTH, short),
            ("supportGraceTimer", BUZZ_GROUNDED, short),
        ];
        for (path, offset, primitive) in fields {
            let expected = (offset, TypeRef::Primitive(primitive));
            assert_eq!(type_field(&table, buzz, path), expected, "{path}");
        }
        assert_eq!(table.types[buzz].size as usize, BUZZ);
        let camera = "Toy2::Camera::GameplayCameraState";
        let (_, orbit) = type_field(&table, camera, "orbitYaw");
        assert_eq!((orbit, ORBIT_YAW), (TypeRef::Primitive(short), 2));
        let particle = "Nu3D::Particles::ParticleInstance";
        let fields = [
            ("pos", 0, TypeRef::Named("Vector3I".into())),
            ("velX", PARTICLE_VELOCITY, TypeRef::Primitive(long)),
            ("velY", PARTICLE_VELOCITY + 4, TypeRef::Primitive(long)),
            ("velZ", PARTICLE_VELOCITY + 8, TypeRef::Primitive(long)),
            ("lifetime", PARTICLE_LIFETIME, TypeRef::Primitive(short)),
            ("typeId", PARTICLE_KIND, TypeRef::Primitive(Primitive::U8)),
        ];
        for (path, offset, ty) in fields {
            assert_eq!(type_field(&table, particle, path), (offset, ty), "{path}");
        }
        assert_eq!(table.types[particle].size as usize, PARTICLE);

        // The bits, by their names in the values files.
        let bits = [
            ("actions", "jump", u32::from(JUMP)),
            ("actions", "fire", FIRE.into()),
            ("actions", "up", UP.into()),
            ("actions", "right", RIGHT.into()),
            ("actions", "down", DOWN.into()),
            ("actions", "left", LEFT.into()),
            ("actions", "spin", SPIN.into()),
            ("actions", "visor_toggle", VISOR_TOGGLE.into()),
            ("gameplay-input", "fire", FIRE.into()),
            ("gameplay-input", "jump", JUMP.into()),
            ("gameplay-input", "spin", SPIN.into()),
            ("buzz-flags", "input_locked", INPUT_LOCKED.into()),
            ("buzz-flags", "in_fluid", IN_FLUID.into()),
            ("buzz-action", "charged_spin", CHARGED_SPIN),
            ("buzz-action", "cosmic_shield", COSMIC_SHIELD),
            ("buzz-action", "ledge_grab", LEDGE_GRAB),
            ("buzz-action", "zipline", ZIPLINE),
            ("buzz-action", "pole", POLE),
            ("buzz-action", "stomp", STOMP),
            ("buzz-action", "swing", SWING),
            ("buzz-action", "grappling_hook", GRAPPLING_HOOK),
            ("buzz-action", "hover_boots", HOVER_BOOTS),
            ("buzz-action", "visor_view", VISOR_VIEW),
            ("buzz-action", "sliding", SLIDING),
        ];
        for (set, name, bit) in bits {
            assert_eq!(mask(set, name), bit, "{name}");
        }
        // No pole takes Buzz with a bit of the 20 that the game's code tests, but for
        // these three.
        let takes = ["grounded", "pole", "firing"].map(|name| mask("buzz-action", name));
        assert_eq!(NO_POLE, 0x000F_FFFF & !takes.iter().sum::<u32>());
        // And a press of Spin starts no spin with one but for the first and the third.
        assert_eq!(NO_SPIN, NO_POLE | mask("buzz-action", "pole"));

        // The numbers of an update, as every executable has them.
        let globals = [
            ("InputManager::g_curButtonsPressed", ACTIONS),
            ("InputManager::g_directionInputState", GAMEPLAY_INPUT),
            ("Renderer::g_frameDelta", FRAME_DELTA),
            ("Toy2::Buzz::g_buzzActionState", ACTION_STATE),
            ("Toy2::Buzz::g_jumpStartY", JUMP_START),
            ("Toy2::Buzz::g_isJumpStartValid", JUMP_START_VALID),
            ("Toy2::g_demoMode", DEMO),
            ("Toy2::g_rocketBootsDuration", ROCKET_BOOTS),
            ("InputManager::g_directionalInputCount", STICK_COUNT),
            ("InputManager::g_analogInputX", STICK_AXIS),
            ("InputManager::g_analogInputY", STICK_AXIS),
            ("Toy2::Buzz::g_poleState", POLE_STATE),
            ("Toy2::Buzz::g_jumpOffCooldown", JUMP_COOLDOWN),
            ("Toy2::Buzz::g_poleRecordOffset", POLE_OFFSET),
            ("Toy2::Buzz::g_isKnockedBack", KNOCKED_BACK),
            ("Toy2::Buzz::g_ziplineState", ZIPLINE_STATE),
            ("Toy2::Buzz::g_ziplineProgress", ZIPLINE_DISTANCE),
            ("Toy2::Buzz::g_ziplineLength", ZIPLINE_LENGTH),
            ("Toy2::Buzz::g_ziplineDirection", ZIPLINE_DIRECTION),
            ("Nu3D::Particles::g_particleInstances", PARTICLE_TABLE),
        ];
        for symbols in belt_data::symbol_tables() {
            for (name, size) in globals {
                let ty = symbols.symbols[name].ty.as_ref().unwrap();
                assert_eq!(table.size_of(ty) as usize, size, "{name}");
            }
            let actor = symbols.symbols["Toy2::g_buzzActor"].ty.as_ref();
            assert_eq!(actor, Some(&TypeRef::Named(buzz.into())));
            let state = symbols.symbols["Toy2::Camera::g_gameplayCameraState"]
                .ty
                .as_ref();
            assert_eq!(state, Some(&TypeRef::Named(camera.into())));
        }
    }
}
