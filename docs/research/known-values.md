# Known values

The [values files](../../data/values/) describe what the game keeps in memory, when a value is meaningful, and what can go wrong if it is changed. Look up `Toy2::g_buzzActor.transform.pos.y`, for example, in [player.json](../../data/values/player.json): the group entry gives the label **Position Y**, its unit and its note. The regional symbol table locates the actor, and the type table supplies the field offsets. The values files contain neither addresses nor offsets.

`cargo xtask values` reports the number of entries and groups, how many entries are marked `seen`, and the values that lack their symbol in each executable. One entry can describe an entire array, such as the 64 actors. Field and global annotations supply notes, units, enums, flag sets or hazards wherever that field is shown. The [common list](../../data/values/common.json) selects group entries and adds computed readouts. A value missing from one build has no assumed US address.

## Reading the evidence

`seen` means a run confirmed the value's description, or another PC tool independently reads the same place with the same meaning. A `?` marks an unconfirmed interpretation. A valid type and an address that resolves tell you where to read; neither proves the label. `Toy2::g_buzzActor.velForward`, for example, is velocity along **world Z**, and `inhibitMovementTimer` in the same actor is the **Cosmic Shield timer**.

Flags have a separate [evidence model](../../crates/belt-data/src/values.rs). Each set accounts for every bit of its width once. A name can denote one bit or a packed number, such as the control scheme in the low six bits of `cameraType`.

| Evidence for a name | What counts |
| --- | --- |
| `effect` | A run measured a change in something other than the flag against a control that differed in the flag. |
| `rule` | The bit followed the state or key that produces it. This counts as observed for recomputed or input bits. Seeing a stored bit turn on does not establish its effect. |
| `bytes` | The interpretation comes from original instructions. A note can identify a known writer even if no reader was found. |
| `source` | The interpretation rests on decompiled source; no measured effect confirms it. |

An unnamed bit is `unmasked` (a whole-value copy or file can carry it; no separate use was found), `unused` (no game writer can set it) or `unknown`. Findings from instructions (`bytes`, `unmasked`, `unused`) hold in all 14 executables. Observed findings (`effect`, `rule`) come from the US and UK games.

## Selected findings

| Area | What establishes the interpretation |
| --- | --- |
| [Player](../../data/values/player.json) | `g_buzzActionState` is rebuilt each update. Its `zipline` bit matches the state at the **start** of the update, not the state after it. `instant_death` is set on fatal falls, but setting it alone does not cause death. No reader is known, so its status is `bytes`. |
| [Input](../../data/values/input.json) | The held action mask is distinct from the gameplay input Buzz reads. Pressing Jump is `0x4000` in the default scheme. The gameplay mask remaps Fire, Jump and Spin by the control scheme and ordinarily drops Cancel. A fresh Menu press compares the current and previous action masks; those continue to be sampled in the game's pause. |
| [Actors](../../data/values/actors.json) | `active` (`0x0002`) identifies actors in the update list. `visible` (`0x0001`) records the culling result and can retain its last value on an inactive actor. The visible-actor count therefore requires **both** bits. `touchable` controls body contact but clearing it does not stop the laser from hitting the actor. |
| [World](../../data/values/world.json) | `ParticleInstance.collisionFlags` is a signed response code. At particle expiry, 0 produces nothing, a positive code selects a burst, and a negative code produces one particle of that kind (-27 gives kind 27). `g_groundContactMeshIdx` is shared query output: the last sector lookup usually leaves the mesh around the camera there. Read the mesh field of Buzz's contact surface for his floor. |
| [Camera and game](../../data/values/game.json) | The pause menu's Active Camera option changes `cameraType` bit `0x40`: the camera keys then turn Buzz and the camera follows. `0x80` allows the vibration total to accumulate. The camera's probe word describes the last update in which Buzz moved with the visor closed. |
| [Renderer](../../data/values/render.json) | Render bits `0x4` and `0x800` turn depth testing and depth writes **off**. A flag in every queued mesh need not affect every draw: the game sends state changes relative to a cache. A pixel change alone cannot tell which flag reached the device. |
| [Levels](../../data/values/levels.json) | Tarmac Trouble's light puzzle uses a nibble for the bottom row and the next nibble for the target. From low to high, the bits in each are red, yellow, green and blue. The helicopter descends while the two rows match and stays put while they differ. Changing the stored pattern need not redraw a lamp until the level next updates its model. |

For a new interpretation, follow the value through its writer **and its reader**, including copies, pointers and whole-word comparisons. For a stored flag or loaded data, choose a visible or numeric outcome and compare identical one-tick steps with and without the bit. For an input or recomputed flag, vary its cause and sample on the side of the update where its consumer reads it. A frozen word is reapplied at the update boundary; scripts can still set and consume a bit within the same update.

## Write hazards

The catalogue marks fields and globals that are unsafe to edit with a `hazard`. The Values panels do not offer ordinary edits or freezes for them, `set` refuses them, and custom hotkey actions exclude them. A hazard applies to the **whole field**, including its individual flag checkboxes. Even for an editable field, changing one checkbox writes the whole integer and requires a hold or a freeze so a stale read cannot overwrite other bits. The struct inspector and raw memory commands allow lower-level edits.

- **A legal type can contain an invalid value.** The frame delta is also a divisor in Buzz's update. A zero delta makes the game divide by zero; the recording reader rejects it. The random cursor is a pointer ([random source](game-internals.md#random-source)). The two RNG readouts edit it as a bounded **table position** (0-1500), rather than accepting an arbitrary pointer. A freeze restarts the sequence each update; the game can still take different random bytes within that update.
- **A timer can depend on a separate object.** The Rocket Boots timer and the associated pickup belong to the same game state. Treating the timer as an independent powerup switch skips the pickup's initialization. Counts, indexes and state-machine values can have similar dependencies; the hazard notes distinguish observed effects from conclusions based on source or instructions.
- **Contact flags are coupled to collision data.** Buzz's floor contact depends on the surface and moving platform under his feet. A position edit does not update all of that state. Position remains editable and carries a caution.
- **Undoing a bit need not undo its effect.** Setting `texture_half_blend` in the extra render flags changes the renderer's cached device state. Textures stay absent after the bit is cleared, until the cache is corrected or a level loads.

The DxWrapper ASI loader can replace a faulting game instruction with NOPs and continue. A game that keeps moving is therefore not evidence that a write succeeded cleanly: discard observations after a reported game fault and repeat in a fresh process. See [Game internals](game-internals.md) for timing and units.
