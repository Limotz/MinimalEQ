// Le zone di frequenza con il loro nome, per chi non sa cosa vuol dire "4 kHz".
// Nomi ed effetti dalla guida "Equalizzatore audio: utilizzarlo efficacemente" (fabiocasamento.com),
// adattati all'ascolto: cosa dà ogni zona e cosa succede se la alzi troppo.
import type { Band, FilterKind } from './model';
import { responseDb } from './dsp';
import { t } from './i18n';

// ---------- i tipi di filtro, per come li vede chi usa MinimalEQ ----------

export const KIND_NAME: Record<FilterKind, string> = {
  peak: 'Campana', lowshelf: 'Mensola bassi', highshelf: 'Mensola acuti',
  highpass: 'Passa-alto', lowpass: 'Passa-basso', notch: 'Notch',
};

// sotto il punto, al posto del guadagno, per i filtri che non ne hanno
export const KIND_SHORT: Record<FilterKind, string> = {
  peak: '', lowshelf: '', highshelf: '', highpass: 'PA', lowpass: 'PB', notch: 'notch',
};

// cosa fa, in una riga (menu e fumetto)
export const KIND_WHAT: Record<FilterKind, string> = {
  peak: 'alza o abbassa una zona attorno alla frequenza',
  lowshelf: 'alza o abbassa tutto sotto la frequenza',
  highshelf: 'alza o abbassa tutto sopra la frequenza',
  highpass: 'toglie tutto sotto la frequenza (rimbombo, vibrazioni)',
  lowpass: 'toglie tutto sopra la frequenza',
  notch: 'taglio strettissimo, per un ronzio (la corrente: 50 Hz)',
};

// Q di partenza scegliendo un tipo: le mensole e i passa-alto/basso stanno bene a 0,71 (niente
// gobbe), il notch è stretto, la campana è quella di sempre
export const KIND_Q: Record<FilterKind, number> = {
  peak: 1.41, lowshelf: 0.71, highshelf: 0.71, highpass: 0.71, lowpass: 0.71, notch: 8,
};

export interface Zone { from: number; to: number; label: string }

// sopra il grafico: poche zone larghe, che si leggono anche a finestra stretta
export const ZONES: readonly Zone[] = [
  { from: 20, to: 60, label: 'Sub' },
  { from: 60, to: 250, label: 'Bassi' },
  { from: 250, to: 2000, label: 'Medi' },
  { from: 2000, to: 6000, label: 'Presenza' },
  { from: 6000, to: 20000, label: 'Aria' },
];

// cosa fa una frequenza, in una riga (nel fumetto del punto sotto il mouse)
export function describe(f: number): string {
  if (f < 45) return t('sub-bassi: forza e impatto, si sentono più che si ascoltano');
  if (f < 90) return t('fondo: il peso dei bassi');
  if (f < 180) return t('calore e colpo, ma in eccesso rimbomba');
  if (f < 350) return t('corpo, ma in eccesso fa "fango"');
  if (f < 700) return t('pienezza, ma in eccesso suona nasale');
  if (f < 1400) return t('attacco di voci e strumenti');
  if (f < 2800) return t('mordente, ma in eccesso suona metallico');
  if (f < 5600) return t('presenza: chiarezza della voce, in eccesso affatica');
  if (f < 11000) return t('brillantezza, ma in eccesso le "s" fischiano');
  return t('aria: ariosità e spazio');
}

function peakIn(bands: readonly Band[], from: number, to: number): number {
  let max = -Infinity;
  for (let i = 0; i < 40; i++) max = Math.max(max, responseDb(bands, from * Math.pow(to / from, i / 39)));
  return max;
}

// medio-alti oltre questo (dB) affaticano; intorno agli 8 kHz oltre questo fischiano le "s"
export const FATIGUE_DB = 4;
export const SIBILANCE_DB = 5;

// Un avviso se la curva alza troppo le zone che stancano l'orecchio, altrimenti null.
export function fatigueWarning(bands: readonly Band[]): string | null {
  if (peakIn(bands, 2000, 6000) > FATIGUE_DB) {
    return t('Tanti medio-alti (2–6 kHz): rendono il suono più chiaro ma, alzati così, possono affaticare l\'ascolto. Prova a scendere un po\'.');
  }
  if (peakIn(bands, 6000, 11000) > SIBILANCE_DB) {
    return t('Tanti acuti intorno agli 8 kHz: le "s" possono diventare fastidiose. Prova a scendere un po\'.');
  }
  return null;
}
