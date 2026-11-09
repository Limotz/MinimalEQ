# Lavorare su MinimalEQ

Questo documento è per chi mette le mani nel codice: **le regole da rispettare perché non si rompa
niente**, cosa è coperto da prove automatiche e cosa invece va collaudato a mano.

Per prerequisiti e comandi: [`rust/README.md`](rust/README.md). Per il quadro d'insieme e come
funziona l'audio: [`README.md`](README.md).

---

## 1. Dove sta cosa

| la cosa è… | va in |
|---|---|
| dati, regole, calcoli, niente I/O | `rust/crates/meq-core` (e scrivici una prova) |
| parla col sistema operativo | `rust/crates/meq-platform`, dietro un tratto di `platform.rs` |
| riguarda finestra, comandi, icona, dialoghi | `rust/src-tauri` |
| si vede nella pagina | `rust/ui/renderer` |
| dati/DSP/contratto che servono **anche** alla pagina | `rust/ui/shared` **e** `meq-core` (vedi §2) |

Se una cosa può stare in `meq-core`, mettila lì: è l'unica parte che si prova in automatico e
l'unica che non dipende né dal sistema né dall'interfaccia.

---

## 2. Tre file esistono in doppio, e devono restare d'accordo

`model`, `dsp` e `api` esistono in Rust (`meq-core/src/`) e in TypeScript (`rust/ui/shared/`).
Non è una svista: il nativo decide e applica, ma la pagina deve validare gli stessi dati e
disegnare la stessa curva che si sente. Se tocchi uno, controlla il gemello.

| Rust | TypeScript | cosa deve combaciare |
|---|---|---|
| `meq-core/src/model.rs` | `ui/shared/model.ts` | nomi dei campi, limiti, elenco app di chiamata |
| `meq-core/src/dsp.rs` | `ui/shared/dsp.ts` | la curva dei filtri, cifra per cifra |
| `meq-core/src/api.rs` | `ui/shared/api.ts` | nomi dei campi di stato e nomi dei canali |

Dopo aver toccato `rust/ui/**`, rilancia `node rust/scripts/prepare.mjs`: altrimenti l'app usa
ancora l'interfaccia compilata di prima.

Della pagina `build.mjs` cambia tre cose, e **si lamenta se non le trova** (così un cambio in
`index.html` non passa inosservato): toglie il `<meta>` della CSP (la mette Tauri
nell'intestazione, col suo nonce), carica `bridge.js` prima di `app.js`, aggiunge
`data-tauri-drag-region` alla barra del titolo.

---

## 3. Aggiungere un'azione (IPC): quattro posti

1. `rust/ui/shared/api.ts` → la costante in `CH` e il metodo in `MeqApi`
2. `rust/src-tauri/src/commands.rs` → il comando, **con la sua validazione**
3. `rust/src-tauri/src/lib.rs` → il nome dentro `tauri::generate_handler![…]`
4. `rust/ui/bridge.ts` → la chiamata `call('nome_comando', { … })`

I nomi: in TypeScript `camelCase`, in Rust `snake_case`. Tauri converte da solo gli argomenti da
`camelCase` a `snake_case`, ma **il nome del comando no**: va scritto in `snake_case` nel ponte.
Attenzione alle parole riservate di Rust: `final` è diventato `finalEdit`/`final_edit`.

Per controllare di non aver dimenticato un pezzo: i metodi di `MeqApi` devono comparire tutti in
`bridge.ts`, e tutti i comandi chiamati devono stare in `generate_handler!`.

**Mai un canale generico.** Niente "esegui questo" o "leggi questo file": un comando per azione,
ognuno che valida i suoi argomenti.

---

## 4. Il lock non si tiene mai durante un'attesa

Lo stato sta in un solo `Arc<Mutex<Core>>`. Regola fissa: **si prende il lock solo per leggere o
aggiornare lo stato, mai mentre si aspetta qualcosa.**

Finestre di scelta file, lettura del catalogo delle app (fino a 45 s), installazioni (fino a 12
minuti) e letture del registro girano tutti su thread di lavoro: i comandi lunghi sono `async` e
usano l'aiutante `blocking(…)` in `commands.rs`. Se aggiungi qualcosa che può durare, fai lo stesso.

---

## 5. I tempi non usano timer che si richiamano da soli

Le scadenze (`apply_at`, `push_at`) le controlla **un solo filo** ogni 16 ms, in `start_ticker`:
60 ms durante il trascinamento, 50 ms verso il motore, 600 ms per il salvataggio, 16 ms per
l'invio dello stato. Se ti serve una nuova scadenza, aggiungila lì, non con un thread che dorme.

---

## 6. I numeri devono uscire come in JavaScript

`meq_core::dsp::to_fixed` riproduce `Number.prototype.toFixed` (la metà si arrotonda allontanandosi
da zero; Rust userebbe il pari più vicino). Serve perché i valori calcolati dal nativo e
dall'interfaccia devono combaciare cifra per cifra — ed è una prova automatica. Usa `to_fixed`
ovunque un numero finisca in un file o in un comando, mai `format!("{:.1}")`.

---

## 7. Il formato su disco non si tocca

`Settings` e `Profile` usano `#[serde(rename_all = "PascalCase")]` per restare compatibili con il
`settings.json` della 1.x e della 2.0. Se aggiungi un campo: dallo stesso nome che ha in
`model.ts`, e assicurati che `sanitize_settings` gli dia un valore di ripiego, perché il file può
arrivare da una versione più vecchia.

Le chiavi che non servono più **si ignorano, non si rifiutano**: un file scritto da una versione
nuova deve restare leggibile da una vecchia e viceversa. (Es. `PerApp`, che era l'interruttore
dell'EQ per app prima che diventasse sempre attivo.)

---

## 8. Aggiungere un sistema operativo

Si implementano i tratti di `meq-core/src/platform.rs` in un nuovo file di `meq-platform`, e lo si
aggancia in `load_platform`. Il resto dell'app non cambia di una riga.

I tratti opzionali (`per_app`, `spectrum`, `analysis`, `catalog`, `setup`) sono `Option`: quello
che un sistema non sa fare resta `None`, e l'interfaccia nasconde da sé la funzione. È così che
l'EQ per app è "sempre attivo su Windows e assente altrove" senza un solo `if` sul sistema nel
codice dell'app.

---

## 9. Prove automatiche

`cargo test --workspace` esegue **65 prove** (32 in `meq-core`, 33 in `meq-platform`), scritte sul
comportamento vero, non sui dettagli interni:

- regole del cambio automatico (app in primo piano, app che suona, ultima usata);
- modifiche "in prova": su disco va la versione salvata finché non premi Salva; tornare al valore
  di partenza non lascia modifiche in sospeso;
- i canali dell'EQ per app annullano esattamente la curva del profilo di base;
- l'EQ per app è attivo dove c'è il motore e spento dove non c'è, senza impostazioni;
- rinomina che aggiorna predefinito, manuale, attivo e selezionato;
- import che non sovrascrive mai e non ruba le app ad altri profili;
- `settings.json` rovinato o di una versione vecchia (`Flat` → `Predefinito`);
- i passi della configurazione guidata e i loro messaggi d'errore, compreso il caso
  "l'esclusiva non si apre";
- allineamento delle catture, ricampionamento e filtri del motore in esclusiva;
- catalogo delle app, analisi intelligente, spettro, verifica delle firme digitali.

Il livello Tauri (`src-tauri`) non ha prove automatiche: lì la verifica è a mano.

---

## 10. Stato: cosa è provato e cosa no

**Provato:** compilazione senza avvisi, le 65 prove, avvio dell'app con interfaccia disegnata
correttamente, lettura/scrittura delle impostazioni, ~34,6 MB di RAM misurati.

**Mai eseguito davvero:** la costruzione dell'installer, e l'installazione di VB-CABLE con la
richiesta UAC (provabile solo su un PC che non lo ha già). Chi ci mette mano per primo collauda.

**Da sapere:**

- la notifica "continuo a funzionare qui" quando l'app si nasconde nell'area di notifica è una
  notifica di sistema: Windows la mostra solo alle app **installate**, quindi in sviluppo può non
  comparire;
- l'interfaccia gira in WebView2, quindi segue gli aggiornamenti di Windows invece di avere il suo
  Chromium: su Linux (WebKitGTK) e macOS (WKWebView) il CSS potrebbe richiedere ritocchi;
- **macOS** non è una priorità: manca l'audio e il clic sull'icona nel Dock;
- **Linux** è scritto ma non è mai stato provato su una macchina vera.
