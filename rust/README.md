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

**Non** serve installare .NET: il programma di supporto in C# si compila con il compilatore che
Windows ha già dentro (`%WINDIR%\Microsoft.NET\Framework64\v4.0.30319\csc.exe`).

Equalizer APO e VB-CABLE **non** vanno installati a mano: se mancano, al primo avvio l'app li
scarica, li verifica e li installa da sola (una sola richiesta di permessi).

Su **Linux** servono anche `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`
e, per far funzionare l'audio, `pipewire` + `wireplumber` + `pipewire-pulse` (`pactl`) e
`xdotool` per la regola "app in primo piano". Il codice c'è ma **non è mai stato provato su una
macchina Linux vera** (vale anche per la versione Electron).

---

## Da zero, dopo un `git clone`

Quattro cose non stanno nel repo perché si rigenerano (`node_modules/`, `native/windows/bin/`,
`rust/target/`, `rust/ui/dist/`), quindi la prima volta:

```bash
npm install                  # esbuild, dalla radice del repo
cd rust
node scripts/prepare.mjs     # compila MinimalEQHelper.exe e l'interfaccia
cargo run                    # compila e avvia l'app
```

`scripts/prepare.mjs` fa due cose: compila il **programma di supporto nativo**
(`MinimalEQHelper.exe`, da `../native/windows/*.cs`) e l'**interfaccia**. L'helper non è
facoltativo: senza di lui restano fuori uso cambio automatico, EQ per app, spettro dal vivo,
analisi intelligente e configurazione guidata (l'app parte lo stesso e lo dice). Si ricompila da
solo soltanto quando i sorgenti C# cambiano.

`cargo run` la prima volta scarica ~480 crates e compila per qualche minuto; dopo, le
ricompilazioni sono di pochi secondi.

---

## Comandi di tutti i giorni

```bash
cd rust
cargo run                  # avvia in sviluppo   <- l'equivalente di "npm start"
node scripts/prepare.mjs   # ricompila helper e interfaccia (serve se tocchi src/renderer, src/shared, ui/ o native/windows/)
node scripts/helper.mjs --force   # ricompila solo l'helper, anche se sembra aggiornato
cargo test --workspace     # 40 prove su dati, DSP, motore, salvataggio e configurazione guidata
cargo build --release      # eseguibile ottimizzato in target/release/minimaleq.exe
```

Se cambi solo codice Rust basta `cargo run`: helper e interfaccia sono già compilati.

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

`cargo tauri build` lancia da solo `scripts/prepare.mjs --prod`, quindi helper e interfaccia
vengono ricompilati prima del pacchetto: non può uscire un installer senza motore. Dentro il
pacchetto finiscono l'eseguibile, l'interfaccia, le icone e `MinimalEQHelper.exe`.

C'è anche `cargo tauri dev`, uguale a `cargo run` ma con `prepare.mjs` fatto in automatico.

### Mentre gira

- La finestra si chiude **nell'area di notifica**: per uscire davvero, tasto destro sull'icona
  accanto all'orologio → *Esci*. Uscendo, Equalizer APO resta senza filtri.
- Le impostazioni stanno in `%APPDATA%\MinimalEQ\settings.json`, le stesse della versione
  Electron e della 1.x.
- Un secondo avvio non apre una seconda finestra: riporta davanti quella che c'è già.
- `minimaleq.exe --hidden` parte direttamente nell'area di notifica (è così che si avvia da solo
  con Windows).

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
    windows/helper.rs   dialogo con MinimalEQHelper.exe
    windows/setup.rs    download e installazioni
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

### Il motore audio resta nativo

Il cuore audio su Windows era **già** nativo: `../native/windows/*.cs`, compilato in
`MinimalEQHelper.exe`, che fa cattura per processo in WASAPI, mix, uscita in esclusiva, spettro
FFT, analisi e lettura della configurazione audio. Parla con l'app su stdin/stdout.

La versione Rust **riusa lo stesso helper, con lo stesso protocollo**: riscriverlo non
cambierebbe di un campione il percorso dell'audio, e farlo a mano vorrebbe dire rifare da zero
~250 KB di codice WASAPI già provato. Quello che è passato a Rust è tutto il resto, cioè quello
che prima girava in Node.

---

## Cosa cambia davvero

| | Electron | Rust |
|---|---|---|
| Logica, profili, DSP, IPC | Node + V8 | nativo |
| Interfaccia | Chromium completo | WebView2 (già nel sistema) |
| Processi | 5+ (main, GPU, renderer, utility…) | 1 + helper |
| RAM a riposo | ~150-250 MB (tipico, non misurato qui) | **34,6 MB** (misurati) |
| Programma di installazione | **115,8 MB** (misurati) | da misurare, atteso sotto i 15 MB |

**Nota onesta sull'interfaccia:** con Tauri la pagina gira in WebView2, non in un'interfaccia
nativa. Quello che diventa nativo è tutto il resto (logica, audio, IPC, salvataggio) e spariscono
Node e Chromium: il guadagno è nel **costo a riposo**, non nella latenza audio, che resta identica
perché il motore è lo stesso. Se serve nativo anche il disegno della finestra, la strada è
un'interfaccia in `egui`: il grafico e lo spettro sono già disegnati su canvas, quindi si
trasportano quasi uguali.

## Scelte che vale la pena conoscere

- **Niente timer che si richiamano da soli.** I `setTimeout` di Electron sono diventati scadenze
  (`apply_at`, `push_at`) che un solo filo controlla ogni 16 ms: stessi tempi (60 ms in
  trascinamento, 50 ms verso l'helper, 600 ms per il salvataggio), nessuna closure ricorsiva.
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
  l'app non gira mai come amministratore: si eleva solo l'helper, e solo durante l'installazione.

---

## Stato: cosa è pronto e cosa no

Tutti i 38 metodi del contratto `MeqApi` sono portati e collegati, e le 40 prove di `cargo test`
passano. Però **molte strade non sono ancora state percorse davvero**:

- **Mai provati in esecuzione**: EQ per app (parcheggio su VB-CABLE e mix dei canali), spettro dal
  vivo, analisi intelligente, configurazione guidata.
- **Avviso di Windows**: quando l'app si nasconde nell'area di notifica manda una notifica di
  sistema (come il fumetto di Electron). Windows le mostra solo alle app **installate**: durante
  lo sviluppo, lanciando l'eseguibile a mano, può non comparire. Dall'installer funziona.
- **macOS**: non è una priorità e non è stato provato. Manca l'audio (come nella versione
  Electron: servirebbe un driver audio virtuale) e il clic sull'icona nel Dock.
- **Linux**: portato riga per riga, mai provato.
