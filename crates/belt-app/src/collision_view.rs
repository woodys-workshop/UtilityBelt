//! The collision view: what the agent needs of the game to draw it in the game's picture,
//! by the names of the tables. The toggles `collision-level`, `collision-actors`,
//! `collision-buzz`, `collision-pickups`, `collision-particles`, `collision-scenery` and
//! `collision-view` of `cheats.rs` send the request.

use belt_features::collision_view::hazards::{TESTS, Test};
use belt_protocol::{CollisionView, Part};

use crate::model::Model;
use crate::shadow_boxes::{Call, collision, resolved};

/// The calls of the collision view in a frame's drawing: the walk of the level's scene,
/// the queueing of the actors, the queueing of a coin's sprite, the drawing of the 2D
/// sprites, the two with which the walk queues a part of the scene, and the two that
/// queue the sprite of a particle, of one that faces the camera and of one that lies
/// flat.
const CALLS: [Call; 8] = [
    (RENDER_GAME, 0x30B, "Nu3D::Scene::RenderWorldGeometry"),
    (RENDER_GAME, 0x315, "Nu3D::Scene::RenderActors"),
    (RENDER_GAME, 0x5D1, QUEUE_SPRITE),
    (RENDER_GAME, 0x985, "Renderer::Sprite::DrawQueuedSprite"),
    (
        "Nu3D::Area::RenderBucketThroughPortals",
        0x1E7,
        RENDER_PRIMITIVE,
    ),
    ("Nu3D::Scene::RenderCellsInRadius", 0x187, RENDER_PRIMITIVE),
    (DRAW_PARTICLES, 0x239, QUEUE_SPRITE),
    (
        DRAW_PARTICLES,
        0x1EE,
        "Renderer::Sprite::QueueGroundAlignedSprite",
    ),
];
const RENDER_GAME: &str = "Toy2::RenderGame";
const RENDER_PRIMITIVE: &str = "Renderer::RenderPrimitive";
const QUEUE_SPRITE: &str = "Renderer::Sprite::QueueQuadSprite";
const DRAW_PARTICLES: &str = "Renderer::Particles::DrawParticles";

/// Where the game's code loads its pointer to the record of the level's swings: the
/// function, and where its instruction has the address of the pointer. The pointer is an
/// entry of `Toy2::Levels::g_recordData`, which the symbols of ten executables lack,
/// because it is longer there. The next two entries are the pointers to the records of
/// the poles and of the ziplines.
const SWINGS: (&str, u32) = ("Toy2::Buzz::HandleSwing", 5);

/// The same for the record of the poles, which the macros name.
pub const POLES: (&str, u32) = ("Toy2::Buzz::HandlePoleClimb", 1);

/// The scenery: the calls of the game's distance test behind which the game hurts or
/// pushes Buzz, in the update, each by the name that the crate `belt-features` has for
/// it, in the order of the request. Each tests Buzz's position against a place, and the
/// agent draws the sphere of the test, or for the beam of the buggy boss the slice of it
/// in which the beam hurts.
fn tests() -> [Call; TESTS.len()] {
    TESTS.map(|test| match test {
        Test::Train => ("Toy2::AlsPenthouse::UpdateTrain", 0x1C, WITHIN),
        Test::Cannon => ("Toy2::AlsPenthouse::UpdateCannon", 0x54, WITHIN),
        Test::Sparks => ("Toy2::AndysHouse::Interactions", 0x66C, WITHIN),
        Test::Laser => ("Toy2::AlsSpaceLand::FireLaser", 0x2B8, WITHIN),
        Test::FirstWheel => (WHEELS, 0x21F, WITHIN),
        Test::SecondWheel => (WHEELS, 0x2A9, WITHIN),
        Test::ThirdWheel => (WHEELS, 0x329, WITHIN),
        // The symbols have the code of Slime Time under the name of Bombs Away.
        Test::SlimeBoss => ("Toy2::BombsAway::Interactions", 0x220, WITHIN),
        Test::BarnPoint => (ENCOUNTER, 0x2F8, WITHIN),
        Test::BarnBeam => (ENCOUNTER, 0xEFE, WITHIN),
        Test::PodBeam => ("Toy2::CreatureBehaviour::ZPod", 0x271, WITHIN),
        Test::BuggyBeam => ("Toy2::CreatureBehaviour::BBuggy", 0x1C2, WITHIN),
    })
}
const WITHIN: &str = "Nu3D::Math::IsWithinDistance";
const WHEELS: &str = "Toy2::TarmacTrouble::UpdatePlane";
const ENCOUNTER: &str = "Toy2::BarnEncounter::Interactions";

/// The 20 calls that the agent redirects while a part of the view is on: those of a
/// frame's drawing, and behind them the tests of the scenery.
pub fn calls() -> Vec<Call> {
    [CALLS.as_slice(), &tests()].concat()
}

/// A view: its parts, which are the level, the actors, Buzz, the pickups, the particles
/// and the scenery. The level is off or in the place of its picture.
pub type View = [Part; 6];

/// A part that is on or off: it draws over the game's own picture of its things, or with
/// `hide` in the place of that picture.
pub fn part(on: bool, hide: bool) -> Part {
    match (on, hide) {
        (false, _) => Part::Off,
        (true, false) => Part::Over,
        (true, true) => Part::InPlace,
    }
}

/// The request that draws a view, or the name that the game's build lacks.
pub fn request(model: &Model, parts: View) -> Result<CollisionView, String> {
    Ok(CollisionView {
        parts,
        calls: resolved(model, &CALLS)?,
        clear: model.address("Renderer::ClearScreen")?,
        fog: model.address("Renderer::SetFogEnable")?,
        draw: model.address("DrawingDevice::DrawPrimitive")?,
        world_transform: model.address("DrawingDevice::SetWorldTransform")?,
        render_state: model.address("Renderer::InitRenderState")?,
        bind_texture: model.address("Renderer::BindTexture")?,
        rotation: model.address("Nu3D::Math::EulerToRotationMatrix")?,
        software: model.address("Renderer::g_isSoftwareRendering")?,
        camera: model.address("Nu3D::Camera::g_cameraWorldPos")?,
        collision: collision(model)?,
        swings: model.address(SWINGS.0)? + SWINGS.1,
        actor_table: model.address("Toy2::g_levelActors")?,
        buzz_actor: model.address("Toy2::g_buzzActor")?,
        pickup_table: model.address("Toy2::Collectables::g_pickupTable")?,
        scene: model.address("NGNLoader::g_ngnImage")?,
        particle_table: model.address("Nu3D::Particles::g_particleInstances")?,
        spin_timer: model.address("Toy2::Buzz::g_spinTimer")?,
        spin_charge: model.address("Toy2::Buzz::g_spinCharge")?,
        stomp_timer: model.address("Toy2::Buzz::g_groundSlamTicker")?,
        tests: resolved(model, &tests())?.map(|(call, _)| call),
        within: model.address(WITHIN)?,
        destroyed: model.address("Toy2::AlsPenthouse::g_cannonFlags")?,
        water: model.address("Toy2::AlsPenthouse::g_waterLevel")?,
        fans: [
            model.address("Toy2::ElevatorHop::g_bossFanSpeed")?,
            model.address("Toy2::ElevatorHop::g_activeFlags")?,
            model.address("Toy2::ElevatorHop::g_fanSpeed")?,
            model.address("Toy2::AirportInfiltration::g_fanSpeed")?,
            model.address("Toy2::Levels::g_datContents[4].visibility")?,
            model.address("Toy2::g_curSectorCopy2")?,
        ],
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::tests::us;
    use crate::shadow_boxes::own;
    use crate::shadow_boxes::tests::COLLISION;

    /// The request with the addresses of the US executable, and the game's own bytes
    /// of its eight calls of a frame.
    #[test]
    fn the_request_of_the_us_executable() {
        let model = us();
        let parts = [
            Part::InPlace,
            Part::Off,
            Part::InPlace,
            Part::Over,
            Part::InPlace,
            Part::Over,
        ];
        let request = CollisionView {
            parts,
            calls: [
                (0x0044_127B, 0x004C_DDD0),
                (0x0044_1285, 0x004C_DC20),
                (0x0044_1541, 0x004B_8E60),
                (0x0044_18F5, 0x004B_8460),
                (0x004B_C647, 0x004B_8490),
                (0x004B_C8A7, 0x004B_8490),
                (0x0044_5BB9, 0x004B_8E60),
                (0x0044_5B6E, 0x004B_8A30),
            ],
            clear: 0x004B_2C80,
            fog: 0x004B_2D20,
            draw: 0x004A_C2A0,
            world_transform: 0x004A_BFD0,
            render_state: 0x004B_6850,
            bind_texture: 0x004C_2870,
            rotation: 0x0045_0C70,
            software: 0x0088_4484,
            camera: 0x00E4_D980,
            collision: COLLISION,
            swings: 0x0043_5105,
            actor_table: 0x0052_C840,
            buzz_actor: 0x0052_F300,
            pickup_table: 0x0055_46B8,
            scene: 0x00B6_2410,
            particle_table: 0x0052_9E58,
            spin_timer: 0x0053_C650,
            spin_charge: 0x0053_C83C,
            stomp_timer: 0x0053_C64C,
            tests: [
                0x0042_8E8C,
                0x0042_9604,
                0x0041_7CEC,
                0x0042_2FD8,
                0x0042_DECF,
                0x0042_DF59,
                0x0042_DFD9,
                0x0041_AC30,
                0x0042_4788,
                0x0042_538E,
                0x0040_6891,
                0x0042_2822,
            ],
            within: 0x0049_F400,
            destroyed: 0x0052_FD48,
            water: 0x0052_FDFC,
            fans: [
                0x0052_FC34,
                0x0052_FC14,
                0x0052_FC38,
                0x0052_FF18,
                0x0054_DA10,
                0x005D_2A8C,
            ],
        };
        assert_eq!(super::request(&model, parts), Ok(request));
        // The game's own bytes of the eight calls.
        let own = own(&model, &CALLS).unwrap();
        let (portals, cells, particles) = (CALLS[4].0, CALLS[5].0, CALLS[6].0);
        let bytes = [
            (RENDER_GAME, 0x30B, [0xE8, 0x50, 0xCB, 0x08, 0x00]),
            (RENDER_GAME, 0x315, [0xE8, 0x96, 0xC9, 0x08, 0x00]),
            (RENDER_GAME, 0x5D1, [0xE8, 0x1A, 0x79, 0x07, 0x00]),
            (RENDER_GAME, 0x985, [0xE8, 0x66, 0x6B, 0x07, 0x00]),
            (portals, 0x1E7, [0xE8, 0x44, 0xBE, 0xFF, 0xFF]),
            (cells, 0x187, [0xE8, 0xE4, 0xBB, 0xFF, 0xFF]),
            (particles, 0x239, [0xE8, 0xA2, 0x32, 0x07, 0x00]),
            (particles, 0x1EE, [0xE8, 0xBD, 0x2E, 0x07, 0x00]),
        ];
        assert_eq!(own, bytes);
    }

    /// The game's own bytes of the first two calls of the distance test in the US
    /// executable.
    #[test]
    fn the_tests_of_buzz_s_position() {
        let tests = tests();
        let own = own(&us(), &tests).unwrap();
        assert_eq!(own[0], (tests[0].0, 0x1C, [0xE8, 0x6F, 0x65, 0x07, 0x00]));
        assert_eq!(own[1], (tests[1].0, 0x54, [0xE8, 0xF7, 0x5D, 0x07, 0x00]));
    }
}
