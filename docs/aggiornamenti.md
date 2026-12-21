# Aggiornamenti automatici

> **La ricetta, ogni volta che pubblico una versione.** Il resto del documento spiega il perché;
> questo pezzo è quello da seguire. Tutto sta su GitHub, nel repo pubblico `Limotz/MinimalEQ`.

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
te. Finito, in `rust/release/` ci sono l'installer firmato, la sua firma e `latest.json`.

### 3. Salva il lavoro e crea il rilascio

```powershell
git add -A; git commit -m "MinimalEQ 2.0.1"; git tag v2.0.1; git push --follow-tags
```

Su GitHub › Releases › *Draft a new release*: tag `v2.0.1`, allega
`rust/release/MinimalEQ-Setup-2.0.1.exe` e pubblica. L'indirizzo dell'installer nel manifest è
`https://github.com/Limotz/MinimalEQ/releases/download/v2.0.1/MinimalEQ-Setup-2.0.1.exe`: deve
scaricarsi prima di andare avanti.

### 4. Solo adesso annuncia la versione

```powershell
copy rust\release\latest.json updates\latest.json
git add updates/latest.json; git commit -m "Aggiornamento: 2.0.1"; git push
```

L'app legge `https://raw.githubusercontent.com/Limotz/MinimalEQ/master/updates/latest.json`.
GitHub lo tiene in cache qualche minuto; le copie installate se ne accorgono da sole entro sei ore,
o subito dalla rotella › *Controlla aggiornamenti*.

> **La regola da ricordare:** il manifest non deve mai dichiarare una versione il cui installer non
> è ancora scaricabile. Pubblicando prima il rilascio (passo 3) e il manifest solo dopo (passo 4),
> questo non può succedere.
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
| `MinimalEQ-Setup-2.0.1.exe` | l'installer, firmato | allegato del rilascio su GitHub |
| `latest.json` | il manifest che l'app legge | `updates/latest.json` nel repo |
| `MinimalEQ-Setup-2.0.1.exe.sig` | la firma | da nessuna parte: è già dentro `latest.json` |

### Dove stanno

| | dove |
|---|---|
| `MinimalEQ-Setup-x.y.z.exe` | allegato del rilascio `vx.y.z` su GitHub |
| `latest.json` | `updates/latest.json` nel repo, ramo `master` |

L'indirizzo del manifest è scritto in `src-tauri/tauri.conf.json` → `plugins.updater.endpoints`.
Cambiarlo significa che le copie già installate continueranno a guardare il vecchio. Fino alla
2.0.9 era `minimaleq.netlify.app/updates/latest.json` (il sito): dalla 2.1.1 è GitHub, e la base
dell'indirizzo dell'installer si cambia senza toccare il codice con `MEQ_UPDATE_URL_BASE=…`
prima di `npm run dist`.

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
