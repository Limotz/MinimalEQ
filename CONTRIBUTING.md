# Contributing to MinimalEQ

Thanks for helping! You don't need to write code to be useful: a clear bug report is worth a lot.

- **Found a bug or have an idea?** [Open an issue](https://github.com/Limotz/MinimalEQ/issues) or tell us on [Discord](https://discord.gg/WBDk2EAtQZ). For bugs, add your MinimalEQ and Windows versions, your headphones or speakers, and the diagnostics file exported right after the problem (Settings → Help → Diagnostics → Export…).
- **Want to change the code?** For anything bigger than a small fix, open an issue first so we can agree on the direction.
- **License:** MinimalEQ is under the [PolyForm Noncommercial License](LICENSE.md). You can read, use and modify it, but not for commercial purposes.

The rest of this page is for people working on the code: the rules that keep things from breaking, what the automatic tests cover and what has to be checked by hand.

Code comments and most of the technical documents are in Italian. Issues and pull requests in English or Italian are both fine. To set up your PC and build the app, see [`rust/README.md`](rust/README.md); for how the audio works, see [`docs/architettura.md`](docs/architettura.md) (in Italian).

---

## Quick start

You need Windows 10 or 11, Rust, the Visual Studio C++ build tools and Node.js.

```bash
npm install                  # from the repository root
cd rust
node scripts/prepare.mjs     # builds the interface
cargo run                    # builds and starts the app
```

Before opening a pull request:

```bash
cd rust
cargo test --workspace
cargo clippy --workspace --all-targets
node scripts/i18n-check.mjs  # lists texts without an English translation
cd ..
npm run typecheck
```

---

## 1. Where things go

| If it is… | it goes in |
|---|---|
| data, rules, maths, no I/O | `rust/crates/meq-core` (and write a test for it) |
| talking to the operating system | `rust/crates/meq-platform`, behind a trait in `platform.rs` |
| about windows, commands, the tray icon, dialogs | `rust/src-tauri` |
| visible on the page | `rust/ui/renderer` |
| needed by the page **and** the native side | `rust/ui/shared` and `meq-core` (see section 2) |

If something can live in `meq-core`, put it there: it depends on neither the system nor the interface, so it is the easiest part to test.

---

## 2. What Rust and TypeScript share

**Types are generated.** The types in `rust/ui/shared/gen/` come from the Rust ones through [ts-rs](https://github.com/Aleph-Alpha/ts-rs). Never edit them by hand: change the Rust type, then run `node rust/scripts/prepare.mjs` or `cargo test`.

**Two files are written twice and must agree.** The native side decides and applies, but the page has to check the same data and draw the same curve you hear. If you touch one, check its twin:

| Rust | TypeScript | What must match |
|---|---|---|
| `meq-core/src/model.rs` | `ui/shared/model.ts` | limits, default values, the list of call apps |
| `meq-core/src/dsp.rs` | `ui/shared/dsp.ts` | the filter curve, digit by digit |

After changing anything in `rust/ui/`, run `node rust/scripts/prepare.mjs` again, or the app keeps using the interface built before.

`build.mjs` also adjusts `index.html` (it removes the CSP `<meta>`, which Tauri sends as a header, loads `bridge.js` before `app.js` and makes the title bar draggable). It **stops with an error** if it can't find those lines, so a change in the page doesn't go unnoticed.

---

## 3. Adding an action

Most actions go through one command, `dispatch`, with a closed list of actions:

1. `meq-core/src/action.rs`: add the variant to `Action` and handle it in `run`, **checking its arguments**.
2. `ui/shared/api.ts`: add the method to `MeqApi`.
3. `ui/bridge.ts`: call `act({ type: 'yourAction', … })`.

If the action needs the shell (file dialogs, hotkeys, updates…), it gets its own command instead:

1. `src-tauri/src/commands.rs`: the command, **checking its arguments**.
2. `src-tauri/src/lib.rs`: its name inside `tauri::generate_handler![…]`.
3. `ui/shared/api.ts` and `ui/bridge.ts`: the method, and `call('your_command', { … })`.

Tauri converts argument names from `camelCase` to `snake_case`, but **not the command name**: write that in `snake_case` in the bridge.

**Never add a generic channel.** No "run this" or "read this file": every action has a name and checks what it receives.

---

## 4. Texts and translations

The Italian text in the code is also the key for its translation. English lives in `rust/ui/shared/i18n.en.ts` (page) and `rust/crates/meq-core/src/i18n_en.rs` (native side). Add the English text whenever you add or change an Italian one, then run `node rust/scripts/i18n-check.mjs`. It always lists "Preamp" and "dB", which are the same in both languages: anything else is missing.

---

## 5. Never hold the lock while waiting

The state lives in a single lock. **Take it only to read or update the state, never while waiting for something.**

File dialogs, reading the app catalog and installations can take from seconds to minutes, so they run on worker threads: long commands are `async` and use the `blocking(…)` helper in `commands.rs`. Do the same for anything that may take time.

---

## 6. Deadlines live in one place

Short deadlines (applying a change, updating the engine, sending the state to the page) are checked by **one thread** every 16 ms, in `start_ticker`. If you need a new one, add it there instead of starting a thread that sleeps.

---

## 7. Numbers must come out as in JavaScript

`meq_core::dsp::to_fixed` reproduces `Number.prototype.toFixed`, so that numbers written by the native side match, digit by digit, the ones shown on the page. Use it wherever a number ends up in a file or a command, never `format!("{:.1}")`.

---

## 8. Don't break the settings file

`Settings` and `Profile` use `#[serde(rename_all = "PascalCase")]` to stay compatible with the `settings.json` of older versions. If you add a field, make sure `sanitize_settings` gives it a fallback value: the file may come from an older version.

Keys that are no longer used are **ignored, not rejected**: files must stay readable between older and newer versions.

---

## 9. Other operating systems

MinimalEQ is made for Windows. The code for Linux exists but has never been tried on a real machine, and on macOS the audio part is missing.

To add a system, implement the traits in `meq-core/src/platform.rs` in a new file of `meq-platform`, and connect it in `load_platform`. Optional features (`per_app`, `spectrum`, `analysis`, `catalog`, `setup`) are `Option`: leave what the system can't do as `None`, and the interface hides it.

---

## 10. Tests

`cargo test --workspace` covers the behaviour that matters most: automatic profile switching, unsaved edits, importing profiles, damaged or old settings files, guided setup, per-app EQ (alignment, level and cancellation), filters, smart analysis, the app catalog and signature checks.

**The window, the tray icon, the installer and real audio have to be checked by hand.** If you touch the audio engine, listen to an app with its own profile while something else is playing, and check `%APPDATA%\MinimalEQ\engine.log`.
