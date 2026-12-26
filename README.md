<div align="center">

<img src="marketing/logo.png" width="96" alt="MinimalEQ logo">

# MinimalEQ

**A different equalizer for every app, all running at the same time.**<br>
Spotify with its sound, your game with its own, the rest of the PC with your base profile.

![Windows 10 · 11](https://img.shields.io/badge/Windows-10%20%C2%B7%2011-0078d4)
![Version 2.1.2](https://img.shields.io/badge/version-2.1.2-ff6a3d)
![Free](https://img.shields.io/badge/price-free-2ea043)
[![Support on Ko-fi](https://img.shields.io/badge/support-Ko--fi-29abe0)](https://ko-fi.com/minimaleq)
[![Discord](https://img.shields.io/badge/chat-Discord-5865f2)](https://discord.gg/WBDk2EAtQZ)

**[⬇ Download for Windows](https://github.com/Limotz/MinimalEQ/releases)** · [Join the Discord](https://discord.gg/WBDk2EAtQZ) · Coming soon to the Microsoft Store

<img src="docs/img/main-window.png" width="820" alt="The MinimalEQ window: a profile's EQ curve and the apps linked to it">

</div>

---

## What it does

| | |
|---|---|
| 🎚️ **An EQ for every app** | Link a profile to Spotify, a game or your browser. Each one plays with its own sound, all at once, with nothing to switch by hand. |
| 🧠 **Smart analysis** | Listens to an app while you use it, recognises whether it's music, a film, voice or a game (and which kind of game), and suggests a curve made for it. |
| 🎧 **Headphone correction** | Pick your model and MinimalEQ corrects its flaws with AutoEQ measurements, underneath every profile. |
| 🔊 **Volume match and Loudness** | Switching profile changes the colour of the sound, not the volume. At low volume the bass doesn't disappear. |
| 🅰️🅱️ **A/B compare and live spectrum** | Hold to hear the original sound; see where the energy is while you adjust. |
| 🎙️ **No double audio when streaming** | Discord, OBS and screen sharing don't hear your audio twice. Call apps are never touched, so your microphone keeps working as it is. |
| 🪶 **Lightweight** | One native program that lives in the notification area. Nothing to configure by hand. |

## Install

1. Download `MinimalEQ-Setup-2.1.2.exe` from the [Releases](https://github.com/Limotz/MinimalEQ/releases) page and run it.
2. On first launch the guided setup installs **VB-CABLE** by VB-Audio, the virtual audio cable that per-app EQ needs. It asks for administrator permission once. VB-CABLE is donationware: free to use, and if you find it useful you can support VB-Audio at [vb-cable.com](https://vb-audio.com/Cable/).
3. Create a profile, link your apps, close the window. Updates arrive by themselves.

### Requirements

- Windows 10 or 11, 64-bit.
- An audio output that supports exclusive mode. Almost all do: USB headphones, DACs, sound cards, speakers. Some Bluetooth headphones and HDMI outputs don't; if yours is one of them, MinimalEQ tells you why and what to do.

## Privacy

MinimalEQ collects no data and has no accounts. The window cannot connect to the internet. The program only downloads VB-CABLE from VB-Audio's official site and its own updates, which are installed only if they carry our signature. It never runs as administrator and never touches your microphones.

## FAQ

<details>
<summary><b>Is it really free?</b></summary>

Yes, with every feature. If you like it you can buy me a coffee on [Ko-fi](https://ko-fi.com/minimaleq). It's optional, and the app asks rarely (you can turn it off in Settings › Support).
</details>

<details>
<summary><b>Does it work with Bluetooth headphones?</b></summary>

It depends on the model. MinimalEQ plays through your output in exclusive mode, and some Bluetooth headphones don't allow it. If yours don't, MinimalEQ doesn't equalize and tells you so, instead of failing silently.
</details>

<details>
<summary><b>Why does it need VB-CABLE?</b></summary>

Windows' default output becomes VB-CABLE, so all the PC's audio goes there and nobody hears it directly. MinimalEQ captures each app on its own, applies its EQ, mixes everything and plays the result on your real output. That's how every app can have a different EQ at the same time.
</details>

<details>
<summary><b>Do Discord, Teams and Zoom keep working?</b></summary>

Yes. Call apps are never captured, otherwise their microphone would stop working. They play with your base profile.
</details>

<details>
<summary><b>Where are my profiles saved?</b></summary>

In `%APPDATA%\MinimalEQ\settings.json`. You can copy that file to another PC.
</details>

## Feedback

Every report helps make MinimalEQ better. Found a bug or have an idea? Tell us on [Discord](https://discord.gg/WBDk2EAtQZ) or [open an issue](https://github.com/Limotz/MinimalEQ/issues). For a bug, attach the diagnostics file (Settings › Export…).

## Support MinimalEQ

MinimalEQ is free and will stay free. If it's useful to you, [buy me a coffee on Ko-fi](https://ko-fi.com/minimaleq) ☕, or leave a review once it's on the Microsoft Store.

## For developers

How to build it: [rust/README.md](rust/README.md). How to help: [CONTRIBUTING.md](CONTRIBUTING.md). How the audio flows and the security details: [docs/architettura.md](docs/architettura.md) (in Italian).

## Credits

Made by **Limotz** and **ZioMark**, with the help of **Claude** (Anthropic) as an AI coding assistant.

VB-CABLE is a product of [VB-Audio Software](https://vb-audio.com/Cable/), distributed as donationware: if it is useful to you, please consider supporting VB-Audio at [vb-cable.com](https://vb-audio.com/Cable/). Headphone measurements come from [AutoEQ](https://github.com/jaakkopasanen/AutoEq).

## License

MinimalEQ is **free for personal and other noncommercial use**: you can download it, use it and look at the code. You can change it and share it for free, keeping the license. You can’t sell it, or use it or its code to make money. The full terms are the [PolyForm Noncommercial License 1.0.0](LICENSE.md).

Copyright © 2026 Limotz and ZioMark.
