//! The dot: a small green square near the top left corner of the game's picture, which the
//! game draws while a client that asked for it is connected. The window asks when it
//! connects, and the command `dot` asks for its connection.

use belt_protocol::Request;

use crate::model::Model;

/// The game's function that queues a 2D sprite. The game draws the queue over every frame:
/// its HUD is made of such sprites.
const QUEUE: &str = "Renderer::Sprite::Queue2DSprite";
/// Texture coordinates, which the function takes by their address and a sprite without a
/// texture does not use: those of an arrow of the game's level select.
const UV: &str = "Toy2::LevelSelect::g_arrowUVs";
/// The dot's distance from the left edge and its width as shares of the picture's width,
/// and its distance from the top edge and its height as shares of the picture's height:
/// 8 pixels each in a picture of 960 by 540, and a square wherever the picture is 16:9.
const ACROSS: f32 = 1.0 / 120.0;
const DOWN: f32 = 1.0 / 67.5;
/// Opaque green: alpha, red, green and blue.
const GREEN: u32 = 0xFF00_FF00;
/// The render flags of the game's own sprites without a texture, such as the bars of a
/// cutscene: two-sided, alpha blended, no depth write.
const FLAGS: u32 = 0xC40;

/// The request that shows the dot, or the name that the game's build lacks.
pub fn request(model: &Model) -> Result<Request, String> {
    let (function, uv) = (model.address(QUEUE)?, model.address(UV)?);
    let (across, down) = (ACROSS.to_bits(), DOWN.to_bits());
    // Left, top, width, height, the coordinates of two corners in the texture, no texture,
    // the colour, the render flags.
    let arguments = [across, down, across, down, uv, uv, 0, GREEN, FLAGS];
    Ok(Request::Dot {
        function,
        arguments,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The symbol table of every executable has the names of the dot.
    #[test]
    fn dot_of_every_executable() {
        for table in belt_data::symbol_tables() {
            let label = &table.build.label;
            let request = request(&Model::new(&table.symbols));
            assert!(request.is_ok(), "{label}: {request:?}");
        }
    }
}
