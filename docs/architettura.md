# MinimalEQ — com'è fatto dentro

> La presentazione per chi usa l'app è nel [README](../README.md). Qui c'è com'è fatta dentro.

Equalizzatore per Windows con **un EQ diverso per ogni app**, tutti attivi insieme: Spotify col suo
profilo, il gioco col suo, il resto del PC col profilo di base. Un solo eseguibile nativo in Rust,
nessun componente di sistema da configurare a mano.

Legge lo stesso `settings.json` della 1.x (`%APPDATA%\MinimalEQ`), quindi i profili esistenti si
aprono senza conversioni.

> **Dov'è il codice:** tutto sotto [`rust/`](../rust/). La guida operativa — prerequisiti, comandi,
> com'è fatto dentro — sta in [`rust/README.md`](../rust/README.md). Qui c'è solo il quadro d'insieme.

---

## Com'è fatto

```
rust/
  crates/meq-core/      dati, DSP, motore dei profili, salvataggio, configurazione guidata
  crates/meq-platform/  tutto quello che tocca il sistema: Windows, Linux, macOS
  src-tauri/            la finestra: comandi, icona nell'area di notifica, finestre di messaggio
  ui/
    renderer/           la pagina: TypeScript puro, senza framework
    shared/             dati, DSP e contratto, gemelli in TypeScript di meq-core
    bridge.ts           ricrea `window.meq` sopra i comandi di Tauri
resources/              icone (generate con scripts/make-icons.ps1)
docs/                   note di progetto (motore in esclusiva)
marketing/              video di presentazione e materiali
```

Aggiungere un sistema operativo vuol dire aggiungere un file in `crates/meq-platform/`: il resto
dell'app non sa su cosa sta girando.

Tre file esistono in doppio, in Rust e in TypeScript (`model`, `dsp`, `api`): il nativo decide e
applica, l'interfaccia deve validare gli stessi dati e disegnare la stessa curva che si sente.

---

## Come funziona l'audio (Windows)

L'EQ lo applica **il motore di MinimalEQ**, non un plugin di sistema:

1. L'uscita predefinita di Windows diventa **VB-CABLE**, un cavo audio virtuale: tutto l'audio del
   PC finisce lì, e nessuno lo ascolta.
2. MinimalEQ cattura quel flusso, più separatamente ogni app che ha un profilo
   (loopback per processo).
3. Applica a ciascuna il suo EQ, somma tutto, e applica una volta sola il profilo di base.
4. Suona il risultato sull'uscita vera (cuffie, DAC, casse) in **modalità esclusiva**.

L'esclusiva è il punto chiave: in quella modalità nessun altro programma può catturare quel flusso,
quindi chi guarda una tua diretta o condivisione schermo **non sente l'audio una seconda volta**.

**L'unico requisito è VB-CABLE**, e lo installa l'app al primo avvio (scarica, verifica la firma di
VB-Audio, installa: una sola richiesta di permessi). Equalizer APO non serve più.

Se l'esclusiva non si apre sull'uscita scelta — certe cuffie Bluetooth, certe uscite HDMI, o
l'opzione disattivata nelle proprietà audio di Windows — MinimalEQ **non equalizza** e lo dice
chiaramente, con il motivo e come rimediare.

### App di chiamata

Discord, Teams, Zoom e simili non vengono mai catturate: altrimenti il loro microfono smette di
funzionare. Suonano col profilo di base. L'elenco sta in `meq-core/src/model.rs`.

---

## Sicurezza

- L'app **non gira mai come amministratore**. Si rilancia come amministratore (`--admin`) solo per
  installare VB-CABLE, e quella copia esce appena ha finito.
- La pagina **non ha rete**: la CSP la mette Tauri nell'intestazione, con il suo nonce. Anche gli
  aggiornamenti li scarica il processo nativo, non la pagina: l'interfaccia ha due comandi,
  *guarda* e *aggiorna*, e non vede né l'indirizzo né la firma.
- **Un aggiornamento si installa solo se è firmato con la nostra chiave**: l'installer scaricato
  viene verificato con la chiave pubblica compilata nell'app. Vedi
  [`docs/aggiornamenti.md`](aggiornamenti.md).
- I permessi di Tauri sono elencati uno per uno in `src-tauri/capabilities/default.json`: niente
  filesystem, niente shell.
- **Un comando per azione**, ognuno con la sua validazione: nessun canale generico tipo "esegui
  questo" o "leggi questo file". L'apertura di indirizzi passa da `open_link_safe`, che apre solo
  gli indirizzi ufficiali.
- I file scaricati si verificano da amministratore, su una copia in una cartella di `%windir%\Temp`
  che un programma senza permessi non può modificare: per VB-CABLE la firma Authenticode deve
  essere valida e intestata a VB-Audio.
- Solo le **uscite** audio vengono toccate: gli ingressi (microfoni) mai.

---

## Edizioni e licenza

Una sola build, con tutto dentro e **gratis**: nessuna funzione a pagamento e nessuna licenza da
controllare. Chi vuole può fare una donazione su [Ko-fi](https://ko-fi.com/minimaleq); l'app lo
chiede di rado, da Impostazioni › Supporto si sceglie quanto spesso o mai.

---

## Stato

- **Windows**: è il sistema dove MinimalEQ fa tutto.
- **Linux**: il codice c'è (PipeWire filter-chain, `bq_peaking`), ma **non è mai stato provato su
  una macchina Linux vera**. Non c'è l'EQ per app.
- **macOS**: interfaccia e profili funzionano, l'audio no. Servirebbe un driver audio virtuale
  (es. BlackHole) o un'estensione Audio Server Plug-in.

Cosa resta da provare davvero, e i dettagli di implementazione, sono in
[`rust/README.md`](../rust/README.md).
