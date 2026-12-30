//! The jump from a hit, for a player who holds Jump down. The game starts a first jump from
//! Jump held down only while Buzz's jump state is none of a jump that is held: in such a
//! state Jump has to be up in an update that finds the floor contact, which makes the state
//! 0, and down in a later one while the grounded timer runs. So the feature lets go of Jump
//! in the one update after the hit, and the update after that has the jump.

/// The bit of Jump in the actions of an update, `InputManager::g_curButtonsPressed`.
const JUMP: u16 = 0x4000;

/// The actions of the update after a hit with Jump let go, or nothing where they stay as
/// they are: Jump is up already, or the game starts the jump from Jump held down in that
/// update by itself, which a release would put off by an update.
///
/// `state` is Buzz's jump state, `Toy2::BuzzActor.jumpState`: 1 during a first jump and 5
/// during a double jump while Jump has been down since its start, and 6 after a double
/// jump whose Jump was let go.
pub fn released(actions: u16, state: i16) -> Option<u16> {
    // As the game's own test before a first jump, `Toy2::Buzz::UpdateJumpAndGravity`.
    let held = state == 1 || state >= 4;
    (actions & JUMP != 0 && held).then_some(actions & !JUMP)
}

#[cfg(test)]
mod tests {
    use super::super::tests::mask;
    use super::*;

    #[test]
    fn jump_is_let_go_where_the_game_starts_nothing_from_it() {
        // The bit of Jump has its name in the values files.
        assert_eq!(mask("actions", "jump"), u32::from(JUMP));
        let (up, fire) = (0x0010, 0x8000);
        // A first jump and a double jump that are held, and a double jump that was let go.
        for state in [1, 4, 5, 6, i16::MAX] {
            assert_eq!(released(up | JUMP, state), Some(up), "{state}");
            assert_eq!(released(JUMP | fire, state), Some(fire), "{state}");
            // Jump is up: nothing is written.
            assert_eq!(released(up | fire, state), None, "{state}");
            assert_eq!(released(0, state), None, "{state}");
        }
        // The game starts the jump from Jump held down by itself.
        for state in [0, 2, 3, -1, i16::MIN] {
            assert_eq!(released(up | JUMP, state), None, "{state}");
        }
    }
}
