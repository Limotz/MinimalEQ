# marketing/

| file | cos'è |
|---|---|
| `minimaleq-reveal-1080p60.mp4` | il video finito, 20 s, 1920×1080 @ 60 fps, H.264 + AAC, −14,3 LUFS |
| `minimaleq-reveal-1080p60-muto.mp4` | stesso video senza audio, per metterci una canzone tua |
| `minimaleq-reveal-audio.wav` | la traccia audio da sola (48 kHz stereo), se vuoi rimissarla |

L'audio è sintetizzato: effetti (whoosh, impatti, clic, sweep) e una base musicale a 120 BPM,
con la griglia allineata all'impatto del logo a 2,15 s. Non è una canzone con licenza: se ne
vuoi una vera, vedi "Mettere una canzone tua" più sotto.

## Il montaggio

| | |
|---|---|
| 0–2,2 s | il segnale audio vibra, una testina lo attraversa e scopre il logo |
| 2,2–4,0 s | logo → **MinimalEQ** → «Il suono giusto, senza pensarci» |
| 4,3–7,4 s | **IL TUO SUONO** — testo a sinistra, finestra a destra: il cursore trascina una banda |
| 8,0–10,5 s | **OGNI APP, LA SUA** — la finestra scivola a sinistra, il testo passa a destra, entrano le app |
| 11,0–13,8 s | **SENZA PENSARCI** — titolo grande al centro, finestra sotto: il profilo cambia da solo |
| 14,0–17,2 s | **ANALISI INTELLIGENTE** — la finestra si oscura, entra il pannello che ascolta e propone la curva |
| 17,5–20 s | logo, pay-off e invito all'azione |

## Rigenerare il video

`scene.html` è l'animazione: deterministica, pilotata da `window.seek(t)` con `t` in secondi (0 → 20).
Niente CSS animation e niente orologio di sistema, così ogni fotogramma esce sempre identico.

```bash
npm install puppeteer-core
node render.mjs --probe     # 18 fotogrammi chiave in probe/, per controllare
node render.mjs             # 1200 fotogrammi in frames/  (~70 s)
node audio.mjs              # audio.wav
ffmpeg -y -framerate 60 -i "frames/f%05d.png" -i audio.wav \
  -filter_complex "[1:a]atrim=0:20,afade=t=out:st=19.35:d=0.65,loudnorm=I=-14:TP=-1.5:LRA=11[a]" \
  -map 0:v -map "[a]" -c:v libx264 -preset slow -crf 16 -pix_fmt yuv420p -profile:v high \
  -c:a aac -b:a 320k -movflags +faststart -shortest master.mp4
```

- **Testi:** array `CAPS` in `scene.html` (`eye` = occhiello, `t` = titolo, `s` = sottotitolo).
- **Posizioni:** `LAY` (sinistra / destra / centro) e `POSE` (dove sta la finestra, secondo per secondo).
- **Tempi:** i numeri dentro `render(t)` sono secondi. Se sposti un tempo nel video,
  sposta la battuta corrispondente in `audio.mjs`: le due liste si rispecchiano.

## Mettere una canzone tua

```bash
ffmpeg -y -i minimaleq-reveal-1080p60-muto.mp4 -i canzone.mp3 \
  -filter_complex "[1:a]atrim=0:20,afade=t=out:st=19.35:d=0.65,loudnorm=I=-14:TP=-1.5:LRA=11[a]" \
  -map 0:v -map "[a]" -c:v copy -c:a aac -b:a 320k -shortest finale.mp4
```

Per tenere gli effetti e aggiungere la musica sotto, missa prima le due tracce:

```bash
ffmpeg -y -i minimaleq-reveal-audio.wav -i canzone.mp3 \
  -filter_complex "[1:a]volume=0.5[m];[0:a][m]amix=inputs=2:duration=first[a]" -map "[a]" mix.wav
```

## Gli asset

`assets.css` (font Quicksand) e `assets.js` (logo) sono i file del prodotto in base64,
così la pagina non ha bisogno di rete. Rigenerarli dalla radice del repo:

```bash
node -e 'const fs=require("fs");
 const f=fs.readFileSync("src/renderer/fonts/quicksand-latin-wght-normal.woff2").toString("base64");
 const l=fs.readFileSync("logo (1).png").toString("base64");
 fs.writeFileSync("marketing/assets.css",`@font-face{font-family:"Quicksand";font-weight:300 700;src:url(data:font/woff2;base64,${f}) format("woff2-variations");}`);
 fs.writeFileSync("marketing/assets.js",`window.LOGO="data:image/png;base64,${l}";`);'
```
