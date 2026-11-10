# Aggiornamenti automatici

> **La ricetta, ogni volta che pubblico una versione.** Il resto del documento spiega il perché;
> questo pezzo è quello da seguire. Due repo: l'app in `C:\Dev\MinimalEQ`, il sito in
> `C:\Dev\MinimalEQ-Web`.

### 1. Alza il numero di versione — tre file, lo stesso numero

| file | riga |
|---|---|
| `rust/Cargo.toml` | `[workspace.package]` → `version = "2.0.1"` |
| `rust/src-tauri/tauri.conf.json` | `"version": "2.0.1"` |
| `package.json` | `"version": "2.0.1"` |

### 2. Costruisci i pacchetti (nell'app)

```powershell
cd C:\Dev\MinimalEQ
npm run dist -- --notes "Cosa è cambiato in questa versione."
```

Le `--notes` sono il testo che la gente legge nell'avviso dentro l'app: scrivile per loro, non per
te. Finito, in `rust/release/` ci sono l'installer firmato, il portable, la firma e `latest.json`.

### 3. Porta installer e manifest sul sito

L'installer e il manifest stanno **entrambi sul sito**: il repo dell'app è privato, e gli allegati
di un rilascio privato su GitHub non si scaricano senza credenziali — l'aggiornamento prenderebbe
un 404.

```powershell
copy C:\Dev\MinimalEQ\rust\release\MinimalEQ-Setup-2.0.1.exe C:\Dev\MinimalEQ-Web\public\updates\
copy C:\Dev\MinimalEQ\rust\release\latest.json              C:\Dev\MinimalEQ-Web\public\updates\
```

### 4. Pubblica il sito

```powershell
cd C:\Dev\MinimalEQ-Web
git add -A; git commit -m "MinimalEQ 2.0.1: installer e manifest"; git push
```

Un solo push porta su il file e il cartello che lo indica: non c'è la finestra in cui il manifest
annuncia una versione che non si può ancora scaricare. Le versioni vecchie si possono lasciare in
`public/updates/` (chi sta scaricando in quel momento non si interrompe) o cancellare dopo qualche
giorno: l'unica che conta è quella nominata dal manifest.

### 5. Controlla che sia andata

```powershell
curl.exe https://minimaleq.netlify.app/updates/latest.json
```

Deve rispondere col numero nuovo. Da qui in poi le copie installate se ne accorgono da sole entro
sei ore, o subito dalla rotella → *Controlla aggiornamenti*.

### 6. Salva il lavoro nell'app

```powershell
cd C:\Dev\MinimalEQ
git add -A; git commit -m "MinimalEQ 2.0.1"; git tag v2.0.1; git push --follow-tags
```

> **La regola da ricordare:** il manifest non deve mai dichiarare una versione il cui installer non
> è ancora scaricabile. Copiando i due file insieme (passo 3) e pubblicandoli con un push solo
> (passo 4) questo non può succedere — ed è il motivo per cui si fa così.
>
> **E la chiave privata (`~/.tauri/minimaleq.key`) non si perde.** È l'unica cosa qui che non si
> rimedia: senza di lei nessuna copia già installata potrà più aggiornarsi, mai.

---

## Come funziona

MinimalEQ si aggiorna da sé: chi ha la 2.0.0 installata non deve scaricare e reinstallare a mano
per avere la 2.0.1. Dentro c'è il [Tauri updater](https://v2.tauri.app/plugin/updater/), con due
regole che valgono sempre:

- **Il controllo e lo scaricamento li fa il processo nativo**, non la pagina. Il CSP della pagina
  non la lascia uscire in rete, e l'interfaccia non vede né l'indirizzo del manifest né la firma:
  vede solo lo stato ("sto controllando", "c'è la 2.0.1", "sto scaricando, 40%") e ha due comandi,
  *guarda* e *aggiorna*.
- **Si installa solo quello che è firmato con la nostra chiave.** L'installer scaricato viene
  verificato con la chiave pubblica scritta in `tauri.conf.json`: un manifest manomesso, o un file
  sostituito lungo la strada, non passa.

## Come si comporta l'app

| quando | cosa fa |
|---|---|
| 10 secondi dopo l'avvio, poi ogni 6 ore | guarda il manifest, zitta |
| trova una versione nuova, finestra aperta | la finestra di messaggio di MinimalEQ: *Aggiorna ora* / *Più tardi* |
| trova una versione nuova, finestra chiusa | un avviso dall'area di notifica; la finestra di messaggio aspetta che riapri |
| la stessa versione, già annunciata | niente: non lo ridice a ogni controllo |
| rotella → AGGIORNAMENTI | lo stato in una riga, e *Controlla aggiornamenti* quando non c'è nulla in corso |
| premi *Aggiorna ora* | scarica (percentuale), salva i profili, rimette l'audio senza filtri, lancia l'installer e riparte |

Il **portable non si aggiorna da sé**: l'installer NSIS lo trasformerebbe in un'installazione vera,
con registro e menu Start, e il portable lo si sceglie proprio per non averli. Lo riconosce dal file
`minimaleq.portable` che `dist.mjs` gli mette accanto (`update::portable()`); nel pannello legge che
si aggiorna a mano, con il collegamento al sito.

Prima che l'installer sostituisca l'eseguibile, l'app passa da `teardown()` (in `src-tauri/src/lib.rs`):
gli stessi passi dell'uscita dal menu dell'icona — profili sul disco, uscita predefinita rimessa
com'era, audio senza filtri. È la stessa funzione che usa `quit()`: un posto solo.

## La chiave di firma

Generata una volta sola, **fuori dal repo**:

```powershell
npx --yes @tauri-apps/cli@^2 signer generate --ci -w "$env:USERPROFILE\.tauri\minimaleq.key"
```

- `~/.tauri/minimaleq.key` — la chiave privata. **Non entra mai nel repo.** Tienine una copia in un
  posto sicuro (gestore di password, chiavetta): è l'unica cosa che permette di firmare.
- `~/.tauri/minimaleq.key.pub` — la chiave pubblica. È già copiata in
  `src-tauri/tauri.conf.json` → `plugins.updater.pubkey`.

La chiave è senza password: `dist.mjs` la usa da solo, senza chiedere niente. La password sarebbe un
lucchetto in più **solo sul file della chiave, sul tuo PC** — non c'entra con chi scarica
MinimalEQ, e non cambia nulla per lui. Se un giorno vuoi metterla, rigenera la chiave con
`-p "lapassword"`, aggiorna `pubkey` e poi esporta `TAURI_SIGNING_PRIVATE_KEY_PASSWORD` prima di
`npm run dist`.

> **Se perdi la chiave privata, nessuno può più aggiornarsi.** Va rifatta la chiave, cambiata la
> `pubkey` e pubblicata una versione nuova — ma le copie già installate hanno la vecchia chiave
> pubblica dentro, e rifiuteranno ogni aggiornamento: quegli utenti dovranno reinstallare a mano.
> È l'unica parte di tutto questo che non si rimedia.

## Cosa esce da `npm run dist`

In `rust/release/` trovi:

| | cos'è | dove va |
|---|---|---|
| `MinimalEQ-Setup-2.0.1.exe` | l'installer, firmato | sito, `public/updates/` |
| `latest.json` | il manifest che l'app legge | sito, `public/updates/` |
| `MinimalEQ-Setup-2.0.1.exe.sig` | la firma | da nessuna parte: è già dentro `latest.json` |
| `MinimalEQ-2.0.1-portable.zip` | il portable, che non si aggiorna da sé | dove distribuisci i download |

### Il sito (Netlify)

Il sito sta nel suo repo, `C:\Dev\MinimalEQ-Web` (Astro). **È già pronto**: il manifest va in
`public/updates/latest.json`, e Astro copia `public/` dentro `dist/` così com'è, quindi quel file
esce servito su `/updates/latest.json`. Il suo `netlify.toml` ha già l'intestazione che impedisce
di metterlo in cache — senza quella, chi controlla continuerebbe a leggere la versione di prima.

Non c'è altro da fare sul sito: a ogni rilascio si sovrascrive quel file e si fa push.

L'indirizzo è scritto in `src-tauri/tauri.conf.json` → `plugins.updater.endpoints`. Cambiarlo
significa che le copie già installate continueranno a guardare il vecchio: se un giorno il sito si
sposta, tieni in piedi un redirect da `/updates/latest.json`.

Gli installer stanno sul sito e non su GitHub Releases perché **il repo dell'app è privato**: gli
allegati di un rilascio privato vogliono le credenziali, e l'aggiornamento prenderebbe un 404.
Se un giorno gli installer dovessero stare altrove (un repo pubblico, un CDN), la base
dell'indirizzo che finisce nel manifest si cambia senza toccare il codice —
`MEQ_UPDATE_URL_BASE=…` prima di `npm run dist`.

## Provarlo prima di pubblicare

Il giro completo si prova in locale, con la versione di sviluppo: `MEQ_UPDATE_ENDPOINT` sposta
l'indirizzo del manifest su un server tuo. Esiste **solo nelle build di sviluppo**
(`#[cfg(debug_assertions)]` in `update::updater()`): nella versione di rilascio quel ramo non viene
nemmeno compilato, e l'unico indirizzo possibile è quello di `tauri.conf.json`. La firma si verifica
comunque, anche in locale: devi servire un file firmato davvero.

```powershell
# 1. costruisci l'installer vero (firmato) della versione di adesso
npm run dist:installer

# 2. servi una cartella con l'installer e un manifest che dichiara una versione più alta
mkdir $env:TEMP\meq-upd
copy rust\release\MinimalEQ-Setup-2.0.0.exe $env:TEMP\meq-upd\
#    in latest.json: "version": "2.0.1", url -> http://127.0.0.1:8787/MinimalEQ-Setup-2.0.0.exe
#    (la firma resta quella del file: è il file che viene verificato, non il numero di versione)
copy rust\release\latest.json $env:TEMP\meq-upd\
npx --yes http-server $env:TEMP\meq-upd -p 8787

# 3. lancia l'app di sviluppo puntata là
$env:MEQ_UPDATE_ENDPOINT = "http://127.0.0.1:8787/latest.json"
npm run tauri dev
```

Dopo dieci secondi deve comparire l'avviso della 2.0.1. *Aggiorna ora* scarica, verifica la firma e
lancia l'installer: alla fine ti ritrovi con la 2.0.0 installata (è quello il file), ed è il segno
che tutto il giro funziona.

Per provare che la **verifica della firma** morde davvero: cambia un carattere dentro `signature`
in `latest.json` e riprova. Lo scaricamento deve finire con un errore, e niente deve installarsi.
