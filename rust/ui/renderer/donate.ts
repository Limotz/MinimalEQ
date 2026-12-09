// MinimalEQ è gratis: ogni tanto chiede, con garbo, di sostenerlo (Ko-fi, e la recensione quando
// sarà sul Microsoft Store).
// Regole: la prima volta dopo 7 giorni d'uso, poi ogni quanto si è scelto in Impostazioni ›
// Supporto (di partenza ogni mese, oppure mai); mai all'avvio né sopra un gioco (solo con la
// finestra davanti da un po' e niente altro aperto, lo decide app.ts). "Ho già donato" vale
// "Mai". Lo stato resta in questo PC.

const KEY = 'meq.donate';
const DAY = 24 * 60 * 60 * 1000;
export const FIRST_AFTER = 7 * DAY;

/** ogni quanti giorni torna il messaggio; 0 = mai */
export type DonateEvery = 7 | 30 | 90 | 0;
export const DONATE_CHOICES: Array<[DonateEvery, string]> = [
  [7, 'Ogni settimana'], [30, 'Ogni mese'], [90, 'Ogni 3 mesi'], [0, 'Mai'],
];
const DEFAULT_EVERY: DonateEvery = 30;

/** MinimalEQ è sul Microsoft Store? Finché non c'è il suo indirizzo, la recensione non si propone */
export const STORE_REVIEW = false;

interface DonateState { first: number; last: number; every: DonateEvery }

function load(): DonateState {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? 'null') as { first?: unknown; last?: unknown; every?: unknown; done?: unknown } | null;
    if (v && typeof v.first === 'number') {
      // "done" è com'era salvato «Ho già donato» prima della scelta della frequenza
      const every = v.done === true ? 0 : DONATE_CHOICES.some(([d]) => d === v.every) ? v.every as DonateEvery : DEFAULT_EVERY;
      return { first: v.first, last: typeof v.last === 'number' ? v.last : 0, every };
    }
  } catch { /* si riparte da oggi */ }
  return { first: 0, last: 0, every: DEFAULT_EVERY };
}

function save(s: DonateState): void {
  try { localStorage.setItem(KEY, JSON.stringify(s)); } catch { /* resta per questa volta */ }
}

/** il primo avvio si segna subito: i 7 giorni contano da lì */
export function donateInit(now = Date.now()): void {
  const s = load();
  if (!s.first) save({ ...s, first: now });
}

/** è ora di chiedere? (solo il calendario: il resto lo guarda chi chiama) */
export function donateDue(now = Date.now()): boolean {
  const s = load();
  if (!s.every || !s.first) return false;
  return now - s.first >= FIRST_AFTER && now - s.last >= s.every * DAY;
}

/** chiesto adesso: la prossima volta fra quanto si è scelto */
export function donateShown(now = Date.now()): void {
  save({ ...load(), last: now });
}

/** ogni quanti giorni torna il messaggio (0 = mai) */
export function donateEvery(): DonateEvery {
  return load().every;
}

/** scelto in Impostazioni › Supporto; "Ho già donato" sceglie 0 (mai) */
export function setDonateEvery(every: DonateEvery): void {
  save({ ...load(), every });
}
