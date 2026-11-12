// Le zone di frequenza con il loro nome, per chi non sa cosa vuol dire "4 kHz".
// Nomi ed effetti dalla guida "Equalizzatore audio: utilizzarlo efficacemente" (fabiocasamento.com),
// adattati all'ascolto: cosa dà ogni zona e cosa succede se la alzi troppo.
import type { Band } from './model';
import { responseDb } from './dsp';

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
  if (f < 45) return 'sub-bassi: forza e impatto, si sentono più che si ascoltano';
  if (f < 90) return 'fondo: il peso dei bassi';
  if (f < 180) return 'calore e colpo, ma in eccesso rimbomba';
  if (f < 350) return 'corpo, ma in eccesso fa "fango"';
  if (f < 700) return 'pienezza, ma in eccesso suona nasale';
  if (f < 1400) return 'attacco di voci e strumenti';
  if (f < 2800) return 'mordente, ma in eccesso suona metallico';
  if (f < 5600) return 'presenza: chiarezza della voce, in eccesso affatica';
  if (f < 11000) return 'brillantezza, ma in eccesso le "s" fischiano';
  return 'aria: ariosità e spazio';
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
    return 'Tanti medio-alti (2–6 kHz): rendono il suono più chiaro ma, alzati così, possono affaticare l\'ascolto. Prova a scendere un po\'.';
  }
  if (peakIn(bands, 6000, 11000) > SIBILANCE_DB) {
    return 'Tanti acuti intorno agli 8 kHz: le "s" possono diventare fastidiose. Prova a scendere un po\'.';
  }
  return null;
}
