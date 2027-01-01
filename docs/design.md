# UtilityBelt design

UtilityBelt has two processes. The ASI loader loads `UtilityBelt.asi` into the 32-bit Toy Story 2 game. A separate app identifies the executable, resolves game data by name, and sends requests to the agent over loopback TCP. Most tools, including the live map and value editor, use the agent's generic memory requests. Add game-specific logic to the agent only when it needs to run at a particular point in the game.

## Crate boundaries

| Crate | Responsibility |
| --- | --- |
| `belt-app` | Window and CLI, game model, tools and recording files. `link.rs` provides live TCP and read-only dump access. The window batches the tools' memory reads; panels draw from the previous reply. Work that must continue with a hidden panel or window runs through the shell's actions and frame logic. `rng.rs` and `rng/` hold the app's side of the [random log](#random-log). |
| `belt-agent` | The ASI: serves one client, copies memory, controls updates and runs game-thread handlers. The app supplies build-specific addresses. Game-specific handlers live in the shadow box, collision view and macro modules. Macros run in the update hook itself. `random.rs` logs the writes of one global for the random log. |
| `belt-features` | The decisions those handlers make from bytes and numbers, without OS calls or fixed game addresses. Layout constants are tested against the type table; feature logic can be tested on the host. The app's map finds the floor of a click with the same walk of a level's collision data. It also generates the random log's probe code. |
| `belt-protocol` | Shared request, reply and status types. One request has one reply. Messages are length-prefixed `postcard` values capped at 16 MiB. Append variants and bump `VERSION` on every wire change; preserve the encoding of `Hello` and `Error` so mismatches can still be reported. |
| `belt-data` | Schemas and loaders for the embedded symbol tables, type layouts, known values, readers of the random table and release-file hashes. |
| `xtask` | Host-side generators, data reports and distribution builds. Generated tables are checked in, so ordinary builds need no original executable or decompilation checkout. |

## Threads and connection lifetime

The agent's I/O thread owns the socket (`127.0.0.1:21720` by default, configurable with `UTILITYBELT_PORT`). A separate thread watches the [hotkeys](#hotkeys) that the last `Keys` request names. The game thread never does socket I/O. Each client that needs the update hook requests it. The hook runs around `Toy2::Game::MainLoop`; a hold waits there and continues to serve requests, and a step runs the requested number of updates before holding again.

During gameplay or a hold, the I/O thread hands memory requests to the hook through a single request slot. If the hook is absent, inactive or fails to take the request within 100 ms, the I/O thread handles it and reports it as unsynchronised. This matters in menus, level loads and long updates. An operation that requires a consistent update boundary, such as saving or restoring a snapshot, must refuse that fallback.

The connection owns the hook, holds, freezes, tape recorder and player, fast-forward, code patches, dot, key watch, [random log](#random-log) and active features. Disconnect releases a hold, stops recurring work, ends the random log and restores redirected calls. Stopping a freeze stops the rewrites; it does not undo a value the game already received. Snapshot slots belong to the game process and can survive reconnecting. In the CLI, use `-` to run `hook` and dependent commands over one connection.

## Adding a tool or handler

The app selects a symbol table by the SHA-256 of `toy2.exe` and checks the loaded image base. Resolve qualified names such as `Toy2::g_buzzActor` and their typed fields through `model.rs`. If a name is missing for one of the tools that `Tools::new` creates, the window disables every tool that needs the symbol table and shows that name. Anything else with a missing name, such as a cheat or a value, is disabled by itself. Put labels, units, flag meanings, evidence and write hazards in `data/values/`, keyed by names rather than addresses or offsets. See [known values](research/known-values.md) for how to classify the evidence. The value panels, `set` and custom hotkey actions reject hazardous edits. Changing one flag bit writes the entire field: require a hold or freeze for a user edit.

Use a batched read or write for work between updates. Define built-in cheats in `CHEATS` and macro controls in `MACROS`, with mutually exclusive pairs in `CONFLICTS`. A practice setup is a cheat of `Kind::Practice`, drawn under its level's heading in the Practice panel. When a feature really needs the arguments or result of a game call, the following contracts apply:

- Use the checked copies in `crates/belt-agent/src/memory.rs`. Check the full range and page protections; skip work on a failed read. Only a proven frame on the game thread's own stack may use `read_frame` without the page walk. A pointer passed on the stack does not establish that its target is on the stack.
- Route code writes through `code.rs` under the hook lock. Check the original bytes in the app before enabling the tool. `code::redirect` validates the expected targets as a group and rolls back earlier writes if a rewrite fails. Refuse a call another mod owns. A redirected call lasts only while needed; patches for fast-forward or a gameplay update restore the original bytes after the update.
- Use `code::entry!`: it runs `before` and `after` below the stack space used by the game's functions and calls the original function exactly once at the original stack depth. Buzz's collision reads bytes left by earlier calls, so even an observer can change gameplay if it puts a frame there. Verify the entry's calling convention, register use, and single-threaded, non-reentrant execution. A game function invoked by a handler must not reach a redirected call.
- A request takes the hook lock before the feature lock. Feature handlers never take the hook lock; both parts release their locks before returning. If `before` substitutes an argument, `after` must restore the original slot even if the feature was switched off during the call. Keep the original function and any substituted data valid for calls already in progress.
- A panic in the agent ends the game. Bound lengths read from the game, check arithmetic and divisors, and grow buffers with `try_reserve`. Production feature code denies indexing and slicing syntax, `unwrap`, `expect` and explicit panic.
- A probe of the [random log](#random-log) is the one other way in which tool code runs in the game: a jump at an instruction that writes the random cursor, to generated code that runs a copy of the instruction. That code changes no flag, because the game uses the flags across those writes, and it writes no stack, makes no call and takes no lock. It reads the stack without the checked copy, at a depth that the agent bounds. All probes share one set of variables, so only the game thread may run a probed instruction. The code, its variables and its ring are never freed: the game thread can be inside them when the log goes off.

A table of the window whose rows can be selected gets its arrow keys from `tables::keys` and the scroll of a selecting drag from `tables::dragged` (`crates/belt-app/src/tables.rs`). The keys go to the table that was used last, so call `keys` with the table's selection in every frame that draws the table, also with nothing selected or with the selected rows not shown.

A panel keeps its persistent fields in its module's `Kept` struct with `#[serde(default)]`, so that a settings file without a field still loads. `settings.rs` writes the file with a top-level `version` of 1, and `Settings::load` deletes a file without a `version`, so the app starts with first-start settings. `Kept::reset` in `shell.rs` (**Reset settings**) must preserve user data such as hotkeys and saved positions. A panel's `ui` runs only while the panel is drawn, so it only draws and names actions in `shared.run`. Time-dependent work runs from `Tools::act` in `shell.rs`, which `App::logic` calls in every frame.

Code that installs or replaces a file in the game folder goes through `install::place`, which backs up a replaced file and leaves every file as it was if the install fails. An update of UtilityBelt replaces the running app's executable the same way, through `install::put`, and its agent through `place`. The app does not start or end a process: the user restarts the game to load an installed file, and the app to run an updated one.

## Regional checks

**Static:** Check changes against all 14 original regional executables. Identify them by hash, verify the full match count over the actual scan range, and inspect each instruction, operand, target, stack layout and calling convention on which the feature relies. A ported symbol identifies a location; it does not prove identical code or field layout. Check for overlap with ToyStory2Fix where both mods touch the same code. See [regional executable checks](research/regions.md) and [game internals](research/game-internals.md).

**Runtime:** Exercise the change in a running game. Test enabling, disabling and disconnecting; try writes during gameplay, in the game's pause menu, at level select and across a level transition. Check the loader log for faults: the loader can skip a faulting instruction and leave a game that appears to work. State the executable, mod configuration and behavior exercised in the description of the change.

## Snapshots and recording files

An experimental **snapshot** copies selected game data, allocated game-heap blocks and stack bytes at the update boundary. The slot also saves state for active macros. Restore checks the level-load mark, heap block addresses and sizes, and writable ranges before writing. It restores stack bytes only at the saved stack position. A slot is usable only in the same process and level load: pointers and device resources cannot be transferred to another visit. Audio playback and graphics device state are outside the snapshot.

A **recording** (`.toy2rec`) can be shared between sessions. It contains a versioned text header and one input row per update from the start of a level. Each row supplies actions, stick input and frame delta. Known check values (Buzz's position and the random cursor) can reveal divergence. File input, editor changes and playback all use the same row validator in `recording.rs`, including the frame delta range of 1-4. A zero delta makes the game divide by zero.

Replay requires the matching executable, ToyStory2Fix presence, level, unlocks and the level's five token bits. A level's load reads the unlocks and the token byte, so while a replay or a move waits for its level, the tool writes both to the game wherever `Toy2::g_levelFileIndex` names no level: in menus, on the results screen and in the level select. A replay that begins at the save state of a level start, or is asked for at the title card, gets no such write and is refused if they differ. The byte's other bits are not compared, although a byte of 31 or more changes what the hint character says. At the level start the tool writes Buzz's lives and health, the pickup animation timer and the control/camera options, which every update reads.

`Keep state` saves the replayable input leading to a snapshot. Loading it in another session costs a replay of those rows. The game's pause menu, teleports, memory edits and gameplay freezes are not reproduced by input; the app saves only the valid prefix. External writes may go undetected. The Recording panel describes the controls as follows:

| Control | Tooltip |
| --- | --- |
| Turn recording on | Turns recording on: the tool then records the input of every visit of a level, from its level start on, unless a recording with a name and rows is open. A visit that is under way is not recorded: leave the level and enter it again. Open turns recording on too |
| Recording status menu | While recording is on, the tool records the input of every visit of a level, from its level start on, unless a recording with a name and rows is open. The caption says whether the game is on the recording. A click opens a menu that turns recording off: the game then takes the keyboard and the controller, and the recording stays as it is |
| Keep state | Writes the input that led to the selected save state to a file with a name of its own. The state comes back by a replay from the start of the level: only for a visit without the pause menu, a cheat or a teleport, and only in the same game. Each replayed update takes about 16 KiB of the game's memory, so a long visit shortens the session |
| Go to end | Replays the recording without showing it and holds the game at its end. Each replayed update takes about 16 KiB of the game's memory |

## Hotkeys

A hotkey is a key or a controller button that runs an action while the game's window has the focus. The app gets no input then, so the agent's watching thread looks every 5 ms at what the last `Keys` request names: Windows virtual-key codes and one range of game memory of at most 32 bytes. A key that goes down is a press if the game's window had the focus at that look and at the one before. A bit of the range is raised when a look reads it as 1 after two looks that read it as 0, whatever window has the focus: Wine's `GetDeviceState` clears the game's joystick state before it fills it, so a single look can find a held button up. A reply has the presses and the raised bits since the reply before, and says whether the game's window has the focus. A restore of a save state leaves the watched range as it is, because the state holds the inputs of its save.

**Controller buttons.** Neither process calls a controller API, and the agent does not know what the range holds. The app names the inputs in the game's DirectInput joystick state (`DIJOYSTATE`, 80 bytes). If the first number of `InputManager::g_isInputDeviceValid` is nonzero, the game opened a joystick of its own, and input n is the button byte at offset `0x30 + n`. Otherwise input n is bit n of a 64-bit mask in the two slider fields at offset `0x18`: ToyStory2Fix writes it from v2.1.0 on, where its `EnhancedControllerSupport` reads controllers through SDL in place of the game, and without that the mask stays 0. The French table lacks the state's symbol, so the app takes the address from the operand of `push OFFSET state` at `InputManager::UpdateInputState + 0x157`, after checking the bytes of that instruction and of the `push 0x50` behind it ([regions](research/regions.md#controller-buttons)). Where the bytes differ, hotkeys work with keys alone.

The app runs the actions of the raised inputs if the reply says that the game's window has the focus. A bind button of the Hotkeys panel that waits takes the first raised input instead, whatever window has the focus. The game samples its controller once per update, so a controller button does nothing during a hold. Where the game reads its own joystick, it does so only while its window has the focus: the press for a bind has to happen there, and a button that is down when that window gets the focus counts as a press.

## Random log

The game reads its random table inline, so no function can be hooked. Every read is followed by exactly one write of the random cursor ([game internals](research/game-internals.md#random-source)), so the agent logs those writes and the app turns them into the lines of the RNG tab.

**Switching.** The agent cannot tell where an instruction starts, so the app tests the game's code first: it asks for the log only where the code names the cursor in the counts and forms of the 14 executables ([regions](research/regions.md#random-log)). `RandomLog(Some(..))` names the instructions, their stack depths from `data/readers.json` and the call whose argument is the actor. It must not vary within a game process: the agent generates its code once. `code::swap` writes every jump and redirects the call, or changes nothing. While the log is on, the agent refuses a `Patch` or `FastForward` place that overlaps a jump or that call. `RandomLog(None)` writes the game's bytes back. A place that cannot be written keeps its jump, so the app sends `RandomLog(None)` before every log.

**Events.** A probe appends an event to a ring that only the game thread writes. The update hook adds a marker before each update, where the recorder reads, so marker N has the cursor of record N, and one after it. The I/O thread answers `RandomEvents` at once, with the events and a count of lost ones. An event of another thread ends the log for the connection.

**Lines.** Unless the box is ticked in advanced mode, recording is on and the hook is installed, the app ends a log that is on and sends the game nothing more of it. `Replay` notes `Stamp`s for the log: `Played` makes an update the line of its row, `Changed` takes the lines from a row on, and `Restored` takes the writes outside updates that no update has followed. Recording code that changes rows or restores a save state has to note its stamp. `Rng::exchange` takes a frame's events before its stamps. A log that goes on inside an update lists the rest of that update's reads as an `outside` line. The log keeps its newest 500,000 entries (`ENTRIES`), because the list is placed with 32-bit floats, which hold offsets exactly only up to the height of 798,915 lines. A stretch of writes outside updates keeps its first 4,096 runs of reads (`RUNS`) and where its last write left the cursor, and is `incomplete` behind those runs.

**Checks.** When changing the probes, how they are enabled or the scan that locates them, repeat the [regional random log checks](research/regions.md#random-log). Compare the generated code with the original instructions in each executable. Replay the same recording with logging off and on, and check that disabling the log or disconnecting restores the original bytes.

## Maintaining the tables

Run Cargo from the repository root. Uppercase arguments below stand for paths or a region label. See [regional tables](research/regions.md#how-a-port-is-made) for the generator inputs.

1. `cargo xtask data DECOMP SDK` regenerates `data/symbols/us.json` and `data/types.json` together. It reads address markers from the decompilation and uses libclang to parse original 32-bit MSVC layouts with `APPLY_FIXES` undefined. `DECOMP` is a Git checkout of [toy2-pc-decomp](https://github.com/woodys-workshop/toy2-pc-decomp), and `SDK` is the x86 xwin directory of the [README's build](../README.md#build-from-source), whose MSVC and Windows SDK headers the task reads. The task also needs the DirectX 6.1 headers under `DECOMP/external/include/directx6/`. The decompilation repository does not include them: its README says where to copy them from the DirectX 6.1 SDK. `LIBCLANG_PATH` can select the library. Both outputs record the source revision.
2. `cargo xtask port US_EXE EXE LABEL` regenerates `data/symbols/LABEL.json`. `US_EXE` and `EXE` are your own original `toy2.exe` files, of the US release and of the release that `LABEL` names. It matches functions in the two executables while ignoring address fields, then checks operand references against neighboring symbols. Unresolved symbols are reported and omitted. Regenerate all 13 ports whenever the US table is regenerated.
3. `cargo xtask values` reports value coverage and missing symbols per build. Run it after changing a table or `data/values/`. Run the workspace tests to catch renamed symbols and fields.
4. `cargo xtask known` updates `data/known/files.json` (release hashes and ToyStory2Fix INI defaults) and `broken.json` (releases or assets without a usable file). Run it when an upstream in `xtask/src/known.rs` publishes a release. It uses `curl` and the GitHub API; review both outputs together.
5. `data/readers.json` is kept by hand. It names each instruction that writes the random cursor in a named function, with its stack depth and labels, and each call that leads to one. Check a changed entry against the 14 original executables.

## Testing and linting

Use the repository's `rust-toolchain.toml`. Host tests cover the model, data and feature logic without launching a game. `cargo test --workspace` needs libclang, which a test in `xtask/src/layouts.rs` loads:

```sh
cargo fmt --check
cargo test --workspace
cargo clippy --workspace -- -D warnings
cargo clippy --workspace --all-targets -- -D warnings
```

With the tools and variables of the [README's build](../README.md#build-from-source) in place, lint the actual agent and app configurations. Without `CC_x86_64_pc_windows_msvc`, `AR_x86_64_pc_windows_msvc` and `CFLAGS_x86_64_pc_windows_msvc`, the app's build of `aws-lc-sys` fails. The agent has no implementation on the Linux host, and its feature code uses a 32-bit `usize` in the game:

```sh
cargo clippy -p belt-agent --target i686-pc-windows-msvc -- -D warnings
cargo clippy -p belt-features --target i686-pc-windows-msvc -- -D warnings
cargo clippy -p belt-app --target x86_64-pc-windows-msvc -- -D warnings
```

`cargo xtask dist` builds the release ASI, Windows app and native Linux app into `dist/` on the Linux build host and verifies that both apps embed the same ASI for installation. The app's update depends on the layout of a GitHub release: the tag is `v` and the workspace version, as `v1.0.1`, and the assets are `dist/UtilityBelt.zip` and `dist/utilitybelt-linux-x86_64` under those names. The update takes the agent and the Windows app from the archive, and the app for another system from the asset `utilitybelt-SYSTEM-PROCESSOR`.
