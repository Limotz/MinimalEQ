// Curva dell'EQ: filtri peaking RBJ, gli stessi che usano Equalizer APO e PipeWire (bq_peaking).
import type { Band, Profile } from './model';

const FS = 48000;

export function peakDb(f: number, f0: number, gain: number, q: number): number {
  if (Math.abs(gain) < 1e-6) return 0;
  const A = Math.pow(10, gain / 40);
  const w0 = (2 * Math.PI * f0) / FS;
  const alpha = Math.sin(w0) / (2 * q);
  const cw0 = Math.cos(w0);
  const b0 = 1 + alpha * A, b1 = -2 * cw0, b2 = 1 - alpha * A;
  const a0 = 1 + alpha / A, a1 = -2 * cw0, a2 = 1 - alpha / A;
  const w = (2 * Math.PI * f) / FS;
  const c1 = Math.cos(w), s1 = Math.sin(w), c2 = Math.cos(2 * w), s2 = Math.sin(2 * w);
  const nr = b0 + b1 * c1 + b2 * c2, ni = b1 * s1 + b2 * s2;
  const dr = a0 + a1 * c1 + a2 * c2, di = a1 * s1 + a2 * s2;
  return 10 * Math.log10((nr * nr + ni * ni) / (dr * dr + di * di));
}

export function responseDb(bands: readonly Band[], f: number): number {
  let sum = 0;
  for (const b of bands) sum += peakDb(f, b.Freq, b.Gain, b.Q);
  return sum;
}

export function maxResponse(bands: readonly Band[]): number {
  let max = -Infinity;
  for (let i = 0; i < 400; i++) {
    const f = 20 * Math.pow(1000, i / 399);
    max = Math.max(max, responseDb(bands, f));
  }
  return max;
}

// Preamp automatico: abbassa il volume quanto basta per evitare la distorsione (clipping)
export function effectivePreamp(p: Pick<Profile, 'AutoPreamp' | 'Preamp' | 'Bands'>): number {
  if (!p.AutoPreamp) return p.Preamp;
  const m = maxResponse(p.Bands);
  return m > 0.05 ? -Math.ceil(m * 10) / 10 : 0;
}

export function fmtGain(v: number): string {
  if (Math.abs(v) < 0.05) return '0';
  return (v > 0 ? '+' : '') + v.toLocaleString('it-IT', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
}

export function fmtFreq(f: number): string {
  return f >= 1000 ? (f / 1000).toLocaleString('it-IT', { maximumFractionDigits: 1 }) + 'k' : String(Math.round(f));
}
