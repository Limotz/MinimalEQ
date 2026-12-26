# Building MinimalEQ

The whole app is here: a single native executable in Rust, with the interface in WebView2 through Tauri.

This page covers what you need, the everyday commands and how the code is laid out. For the rules to follow when changing the code, see [`../CONTRIBUTING.md`](../CONTRIBUTING.md).

---

## What you need

On **Windows 10 or 11**, the system MinimalEQ is made for:

| | Why | Where |
|---|---|---|
| **Rust** 1.82 or newer | builds the app | [rustup.rs](https://rustup.rs), default `x86_64-pc-windows-msvc` toolchain |
| **Visual Studio Build Tools**, "Desktop development with C++" workload | the MSVC linker Rust needs | [visualstudio.microsoft.com/downloads](https://visualstudio.microsoft.com/downloads/) |
| **Node.js** 18 or newer | builds the interface with esbuild | [nodejs.org](https://nodejs.org) |
| **WebView2 Runtime** | draws the interface | already part of Windows 11 and up-to-date Windows 10; otherwise [get it here](https://developer.microsoft.com/microsoft-edge/webview2/) |

You **don't** need to install VB-CABLE by hand: if it is missing, the app offers to download it on first start, checks its signature and installs it, asking for administrator permission once.

On **Linux** you also need `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev` and, for audio, `pipewire`, `wireplumber`, `pipewire-pulse` (`pactl`) and `xdotool`. The code is there, but it has **never been tried on a real Linux machine**.

---

## From a fresh clone

`node_modules/`, `rust/target/` and `rust/ui/dist/` are not in the repository because they are generated, so the first time:

```bash
npm install                  # esbuild and TypeScript, from the repository root
cd rust
node scripts/prepare.mjs     # builds the interface
cargo run                    # builds and starts the app
```

The first build downloads and compiles all the dependencies, so it takes a few minutes. After that it is much faster.

If MinimalEQ is already installed, quit it first (right-click its icon near the clock → *Quit*): only one copy runs at a time. The version you build uses the same settings folder as the installed one, so back up `%APPDATA%\MinimalEQ\settings.json` if you care about your profiles.

---

## Everyday commands

From the `rust` folder:

```bash
cargo run                  # start in development
node scripts/prepare.mjs   # rebuild the interface (needed after changes in ui/)
cargo test --workspace     # all the automatic tests
cargo build --release      # optimised executable: target/release/minimaleq.exe
```

If you only change Rust code, `cargo run` is enough.

There is a single edition with everything in it, and it is free: no paid features and no license keys.

To see the app in English on an Italian Windows, set `MINIMALEQ_LANG=en` before starting it.

### The installer

```bash
node scripts/dist.mjs --notes "What changed."   # the notes the app shows with the update
```

It creates three files in `rust/release/`:

| | What it is |
|---|---|
| `MinimalEQ-Setup-<version>.exe` | the NSIS installer |
| `MinimalEQ-Setup-<version>.exe.sig` | its signature, for automatic updates |
| `latest.json` | the file the app reads to know whether there is a new version |

This is for the maintainers: it needs the private key that signs the updates, and stops without it. To try your changes, `cargo build --release` is all you need. The release steps are in [`docs/aggiornamenti.md`](../docs/aggiornamenti.md) (in Italian).

### While it runs

- Closing the window keeps MinimalEQ **in the notification area**. To really quit, right-click the icon near the clock → *Quit*: the engine stops and the audio goes back to normal, without filters.
- Settings and log are in `%APPDATA%\MinimalEQ` (`settings.json`, `engine.log`).
- Starting it twice doesn't open a second window: it brings back the first one.
- `minimaleq.exe --hidden` starts straight in the notification area; this is how it starts with Windows.
- `--restore`, `--uninstall` and `--admin` are used by the app, Windows and the uninstaller. Don't run them by hand.

---

## How the code is laid out

```
rust/
  crates/meq-core/      data, DSP, profile engine, saving, guided setup
    model.rs            profiles and settings, with their validation
    dsp.rs              filter curves, automatic preamp
    api.rs              the state sent to the interface
    action.rs           the closed list of actions the interface can ask for
    engine.rs           which profile is active, per-app channels, unsaved edits
    store.rs            grouped, atomic saving
    setup.rs            the steps of the guided setup
    platform.rs         the traits each system implements
    apply.rs            applies the profile on its own thread
    i18n.rs, i18n_en.rs texts and their English translation
  crates/meq-platform/  everything that touches the operating system
    analysis.rs         recognises what is playing and proposes a curve
    excl/               engine parts that don't depend on Windows: alignment, filters, buffers
    windows/excl/       the engine: per-app capture, mix, exclusive output
    windows/setup.rs    download and installation of VB-CABLE
    windows/admin.rs    the part that runs as administrator
    windows/apps.rs     apps in the foreground, playing and open
    windows/catalog.rs  the app catalog, with icons
    windows/sysinfo.rs  audio outputs and VB-CABLE
    windows/spectrum.rs, windows/analysis.rs   live spectrum and audio for the smart analysis
    linux.rs            PipeWire filter-chain (untested)
    mac.rs              interface only, audio still missing
  src-tauri/            the window: commands, tray icon, dialogs, overlay, updates
    commands.rs         the commands, with their validation
    core.rs, lib.rs     startup, state, timing, exit
    visitor.rs          you'll see
    capabilities/       Tauri permissions, one by one
  ui/                   the interface
    renderer/           the page: plain TypeScript, no framework
    shared/             data, curve and contract shared with the native side
    bridge.ts           provides `window.meq` on top of the Tauri commands
    build.mjs           builds everything into ui/dist with esbuild
```

### The audio engine is inside the executable

There are no helper programs to start and keep alive: per-app capture, mix, exclusive output, spectrum, analysis and app catalog are all in `meq-platform`. The app starts a second copy of itself, as administrator, only to install or remove VB-CABLE.

The engine works **only in exclusive mode**: if it can't open the output that way, it says so clearly instead of equalising halfway. The reasons, and the maths of the mix, are in [`docs/motore-esclusivo.md`](../docs/motore-esclusivo.md) (in Italian).

### Security

- The page has no network access: its security policy only allows talking to the native side.
- Tauri permissions are listed one by one in `src-tauri/capabilities/default.json`: no file system and no shell.
- The app never runs as administrator, except for the short-lived copy that installs or removes VB-CABLE.
- Updates are installed only if they are signed with our key.

---

## Good to know

- Windows shows the "still running here" notification only for **installed** apps, so it may not appear while developing.
- macOS and Linux are not priorities: see [Other operating systems](../CONTRIBUTING.md#9-other-operating-systems).
