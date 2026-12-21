# Guida all'assistenza: leggere la diagnostica di MinimalEQ

Questa guida serve a capire da soli cosa succede sul PC di chi segnala un problema, partendo dal file `MinimalEQ-diagnostica.txt`.

---

## 1. Cosa chiedere a chi ha il problema

1. **Il file di diagnostica, esportato subito dopo il problema.** Il file contiene solo la fine del registro, quindi se lo esporta il giorno dopo il momento del problema potrebbe non esserci più.
   Come: **Impostazioni › Aiuto › Diagnostica › Esporta…**, poi salva il file e allegalo (Discord, forum ⚙️︱bug-reports, oppure una Issue su GitHub).
2. **Cosa stava facendo:** quale gioco o app, con quali cuffie o casse.
3. **Più o meno a che ora è successo.** Ogni riga del registro ha l'ora, quindi così sai dove guardare.
4. **Se succede anche con MinimalEQ chiuso del tutto:** clic destro sull'icona vicino all'orologio › Esci. Questa è la prova più utile: se il problema resta anche così, non è MinimalEQ.

Il file non contiene dati personali. Ci sono i nomi delle app, delle uscite audio e delle cuffie, e le impostazioni di MinimalEQ.

---

## 2. Com'è fatto il file

Il file è diviso in sezioni, ognuna con un titolo tra `=====`:

| Sezione | Cosa c'è | A cosa serve |
|---|---|---|
| `MinimalEQ` | Versione e sistema | Controllare che non sia una versione vecchia |
| `stato` | La frase che l'app mostra in basso | Capire subito se l'EQ è attivo |
| `motore audio` | Lo stato del motore in quel momento | Uscita, app agganciate, errori |
| `settings.json` | Tutte le impostazioni e i profili | Preamp, cuffie, profili per app |
| `setup.json` | La configurazione guidata | Se VB-CABLE è installato e pronto |
| `real-output.txt` | L'uscita vera che c'era prima di MinimalEQ | Serve solo per rimettere le cose a posto |
| `engine.log` | Le ultime 2000 righe del registro | **La parte più importante** |
| `engine.log.old` | Le ultime 300 righe del registro precedente | Cosa è successo prima dell'ultimo avvio |

---

## 3. Il controllo in 2 minuti

Guarda queste cose nell'ordine.

### a) Versione
Nella prima sezione: `versione 2.1.1`. Se è più vecchia dell'ultima uscita, la prima risposta è «aggiorna».

### b) Stato
| Cosa c'è scritto | Cosa vuol dire |
|---|---|
| `EQ attivo · ogni app con un profilo suona col suo` | Tutto normale |
| `EQ spento: senti l'audio originale` | L'EQ è spento a mano (`"Bypass": true`) |
| `Confronto: stai sentendo l'audio originale` | È attivo il confronto A/B |
| `EQ non attivo: …` | **Problema:** il motivo è scritto dopo i due punti |
| `Avvio del motore…` | Si stava ancora avviando quando ha esportato |

### c) Motore audio (il blocco JSON)
| Campo | Cosa guardare |
|---|---|
| `running` | Deve essere `true` |
| `error` | Deve essere `null`. Se c'è un testo, è il problema |
| `output` / `format` | L'uscita vera usata (cuffie, DAC…) e il formato, es. `24 bit · 48 kHz` |
| `apps` | Le app che passano da MinimalEQ in quel momento, ognuna con il suo profilo (`channel`) |
| `skipped` | App collegate a un profilo ma lasciate sull'audio originale (vedi sotto) |
| `pinned` | **Attenzione:** app impostate a mano sull'uscita vera. In modalità esclusiva restano **mute** |
| `mode` | `exclusive` (normale) o `shared` |

Le app in `skipped` hanno un motivo:
- `call`: è un'app di chiamate (es. Discord). L'EQ si fa da parte apposta, così il microfono funziona sempre.
- `mic`: sta usando il microfono, e finché lo usa resta sull'audio originale.
- `split`: manda una parte dell'audio fuori da MinimalEQ, quindi resta originale per non farla sentire doppia.

Sono tutti comportamenti voluti, non errori.

### d) Impostazioni (settings.json)
| Campo | Cosa guardare |
|---|---|
| `"Bypass": true` | EQ spento a mano |
| `"Headphones"` | Correzione cuffie attiva: abbassa tutto il volume di qualche dB (vedi sezione 5) |
| Nei profili: `"Apps": [...]` | Quali app usano quel profilo |
| Nei profili: `"Preamp"` e `"AutoPreamp"` | Se `AutoPreamp` è `false` e `Preamp` è alto (es. `+12`), quell'app suona molto più forte del resto. **Causa frequente di sbalzi di volume** |

---

## 4. Leggere il registro (engine.log)

Ogni riga è: **data e ora**, poi **cosa è successo**. Quando una riga riguarda un'app, inizia con il nome del suo eseguibile (`spotify.exe:`, `chrome.exe:`…).

Le righe che si ripetono tante volte sono normali. Conta soprattutto **quanto spesso** compaiono le righe di problema, e **quando**: vicino all'ora del problema?

### Avvio e uscita audio
| Riga | Cosa vuol dire | Normale? |
|---|---|---|
| `motore: controllo avviato` | MinimalEQ è partito | Sì |
| `uscita avviata: <nome> (<formato>)` | Suona sull'uscita vera | Sì |
| `EQ all'avvio: … · per app: …` | Quali profili sono attivi all'avvio | Sì |
| `VB-CABLE: pacchetti da X ms` | Il ritmo dei pacchetti audio di VB-CABLE | Sì |
| `uscita scelta scollegata: ripiego su …` | Cuffie o DAC staccati, usa un'altra uscita | Sì, se le ha staccate |
| `uscita scelta di nuovo disponibile: …` | Le ha ricollegate | Sì |
| `uscita fermata: …` | L'uscita si è fermata (sospensione, cuffie spente…) | Se capita una volta sì; se si ripete, no |
| `motore non avviato: …` | **Non parte.** Il motivo è dopo i due punti | No |
| `L'uscita non accetta la modalità esclusiva.` | Quell'uscita (spesso Bluetooth o HDMI) non funziona con MinimalEQ | No: va cambiata uscita |
| `Nessuna uscita audio attiva…` | Non c'è nessuna uscita collegata | No |

### App e catture
| Riga | Cosa vuol dire | Normale? |
|---|---|---|
| `<app>: cattura avviata (processo N)` | MinimalEQ ha preso l'audio di quell'app | Sì |
| `<app>: cattura fermata` | L'app ha smesso di suonare o è stata chiusa | Sì |
| `<app>: ora passa da MinimalEQ` | Un'app che era sull'uscita vera ora passa da MinimalEQ | Sì |
| `<app>: processo … già incluso…` | Le app con più processi (Chrome, Discord) si catturano una volta sola | Sì |
| `cattura di <app>: …` / `cattura dell'audio: …` | Errore nel prendere l'audio di un'app | No |

### Allineamento (EQ per app)
Per dare un profilo a una singola app, MinimalEQ toglie dal tutto il suo suono originale e lo rimette con l'EQ. Per farlo deve «agganciare» esattamente l'audio dell'app.

| Riga | Cosa vuol dire | Normale? |
|---|---|---|
| `<app>: allineata, annullamento N dB` | Agganciata. Più alto è N, meglio è (sopra 40 dB è ottimo) | Sì |
| `<app>: annullamento scarso N dB` | Agganciata ma resta un po' dell'originale. Il numero conta anche l'altro audio del PC: con un gioco o un video insieme può scendere fino a valori negativi anche se va tutto bene | Sì, soprattutto con altro audio |
| `<app>: il suo audio non si ritrova nel tutto … senza EQ finché non torna` | Ha perso l'aggancio: l'app suona **senza il suo profilo** finché non lo ritrova | Ogni tanto sì. **Ogni pochi secondi no** |
| `<app>: sfasata di N ms, riallineata` (dalla 2.1.2; prima: `… senza EQ finché non si riallinea`) | Lo spostamento era cambiato davvero (confermato da 3 controlli di fila) ed è stato corretto | Ogni tanto sì |
| `<app>: riallineata…` / `ritrovata spostata…` / `sfasata di N campioni…, corretta` | Ha ritrovato l'aggancio | Sì |
| `<app>: buco nella cattura, riaggancio` | Un attimo di audio perso, si riaggancia | Ogni tanto sì |

**Se un'app perde l'aggancio di continuo e il suo profilo ha un preamp alto, il volume di quell'app sale e scende di colpo.** È proprio il caso del tester con Chrome.

### Volume e livelli
| Riga | Cosa vuol dire | Normale? |
|---|---|---|
| `volume: uscita X% -> Y% (da Windows)` | Hai cambiato il volume di Windows e MinimalEQ l'ha portato sulle cuffie | Sì |
| `volume: CABLE X% -> Y% (dall'uscita)` | Il volume è cambiato dalle cuffie (rotella) | Sì |
| `<app>: abbassata nel mix (N%)` / `di nuovo a volume pieno nel mix` | MinimalEQ pensa che quell'app sia stata abbassata, per esempio da Windows o Discord durante una chiamata | Se compare raramente sì; vedi la nota in fondo |
| `limitatore: abbassato il suono per N ms…` | Il suono era troppo forte e MinimalEQ l'ha limitato per non distorcere | Ogni tanto sì; tante volte vuol dire un profilo con troppi bassi o un preamp troppo alto |
| `audio non valido in uscita (NaN): filtri azzerati` | **Errore interno** | No: mandamelo |

### Scatti e tempi
| Riga | Cosa vuol dire | Normale? |
|---|---|---|
| `scatto: l'audio catturato è arrivato tardi…` | Un piccolo scatto udibile, e MinimalEQ si dà più margine | Ogni tanto sì |
| `uscita in ritardo: N volte…` | Il PC era sotto sforzo e l'uscita ha aspettato | Ogni tanto sì |
| `margine stretto…` / `margine: il minimo…` / `anticipo ripreso…` / `nessuno scatto: anticipo ora N ms` | Regolazione automatica del ritardo | Sì |
| `riallineo l'uscita: troppo avanti` | Si rimette in pari, per esempio dopo la sospensione | Sì |
| `velocità della sorgente: correzione +X%` | Orologi diversi, per esempio durante una chiamata Discord | Sì |
| `tutto: …` | Dettagli tecnici su VB-CABLE | Sì, servono a me |

Se gli scatti sono **tanti** (decine all'ora), chiedi:
- se ha programmi pesanti aperti;
- se usa cuffie wireless o USB;
- di aggiornare i driver audio.

---

## 5. Problemi comuni: cosa cercare e cosa rispondere

### «Non sento niente da un'app»
- **Cerca:** il nome dell'app in `pinned` nel blocco «motore audio».
- **Causa:** l'app è impostata a mano sull'uscita vera (Impostazioni di Windows › Volume app), e in modalità esclusiva resta muta.
- **Risposta:** in MinimalEQ c'è il pulsante **«Riporta su Predefinito»** nell'avviso. Poi bisogna riaprire l'app, oppure sceglierne l'uscita dal suo menu (Discord, OBS).

### «Non sento niente da nessuna parte» / «EQ non attivo»
- **Cerca:**
  - la riga `stato`;
  - `error` e `fallback` nel blocco «motore audio»;
  - `motore non avviato` nel registro.
- **Cause frequenti:** VB-CABLE non installato (`setup.json`); un'uscita che non accetta la modalità esclusiva (Bluetooth, alcune HDMI); nessuna uscita collegata.

### «Il volume si abbassa da solo» / «va su e giù»
- **Prima chiedi la prova con MinimalEQ chiuso.** Se succede anche così, non è MinimalEQ: di solito è Windows (`mmsys.cpl` › scheda **Comunicazioni** › «Non fare nulla»), Discord (attenuazione) o il software delle cuffie.
- **Se succede solo con MinimalEQ acceso, cerca:**
  - un profilo per app con `"AutoPreamp": false` e un `Preamp` alto;
  - per quella stessa app, tante righe `non si ritrova nel tutto` o `sfasata`.
- **Risposta:** mettere il preamp di quel profilo su automatico, oppure togliere quell'app dai profili per app, e poi riprovare.

### «Il volume è più basso di prima»
- **Cerca:** `"Headphones"` in settings.json e il preamp del profilo di base.
- **Causa:** la correzione delle cuffie e il preamp automatico abbassano tutto di qualche dB (per alcune cuffie anche 10 dB) per non distorcere. È voluto.
- **Risposta:** alzare il volume di Windows o delle cuffie. Il suono non perde qualità, perché il volume lo abbassa l'uscita.

### «Scatti / crepitii»
- **Cerca:** quante righe `scatto:` e `uscita in ritardo` ci sono, e a che ora.
- **Risposta:** se sono poche, è normale dopo l'avvio o la sospensione. Se sono tante, chiedi di chiudere programmi pesanti e aggiornare i driver, poi passamelo.

### «Suona distorto»
- **Cerca:** tante righe `limitatore:`.
- **Causa:** un profilo con troppi bassi, oppure un preamp messo a mano troppo alto.
- **Risposta:** preamp su automatico, oppure abbassare le bande più alte.

### «Dopo la sospensione l'audio è strano / al rallentatore»
- **Cerca:** `uscita fermata`, `riallineo l'uscita`, `uscita avviata` dopo l'ora del risveglio.
- **Risposta:** controlla che sia l'ultima versione (correzione del risveglio dalla sospensione). Se succede ancora, passamelo.

### «L'EQ non fa niente su un'app»
- **Cerca:** l'app in `apps` (se c'è, passa da MinimalEQ) o in `skipped` (con il motivo).
- **Risposta:** se è in `skipped` per `call` o `mic`, è voluto. Se non compare da nessuna parte, l'app forse non ha suonato da quando MinimalEQ è partito, oppure il nome del suo eseguibile non è tra le app del profilo.

---

## 6. Risposte pronte (in inglese, per Discord)

**Chiedere la diagnostica**
> Thanks for the report! Could you export the diagnostics right after the problem happens (Settings → Help → Diagnostics → Export…) and attach the file here? Please also tell us what you were doing and roughly at what time.

**Prova con l'app chiusa**
> Could you try once with MinimalEQ fully closed (right-click the tray icon → Exit)? If the problem still happens, it comes from something else (Windows, Discord or the headset software).

**Preamp manuale**
> Your profile for <app> has a manual preamp of +12 dB. Please switch it back to automatic and try again: it makes that app jump in volume when MinimalEQ re-syncs it.

**App muta (pinned)**
> <app> is set directly to your real output in Windows, so it bypasses MinimalEQ and stays silent. Use "Move back to Default" in MinimalEQ, then restart <app>.

---

## 7. Quando passarla a me

Mandamela così com'è quando vedi:
- `audio non valido in uscita (NaN)`;
- `motore non avviato` con un motivo che non è tra quelli sopra;
- `error` nel blocco «motore audio» con un testo che non capisci;
- tanti scatti anche su un PC potente e con l'ultima versione;
- qualcosa che succede solo con MinimalEQ acceso e che questa guida non spiega.
