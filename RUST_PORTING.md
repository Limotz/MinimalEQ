# MinimalEQ: la versione nativa in Rust

Questo documento è per chi lavora sul repo. Racconta **cosa è stato portato da Electron a Rust,
cosa no e perché**, come si avvia e si costruisce la versione Rust, e le poche regole da
rispettare perché le due versioni restino allineate.

La guida operativa breve (prerequisiti, comandi) sta in [`rust/README.md`](rust/README.md).
Qui c'è il contesto che serve prima di mettere le mani al codice.

---

## 1. In due righe

Nel repo convivono **due contenitori per la stessa app**:

| | dove | cosa gira |
|---|---|---|
| **Electron** (quella di oggi) | `src/`, `build.mjs`, `package.json` | logica in Node, interfaccia in Chromium |
| **Rust** (la porta nativa) | `rust/` | logica nativa, interfaccia in WebView2 via Tauri |

Le due versioni **condividono l'interfaccia** (`src/renderer` + `src/shared`) e **lo stesso
`settings.json`** (`%APPDATA%\MinimalEQ`), quindi si possono alternare sullo stesso PC senza
convertire niente. Il motore audio nativo (`native/windows`) è lo stesso per entrambe.

---

## 2. Cosa è stato portato

Tutto il processo principale di Electron, file per file. Il nome del file Rust corrisponde a
quello TypeScript apposta, per poterli confrontare a colpo d'occhio.

| Electron | Rust | Contenuto |
|---|---|---|
| `src/shared/model.ts` | `rust/crates/meq-core/src/model.rs` | profili, impostazioni, validazione, file `.meq` |
| `src/shared/dsp.ts` | `rust/crates/meq-core/src/dsp.rs` | curva dei filtri peaking RBJ, preamp automatico |
| `src/shared/api.ts` | `rust/crates/meq-core/src/api.rs` | il contratto con l'interfaccia |
| `src/shared/edition.ts` | `rust/crates/meq-core/src/edition.rs` | Pro / Lite |
| `src/main/engine.ts` | `rust/crates/meq-core/src/engine.rs` | cambio automatico, modifiche "in prova", canali EQ per app |
| `src/main/store.ts` | `rust/crates/meq-core/src/store.rs` | salvataggio raggruppato e atomico |
| `src/main/setup.ts` | `rust/crates/meq-core/src/setup.rs` | i passi della configurazione guidata |
| `src/main/platform/types.ts` | `rust/crates/meq-core/src/platform.rs` | i tratti che ogni sistema implementa |
| `src/main/platform/windows.ts` | `rust/crates/meq-platform/src/windows/` | Equalizer APO, helper, installazioni |
| `src/main/platform/linux.ts` | `rust/crates/meq-platform/src/linux.rs` | PipeWire filter-chain |
| `src/main/platform/mac.ts` | `rust/crates/meq-platform/src/mac.rs` | solo interfaccia, audio assente |
| `src/main/download.ts` | `rust/crates/meq-platform/src/download.rs` | https con limiti e MD5 |
| `src/main/platform/common.ts` | `rust/crates/meq-platform/src/run.rs` | avvio di programmi senza shell |
| `src/main/ipc.ts` | `rust/src-tauri/src/commands.rs` | un comando per azione, con validazione |
| `src/main/main.ts` | `rust/src-tauri/src/lib.rs` + `core.rs` | avvio, stato, tempi, uscita, finestra |
| (tray in `main.ts`) | `rust/src-tauri/src/tray.rs` | icona nell'area di notifica |
| `src/main/security.ts` | `tauri.conf.json` + `capabilities/` | CSP e permessi (meccanismo diverso, stesso scopo) |
| `src/preload/preload.ts` | `rust/ui/bridge.ts` | ricrea `window.meq` |
| `src/renderer/**` | **riusato così com'è** | l'interfaccia non è stata duplicata |

**Funzioni: tutte.** I 38 metodi di `MeqApi` sono implementati e collegati: profili, cambio
automatico, modifiche in prova con Salva/Annulla, import/export `.meq`, app collegate, selettore
app con icone, EQ per app, motore esclusivo, spettro dal vivo, analisi intelligente,
configurazione guidata, temi e colore delle onde, avvio automatico, area di notifica, finestre di
messaggio, Equalizer APO, PipeWire.

### Cosa NON è stato riscritto, di proposito

**Il motore audio.** `native/windows/*.cs` (→ `MinimalEQHelper.exe`) era **già nativo**: cattura
per processo in WASAPI, mix, uscita in modalità esclusiva, FFT dello spettro, analisi, lettura
della configurazione audio di Windows. Parla con l'app su stdin/stdout con righe di testo.

La versione Rust **riusa lo stesso helper con lo stesso protocollo**. Riscriverlo non cambierebbe
di un campione il percorso dell'audio e vorrebbe dire rifare da zero ~250 KB di codice WASAPI già
provato sul campo. Quello che è passato a Rust è il livello Node che ci stava sopra.

Conseguenza pratica: **la latenza e la resa audio sono identiche** nelle due versioni. Il guadagno
della porta è il costo a riposo, non il suono.

---

## 3. Avviare in sviluppo

Prerequisiti (Windows): **Rust 1.82+** ([rustup](https://rustup.rs), toolchain MSVC), **Build
Tools di Visual Studio** con il carico "Sviluppo di applicazioni desktop con C++" (serve il
linker), **Node.js 18+**, **WebView2 Runtime** (già presente su Windows 11 e Windows 10
aggiornati). Non serve installare .NET: l'helper C# si compila con il compilatore che Windows ha
già dentro.

Dopo un `git clone` (quattro cose si rigenerano e non stanno nel repo: `node_modules/`,
`native/windows/bin/`, `rust/target/`, `rust/ui/dist/`):

```bash
npm install                  # esbuild, dalla radice del repo
cd rust
node scripts/prepare.mjs     # compila MinimalEQHelper.exe e l'interfaccia
cargo run                    # compila e avvia l'app   <- l'equivalente di "npm start"
```

La prima compilazione scarica ~480 crates e dura qualche minuto; le successive sono di secondi.

**`scripts/prepare.mjs` non è facoltativo al primo giro**: compila il programma di supporto
nativo. Senza, l'app parte ma restano fuori uso cambio automatico, EQ per app, spettro, analisi e
configurazione guidata (e lo dice nell'interfaccia).

Poi, nel lavoro di tutti i giorni:

| hai toccato | cosa rilanciare |
|---|---|
| solo codice Rust (`rust/crates`, `rust/src-tauri`) | `cargo run` |
| `src/renderer`, `src/shared`, `rust/ui` | `node scripts/prepare.mjs` poi `cargo run` |
| `native/windows/*.cs` | `node scripts/prepare.mjs` (ricompila l'helper da solo) |

Comandi utili:

```bash
cargo test --workspace            # le 40 prove (serve --workspace: vedi nota sotto)
cargo build --release             # eseguibile ottimizzato
node scripts/helper.mjs --force   # ricompila l'helper anche se sembra aggiornato
node scripts/prepare.mjs --lite   # interfaccia dell'edizione Lite
cargo run --features lite         # app dell'edizione Lite
```

> **Nota su `cargo test`.** Il workspace ha `default-members = ["src-tauri"]`, così `cargo run` e
> `cargo build` fanno l'app senza dover scrivere `-p minimaleq`. Il rovescio è che un `cargo test`
> secco proverebbe **solo** `src-tauri`, che non ha prove: usa sempre **`cargo test --workspace`**.

### Mentre gira

- La **X chiude nell'area di notifica**: per uscire davvero, tasto destro sull'icona → *Esci*.
  Uscendo, l'helper riporta le app spostate all'uscita normale ed Equalizer APO resta senza filtri.
- Un secondo avvio non apre una seconda finestra: riporta davanti quella che c'è.
- `minimaleq.exe --hidden` parte direttamente nell'area di notifica (così fa l'avvio automatico).
- Le impostazioni stanno in `%APPDATA%\MinimalEQ\settings.json`, **le stesse della versione
  Electron**: attenzione a non tenere aperte le due versioni insieme, si pestano i piedi.

---

## 4. Costruire il pacchetto

```bash
cargo install tauri-cli --version "^2" --locked   # una volta sola, qualche minuto
cd rust
cargo tauri build                                 # -> target/release/bundle/nsis/*.exe
```

`cargo tauri build` lancia da solo `scripts/prepare.mjs --prod`, quindi helper e interfaccia sono
sempre ricompilati prima del pacchetto: **non può uscire un installer senza motore** (era un
problema vero della versione Electron, risolto allo stesso modo in `build.mjs`). Nel pacchetto
finiscono eseguibile, interfaccia, icone e `MinimalEQHelper.exe`.

C'è anche `cargo tauri dev`, uguale a `cargo run` ma con `prepare.mjs` automatico.

> **Non ancora verificato:** alla data di scrittura `cargo tauri build` non è mai stato eseguito
> fino in fondo. La configurazione NSIS c'è ed è coerente con i percorsi che il codice cerca a
> runtime, ma il primo che lo lancia è anche il primo che lo collauda. Dopo, aggiornate qui la
> dimensione reale dell'installer.

---

## 5. Regole per non rompere niente

### 5.1 L'interfaccia è condivisa: una modifica vale per due

`rust/ui/build.mjs` compila **la stessa** interfaccia della versione Electron. Non ci sono copie.
Quindi:

- se tocchi `src/renderer` o `src/shared`, stai modificando **entrambe** le versioni;
- dopo averlo fatto, rilancia `node rust/scripts/prepare.mjs`, altrimenti nella versione Rust
  vedi ancora quella vecchia;
- della pagina `build.mjs` cambia solo tre cose, e si lamenta se non le trova (così un cambio in
  `index.html` non passa inosservato): toglie il `<meta>` della CSP (la mette Tauri
  nell'intestazione, col suo nonce), carica `bridge.js` prima di `app.js`, aggiunge
  `data-tauri-drag-region` alla barra del titolo.

### 5.2 Aggiungere un'azione (IPC): sei posti

Una nuova azione dell'interfaccia va aggiunta **in sei punti**: il primo vale per entrambe le
versioni, poi due per Electron e tre per Rust.

1. `src/shared/api.ts` → la costante in `CH` e il metodo in `MeqApi` *(condiviso)*
2. `src/preload/preload.ts` → la riga per Electron
3. `src/main/ipc.ts` → il gestore di Electron
4. `rust/src-tauri/src/commands.rs` → il comando Rust, **con la stessa validazione**
5. `rust/src-tauri/src/lib.rs` → il nome dentro `tauri::generate_handler![…]`
6. `rust/ui/bridge.ts` → la chiamata `call('nome_comando', { … })`

I nomi: in TypeScript `camelCase`, in Rust `snake_case`. Tauri converte da solo gli argomenti da
`camelCase` a `snake_case`, ma **il nome del comando no**: va scritto in `snake_case` nel ponte.
Attenzione alle parole riservate di Rust: `final` è diventato `finalEdit`/`final_edit`.

Per controllare di non aver dimenticato un pezzo, i metodi di `MeqApi` devono comparire tutti in
`bridge.ts` e tutti i comandi chiamati devono stare in `generate_handler!`.

### 5.3 Il lock non si tiene mai durante un'attesa

Lo stato sta in un solo `Arc<Mutex<Core>>`. Regola fissa: **si prende il lock solo per leggere o
aggiornare lo stato, mai mentre si aspetta qualcosa.**

Finestre di scelta file, lettura del catalogo delle app (fino a 45 s), installazioni (fino a 40
minuti), lettura del registro e `link()` di Equalizer APO girano tutti su thread di lavoro: i
comandi lunghi sono `async` e usano l'aiutante `blocking(…)` in `commands.rs`. Se aggiungi
qualcosa che può durare, fai lo stesso.

### 5.4 I tempi non usano timer che si richiamano da soli

I `setTimeout` di Electron sono diventati scadenze (`apply_at`, `push_at`) che **un solo filo**
controlla ogni 16 ms in `start_ticker`. I tempi sono gli stessi dell'originale: 60 ms durante il
trascinamento, 50 ms verso l'helper, 600 ms per il salvataggio, 16 ms per l'invio dello stato.
Se ti serve una nuova scadenza, aggiungila lì, non con un thread che dorme.

### 5.5 I numeri devono uscire come in JavaScript

`meq_core::dsp::to_fixed` riproduce `Number.prototype.toFixed` (la metà si arrotonda allontanandosi
da zero; Rust userebbe il pari più vicino). Serve perché il file che le due versioni scrivono per
Equalizer APO è identico cifra per cifra — ed è una prova automatica. Usa `to_fixed` ovunque un
numero finisca in un file o in un comando, mai `format!("{:.1}")`.

### 5.6 Il formato su disco non si tocca

`Settings` e `Profile` usano `#[serde(rename_all = "PascalCase")]` per restare compatibili con il
`settings.json` della 1.x e della 2.0 Electron. Se aggiungi un campo: dallo stesso nome che ha in
`model.ts`, e assicurati che `sanitize_settings` gli dia un valore di ripiego, perché il file può
arrivare da una versione più vecchia.

### 5.7 Aggiungere un sistema operativo

Si implementano i tratti di `meq-core/src/platform.rs` in un nuovo file di `meq-platform`, e lo si
aggancia in `load_platform`. Il resto dell'app non cambia di una riga. È la stessa struttura della
versione Electron.

---

## 6. Prove automatiche

`cargo test --workspace` esegue **40 prove** (31 in `meq-core`, 9 in `meq-platform`), scritte sul
comportamento vero, non sui dettagli interni:

- regole del cambio automatico (app in primo piano, app che suona, ultima usata);
- modifiche "in prova": su disco va la versione salvata finché non premi Salva; tornare al valore
  di partenza non lascia modifiche in sospeso;
- i canali dell'EQ per app annullano esattamente la curva di Equalizer APO;
- rinomina che aggiorna predefinito, manuale, attivo e selezionato;
- import che non sovrascrive mai e non ruba le app ad altri profili;
- `settings.json` rovinato o di una versione vecchia (`Flat` → `Predefinito`);
- il file di Equalizer APO, riga per riga, bypass compreso;
- i messaggi dell'helper (stato motore, configurazione del PC, catalogo, analisi);
- i passi della configurazione guidata e i loro messaggi d'errore.

Il livello Tauri (`src-tauri`) non ha prove automatiche: lì la verifica è a mano.

---

## 7. Stato: cosa è provato e cosa no

**Provato:** compilazione senza avvisi, le 40 prove, avvio dell'app con interfaccia disegnata
correttamente, aggancio dell'helper, lettura/scrittura delle impostazioni, ~34,6 MB di RAM
misurati (contro i 115,8 MB del solo installer di Electron).

**Mai eseguito davvero:** EQ per app (parcheggio su VB-CABLE e mix dei canali), motore esclusivo,
spettro dal vivo, analisi intelligente, configurazione guidata, e la costruzione dell'installer.
Chi ci mette mano per primo collauda.

**Differenze note rispetto a Electron:**

- la notifica "continuo a funzionare qui" quando l'app si nasconde nell'area di notifica è una
  notifica di sistema: Windows la mostra solo alle app **installate**, quindi in sviluppo può non
  comparire;
- l'interfaccia gira in WebView2, quindi segue gli aggiornamenti di Windows invece di avere il suo
  Chromium: su Linux (WebKitGTK) e macOS (WKWebView) il CSS potrebbe richiedere ritocchi;
- **macOS** non è una priorità: manca l'audio (come in Electron) e il clic sull'icona nel Dock;
- **Linux** è portato riga per riga ma non è mai stato provato su una macchina vera (vale anche
  per l'originale).

---

## 8. Se devo scegliere dove scrivere una cosa

| la cosa è… | va in |
|---|---|
| dati, regole, calcoli, niente I/O | `meq-core` (e scrivici una prova) |
| parla col sistema operativo | `meq-platform`, dietro un tratto di `platform.rs` |
| riguarda finestra, comandi, icona, dialoghi | `src-tauri` |
| si vede nella pagina | `src/renderer` — **ricorda che vale anche per Electron** |

Se una cosa può stare in `meq-core`, mettila lì: è l'unica parte che si prova in automatico e
l'unica che non dipende né dal sistema né dall'interfaccia.
