// Curva dell'EQ: filtri RBJ ("Audio EQ Cookbook"), gli stessi che usano Equalizer APO e PipeWire.
// Gemello di dsp.rs (coeffs, band_db): l'interfaccia disegna la stessa curva che si sente.
import { hasGain, type Band, type Profile } from './model';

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

// una campana (il filtro di sempre)
export function peakDb(f: number, f0: number, gain: number, q: number): number {
  return bandDb(f, { Freq: f0, Gain: gain, Q: q });
}

export function responseDb(bands: readonly Band[], f: number): number {
  let sum = 0;
  for (const b of bands) sum += bandDb(f, b);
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

// ---------- volume uguale tra i profili (gemello di dsp.rs) ----------

// Risposta in potenza (dB) del filtro K di ITU-R BS.1770 (la misura dei LUFS) a `f` Hz
function kWeightDb(f: number): number {
  const stage = (b: number[], a: number[]) => {
    const w = 2 * Math.PI * f / FS;
    const c1 = Math.cos(w), s1 = Math.sin(w), c2 = Math.cos(2 * w), s2 = Math.sin(2 * w);
    const nr = b[0] + b[1] * c1 + b[2] * c2, ni = -(b[1] * s1 + b[2] * s2);
    const dr = a[0] + a[1] * c1 + a[2] * c2, di = -(a[1] * s1 + a[2] * s2);
    return 10 * Math.log10((nr * nr + ni * ni) / (dr * dr + di * di));
  };
  return stage([1.53512485958697, -2.69169618940638, 1.19839281085285], [1, -1.69065929318241, 0.73248077421585])
    + stage([1, -2, 1], [1, -1.99004745483398, 0.99007225036621]);
}

// Di quanto la curva cambia il volume percepito (dB): rumore rosa pesato col filtro K
export function loudnessDb(bands: readonly Band[]): number {
  let withEq = 0, without = 0;
  for (let i = 0; i < 300; i++) {
    const f = 20 * Math.pow(1000, i / 299);
    const w = Math.pow(10, kWeightDb(f) / 10);
    withEq += w * Math.pow(10, responseDb(bands, f) / 10);
    without += w;
  }
  return 10 * Math.log10(withEq / without);
}

type PreampProfile = Pick<Profile, 'AutoPreamp' | 'Preamp' | 'Bands'> & { Off?: boolean };

// Il preamp di un profilo tenendo conto delle impostazioni: con il volume uguale, tutti i profili
// automatici allo stesso volume percepito, col margine del profilo che ne ha bisogno di più
export function profilePreamp(p: PreampProfile, s: { EqualLoudness: boolean; Profiles: readonly PreampProfile[] }): number {
  if (!p.AutoPreamp || !s.EqualLoudness) return effectivePreamp(p);
  let common = 0;
  for (const x of s.Profiles) {
    if (x.AutoPreamp && !x.Off) common = Math.max(common, maxResponse(x.Bands) - loudnessDb(x.Bands));
  }
  const v = loudnessDb(p.Bands) + common;
  return v > 0.05 ? -Math.ceil(v * 10) / 10 : 0;
}

export function fmtGain(v: number): string {
  if (Math.abs(v) < 0.05) return '0';
  return (v > 0 ? '+' : '') + v.toLocaleString('it-IT', { minimumFractionDigits: 1, maximumFractionDigits: 1 });
}

export function fmtFreq(f: number): string {
  return f >= 1000 ? (f / 1000).toLocaleString('it-IT', { maximumFractionDigits: 1 }) + 'k' : String(Math.round(f));
}
