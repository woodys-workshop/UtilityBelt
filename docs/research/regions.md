# Regional executables

UtilityBelt recognizes 14 distinct retail PC executables. It selects a [symbol table](../../data/symbols/) by the **SHA-256 of the executable file** and checks that the game loaded at the table's image base (`0x00400000`). A disc language, a file name or a matching file size does not establish compatibility. An unrecognized hash or a different load address gives an unsupported build. A re-release with an identical executable uses the same table; a demo, modified file or rebuild with a different hash needs evidence of its own.

## Coverage

Each linked table contains the full hash. A missing symbol is one of the 3,243 US names for which the port did not establish an address.

| Retail executable | SHA-256 prefix | Symbols present | Missing |
| --- | --- | ---: | ---: |
| [US](../../data/symbols/us.json) | `023eb6a9459443b3` | 3,243 | 0 |
| [Czech](../../data/symbols/czech.json) | `6d0549f7d289c258` | 3,091 | 152 |
| [Danish](../../data/symbols/danish.json) | `60341497bac08743` | 3,014 | 229 |
| [Dutch](../../data/symbols/dutch.json) | `acc7cfd3b5d0f9c6` | 3,013 | 230 |
| [Finnish](../../data/symbols/finnish.json) | `28edf6c8a50c9e5e` | 3,009 | 234 |
| [French](../../data/symbols/french.json) | `72f9647e601cb39f` | 3,010 | 233 |
| [German](../../data/symbols/german.json) | `63667c567871bb9e` | 3,030 | 213 |
| [Italian](../../data/symbols/italian.json) | `e46abf778d2c5328` | 3,018 | 225 |
| [Norwegian](../../data/symbols/norwegian.json) | `66e853a746b375f2` | 3,016 | 227 |
| [Polish](../../data/symbols/polish.json) | `74bada2d0032379a` | 3,091 | 152 |
| [Russian](../../data/symbols/russian.json) | `91a688c157f74b64` | 3,121 | 122 |
| [Spanish](../../data/symbols/spanish.json) | `19e5b251aad700ae` | 3,015 | 228 |
| [Swedish](../../data/symbols/swedish.json) | `d0f1fcab148839db` | 3,013 | 230 |
| [UK](../../data/symbols/uk.json) | `cac9d84baa2172e3` | 3,061 | 182 |

The Czech, Polish and Russian executables are patched US images. All their **accepted** symbols have their US addresses. Czech and Polish also contain code in former padding and redirect references to translated strings in `.trans`. An English string can exist at its US address while the game reads the translation elsewhere. The other ten executables are separate builds. Danish, Finnish, Norwegian and Spanish share function addresses but differ in their data. Even within the UK build, Buzz's address differs from US by `0x1180` and the engine level index by `0x1200`.

## How a port is made

The US [symbols](../../data/symbols/us.json) and [type layouts](../../data/types.json) were generated from [toy2-pc-decomp](https://github.com/woodys-workshop/toy2-pc-decomp) at [`f58d537d66ddc94642861a8e288a4f1c96c7b0a0`](https://github.com/woodys-workshop/toy2-pc-decomp/commit/f58d537d66ddc94642861a8e288a4f1c96c7b0a0), including types from the DirectX and Windows SDK headers. The generated tables may be redistributed with UtilityBelt.

`cargo xtask data DECOMP SDK` reads the address markers and obtains layouts from libclang for 32-bit MSVC with `APPLY_FIXES` undefined. Recompiling the game does not reproduce the original addresses.

`cargo xtask port US_EXE EXE LABEL` checks the US executable's hash, reads both executables, writes `data/symbols/LABEL.json` and prints the unresolved names and reasons. The [generator](../../xtask/src/port.rs) uses this evidence:

1. Compare the bytes from each US function start to the next named function. Mask 32-bit absolute address fields listed by US relocations and the 32-bit displacements of calls and jumps outside that span. Keep local branch distances. Require exactly one match in **each** executable's `.text`.
2. Collect the two function starts and the corresponding targets of each masked operand. A reference to an interior field can locate a typed global: subtract the field's offset. Search only within the US type size and stop at the next symbol. An untyped global needs a reference to its first byte.
3. Use the nearest unambiguous reference below and above the symbol to check its displacement. Exactly one candidate displacement must agree with both neighbours for a global, or with at least one for a function. Neighbours can reject an address; they cannot supply one for an unreferenced symbol.
4. Store consecutive accepted US symbols with equal displacement as a block: `first`, `last`, `address`. For a named symbol in that range the regional address is `address + (us_address - first)`. Gaps stay unresolved. Regenerate **all** ports when the US table changes: inserting a US name inside an existing block would otherwise make it look verified.

The method does not follow pointers stored only in data, so many movement scripts and sound tables have no ported symbol. A function found through its callers can also have a changed body. Checking a call target does not verify its implementation, or the offsets and sizes of all the data it uses. The game clears 96 pointers in `Toy2::Levels::g_recordData` in the US family but 128 in the ten separate builds. Those ten tables omit the symbol. The collision view instead locates the swing pointer from a verified load in game code; the pole and zipline pointers are the next two entries in all 14 executables. The app does not apply the US array length to those builds.

## Checking a hook site

For a new hook, inspect the instructions and operands at the site in every original: count all matches over the actual scan range, identify the caller and target, and check the argument slots, return convention and registers the caller needs. A byte match alone does not establish those facts.

For example, the [update hook](../../crates/belt-agent/src/code.rs) scans `SizeOfCode` bytes from `BaseOfCode` for a direct call to `Toy2::Game::MainLoop`. In all 14 original files exactly one call targets it, with bytes `E8 67 03 00 00`. It is the no-argument gameplay branch beside the call to `PauseLoop`. The instruction is at `0x0049DC74` in US and `0x0049ECF4` in UK. A running game may also have a fix loaded, so the agent checks the live call before redirecting it.

A name that resolves in a regional table identifies a location. It does not establish the runtime meaning of the value there. For evidence on individual values see [Known values](known-values.md).

## Random log

The [random log](../design.md#random-log) puts a jump on each instruction that writes the [random cursor](game-internals.md#random-source) and redirects one call.

Each of the 14 originals names the cursor in 300 loads, 244 stores, 2 increments and 4 resets, and in no other form. Each of the 250 writes is a whole instruction with no direct branch into it, at the US offset in its function and with the US stack depth. `Toy2::Game::UpdateActors + 0x22B` is the only direct call to `Toy2::Actor::UpdateAIMovement` in each. In each executable, the generated code of every place leaves the same registers, flags, stack and cursor as the game's own instruction. The game's one other thread reaches no probed instruction by direct calls and jumps. No code range that ToyStory2Fix v2.0.0, the Archipelago client, the autosplitter or UtilityBelt's other tools touch shares a byte with a probed instruction or the actor's call. No symbol table names six unreferenced functions with 12 of the writes, and the tables of the nine separate builds other than UK lack `Toy2::PostGameRecap::Tick` with 5 more: these writes are logged without a caller and show as addresses.

## Controller buttons

The [hotkeys](../design.md#hotkeys) read controller buttons from the game's DirectInput joystick state. The French table lacks `InputManager::g_joystickState`, so the app takes the state's address from the game's code. `InputManager::UpdateInputState` and `InputManager::g_isInputDeviceValid` are in all 14 tables.

**Static.** In each of the 14 originals, `InputManager::UpdateInputState + 0x157` has the bytes `68 <address> 6A 50`: `push OFFSET state` and `push 0x50`, the buffer and the length of the `GetDeviceState` call. The operand is the address that the table has for the state in the 13 tables that have it, and the `cmp` at `+ 0x12C` names the address that each table has for `InputManager::g_isInputDeviceValid`. No instruction has an address at offsets `0x08` to `0x2F` of the state as an operand; indexed access from another address would not appear as such an operand. The two slider fields at `0x18`, where ToyStory2Fix writes its mask, are among them. By its source, ToyStory2Fix v2.1.0 takes the state's address from the same operand and writes none of these seven bytes.

**Behavior.** In the mask layout (ToyStory2Fix from v2.1.0 with `EnhancedControllerSupport`), each press raises its input's bit once, however long the button is held. A press while another window has the focus is reported with the focus flag clear, and returning the focus to the game registers no second press. A controller connected after game startup works; disconnecting one with a button held registers no press. The game's own layout applies with `EnhancedControllerSupport = false`, with a ToyStory2Fix build without SDL and without ToyStory2Fix. There the buttons map to the button bytes in order. A held button registers once, although a rare read samples its byte as zero. A button that is still down when the game regains the focus registers as a press then.
