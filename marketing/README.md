# marketing/

Product reveal film for MinimalEQ.

| file | what it is |
|---|---|
| `minimaleq-reveal-1080p60.mp4` | the finished film — 36 s, 1920×1080 @ 60 fps, H.264 + AAC, −14.3 LUFS |
| `minimaleq-reveal-1080p60-silent.mp4` | same picture, no audio, for dropping a licensed track on |
| `minimaleq-reveal-audio.wav` | the soundtrack on its own (48 kHz stereo) |

−14.3 LUFS is YouTube's playback target, so the film is not turned down on upload.

## The cut

| | |
|---|---|
| 0–2.3 s | the signal breathes, a playhead crosses it and uncovers the logo |
| 2.3–4.6 s | logo → **MinimalEQ** → "Sound that finally fits." |
| 5.3–10.0 s | **SHAPE IT** — copy left, window right: the curve draws, a cursor drags a band, the live spectrum rises |
| 10.8–14.3 s | **ONE EACH** — the window slides left, copy crosses to the right, linked apps land, the other profiles' curves ghost in |
| 14.9–18.3 s | **HANDS OFF** — big centred title, window below: the profile switches itself |
| 18.9–23.0 s | **SMART ANALYSIS** — the window dims, the panel listens and proposes a curve |
| 23.5–27.0 s | **MAKE IT YOURS** — dark → light → OLED, accent cycling through the real palette |
| 27.6–31.0 s | **NOTHING TO CONFIGURE** — the setup wizard installs and ticks itself off |
| 31.5–36 s | logo, pay-off, call to action — held long enough to read |

Themes and accent colours are the real ones, read from `rust/ui/shared/model.ts` (`THEMES`, `WAVES`).

## Sound

Synthesized, not sampled, and deliberately soft: air swells for movement, warm
pentatonic bells (A-minor) for events, sub weight for impacts. No noise bursts and
no resonant sweeps. Under it, a 120 BPM bed — pad, round kick, shaker, sub bass —
whose downbeat is pinned to the logo reveal at 2.30 s, so the bar lines fall on the
cuts. The kick drops out between 19 s and 21 s to let the smart-analysis beat breathe.

## Rebuilding it

`scene.html` is the animation: deterministic, driven by `window.seek(t)` with `t` in
seconds (0 → 36). No CSS animation and no wall clock, so every frame is reproducible.

```bash
npm install puppeteer-core
node render.mjs --probe     # 21 key frames into probe/, to eyeball
node render.mjs             # 2160 frames into frames/   (~2.5 min)
node audio.mjs              # audio.wav
ffmpeg -y -framerate 60 -i "frames/f%05d.png" -i audio.wav \
  -filter_complex "[1:a]atrim=0:36,afade=t=out:st=35.1:d=0.9,loudnorm=I=-14:TP=-1.5:LRA=11[a]" \
  -map 0:v -map "[a]" -c:v libx264 -preset slow -crf 16 -pix_fmt yuv420p -profile:v high \
  -c:a aac -b:a 320k -movflags +faststart -shortest master.mp4
```

- **Copy:** the `CAPS` array in `scene.html` (`eye` = kicker, `t` = headline, `s` = sub).
- **Composition:** `LAY` (left / right / centre / bottom-left) and `POSE` (where the window
  sits, second by second).
- **Timing:** every number inside `render(t)` is a second. Move a beat in the picture and
  move the matching cue in `audio.mjs` — the two lists mirror each other.

## Using your own track

```bash
ffmpeg -y -i minimaleq-reveal-1080p60-silent.mp4 -i track.mp3 \
  -filter_complex "[1:a]atrim=0:36,afade=t=out:st=35.1:d=0.9,loudnorm=I=-14:TP=-1.5:LRA=11[a]" \
  -map 0:v -map "[a]" -c:v copy -c:a aac -b:a 320k -shortest final.mp4
```

To keep the sound design and put music underneath it, mix the two first:

```bash
ffmpeg -y -i minimaleq-reveal-audio.wav -i track.mp3 \
  -filter_complex "[1:a]volume=0.5[m];[0:a][m]amix=inputs=2:duration=first[a]" -map "[a]" mix.wav
```

## Assets

`assets.css` (Quicksand) and `assets.js` (the logo) are the product's own files, base64'd
so the page needs no network. Regenerate them from the repo root:

```bash
node -e 'const fs=require("fs");
 const f=fs.readFileSync("rust/ui/renderer/fonts/quicksand-latin-wght-normal.woff2").toString("base64");
 const l=fs.readFileSync("marketing/logo.png").toString("base64");
 fs.writeFileSync("marketing/assets.css",`@font-face{font-family:"Quicksand";font-weight:300 700;src:url(data:font/woff2;base64,${f}) format("woff2-variations");}`);
 fs.writeFileSync("marketing/assets.js",`window.LOGO="data:image/png;base64,${l}";`);'
```

## Note on the copy

The on-screen UI is in English to match the film; the shipping app is in Italian.
The call to action reads "Get MinimalEQ" — swap it for your real wording or URL.
