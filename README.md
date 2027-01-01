# UtilityBelt

UtilityBelt is an all-in-one toolbelt for the 1999 PC game *Toy Story 2: Buzz Lightyear to the Rescue*, including debugging, practicing, cheating, TASing, and more.

![Demo Screen](docs/images/demo.png)

## Install and run

Note you need vulkan gpu driver support to run this application.

1. Download `UtilityBelt.zip` from the [releases page](https://github.com/woodys-workshop/UtilityBelt/releases) and extract it into the game folder, the one containing `toy2.exe`. This puts `utilitybelt.exe` beside the game and the plugin at `scripts/UtilityBelt.asi`. If you [build from source](#build-from-source), the archive is `dist/UtilityBelt.zip`.
2. Start the game, then the app. The app connects automatically and reconnects after later restarts.
3. If the window offers **Install ToyStory2Fix** or **Install agent**, that file is missing: click the button and restart the game. If it shows **Agent mismatch**, click that and choose **Install agent** to install the app's matching plugin, then restart the game.
4. If the window shows **Update available**, a newer UtilityBelt release is out: click that and choose **Update UtilityBelt**, then restart the app and the game. The button replaces the app and, if the app has found the game folder, the plugin in it. Untick **Check for updates** in **About** to stop the app asking GitHub for newer releases.

## Usage

- **Map:** Left-drag to pan, right-drag to rotate and scroll to zoom. Click a spot and choose **Teleport here** to start a practice attempt there. Click an actor or pickup to see its actions.
- **Common values** shows health, position and speed. Search to pin another [known value](docs/research/known-values.md), click an editable value to change it, or tick its box to freeze it.
- **Cheats** includes movement controls, saved positions and experimental save states. **F7** saves and **F8** restores by default. The ten save-state slots apply to the current level visit; leaving or reloading the level clears them. Restoring does not rewind audio. Under **Unlocks**, the **Powerups** buttons unlock or lock each powerup, and the pickups of the level follow at once. The **Moves** tab takes single moves of Buzz away, such as the double jump, the ledge grab or the laser.
- **Practice** sets the game up for a trick, with a section for each level. In Al's Toy Barn, the two **Text storage** buttons put Buzz above Hamm with a token text stored, without coins or with the 50 coins for Hamm's token: his text and the token menu come up together. Both also put the puzzle token on the cabinets back as uncollected. Use one again to start the attempt over, or save a state after it and restore that.
- **Collision** draws collision shapes in the game. Enable **Shadow boxes** to mark wall corners where Buzz may be able to jump in midair. **Macros** can time a double jump, climb a pole or rapid-fire the laser while you hold its button. Macros start off. Assign keys or controller buttons in **Hotkeys** to use these tools while the game has focus; a controller button does nothing during a hold.
- Tick **Advanced** for the struct inspector, hex view, Void panel and frame control. **Hold** stops gameplay between updates; **Step** advances it. Slow motion and fast-forward help when checking a route.
- **Tables:** In **Actors**, **Recording** and **RNG**, the up and down arrow keys move the selection, and in the last two Shift extends it and a selecting drag scrolls the table while the pointer is held above or below it.

**Record a level:** In advanced mode, choose **Turn recording on** in **Recording**, tick **Frame delta 1** in **Frame control**, then enter the level. Recording starts at the first gameplay update, so leave and re-enter if already playing. Use F7 and F8 to retry a section; new input replaces the rows after the restored state. **Replay from start** plays the route, and **Save** writes its repeatable input. Cheats, teleports, frozen values and the game's pause menu can stop replay from reproducing the run. Replay needs the same game executable as the recording, and ToyStory2Fix present or absent as it was then. It sets the game's unlocks, level tokens and control and camera options to the recording's, and the game's next save keeps them. Unlocks and tokens are set while the replay waits for its level in the menus or level select, so ask for the replay there if they differ.

The window saves its layout, hotkeys, saved positions and preferences in `utilitybelt.json` beside the app. It saves recordings in `recordings/<region>/` beside that file. For example, a US recording named `attic` is `recordings/us/attic.toy2rec`. The app backs up unsaved changes every 15 seconds; **Open** lists the `.backup.toy2rec` files. Recording starts off each time you launch the app.

**Log random reads:** The **RNG** tab lists what read the game's [random table](docs/research/game-internals.md#random-source) in each update. In advanced mode with recording on, tick **Log random reads**: each update that the game then records or replays gets a line with the position of the random cursor, how far its reads moved it and who read how many bytes. Lines leave when the game goes back before their row or the row changes, and a replay logs them again. The list keeps its newest 500,000 lines. The detail has each read's table values, game object and caller, or totals per reader for several selected lines. An update's number has the warning color where it is `out of step`, `not accounted for` or `incomplete`, and **Copy** puts the listed or selected lines on the clipboard, the first 10,000 at most. While the game logs, its code has a jump at each instruction that writes the random cursor: the hex view, `read` and a dump show those jumps, and `patch` and `fast-forward` refuse a place that overlaps one.

## Command line

On Windows, launching the GUI can briefly open a console while the window starts. CLI commands keep their console.

Run `.\utilitybelt.exe --version` in PowerShell to print the app's release version. This works without the game running.

Close the app window before using the CLI against the same game. These examples run in PowerShell from the app's folder, with the game in a level:

```powershell
.\utilitybelt.exe identity                             # Game executable path and hash
.\utilitybelt.exe read Toy2::g_buzzActor.transform.pos # Buzz's X, Y and Z
.\utilitybelt.exe dump game.dump                       # Capture the current level
.\utilitybelt.exe --dump game.dump values Camera       # Inspect the capture offline
```

For frame control, use `-` to keep one connection open. This example holds gameplay, advances one update, reads Buzz's position, then resumes:

```powershell
@'
hook Toy2::Game::MainLoop
mode hold
step 1
read Toy2::g_buzzActor.transform.pos
mode run
'@ | .\utilitybelt.exe -
```

`rng on`, after `hook`, switches the same log on for such a connection, and `rng read FILE` writes its events. Run this example before the recording's level is entered, because `replay` waits for the level start:

```powershell
@'
hook Toy2::Game::MainLoop
rng on
replay recordings/us/attic.toy2rec
rng read attic-rng.tsv
rng off
'@ | .\utilitybelt.exe -
```

The file is tab-separated text whose second line names the fields: `U` and `D` lines mark an update's start and end, `W` lines are writes of the random cursor and `L` lines count lost events.

The update hook, holds, freezes, active macros and the random log end when the client disconnects. For setup without the window, `utilitybelt game` reports the detected folder. If your chosen folder needs an ASI loader, run `utilitybelt install fix FOLDER` first. Then `utilitybelt install agent FOLDER` installs the embedded agent. `utilitybelt install app FOLDER` replaces the app with the newest UtilityBelt release and installs that release's agent. `FOLDER` is the directory containing `toy2.exe`.

## Compatibility

The app selects a symbol table by the SHA-256 of `toy2.exe`. It includes tables for the Czech, Danish, Dutch, Finnish, French, German, Italian, Norwegian, Polish, Russian, Spanish, Swedish, UK and US disc releases. See [regional compatibility](docs/research/regions.md) for the differences between releases.

For a game running under Wine or Proton, a native Linux app, `utilitybelt-linux-x86_64`, is available on the [releases page](https://github.com/woodys-workshop/UtilityBelt/releases) and runs from any folder. The Windows app also runs under Wine or Proton: it can connect to a game in another Wine prefix, but it discovers games only in its own prefix.

## Antivirus warnings

Antivirus software may flag the app or the plugin. These detections are false positives: the tool reads and writes another process's memory and loads a plugin into the game, which such software treats as suspicious. The source is available if you prefer to [build the files yourself](#build-from-source).

## Advanced Installation/Run Options

The agent serves one client at a time on `127.0.0.1:21720` by default. To choose which agent the app connects to, set a different `UTILITYBELT_PORT` before starting each game and give the app the matching port via the same variable or `--port PORT`.

To choose where the app inspects and installs files, set `UTILITYBELT_GAME` in the app's environment to the folder containing `toy2.exe`. This also works if the app cannot detect the game. If it detects multiple games configured for its port, it does not choose a folder automatically. Without a selected folder, update checks use the ToyStory2Fix version loaded by the connected game.

If the agent is installed but never connects under Wine or Proton, check the `dsound` override in the game's prefix: it should be `native,builtin`. **About** lists the executable, loaded modules, builds and paths. The agent writes `UtilityBelt.log` beside `toy2.exe`.

When the installer replaces files, it moves the originals to a numbered folder under `UtilityBelt-backups/` beside `toy2.exe`. An update moves the previous app to such a folder beside the app. A ToyStory2Fix update carries over changed INI options from a known release unless you choose **Reset its options**. For an unrecognized build it installs the new release's defaults and backs up the old INI.

## Build from source

Build on **x86_64 Linux** with rustup, a host C compiler and linker, `pkg-config`, and LLVM's `clang-cl`, `llvm-lib`, `llvm-rc` and `lld-link` on `PATH`. Building on a Windows host is not supported. [`rust-toolchain.toml`](rust-toolchain.toml) selects Rust 1.100.0 and the `i686-pc-windows-msvc` and `x86_64-pc-windows-msvc` targets. The generated game tables are included in the repository.

Supply the MSVC CRT and Windows SDK headers and libraries for both architectures. The example uses the layout produced by [xwin](https://github.com/Jake-Shadle/xwin) `splat`, with one directory per architecture; preserve its case-correcting symlinks.

```sh
xwin --arch x86 splat --output /path/to/xwin-x86
xwin --arch x86_64 splat --output /path/to/xwin-x64
```

From the checkout root, replace the two SDK roots below with your own absolute paths without spaces. Use Cargo's default `target/` directory: the distribution task reads the release binaries there.

```sh
export PATH="$HOME/.cargo/bin:$PATH"
sdk32=/path/to/xwin-x86
sdk64=/path/to/xwin-x64

windows_flags() {
    echo -Ctarget-feature=+crt-static "-Lnative=$1/crt/lib/$2" \
        "-Lnative=$1/sdk/lib/um/$2" "-Lnative=$1/sdk/lib/ucrt/$2" -Clink-arg=/ignore:4099
}
export CARGO_TARGET_I686_PC_WINDOWS_MSVC_LINKER=lld-link
export CARGO_TARGET_I686_PC_WINDOWS_MSVC_RUSTFLAGS="$(windows_flags "$sdk32" x86)"
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_LINKER=lld-link
export CARGO_TARGET_X86_64_PC_WINDOWS_MSVC_RUSTFLAGS="$(windows_flags "$sdk64" x86_64)"

# Build the Windows app's AWS-LC TLS provider with the x64 SDK.
export CC_x86_64_pc_windows_msvc=clang-cl
export AR_x86_64_pc_windows_msvc=llvm-lib
export CFLAGS_x86_64_pc_windows_msvc="/imsvc $sdk64/crt/include /imsvc $sdk64/sdk/include/ucrt \
/imsvc $sdk64/sdk/include/um /imsvc $sdk64/sdk/include/shared"

cargo xtask dist
```

The binaries are `dist/UtilityBelt.asi` (32-bit Windows plugin), `dist/utilitybelt.exe` (Windows app) and `dist/utilitybelt` (native Linux app). The Linux app is also copied to `dist/utilitybelt-linux-{arch}`, for example `dist/utilitybelt-linux-x86_64`. The task checks that both apps embed that plugin. The Windows release archive, `dist/UtilityBelt.zip`, contains only `utilitybelt.exe` and `scripts/UtilityBelt.asi`.

Set `version` under `[workspace.package]` in [`Cargo.toml`](Cargo.toml) for a release. The app and plugin inherit that version; the **About** panel also shows the Git commit for distribution builds made from a Git checkout.

## Further reading

- [Design and contributor guide](docs/design.md): how the app, agent, tools and game data fit together.
- [Game internals](docs/research/game-internals.md): the gameplay loop and the game behavior the tools rely on.

## License and credits

UtilityBelt's code is licensed under the [MIT License](LICENSE). Its text storage setups follow Andet's Toy 2 Trainer (ATB Text Storage). Its move toggles use the code edits of [Archipelago for Toy Story 2 PC](https://github.com/woodys-workshop/ArchipelagoToyStory2PC).

The [symbol tables](data/symbols/) and [type layouts](data/types.json) derived from [toy2-pc-decomp](https://github.com/woodys-workshop/toy2-pc-decomp) are redistributed with permission.
