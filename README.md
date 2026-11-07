# MinimalEQ 2.0 (Electron)

This is MinimalEQ 1.1 rebuilt with Electron. It works on Windows and Linux; macOS gets the interface without audio for now.
It uses the same `settings.json` as 1.1 (`%APPDATA%\MinimalEQ` on Windows), so your existing profiles carry over.

## Commands

```bash
npm install
npm start            # build and launch in development
npm run typecheck    # check the TypeScript
npm run helper:win   # recompile native/windows/bin/MinimalEQHelper.exe (Windows only)
npm run dist:win     # installer + zip in release/
npm run dist:linux   # AppImage + .deb (run on Linux)
npm run dist:mac     # .dmg (run on macOS)
```

## Structure

```
src/shared/      data, validation, curve calculation (DSP), IPC contract: identical for main and UI
src/main/        main process
  main.ts        window, tray, single instance, startup and shutdown
  security.ts    app:// protocol, CSP, permissions, navigation, IPC sender check
  ipc.ts         one handler per action, with argument validation
  engine.ts      auto-switch logic (same as 1.1) and applying to the backend
  store.ts       asynchronous, debounced, atomic saves
  platform/      one implementation per operating system
    types.ts     AudioBackend / AppMonitor / Autostart interfaces
    windows.ts   Equalizer APO + native helper
    linux.ts     PipeWire filter-chain + pactl/xdotool//proc
    mac.ts       interface ready, audio still to do
src/preload/     contextBridge: exposes only window.meq (never ipcRenderer)
src/renderer/    vanilla TypeScript interface, no frameworks
native/windows/  MinimalEQHelper.cs: audio sessions, foreground window, linking APO (UAC)
resources/       icons (generated with scripts/make-icons.ps1)
```

Adding an operating system means writing a new file in `src/main/platform/`. Nothing else changes.

## Security (Electron checklist)

- Electron isolation is fully on: `contextIsolation`, `sandbox`, and `nodeIntegration: false`.
  - The page cannot use Node.
  - The preload exposes only named functions.
- The page loads through the `app://meq` protocol, not `file://`.
  - It serves only files from the UI folder, with a fixed MIME type list and path-traversal protection.
- The CSP is strict (header + meta): no inline scripts and no network (`connect-src 'none'`).
  - Every outgoing request from the page is blocked.
- Permissions are always denied, and navigation, new windows and webviews are blocked.
- Every IPC message is checked:
  - Sender: it must be the main frame of our window at `app://meq/`.
  - Arguments: types and value ranges.
- `shell.openExternal` only opens one fixed URL (the Equalizer APO download page).
- Fuses (electron-builder `electronFuses`) switch off:
  - `runAsNode`
  - `NODE_OPTIONS`
  - `--inspect`
  - loading code from outside the asar
- They also switch on asar integrity checking.
- The app never runs as administrator. Only the helper asks for elevation (UAC), and only while linking Equalizer APO.

## Performance

- There is one esbuild bundle per process, so only a few files are read at startup.
- The platform module is loaded with a dynamic import.
- There is no application menu (`Menu.setApplicationMenu(null)`).
- The window opens on `ready-to-show` with the theme's colour, so it never flashes white.
- All I/O is asynchronous: files, `reg.exe`, PipeWire and the helper. No synchronous IPC.
- During drag the profile is applied at most every 60 ms, and saving is grouped (600 ms).
- The graph is drawn on a canvas, at most once per frame.

## Linux (PipeWire)

- MinimalEQ starts its own filter-chain: a virtual output called "MinimalEQ" made of `bq_peaking` filters.
- It sets that output as the default.
- Values change in real time with `pw-cli set-param`.
- Requirements: `pipewire`, `wireplumber`, `pipewire-pulse` (`pactl`).
- For the "app in the foreground" rule you also need `xdotool` (X11 only; on Wayland the rule is skipped).
- **Not yet tested on a real Linux machine.**

## Per-app EQ (Windows, experimental)

Every profile with linked apps (except the default one) becomes a channel, and all channels run at the same time.

1. The apps of a channel are moved to a "parking" output where nobody listens.
   - VB-CABLE is recommended.
   - This uses the same unofficial Windows API as EarTrumpet. An app can only be moved after it starts playing.
2. The helper (`native/windows/Engine.cs`) captures each app separately with per-process loopback.
3. It applies the channel's EQ and mixes everything on Windows' default output.
4. Apps without a profile stay on the normal output with the default profile (Equalizer APO).
   - Because APO also processes the engine's output, each channel also applies the inverse of APO's profile.
   - A peaking filter with the opposite gain cancels it exactly.

Measured results:
- Delay: about 40 ms, no underruns. Breakdown: about 27 ms for Windows capture plus the 10 ms queue, and 12 ms for the output buffer.
- At 1 kHz the output matches the profile's curve within 0.1 dB.

When the engine is switched off or MinimalEQ closes, the apps go back to the normal output.
If the helper is killed, the next start restores them using `%APPDATA%\MinimalEQ\routed-apps.txt`.

Known limits:
- Apps that choose an output device themselves (for example Discord with a specific device selected) are not moved.
- Very old apps (MME/waveOut) don't follow the move.

## Setup wizard (Windows)

On first launch, MinimalEQ checks the PC and opens "Configura l'audio" if something is missing. The user only presses buttons: no web searches and no manual configuration.

1. **Equalizer APO**
   - The app downloads it from the official SourceForge project (version 1.4.2 x64).
   - Then it installs it silently (`/S`) and links it to MinimalEQ, with a single UAC prompt.
2. **EQ on the output in use**
   - The app reads from the registry (`MMDevices\...\FxProperties`) which outputs Equalizer APO is active on.
   - If the default output doesn't have it, the app opens Equalizer APO's window and tells you which output to tick.
   - If you later switch to an output without the EQ, the wizard opens again by itself.
3. **Restart**
   - This step appears only after Equalizer APO is activated on a new output. It disappears on its own after the restart.
4. **VB-CABLE** (optional, only for per-app EQ)
   - The app finds the latest pack on vb-audio.com and installs it silently (`-i -h`).
   - Afterwards it restores the default output and microphone, because Windows sometimes switches them to the new cable.
   - VB-CABLE is donationware by VB-Audio Software: the wizard credits it and links to vb-cable.com, as its licence requires.

### Download safety

Downloads use `node:https`, so the interface stays without network access. Only https is allowed, with a size limit and a timeout.

The helper then works on its own copy, running as administrator:
1. It copies the file to a folder in `%windir%\Temp` that only administrators can modify.
2. It checks the copy:
   - Equalizer APO: the MD5 that the project publishes in its SourceForge file feed.
   - VB-CABLE: the Authenticode signature, which must be valid and issued to the VB-Audio certificate (`CN=BUREL VINCENT`, registration number 423 734 177).
3. Only then does it run the installer.

## Saving and reverting profiles

Moving the points is heard immediately, but the changes are only "on trial" until you press **Save** (Ctrl+S). **Revert** (Ctrl+Z) goes back to the last saved version.

- On disk, only the saved versions are written: `Engine.persistable()`.
- When MinimalEQ closes, Equalizer APO is left with the saved version of the active profile.

## Live spectrum (Windows)

The spectrum is **off by default**. You switch it on with the icon at the bottom left of the graph, or in Settings.

- **Capture:** the helper (`Spectrum.cs`) captures the default output in loopback (so already with the EQ applied).
- **Analysis:** it computes an FFT of 4096 samples and sends 96 logarithmic bands 30 times per second.
- **Cost:** about 0.5% of one core in the helper, measured.
- **Drawing:** the interface draws the spectrum on its own canvas, under the curve. Grid, labels and curve are not redrawn every frame.
- **When it runs:** capture only works while the window is visible. In the tray or minimised it does nothing.

## Not ported yet

- Smart analysis (`AnalisiAudio.cs`). The plan is to add it to the Windows helper as an `analyze <pid>` command.
- macOS audio. It needs a virtual audio driver.
