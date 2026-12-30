//! The dot: a call into the game before every update, for as long as the client that asked
//! for it is connected. The app names a function that makes the game draw a mark over its
//! picture.

use std::mem;

use crate::code;

/// A cdecl function of the game. The caller removes the arguments, so a function that takes
/// fewer of them ignores the rest.
type Function = extern "C" fn(u32, u32, u32, u32, u32, u32, u32, u32, u32);

/// The call that a client has asked for.
pub struct Dot {
    function: u32,
    arguments: [u32; 9],
}

impl Dot {
    /// The call of a `Dot` request.
    pub fn new(function: u32, arguments: [u32; 9]) -> Result<Self, String> {
        code::called(&[function])?;
        Ok(Self {
            function,
            arguments,
        })
    }

    /// Makes the call. Runs on the game thread before an update.
    pub fn draw(&self) {
        let a = self.arguments;
        // SAFETY: the app sent this address as that of a cdecl function of the game that
        // takes these arguments, at most nine of four bytes, returns no float and may run
        // between two updates.
        let function: Function = unsafe { mem::transmute(self.function as usize) };
        function(a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8]);
    }
}
