# Motore "EQ per app" senza audio doppio

**Stato: fatto e in produzione.** È l'unico motore dell'EQ, sempre attivo, e vive in
`rust/crates/meq-platform/src/windows/excl/`. Non c'è un interruttore e non c'è un ripiego: se
l'esclusiva non si apre sull'uscita scelta, MinimalEQ non equalizza e lo dice, col motivo e come
rimediare.

> Nota storica: questo documento nasce come progetto, quando il motore era un prototipo in C#
> (`native/windows/ExclEngine.cs`) attivabile da un'opzione "Motore nuovo (prova)". Il C# e
> l'opzione non ci sono più; la matematica e le misure qui sotto valgono ancora.

### Cosa c'è

- Se l'esclusiva non può funzionare (disattivata o non supportata, uscita occupata) il motore si
  arresta e l'interfaccia dice perché.
- Uscita universale: l'uscita vera è quella predefinita di Windows al momento dell'accensione. Se ne
  scegli un'altra dal menu del volume, il motore ci passa e rimette CABLE come predefinita. Uscita
  staccata = si passa alla prima disponibile.
- Formato: la frequenza scelta in Windows per quell'uscita (poi 48/44,1/96 kHz), 24 bit interi,
  poi float 32, 32 e 16 bit; stereo sui primi due canali (mono = media).
- Ruolo "comunicazioni" spostato su CABLE solo se era la stessa uscita (cuffie per le chiamate separate: restano).
- Ripristino: file `%APPDATA%\MinimalEQ\real-output.txt` + voce RunOnce; l'uscita torna com'era
  alla chiusura (anche brusca di MinimalEQ: l'helper vede la pipe chiusa), al riavvio dell'helper e all'accesso.
- App fissate sull'uscita vera: avviso nella finestra dopo 3 secondi di fila.
- Spettro: il motore passa il suono finale allo spettro (CABLE non ha l'EQ).
- Il profilo di base lo applica il motore stesso, una volta sola sul mix finale.

Prove (Spotify + profilo, DAC-X6): esclusiva 24 bit / 48 kHz, 0 buchi, cancellazione esatta
(>100 dB) con solo Spotify, spettatore = una copia, cambio uscita DAC → LG → DAC con un solo scatto
per cambio, uscita ripristinata alla chiusura (anche forzata). Ritardo ~47 ms (da limare).

Correzioni dopo le prove (8/11/2026), per un suono robotico o distorto dopo ON/OFF o EQ per app:

- deriva degli orologi: non si salta né si ripete più un campione (fino a 20 volte al secondo dopo ogni
  avvio = suono granuloso); si ricampiona di continuo con un rapporto entro ±0,2%, regolato sulla media
  dell'anticipo rispetto a TUTTO;
- il controllo di allineamento prova gli spostamenti su una copia, senza toccare quello che sta suonando;
- un'app appena agganciata (o riagganciata dopo un buco) non si corregge finché il controllo non
  conferma l'allineamento: nel frattempo suona com'è, senza il suo EQ;
- le app di un profilo spento restano catturate, così riaccendendolo sono già allineate;
- il file per Equalizer APO si scrive a parte e si sostituisce in un colpo solo (APO non lo legge a metà).

Volume e ritardo (8/11/2026):

- volume hardware: se l'uscita vera ha il volume hardware, CABLE e uscita restano allineati nei due
  sensi (volume e muto) e il suono esce a piena scala; all'accensione vince il volume che stavi già
  sentendo (quello dell'uscita vera, o di CABLE se era già predefinita). Senza hardware: volume software.
- ritardo: TUTTO arriva a pacchetti da 10 ms con ~2,5 ms di variazione (misurato: margine minimo 22,5 ms
  su 25), ma ogni tanto arriva più tardi: con 10–12 ms di anticipo c'era uno scatto ogni qualche minuto.
  L'anticipo parte quindi da 15 ms, sale di 5 ms a ogni scatto (fino a 30) e scende di 1 ms dopo 2 minuti
  tranquilli; uno scatto si sfuma (a zero e di nuovo su) invece di tagliare. Thread audio nel servizio
  multimedia di Windows (MMCSS). Risultato: ~37 ms (prima ~46), nessuno scatto sentito nelle prove.
- blocchi dell'uscita esclusiva da 10 ms (non 5): in gioco (Rainbow Six) con 5 ms il thread arrivava
  in ritardo e il DAC suonava blocchi non pronti, un crepitio "elettrico" senza eventi nel registro.
  Con 10 ms nessun ritardo in 12 minuti di partita; ritardo totale ~42 ms. Il registro ora scrive
  "uscita in ritardo" quando un risveglio arriva oltre 1,5 blocchi dopo il precedente.

Spettro per profilo (8/11/2026): con il motore nuovo, aprendo un profilo con app lo spettro mostra
solo le sue app, come le senti (correzione + profilo di base = il loro profilo). Il motore prepara
questa copia solo per il profilo aperto nella finestra (comando `specchannel` all'helper). Prova:
Edge in pausa e Spotify che suona = spettro di Edge a zero, quello di Spotify pieno.

Registro e pacchetti persi (8/11/2026):

- registro degli eventi del motore in `%APPDATA%MinimalEQengine.log` (scatti, app sganciate o
  riallineate, sfasamenti, volume, avvio/arresto dell'uscita), scritto una volta al secondo fuori dal
  thread audio, ~1 MB al massimo;
- Windows ogni tanto perde un pacchetto da 10 ms della cattura TUTTO senza segnalarlo: le app restavano
  sfasate di 10 ms per 1–2 s (sbalzo e distorsione). Ora TUTTO controlla gli orari e lascia vuoto il posto
  del pacchetto perso (solo pacchetti interi, non nel primo mezzo secondo, quando gli orari sono irregolari);
- un'app che risulta sfasata smette subito di essere corretta (suona com'è, senza il suo EQ) finché il
  controllo successivo non la riallinea.

Da fare: 5.1/7.1 vero,
prove con OBS, giochi, Bluetooth e sospensione (fase 5).

## Il problema

Con "EQ per app" attivo, chi guarda una diretta o una condivisione dello schermo su Discord sente
l'audio due volte.

Il motore di oggi:

1. sposta l'app con un profilo (es. Spotify) su VB-CABLE, dove nessuno la ascolta;
2. ne cattura l'audio con la **cattura per processo** di Windows (process loopback);
3. applica l'EQ e fa suonare la copia sull'uscita vera, in modalità **condivisa**.

Così esistono due flussi con lo stesso contenuto: **A** (Spotify originale, su VB-CABLE) e
**B** (la copia equalizzata di MinimalEQ). Quando Discord condivide lo schermo cattura "tutti i
processi tranne Discord", per processo e senza guardare l'uscita usata, quindi prende sia A sia B.

## Cosa abbiamo misurato

I test sono in `scratchpad/excltest` (non nel repo) e sono stati fatti su "CABLE In 16ch", quindi
non si sentiva nulla.

| Prova | Risultato |
|---|---|
| Tono in modalità condivisa → cattura per processo | catturato (−10,5 dBFS) |
| Tono in modalità **esclusiva** (5 s di audio scritti) → cattura per processo | **silenzio** |
| App silenziata nel mixer di Windows → cattura per processo | silenzio (silenziare non separa niente) |
| Tono su "CABLE In 16ch" → loopback di "CABLE Input" | presente: i due ingressi del cavo **non** sono separati |
| Cattura "tutto tranne Discord" contro cattura del solo tono (rumore bianco) | allineate (spostamento 0, una volta esattamente 1 pacchetto da 10 ms); sottrazione −40 dB, il resto è l'altro audio del PC |
| DAC-X6 | esclusivo OK fino a 192 kHz (16/24 bit), periodo minimo 3 ms, volume hardware sì |
| Suoni di sistema | sessione con pid 0: non si possono catturare per singolo processo |

**Conclusioni:**

- Un flusso in **modalità esclusiva** è invisibile a Discord. Se MinimalEQ suona così, chi guarda
  sente solo gli originali, una volta sola e senza EQ: è lo stesso che succede oggi per le app sul
  profilo Predefinito, perché l'EQ di APO viene applicato dopo il punto in cui Discord cattura.
- L'esclusiva occupa il DAC: **tutto** l'audio del PC deve passare da MinimalEQ.
- Le app non si possono catturare tutte una per una, per colpa dei suoni di sistema (pid 0). Si
  cattura invece **"tutto"** con una sola cattura che esclude solo MinimalEQ, e poi si correggono le
  app con un profilo sottraendo la loro cattura per processo, che è allineata al campione.

## Prove del prototipo (`native/windows/proto/MixProto.cs`, 8/11/2026)

Spotify con un profilo (+8 dB a 80 Hz), uscita DAC-X6 in esclusiva a 24 bit con blocchi da 5 ms.
"Spettatore" = cattura "tutti i processi tranne Discord", cioè quello che riceve Discord in condivisione.

| Prova | Risultato |
|---|---|
| Spettatore, motore di oggi | **due copie** di Spotify (originale + copia con EQ a ~19 ms) |
| Spettatore, nessun motore | una copia (tolta quella, resta −120 dB) |
| Spettatore, prototipo attivo | **una copia** (tolta quella, resta −120 dB): l'audio doppio sparisce |
| Uscita sul monitor LG (in silenzio) | catture "tutto" e app in pari (911 pacchetti a testa), cancellazione esatta |
| Uscita sul DAC-X6 | "tutto" perde ~1 pacchetto al secondo, senza che Windows lo segnali → cancellazione locale scarsa (−5…+2 dB), quindi EQ dell'app sbagliato e piccoli buchi |

Causa della perdita sul DAC: Discord aveva l'uscita impostata **esplicitamente** su DAC-X6.
Con il DAC in esclusiva il suo flusso restava bloccato, e la cattura "tutto" (che include Discord) ne
risentiva. **Confermato:** con l'uscita di Discord su "Predefinito" (40 s sul DAC-X6):

| Misura | Risultato |
|---|---|
| Spettatore | una copia (tolta quella, resta −120 dB) |
| Catture "tutto" e app | in pari (~48 005 frame/s entrambe), nessun buco, nessun flag |
| Buchi in uscita / aggiustamenti di deriva | 0 / 0 |
| Cancellazione dell'originale | 20–28 dB con altro audio del PC (Discord), fino a 74 dB con solo Spotify |
| Ritardo | ~35–40 ms (obiettivo 30: da limare) |

Quindi un'app fissata sul DAC non solo resta muta, ma rovina la cattura "tutto": nel motore vero va
**rilevata** (sessione attiva sull'uscita vera mentre è in esclusiva) e segnalata con un avviso.

Altre cose emerse:

- Gli orari (qpc) dei pacchetti delle due catture possono differire fino a ~10–15 ms: l'app si aggancia
  a "tutto" una volta e poi prosegue di seguito; il controllo a correlazione corregge lo sfasamento di
  un pacchetto solo se lo confermano due controlli di fila.
- La deriva tra gli orologi si corregge su una media di ~1 s dell'anticipo (non sul valore istantaneo,
  che salta di 10 ms a ogni pacchetto): circa 1 aggiustamento di un campione al secondo.
- La `devicePosition` della cattura per processo non è un contatore utile (resta a 0).

## Come funziona il motore

```
 Windows: uscita predefinita = CABLE Input ("MinimalEQ")
   tutte le app, suoni di sistema, Discord...  ──►  CABLE Input  (nessuno la ascolta)

 MinimalEQ
   TUTTO  = cattura "tutti i processi tranne me"
   X1..Xn = cattura per processo di ogni app con un profilo

   mix = D( TUTTO − ΣXi )  +  Σ Pi(Xi)          D = profilo Predefinito, Pi = profilo dell'app
       = D( TUTTO + Σ (Pi·D⁻¹ − 1)(Xi) )         (forma usata: un solo EQ finale)

   × volume (copiato dal volume di Windows su CABLE Input)
   ──►  DAC in modalità ESCLUSIVA  (invisibile alle catture per processo)
```

- **Equalizer APO non serve più, e non è più usato.** In esclusiva gli APO non vengono applicati,
  quindi il profilo Predefinito lo applica il motore stesso. Dato che l'EQ per app è sempre attivo
  (non è più un'opzione), APO è stato rimosso del tutto: l'unico componente esterno è VB-CABLE.
  Se l'esclusiva non si apre su un'uscita, MinimalEQ non equalizza e lo dice — non c'è ripiego.
- **Correzione per app:** il filtro `Pi·D⁻¹` c'è già oggi (inverso esatto dei peaking). Il nuovo
  `−1` è la sottrazione dell'originale che sta dentro TUTTO.
- **Allineamento:** si usa la posizione del dispositivo restituita da `GetBuffer` (stessa base per
  tutte le catture del processo). In più c'è un controllo a correlazione ogni pochi secondi: se le
  due catture sono sfasate (es. di un pacchetto), si corregge lo spostamento. Se non c'è certezza,
  l'app torna senza EQ per app invece di produrre un'eco.
- **App di chiamata:** non si spostano e non si catturano per processo, come oggi. Il loro audio
  arriva dentro TUTTO. Il microfono non si tocca mai.
- **Volume:** i tasti del volume regolano l'uscita predefinita, cioè CABLE Input. Il motore legge
  volume e muto di CABLE Input e li applica. Siccome il DAC ha il volume hardware, si può anche
  copiarlo lì per non perdere qualità a volume basso.
- **Spettro:** si calcola dal mix finale (quello che senti davvero) e, per i profili con app, dalla
  cattura di quell'app. Così lo spettro di un profilo mostra solo la sua app.

## Cose da gestire

| Tema | Soluzione prevista |
|---|---|
| Uscita predefinita cambiata in CABLE | MinimalEQ la imposta all'avvio del motore e la ripristina all'uscita. Se si chiude male, la ripristina con il sistema `restore` / ripristino all'accesso che esiste già |
| Nome "CABLE Input" nel menu del volume di Windows | durante la configurazione (già da amministratore) si rinomina in "MinimalEQ" |
| Scelta dell'uscita vera (DAC, cuffie, HDMI) | nuova impostazione "Uscita" in MinimalEQ: di default è l'ultima predefinita prima di CABLE |
| App impostate esplicitamente sul DAC (es. uscita di Discord = DAC-X6) | in esclusiva non possono suonare: avviso nell'interfaccia ("imposta l'uscita su Predefinito") |
| Uscite senza esclusiva (alcune Bluetooth/HDMI) o esclusiva disattivata | si torna al motore di oggi (condiviso) con un avviso: "durante le dirette l'audio può sentirsi doppio" |
| Orologi diversi (CABLE e DAC) | ricampionamento adattivo leggero al posto dello scarto dei campioni che si fa oggi |
| Latenza | obiettivo ≤ 30 ms come oggi: pacchetti da 10 ms, esclusiva con periodo 3–5 ms |
| Giochi in esclusiva sull'uscita predefinita | rari: il loro audio non passa da TUTTO. Da segnalare se capita |
| Sospensione/ripresa, DAC staccato, cambio frequenza | si riapre l'esclusiva, come oggi si riapre l'uscita condivisa |
| Uscite senza esclusiva | MinimalEQ non equalizza e lo dice, col motivo e come rimediare |

## Passi

1. **Prototipo da riga di comando** (fuori dall'app): TUTTO + correzione di un'app + esclusiva sul
   DAC. Prove: Spotify con un profilo + condivisione schermo su Discord (chi guarda deve sentire
   l'audio una volta), chiamata Discord (microfono e voci), latenza misurata.
2. **Motore nell'helper**, dietro un interruttore "Motore nuovo (prova)" nelle impostazioni Pro.
   Il motore di oggi resta come riserva.
3. Uscita predefinita su CABLE con ripristino sicuro, volume copiato, impostazione "Uscita",
   rinomina in "MinimalEQ".
4. Spettro dal mix e spettro per app.
5. Prove complete (diretta Discord e OBS, chiamate, giochi, Bluetooth, sospensione, chiusura
   forzata), poi diventa il motore predefinito della Pro.
