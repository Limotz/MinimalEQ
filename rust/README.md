# MinimalEQ 2.0 — guida operativa

Qui c'è tutta l'app: un solo eseguibile nativo in Rust, con l'interfaccia in WebView2 via Tauri.
Legge e scrive lo **stesso** `settings.json` della 1.x (`%APPDATA%\MinimalEQ`), quindi i profili
esistenti si aprono senza conversioni.

Questo documento è il "come si fa": prerequisiti, comandi, com'è fatto dentro. Per le regole da
rispettare quando si modifica il codice c'è [`../CONTRIBUTING.md`](../CONTRIBUTING.md).

---

## Cosa serve

Su **Windows 10/11** (il sistema dove MinimalEQ fa tutto):

| | Perché | Come |
|---|---|---|
| **Rust** 1.82 o più nuovo | compila l'app | [rustup.rs](https://rustup.rs) — toolchain `x86_64-pc-windows-msvc` (quella predefinita) |
| **Build Tools di Visual Studio**, carico "Sviluppo di applicazioni desktop con C++" | il linker di MSVC, che serve a Rust | [visualstudio.microsoft.com/downloads](https://visualstudio.microsoft.com/downloads/) |
| **Node.js** 18 o più nuovo | compila l'interfaccia con esbuild | [nodejs.org](https://nodejs.org) |
| **WebView2 Runtime** | disegna l'interfaccia | già presente su Windows 11 e sui Windows 10 aggiornati; se manca: [developer.microsoft.com/microsoft-edge/webview2](https://developer.microsoft.com/microsoft-edge/webview2/) |

VB-CABLE **non** va installato a mano: se manca, al primo avvio l'app lo scarica, ne verifica la
firma e lo installa da sola (una sola richiesta di permessi). È l'unico componente esterno che
serve — l'EQ lo applica il motore di MinimalEQ, non più Equalizer APO.

Su **Linux** servono anche `libwebkit2gtk-4.1-dev`, `libayatana-appindicator3-dev`, `librsvg2-dev`
e, per far funzionare l'audio, `pipewire` + `wireplumber` + `pipewire-pulse` (`pactl`) e
`xdotool` per la regola "app in primo piano". Il codice c'è ma **non è mai stato provato su una
macchina Linux vera**.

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
node scripts/prepare.mjs   # ricompila l'interfaccia (serve se tocchi qualcosa sotto ui/)
cargo test --workspace     # 64 prove su dati, DSP, motore, catalogo, firme e configurazione guidata
cargo build --release      # eseguibile ottimizzato in target/release/minimaleq.exe
```

Se cambi solo codice Rust basta `cargo run`: l'interfaccia è già compilata.

Non ci sono edizioni: una sola build, con tutto dentro (EQ per app, Analisi intelligente, spettro
dal vivo). Le funzioni a pagamento si sbloccheranno con una licenza a runtime, non con una
compilazione separata.

### Pacchetti pronti (installer e portable)

```bash
node scripts/dist.mjs              # installer + portable  -> rust/release/
node scripts/dist.mjs --installer  # solo l'installer NSIS
node scripts/dist.mjs --portable   # solo il portable (riusa l'eseguibile già compilato)
```

Produce in `rust/release/`:

| | cos'è |
|---|---|
| `MinimalEQ-Setup-2.0.0.exe` | installer NSIS: voce nel menu Start, disinstallazione, avvio automatico |
| `MinimalEQ-2.0.0-portable.zip` | eseguibile + `resources/`: si scompatta e si lancia, niente da installare |
| `MinimalEQ-Setup-2.0.0.exe.sig` | la firma dell'installer, per l'aggiornamento automatico |
| `latest.json` | il manifest che l'app legge per sapere se c'è una versione nuova |

L'installer esce **firmato**: serve la chiave privata in `~/.tauri/minimaleq.key`, e senza quella
`dist.mjs` si ferma prima di costruire. Come si genera, dove va caricato cosa e come si prova il
giro completo in locale: **[`docs/aggiornamenti.md`](../docs/aggiornamenti.md)**.

Il portable funziona perché `resources()` in `src-tauri/src/lib.rs` cerca le icone **prima**
accanto all'eseguibile: basta che `resources/` resti nella stessa cartella di `minimaleq.exe`.
VB-CABLE però serve comunque, e per installarlo l'app chiede i permessi come sempre.

La CLI di Tauri arriva da `npx @tauri-apps/cli@^2` (binario già compilato, nessuna attesa). Se
preferisci averla come comando `cargo`: `cargo install tauri-cli --version "^2" --locked`, poi
`cargo tauri build` e `cargo tauri dev` funzionano allo stesso modo.

`tauri build` lancia da solo `scripts/prepare.mjs --prod`, quindi l'interfaccia viene ricompilata
e minificata prima del pacchetto.

### Mentre gira

- La finestra si chiude **nell'area di notifica**: per uscire davvero, tasto destro sull'icona
  accanto all'orologio → *Esci*. Uscendo, il motore si ferma e l'audio torna senza filtri.
- Le impostazioni stanno in `%APPDATA%\MinimalEQ\settings.json`, le stesse della 1.x.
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
    model.rs            profili e impostazioni + validazione
    dsp.rs              curva dei filtri peaking RBJ, preamp automatico
    api.rs              il contratto con l'interfaccia
    engine.rs           quale profilo è attivo, canali per app, modifiche in prova
    store.rs            salvataggio raggruppato e atomico
    setup.rs            i passi della configurazione guidata
    platform.rs         i tratti che ogni sistema implementa
    apply.rs            scrittura del profilo su un thread a parte
  crates/meq-platform/  tutto quello che tocca il sistema operativo
    windows/native.rs   l'EQ lo fa il motore: niente componenti di sistema
    windows/setup.rs    download e installazione di VB-CABLE
    windows/admin.rs    la parte da amministratore (--admin)
    windows/excl/       il motore: cattura per processo, mix, uscita in esclusiva
    windows/apps.rs     app in primo piano, che suonano e aperte
    windows/catalog.rs  catalogo delle app con icone
    windows/sysinfo.rs  uscite audio e VB-CABLE
    windows/spectrum.rs + analysis.rs   spettro dal vivo e analisi intelligente
    linux.rs            PipeWire filter-chain
    mac.rs              interfaccia pronta, audio da fare
    download.rs         https con limiti, dimensione massima e timeout
  src-tauri/            la finestra: comandi, icona, finestre di messaggio
    commands.rs         un comando per azione, con validazione
    core.rs + lib.rs    avvio, stato, tempi, uscita
    tray.rs             icona nell'area di notifica
    capabilities/       i permessi di Tauri, uno per uno
  ui/                   l'interfaccia
    renderer/           la pagina: TypeScript puro, senza framework
    shared/             model, dsp e api: i gemelli in TypeScript di meq-core
    bridge.ts           ricrea `window.meq` sopra i comandi di Tauri
    build.mjs           compila tutto in ui/dist con esbuild
```

### L'interfaccia

`ui/build.mjs` compila `renderer/` + `shared/` + `bridge.ts` in `ui/dist`, che è quello che Tauri
serve alla WebView2. `ui/renderer/index.html` resta una pagina leggibile da sola; tre righe le
mette il build, e **si lamenta se non le trova** (così un cambio alla pagina non passa
inosservato):

1. la CSP la mette Tauri nell'intestazione (col suo nonce), quindi il `<meta>` viene tolto;
2. `bridge.js` si carica prima di `app.js`, perché `window.meq` deve esistere per primo;
3. la barra del titolo prende `data-tauri-drag-region`, e i tre pulsanti della finestra li
   disegna `window.css`, generato dal build.

`ui/shared/` contiene i gemelli in TypeScript di `model`, `dsp` e `api`: il nativo decide e
applica, ma la pagina deve validare gli stessi dati e disegnare la stessa curva che si sente.
Se tocchi uno dei due lati, vedi le regole in [`../CONTRIBUTING.md`](../CONTRIBUTING.md).

### Il motore audio è dentro l'eseguibile

Niente processi di supporto da avviare e tenere vivi: cattura per processo in WASAPI, mix, uscita
in esclusiva, spettro, analisi, catalogo, configurazione e installazioni stanno tutte in
`meq-platform` (`windows/excl/` per il motore). L'unico processo esterno che MinimalEQ lancia è
se stesso, con `--admin`, per installare VB-CABLE.

È un motore **solo esclusiva**: se non può aprire l'uscita in quella modalità lo dice chiaramente,
invece di equalizzare a metà. Il perché, e la matematica del mix, sono in
[`../docs/motore-esclusivo.md`](../docs/motore-esclusivo.md).

---

## Quanto costa a riposo

| | misurato |
|---|---|
| Processi | 1 (+ WebView2) |
| RAM a riposo | **34,6 MB** |
| Programma di installazione | **2,59 MB** |

Per confronto, la stessa app in Electron (la versione precedente, ora rimossa dal repo) stava
a ~150-250 MB di RAM e 115,8 MB di installer.

**Nota onesta sull'interfaccia:** con Tauri la pagina gira in WebView2, non in un'interfaccia
nativa. Nativo è tutto il resto (logica, audio, IPC, salvataggio): il guadagno è nel **costo a
riposo**, non nella latenza audio. Se servisse nativo anche il disegno della finestra, la strada è
un'interfaccia in `egui`: il grafico e lo spettro sono già disegnati su canvas, quindi si
trasporterebbero quasi uguali.

## Scelte che vale la pena conoscere

- **Niente timer che si richiamano da soli.** Le scadenze (`apply_at`, `push_at`) le controlla un
  solo filo ogni 16 ms: 60 ms in trascinamento, 50 ms verso il motore, 600 ms per il salvataggio.
- **Il lock non si tiene mai durante un'attesa.** Finestre di scelta file, lettura del menu Start
  (fino a 45 s), installazione di VB-CABLE (fino a 12 minuti) e lettura del registro girano su
  thread di lavoro; il lock si prende solo per aggiornare lo stato.
- **Il salvataggio prepara il JSON quando la modifica avviene**, così il thread che scrive non
  deve richiamare il motore: un lock in meno e nessun rischio di blocco incrociato.
- **`to_fixed`** riproduce l'arrotondamento di `Number.toFixed` di JavaScript (la metà si
  allontana da zero, Rust userebbe il pari più vicino): i valori calcolati dal nativo e
  dall'interfaccia restano identici cifra per cifra.
- **Sicurezza**: la pagina non ha rete (`connect-src` solo verso l'IPC), i permessi di Tauri sono
  elencati uno per uno in `src-tauri/capabilities/default.json` (niente filesystem, niente shell),
  gli indirizzi si aprono solo da `open_link_safe`, e l'app non gira mai come amministratore: si
  rilancia come amministratore (`--admin`) solo per installare VB-CABLE, e quella copia esce
  appena ha finito.

---

## Stato: cosa è pronto e cosa no

Tutti i metodi del contratto `MeqApi` sono implementati e collegati, e le 65 prove di `cargo test`
passano. Su Windows sono stati provati in esecuzione EQ per app, spettro dal vivo, analisi
intelligente, catalogo delle app e configurazione guidata. Restano da provare:

- **Installazione come amministratore**: VB-CABLE con la richiesta UAC si può provare davvero
  solo su un PC che non lo ha ancora.
- **Avviso di Windows**: quando l'app si nasconde nell'area di notifica manda una notifica di
  sistema. Windows le mostra solo alle app **installate**: durante lo sviluppo, lanciando
  l'eseguibile a mano, può non comparire. Dall'installer funziona.
- **macOS**: non è una priorità e non è stato provato. Manca l'audio (servirebbe un driver audio
  virtuale) e il clic sull'icona nel Dock.
- **Linux**: scritto riga per riga, mai provato.
