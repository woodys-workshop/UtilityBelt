//! The logic of the agent's feature modules: what a feature decides from the bytes and the
//! numbers that the agent reads in the game. Nothing here calls the system or holds an
//! address, so the tests run on the host, and the agent keeps the handlers and the reads.
//!
//! A panic in the agent ends the game. So outside the tests nothing here indexes, unwraps
//! or panics, a length from the game's data is held against a bound before it is used, and
//! a buffer grows with `try_reserve`.
#![cfg_attr(
    not(test),
    deny(
        clippy::indexing_slicing,
        clippy::unwrap_used,
        clippy::expect_used,
        clippy::panic
    )
)]

pub mod collision_view;
pub mod macros;
pub mod random;
pub mod shadow_boxes;
