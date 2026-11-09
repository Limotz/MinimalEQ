# MinimalEQ 2.0 — versione nativa in Rust

Stessa app, stesse funzioni, stesso aspetto della versione Electron che sta in `../src`, ma la
logica non gira più in Node: è un solo eseguibile nativo in Rust. Legge e scrive lo **stesso**
`settings.json` (`%APPDATA%\MinimalEQ`), quindi i profili esistenti si aprono senza conversioni e
le due versioni si possono alternare.

---

## Cosa serve

Su **Windows 10/11** (il sistema dove MinimalEQ fa tutto):

| | Perché | Come |
|---|---|---|
| **Rust** 1.82 o più nuovo | compila l'app | [rustup.rs](https://rustup.rs) — toolchain `x86_64-pc-windows-msvc` (quella predefinita) |
| **Build Tools di Visual Studio**, carico "Sviluppo di applicazioni desktop con C++" | il linker di MSVC, che serve a Rust | [visualstudio.microsoft.com/downloads](https://visualstudio.microsoft.com/downloads/) |
| **Node.js** 18 o più nuovo | compila l'interfaccia con esbuild | [nodejs.org](https://nodejs.org) |
| **WebView2 Runtime** | disegna l'interfaccia | già presente su Windows 11 e sui Windows 10 aggiornati; se manca: [developer.microsoft.com/microsoft-edge/webview2](https://developer.microsoft.com/microsoft-edge/webview2/) |

Equalizer APO e VB-CABLE **non** vanno installati a mano: se mancano, al primo avvio l'app li
scarica, li verifica e li installa da sola (una sola richiesta di permessi).

Su **Linux** servono anche `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`
e, per far funzionare l'audio, `pipewire` + `wireplumber` + `pipewire-pulse` (`pactl`) e
`xdotool` per la regola "app in primo piano". Il codice c'è ma **non è mai stato provato su una
macchina Linux vera** (vale anche per la versione Electron).

---

## Da zero, dopo un `git clone`

Tre cose non stanno nel repo perché si rigenerano (`node_modules/`, `rust/target/`,
`rust/ui/dist/`), quindi la prima volta:

```bash
npm install                  # esbuild, dalla radice del repo
cd rust
node scripts/prepare.mjs     # compila l'interfaccia
cargo run                    # compila e avvia l'app
```

`scripts/prepare.mjs` compila l'**interfaccia**. Non c'è più nessun programma di supporto da
compilare: audio, catalogo, configurazione e installazioni sono tutti in Rust.

`cargo run` la prima volta scarica ~480 crates e compila per qualche minuto; dopo, le
ricompilazioni sono di pochi secondi.

---

## Comandi di tutti i giorni

```bash
cd rust
cargo run                  # avvia in sviluppo   <- l'equivalente di "npm start"
node scripts/prepare.mjs   # ricompila l'interfaccia (serve se tocchi src/renderer, src/shared o ui/)
cargo test --workspace     # 64 prove su dati, DSP, motore, catalogo, firme e configurazione guidata
cargo build --release      # eseguibile ottimizzato in target/release/minimaleq.exe
```

Se cambi solo codice Rust basta `cargo run`: l'interfaccia è già compilata.

Edizione Lite (senza EQ per app, Analisi intelligente e spettro):

```bash
node scripts/prepare.mjs --lite
cargo run --features lite
```

### Programma di installazione

Serve `tauri-cli`, una volta sola:

```bash
cargo install tauri-cli --version "^2" --locked   # qualche minuto di compilazione
cargo tauri build                                 # -> target/release/bundle/nsis/*.exe
```

`cargo tauri build` lancia da solo `scripts/prepare.mjs --prod`, quindi l'interfaccia viene
ricompilata prima del pacchetto. Dentro il pacchetto finiscono l'eseguibile e le icone.

C'è anche `cargo tauri dev`, uguale a `cargo run` ma con `prepare.mjs` fatto in automatico.

### Mentre gira

- La finestra si chiude **nell'area di notifica**: per uscire davvero, tasto destro sull'icona
  accanto all'orologio → *Esci*. Uscendo, Equalizer APO resta senza filtri.
- Le impostazioni stanno in `%APPDATA%\MinimalEQ\settings.json`, le stesse della versione
  Electron e della 1.x.
- Un secondo avvio non apre una seconda finestra: riporta davanti quella che c'è già.
- `minimaleq.exe --hidden` parte direttamente nell'area di notifica (è così che si avvia da solo
  con Windows).
- `minimaleq.exe --restore` (senza finestra) rimette l'uscita predefinita di prima: lo lancia
  Windows al primo accesso dopo un crash. `minimaleq.exe --admin …` lo usa l'app stessa per le
  installazioni come amministratore: non va lanciato a mano.

---

## Com'è fatta

```
rust/
  crates/meq-core/      dati, DSP, motore dei profili, salvataggio, configurazione guidata
    model.rs            profili e impostazioni + validazione   (= src/shared/model.ts)
    dsp.rs              curva dei filtri peaking RBJ           (= src/shared/dsp.ts)
    api.rs              contratto con l'interfaccia            (= src/shared/api.ts)
    engine.rs           cambio automatico, modifiche in prova  (= src/main/engine.ts)
    store.rs            salvataggio raggruppato e atomico      (= src/main/store.ts)
    setup.rs            i passi della configurazione guidata   (= src/main/setup.ts)
    platform.rs         i tratti che ogni sistema implementa   (= src/main/platform/types.ts)
    apply.rs            scrittura del profilo su un thread a parte
  crates/meq-platform/  tutto quello che tocca il sistema operativo
    windows/apo.rs      Equalizer APO                          (= platform/windows.ts)
    windows/setup.rs    download e installazioni
    windows/admin.rs    installazioni e collegamento come amministratore (--admin)
    windows/excl/       motore nuovo: cattura per processo, mix, uscita in esclusiva
    windows/apps.rs     app in primo piano, che suonano e aperte
    windows/catalog.rs  catalogo delle app con icone
    windows/sysinfo.rs  stato di Equalizer APO, uscite e VB-CABLE
    windows/spectrum.rs + analysis.rs   spettro dal vivo e analisi intelligente
    linux.rs            PipeWire filter-chain                  (= platform/linux.ts)
    mac.rs              interfaccia pronta, audio da fare      (= platform/mac.ts)
    download.rs         https con limiti e MD5                 (= src/main/download.ts)
  src-tauri/            la finestra: comandi, icona, finestre di messaggio
    commands.rs         un comando per azione, con validazione (= src/main/ipc.ts)
    core.rs + lib.rs    avvio, stato, tempi, uscita            (= src/main/main.ts)
    tray.rs             icona nell'area di notifica
    capabilities/       i permessi di Tauri, uno per uno
  ui/
    bridge.ts           ricrea `window.meq` sopra i comandi di Tauri (= src/preload/preload.ts)
    build.mjs           compila l'interfaccia di `../src/renderer`
```

### L'interfaccia non è stata duplicata

`ui/build.mjs` compila **la stessa** interfaccia della versione Electron (`src/renderer` +
`src/shared`): niente copie da tenere allineate, una correzione vale per entrambe le versioni.
Al posto del preload c'è `ui/bridge.ts`, che espone lo stesso `window.meq` chiamando i comandi di
Tauri. Della pagina cambiano solo tre righe, generate al volo:

1. la CSP la mette Tauri nell'intestazione (col suo nonce), quindi il `<meta>` viene tolto;
2. `bridge.js` si carica prima di `app.js`;
3. la barra del titolo prende `data-tauri-drag-region`, e i tre pulsanti della finestra li
   disegna `window.css` (in Electron li metteva `titleBarOverlay`).

Per questo `node ui/build.mjs` va rifatto anche quando modifichi la versione Electron.

### Il motore audio è in Rust

Prima l'audio su Windows lo faceva un programma di supporto in C# (`MinimalEQHelper.exe`, da
`../native/windows/*.cs`, ancora usato dalla versione Electron). Nella versione Rust è stato
portato tutto: cattura per processo in WASAPI, mix, uscita in esclusiva, spettro, analisi,
catalogo, configurazione e installazioni. Il motore di oggi a VB-CABLE del C# non c'è più:
l'EQ per app usa sempre il motore nuovo, e se non può funzionare sull'uscita scelta lo dice e
resta spento (l'EQ su tutto l'audio continua con Equalizer APO).

---

## Cosa cambia davvero

| | Electron | Rust |
|---|---|---|
| Logica, profili, DSP, IPC | Node + V8 | nativo |
| Interfaccia | Chromium completo | WebView2 (già nel sistema) |
| Processi | 5+ (main, GPU, renderer, utility…) | 1 (+ WebView2) |
| RAM a riposo | ~150-250 MB (tipico, non misurato qui) | **34,6 MB** (misurati) |
| Programma di installazione | **115,8 MB** (misurati) | **2,59 MB** (misurati) |

**Nota onesta sull'interfaccia:** con Tauri la pagina gira in WebView2, non in un'interfaccia
nativa. Quello che diventa nativo è tutto il resto (logica, audio, IPC, salvataggio) e spariscono
Node e Chromium: il guadagno è nel **costo a riposo**, non nella latenza audio, che resta identica
perché il motore è lo stesso. Se serve nativo anche il disegno della finestra, la strada è
un'interfaccia in `egui`: il grafico e lo spettro sono già disegnati su canvas, quindi si
trasportano quasi uguali.

## Scelte che vale la pena conoscere

- **Niente timer che si richiamano da soli.** I `setTimeout` di Electron sono diventati scadenze
  (`apply_at`, `push_at`) che un solo filo controlla ogni 16 ms: stessi tempi (60 ms in
  trascinamento, 50 ms verso il motore, 600 ms per il salvataggio), nessuna closure ricorsiva.
- **Il lock non si tiene mai durante un'attesa.** Finestre di scelta file, lettura del menu Start
  (fino a 45 s), installazioni (fino a 40 minuti) e lettura del registro girano su thread di
  lavoro; il lock si prende solo per aggiornare lo stato.
- **Il salvataggio prepara il JSON quando la modifica avviene**, così il thread che scrive non
  deve richiamare il motore: un lock in meno e nessun rischio di blocco incrociato.
- **`to_fixed`** riproduce l'arrotondamento di `Number.toFixed` di JavaScript (la metà si
  allontana da zero, Rust userebbe il pari più vicino): il file di Equalizer APO scritto dalle due
  versioni è identico cifra per cifra.
- **Sicurezza**: la pagina non ha rete (`connect-src` solo verso l'IPC), i permessi di Tauri sono
  elencati uno per uno in `src-tauri/capabilities/default.json` (niente filesystem, niente shell),
  `shell.openExternal` diventa `open_link_safe`, che apre solo i due indirizzi ufficiali, e
  l'app non gira mai come amministratore: si rilancia come amministratore (`--admin`) solo per
  installare o collegare Equalizer APO e VB-CABLE, e quella copia esce appena ha finito.

---

## Stato: cosa è pronto e cosa no

Tutti i 38 metodi del contratto `MeqApi` sono portati e collegati, e le 64 prove di `cargo test`
passano. Su Windows sono stati provati in esecuzione EQ per app col motore nuovo, spettro dal
vivo, analisi intelligente, catalogo delle app e configurazione guidata. Restano da provare:

- **Installazioni come amministratore**: Equalizer APO, VB-CABLE e collegamento con la richiesta
  UAC si possono provare davvero solo su un PC che non li ha ancora.
- **Avviso di Windows**: quando l'app si nasconde nell'area di notifica manda una notifica di
  sistema (come il fumetto di Electron). Windows le mostra solo alle app **installate**: durante
  lo sviluppo, lanciando l'eseguibile a mano, può non comparire. Dall'installer funziona.
- **macOS**: non è una priorità e non è stato provato. Manca l'audio (come nella versione
  Electron: servirebbe un driver audio virtuale) e il clic sull'icona nel Dock.
- **Linux**: portato riga per riga, mai provato.
