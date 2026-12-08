# Glossario di MinimalEQ

Termini del dominio, così codice Rust, UI e discussioni usano le stesse parole.

## Preamp del profilo
Il guadagno del solo profilo: quello scelto a mano, oppure quello automatico (contro la
distorsione o a volume uguale tra i profili). È il numero che la UI mostra e che il cursore del
preamp manuale controlla. In codice: `dsp::profile_preamp`.

## Preamp applicato
Il guadagno che il motore applica davvero all'intera catena: il preamp del profilo più la parte
dovuta ai filtri sotto tutti i profili (correzione delle cuffie, loudness). Può essere più basso del
preamp del profilo. Non viene mostrato nella UI (decisione dell'8/12/2026). In codice: `dsp::chain_preamp`.

## Tipi condivisi
I tipi che passano tra motore e UI nascono in Rust (meq-core) e i `.ts` vengono generati con ts-rs
(decisione dell'8/12/2026): niente copie scritte a mano.

## Vista del profilo
Quello che la UI riceve per ogni profilo (`AppState.profiles`, tipo `ProfileView`): le regole
già calcolate dal motore. `locked` (predefinito o profilo pronto: curva bloccata, non si rinomina
né si esporta), `enabled` (EQ non in pausa e profilo acceso), `playing` (sta suonando adesso),
`preamp` (il preamp del profilo) e `canRemove`. La UI le mostra e non le ricalcola; i dati salvati
restano in `settings.Profiles` e settings.json non cambia (decisione dell'8/12/2026).

Anche durante il trascinamento di una banda il preamp del profilo lo calcola il motore: la modifica
dal vivo restituisce il valore nuovo e la UI tiene solo l'ultima risposta. In TS resta solo il
calcolo della curva disegnata (decisione dell'8/12/2026).

## Azione
Una richiesta della UI al motore, da un elenco chiuso e tipizzato definito in meq-core (es. sblocca
un'app, cambia uscita, modifica le bande). Passa da un solo comando Tauri, `dispatch`; il motore la
valida e la esegue. Restano comandi a parte solo quelli che servono alla shell (scelta file,
finestra, aggiornamenti). Decisione dell'8/12/2026.

## Notifica alla UI
Solo il ticker (ogni 16 ms) manda lo stato alla UI, e solo se il motore si è segnato "cambiato".
`dispatch` non avvisa mai la UI da sé: restituisce soltanto la risposta diretta (errore di
validazione, preamp durante il trascinamento). I campi del motore non sono pubblici: chi cambia lo
stato passa dai suoi metodi, che segnano il cambiamento da soli. Decisione dell'8/12/2026.

Confine di questo lavoro: meq-core, src-tauri e UI. L'interfaccia `PerAppEngine` verso la
piattaforma (unpin compreso), `Router` e `Control` restano come sono; si sistemano col candidato
`Control` dopo un fake per WASAPI.
