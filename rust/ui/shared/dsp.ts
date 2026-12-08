// Curva dell'EQ: filtri RBJ ("Audio EQ Cookbook"), gli stessi che usano Equalizer APO e PipeWire.
// Gemello di dsp.rs (coeffs, band_db): l'interfaccia disegna la stessa curva che si sente. Serve
// solo per disegnare, a ogni fotogramma: il preamp lo calcola il motore (glossario).
import { hasGain, type Band } from './model';

const FS = 48000;

// [b0, b1, b2, a0, a1, a2] del filtro di una banda
function coeffs(b: Band): number[] {
  const f0 = Math.min(Math.max(b.Freq, 1), FS * 0.49);
  const q = Number.isFinite(b.Q) ? Math.max(b.Q, 0.1) : 1;
  const A = Math.pow(10, b.Gain / 40);
  const w0 = 2 * Math.PI * f0 / FS;
  const cw = Math.cos(w0), alpha = Math.sin(w0) / (2 * q), sa = 2 * Math.sqrt(A) * alpha;
  switch (b.Type ?? 'peak') {
    case 'lowshelf': return [
      A * ((A + 1) - (A - 1) * cw + sa), 2 * A * ((A - 1) - (A + 1) * cw), A * ((A + 1) - (A - 1) * cw - sa),
      (A + 1) + (A - 1) * cw + sa, -2 * ((A - 1) + (A + 1) * cw), (A + 1) + (A - 1) * cw - sa];
    case 'highshelf': return [
      A * ((A + 1) + (A - 1) * cw + sa), -2 * A * ((A - 1) + (A + 1) * cw), A * ((A + 1) + (A - 1) * cw - sa),
      (A + 1) - (A - 1) * cw + sa, 2 * ((A - 1) - (A + 1) * cw), (A + 1) - (A - 1) * cw - sa];
    case 'highpass': return [(1 + cw) / 2, -(1 + cw), (1 + cw) / 2, 1 + alpha, -2 * cw, 1 - alpha];
    case 'lowpass': return [(1 - cw) / 2, 1 - cw, (1 - cw) / 2, 1 + alpha, -2 * cw, 1 - alpha];
    case 'notch': return [1, -2 * cw, 1, 1 + alpha, -2 * cw, 1 - alpha];
    default: return [1 + alpha * A, -2 * cw, 1 - alpha * A, 1 + alpha / A, -2 * cw, 1 - alpha / A];
  }
}

// fa qualcosa all'audio: un filtro col guadagno solo se il guadagno non è quasi zero
export function bandActive(b: Band): boolean {
  return !hasGain(b.Type) || Math.abs(b.Gain) >= 0.05;
}

// quanto una banda alza o abbassa (dB) alla frequenza f
export function bandDb(f: number, b: Band): number {
  if (!bandActive(b)) return 0;
  const [b0, b1, b2, a0, a1, a2] = coeffs(b);
  const w = (2 * Math.PI * f) / FS;
  const c1 = Math.cos(w), s1 = Math.sin(w), c2 = Math.cos(2 * w), s2 = Math.sin(2 * w);
  const nr = b0 + b1 * c1 + b2 * c2, ni = b1 * s1 + b2 * s2;
  const dr = a0 + a1 * c1 + a2 * c2, di = a1 * s1 + a2 * s2;
  return Math.max(-120, 10 * Math.log10((nr * nr + ni * ni) / (dr * dr + di * di)));
}

export function responseDb(bands: readonly Band[], f: number): number {
  let sum = 0;
  for (const b of bands) sum += bandDb(f, b);
  return sum;
}

export function fmtGain(v: number): string {
  if (Math.abs(v) < 0.05) return '0';
  return (v > 0 ? '+' : '') + v.toLocaleString('it-IT', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
}

export function fmtFreq(f: number): string {
  return f >= 1000 ? (f / 1000).toLocaleString('it-IT', { maximumFractionDigits: 1 }) + 'k' : String(Math.round(f));
}
