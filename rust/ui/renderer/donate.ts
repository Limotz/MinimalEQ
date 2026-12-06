// MinimalEQ è gratis: ogni tanto chiede, con garbo, una donazione su Ko-fi.
// Regole: la prima volta dopo 7 giorni d'uso, poi al massimo una volta ogni 30 giorni; mai
// all'avvio né sopra un gioco (solo con la finestra davanti da un po' e niente altro aperto, lo
// decide app.ts). "Ho già donato" la spegne per sempre. Lo stato resta in questo PC.

const KEY = 'meq.donate';
const DAY = 24 * 60 * 60 * 1000;
export const FIRST_AFTER = 7 * DAY;
export const EVERY = 30 * DAY;

interface DonateState { first: number; last: number; done: boolean }

function load(): DonateState {
  try {
    const v = JSON.parse(localStorage.getItem(KEY) ?? 'null') as Partial<DonateState> | null;
    if (v && typeof v.first === 'number') {
      return { first: v.first, last: typeof v.last === 'number' ? v.last : 0, done: v.done === true };
    }
  } catch { /* si riparte da oggi */ }
  return { first: 0, last: 0, done: false };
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
  if (s.done || !s.first) return false;
  return now - s.first >= FIRST_AFTER && now - s.last >= EVERY;
}

/** chiesto adesso: la prossima volta fra 30 giorni */
export function donateShown(now = Date.now()): void {
  save({ ...load(), last: now });
}

/** "Ho già donato": non si chiede più */
export function donateDone(): void {
  save({ ...load(), done: true });
}
