//! The shadow boxes: what the agent needs of the game to mark them in the game's picture,
//! by the names of the tables. The cheat `shadow-boxes` of `cheats.rs` sends the request.

use std::ops::RangeInclusive;

use belt_protocol::{Collision, ShadowBoxes};

use crate::model::Model;

/// A call in the game's code that the agent redirects: the function that holds the call
/// instruction, the offset of the instruction there, and the function that it goes to.
pub type Call = (&'static str, u32, &'static str);
/// A call as a place of the game's code: the function, the offset into it, and the game's
/// own bytes there, which are `E8` and the distance from the next instruction to the
/// function that the call goes to.
pub type Own = (&'static str, u32, [u8; 5]);

/// The clearance of the shadow boxes without a number, and the numbers of its slider, in
/// units. A number that is typed or given to the command can be any that the request holds.
pub const CLEARANCE: u32 = 3300;
pub const CLEARANCES: RangeInclusive<u32> = 0..=10_000;

/// The calls of the shadow boxes: where a frame's drawing flushes its 3D queues, and in
/// Buzz's collision the four sweeps of a corner, the sweep of the wall segments, the
/// substep of his body, and his footing.
pub const CALLS: [Call; 8] = [
    ("Toy2::RenderGame", 0x979, "Renderer::FlushRenderQueues"),
    (SWEEP_TRIANGLE, 0x56E, SWEEP_VERTEX),
    (SWEEP_TRIANGLE, 0x62E, SWEEP_VERTEX),
    (SWEEP_TRIANGLE, 0x6E7, SWEEP_VERTEX),
    (SWEEP_TRIANGLE, 0x77B, SWEEP_VERTEX),
    (RESOLVE_SUBSTEP, 0x6B7, "Toy2::Collision::SweepWallSegments"),
    ("Toy2::Buzz::ResolveCollisions", 0x1118, RESOLVE_SUBSTEP),
    (
        "Toy2::Buzz::HandleGameplay",
        0x85E,
        "Toy2::Buzz::ResolveFooting",
    ),
];
const SWEEP_TRIANGLE: &str = "Toy2::Collision::SweepTriangle";
const SWEEP_VERTEX: &str = "Toy2::Collision::SweepVertex";
const RESOLVE_SUBSTEP: &str = "Toy2::Collision::ResolveSubstep";

/// The address of a call instruction and of the function that it goes to, or the name that
/// the game's build lacks.
pub fn resolve(model: &Model, &(holder, offset, function): &Call) -> Result<(u32, u32), String> {
    Ok((model.address(holder)? + offset, model.address(function)?))
}

/// The addresses of some calls, each as `resolve` has it, or the name that the game's build
/// lacks.
pub fn resolved<const N: usize>(
    model: &Model,
    calls: &[Call; N],
) -> Result<[(u32, u32); N], String> {
    let mut addresses = [(0, 0); N];
    for (addresses, call) in addresses.iter_mut().zip(calls) {
        *addresses = resolve(model, call)?;
    }
    Ok(addresses)
}

/// The calls as places of the game's code, or the name that the game's build lacks. A
/// cheat tests them before the agent redirects the calls, as it tests the places that it
/// patches.
pub fn own(model: &Model, calls: &[Call]) -> Result<Vec<Own>, String> {
    let place = |call: &Call| {
        let (address, function) = resolve(model, call)?;
        let [a, b, c, d] = function.wrapping_sub(address + 5).to_le_bytes();
        Ok((call.0, call.1, [0xE8, a, b, c, d]))
    };
    calls.iter().map(place).collect()
}

/// Where the game has the collision of its level, for the requests of both features, or
/// the name that the game's build lacks.
pub fn collision(model: &Model) -> Result<Collision, String> {
    Ok(Collision {
        meshes: model.address("Toy2::Collision::g_collisionMeshInstances")?,
        platforms: model.address("Toy2::Platform::g_platformDescriptors")?,
        level_file: model.address("SoftwareRenderer::g_levelFileIndex")?,
        level_data: model.address("Toy2::Levels::g_levelDataBase")?,
        level_data_end: model.address("Toy2::Collision::g_collisionCache")?,
        wall_lists: model.address("Toy2::Collision::g_terrainListHeads[1]")?,
        // With its length, which the type table has.
        arena: model.range("Toy2::Levels::g_levelDataHeapBase")?,
        transition: model.address("Toy2::g_levelTransition")?,
        transition_timer: model.address("Toy2::g_levelTransitionTimer")?,
    })
}

/// The request that marks the shadow boxes with a clearance, without the corners that Buzz
/// cannot use for `hide`, and with Jump let go after a hit for `buffer_jump`, or the name
/// that the game's build lacks.
pub fn request(
    model: &Model,
    clearance: u32,
    hide: bool,
    buffer_jump: bool,
) -> Result<ShadowBoxes, String> {
    Ok(ShadowBoxes {
        clearance,
        hide,
        buffer_jump,
        calls: resolved(model, &CALLS)?,
        queue_segment: model.address("Renderer::Sprite::QueueSegment")?,
        // The test of the level's geometry, on the planes of the picture. That of an actor
        // is the same code, on planes of a 4:3 view where ToyStory2Fix keeps them so.
        test_sphere: model.address("Nu3D::Frustum::TestSphereAllPlanesAlt")?,
        rotation: model.address("Nu3D::Math::EulerToRotationMatrix")?,
        collision: collision(model)?,
        free_sprites: model.address("Renderer::g_spriteBufferCount")?,
        paused: model.address("Toy2::g_isPaused")?,
        frame_delta: model.address("Renderer::g_frameDelta")?,
        buzz_position: model.address("Toy2::g_buzzActor.transform.pos")?,
        floor_contact: model.address("Toy2::g_buzzActor.collisionFlags")?,
        collision_state: model.address("Toy2::Collision::g_buzzCollisionStates[0]")?,
        actions: model.address("InputManager::g_curButtonsPressed")?,
        jump_state: model.address("Toy2::g_buzzActor.jumpState")?,
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::model::tests::us;

    /// Where the US executable has the collision of its level.
    pub const COLLISION: Collision = Collision {
        meshes: 0x0072_95A8,
        platforms: 0x0072_8720,
        level_file: 0x00A4_CC74,
        level_data: 0x0054_DE98,
        level_data_end: 0x0072_871C,
        wall_lists: 0x0072_90F4,
        arena: (0x005D_2BE8, 0x0013_1000),
        transition: 0x0052_B7DC,
        transition_timer: 0x0052_F2DC,
    };

    /// The addresses that the names have in the US executable.
    #[test]
    fn the_request_of_the_us_executable() {
        let model = us();
        let (vertex, substep) = (0x0048_1D00, 0x0048_2A00);
        let request = ShadowBoxes {
            clearance: 2000,
            hide: true,
            buffer_jump: true,
            calls: [
                (0x0044_18E9, 0x004B_6A50),
                (0x0048_251E, vertex),
                (0x0048_25DE, vertex),
                (0x0048_2697, vertex),
                (0x0048_272B, vertex),
                (0x0048_30B7, 0x0048_0660),
                (0x0048_5498, substep),
                (0x0043_6A7E, 0x0043_4550),
            ],
            queue_segment: 0x0049_D2D0,
            test_sphere: 0x004B_A270,
            rotation: 0x0045_0C70,
            collision: COLLISION,
            free_sprites: 0x0050_8700,
            paused: 0x0052_B818,
            frame_delta: 0x0052_F2D4,
            buzz_position: 0x0052_F300,
            floor_contact: 0x0052_F38E,
            collision_state: 0x0072_9178,
            actions: 0x0088_279C,
            jump_state: 0x0052_F38C,
        };
        assert_eq!(super::request(&model, 2000, true, true), Ok(request));
        // The game's own bytes of the draw call and of the call of Buzz's footing, which
        // goes backward.
        let own = own(&model, &CALLS).unwrap();
        let draw = ("Toy2::RenderGame", 0x979, [0xE8, 0x62, 0x51, 0x07, 0x00]);
        let footing = (
            "Toy2::Buzz::HandleGameplay",
            0x85E,
            [0xE8, 0xCD, 0xDA, 0xFF, 0xFF],
        );
        assert_eq!((own[0], own[7]), (draw, footing));
    }
}
