/* MinimalEQ reveal — sound design + music bed, synthesized to a WAV.
   Palette is deliberately soft: air swells instead of noise bursts, warm
   pentatonic bells instead of clicks, no high-Q resonance anywhere.
   Every cue is locked to the timestamps in scene.html's render(t).          */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
const DIR = path.dirname(fileURLToPath(import.meta.url));

const SR = 48000, DUR = 36.8, N = (SR * DUR) | 0;
const L = new Float64Array(N), R = new Float64Array(N);
const SL = new Float64Array(N), SR_ = new Float64Array(N);   // reverb sends

/* deterministic noise, so a re-render is bit-identical */
let _s = 0x2f6e2b1;
const rnd = () => { _s ^= _s << 13; _s ^= _s >>> 17; _s ^= _s << 5; return (_s >>> 0) / 2147483648 - 1; };

const pan2 = p => [Math.cos((p + 1) * Math.PI / 4), Math.sin((p + 1) * Math.PI / 4)];
function add(i, l, r, send = 0) {
  if (i < 0 || i >= N) return;
  L[i] += l; R[i] += r;
  if (send) { SL[i] += l * send; SR_[i] += r * send; }
}
/* smooth, click-free bell curve */
const bump = (p, sh = 1.6) => Math.pow(Math.sin(Math.PI * Math.max(0, Math.min(1, p))), sh);

/* ------------------------------------------------------------- PALETTE --- */

/* AIR — the swoosh. Wide, gentle noise band, slow in and out, lots of space. */
function air(t0, dur, f0, f1, gain, { pan = 0, send = 0.62, shape = 1.7, q = 0.75 } = {}) {
  const n = (dur * SR) | 0, s0 = (t0 * SR) | 0, [gl, gr] = pan2(pan);
  let lp = 0, bp = 0, sm = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n;
    const f = f0 * Math.pow(f1 / f0, p);
    const F = 2 * Math.sin(Math.PI * Math.min(f, 7000) / SR), Q = 1 / q;
    const hp = rnd() - lp - Q * bp; bp += F * hp; lp += F * bp;
    sm += 0.35 * (bp - sm);                       // take the edge off
    const v = sm * bump(p, shape) * gain;
    add(s0 + i, v * gl, v * gr, send);
  }
}

/* RISE — a soft filtered swell that climbs; no resonance, no hiss */
function rise(t0, dur, f0, f1, gain, { send = 0.5, shape = 1.4, pan = 0 } = {}) {
  const n = (dur * SR) | 0, s0 = (t0 * SR) | 0, [gl, gr] = pan2(pan);
  let lp1 = 0, lp2 = 0, ph = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n;
    const f = f0 * Math.pow(f1 / f0, p);
    ph += 2 * Math.PI * (f * 0.5) / SR;
    const src = rnd() * 0.55 + Math.sin(ph) * 0.45;         // noise + a soft tone
    const a = 1 - Math.exp(-2 * Math.PI * Math.min(f, 6500) / SR);
    lp1 += a * (src - lp1); lp2 += a * (lp1 - lp2);
    const v = lp2 * bump(p, shape) * gain;
    add(s0 + i, v * gl, v * gr, send);
  }
}

/* BELL — warm, wooden, soft attack. The only "event" sound in the film. */
function bell(t0, freq, gain, { decay = 3.4, pan = 0, send = 0.55 } = {}) {
  const dur = Math.min(3.2, 5 / decay + 0.35);
  const n = (dur * SR) | 0, s0 = (t0 * SR) | 0, [gl, gr] = pan2(pan);
  let p1 = 0, p2 = 0, p3 = 0, lp = 0;
  const a = 1 - Math.exp(-2 * Math.PI * 4200 / SR);
  for (let i = 0; i < n; i++) {
    const t = i / SR;
    p1 += 2 * Math.PI * freq / SR;
    p2 += 2 * Math.PI * freq * 2.0 / SR;
    p3 += 2 * Math.PI * freq * 3.01 / SR;
    const atk = 1 - Math.exp(-t / 0.010);                   // 10 ms, no click
    const s = Math.sin(p1) * Math.exp(-t * decay)
            + Math.sin(p2) * 0.28 * Math.exp(-t * decay * 1.9)
            + Math.sin(p3) * 0.11 * Math.exp(-t * decay * 3.0);
    lp += a * (s - lp);
    const v = lp * atk * gain;
    add(s0 + i, v * gl, v * gr, send);
  }
}

/* THUMP — soft sub weight. Slow attack, no transient spike. */
function thump(t0, gain, { f0 = 96, f1 = 38, dur = 1.9, decay = 2.3, send = 0.14 } = {}) {
  const n = (dur * SR) | 0, s0 = (t0 * SR) | 0; let ph = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n, t = i / SR;
    ph += 2 * Math.PI * (f1 + (f0 - f1) * Math.exp(-t * 7)) / SR;
    const env = Math.exp(-p * decay) * (1 - Math.exp(-t / 0.012));
    const v = Math.sin(ph) * env * gain;
    add(s0 + i, v, v, send);
  }
}

/* --------------------------------------------------------------- MUSIC --- */
/* 120 BPM, grid offset so the downbeat lands on the logo reveal at 2.30 s   */
const T0 = 2.30, BEAT = 0.5, BAR = 4 * BEAT;
const bar = n => T0 + n * BAR;

const CHORDS = [
  { at: bar(0),  len: BAR * 2,   notes: [110.00, 130.81, 164.81], root: 55.00 },  // Am
  { at: bar(2),  len: BAR * 2,   notes: [ 87.31, 130.81, 174.61], root: 43.65 },  // F
  { at: bar(4),  len: BAR * 2,   notes: [ 98.00, 130.81, 164.81], root: 65.41 },  // C
  { at: bar(6),  len: BAR * 2,   notes: [ 98.00, 123.47, 146.83], root: 49.00 },  // G
  { at: bar(8),  len: BAR * 2,   notes: [110.00, 130.81, 164.81], root: 55.00 },  // Am
  { at: bar(10), len: BAR * 2,   notes: [ 87.31, 130.81, 174.61], root: 43.65 },  // F
  { at: bar(12), len: BAR * 2,   notes: [ 98.00, 130.81, 164.81], root: 65.41 },  // C
  { at: bar(14), len: BAR * 1,   notes: [ 98.00, 123.47, 146.83], root: 49.00 },  // G
  { at: bar(15), len: BAR * 2.4, notes: [110.00, 130.81, 164.81], root: 55.00 },  // Am resolve
];

const kicks = [];
function duck(t) {
  let d = 1;
  for (const k of kicks) { const x = t - k; if (x >= -0.01 && x < 0.44) d = Math.min(d, 0.48 + 0.52 * Math.pow(Math.max(0, x) / 0.44, 0.6)); }
  return d;
}

function pad(c, gain, openFrom, openTo) {
  const n = (c.len * SR) | 0, s0 = (c.at * SR) | 0;
  const os = c.notes.flatMap(f => [0.997, 1.003, 2].map(d => ({ f: f * (d === 2 ? 2 : d), ph: rnd() * 6.28, g: d === 2 ? 0.3 : 1 })));
  let lp = 0, lp2 = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n, t = c.at + i / SR;
    const env = Math.min(1, p * 7) * Math.min(1, (1 - p) * 6);
    let s = 0;
    for (const o of os) { o.ph += 2 * Math.PI * o.f / SR; s += (Math.sin(o.ph) + 0.18 * Math.sin(o.ph * 3)) * o.g; }
    s /= os.length;
    const cut = openFrom * Math.pow(openTo / openFrom, p);
    const a = 1 - Math.exp(-2 * Math.PI * cut / SR);
    lp += a * (s - lp); lp2 += a * (lp - lp2);
    const v = lp2 * env * gain * duck(t);
    add(s0 + i, v * 0.9, v * 1.1, 0.55);
  }
}

function bassNote(t0, dur, f, gain) {
  const n = (dur * SR) | 0, s0 = (t0 * SR) | 0; let ph = 0, lp = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n, t = t0 + i / SR;
    ph += 2 * Math.PI * f / SR;
    const src = Math.sin(ph) + 0.22 * Math.sin(ph * 2);
    const a = 1 - Math.exp(-2 * Math.PI * 150 / SR);
    lp += a * (src - lp);
    const v = lp * Math.min(1, p * 34) * Math.pow(1 - p, 1.1) * gain * duck(t);
    add(s0 + i, v, v, 0.04);
  }
}

/* soft round kick: sub weight, almost no click */
function kick(t0, gain) {
  const n = (0.5 * SR) | 0, s0 = (t0 * SR) | 0; let ph = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n, t = i / SR;
    ph += 2 * Math.PI * (46 + 90 * Math.exp(-t * 30)) / SR;
    const v = Math.sin(ph) * Math.exp(-p * 6.5) * (1 - Math.exp(-t / 0.004)) * gain;
    add(s0 + i, v, v, 0.06);
  }
}

/* shaker instead of a hi-hat — softer, rounder */
function shaker(t0, gain, pan) {
  const n = (0.10 * SR) | 0, s0 = (t0 * SR) | 0, [gl, gr] = pan2(pan);
  let bp = 0, lp = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n;
    const F = 2 * Math.sin(Math.PI * 3600 / SR);
    const hp = rnd() - lp - 1.4 * bp; bp += F * hp; lp += F * bp;
    const v = bp * bump(p, 1.1) * gain;
    add(s0 + i, v * gl, v * gr, 0.4);
  }
}

/* A-minor pentatonic, the only notes any bell plays */
const PENT = [440.00, 523.25, 587.33, 659.25, 784.00, 880.00, 1046.50, 1174.66, 1318.51, 1568.00];
const pent = i => PENT[Math.max(0, Math.min(PENT.length - 1, i))];

/* ======================= arrangement ======================= */

/* -- music -- */
for (let t = bar(2); t < 30.9; t += BEAT) {
  if (t > 19.0 && t < 21.0) continue;                 // breathe under smart analysis
  kicks.push(t);
}
kicks.push(31.50);                                     // outro
for (const c of CHORDS) pad(c, 0.30, c.at < 4 ? 300 : 950, 2300);
pad({ at: 0, len: 2.5, notes: [110.00, 164.81] }, 0.17, 170, 650);   // opening drone
for (const k of kicks) kick(k, k === 31.50 ? 0.85 : 0.68);
for (let t = bar(3) + BEAT / 2; t < 30.8; t += BEAT) {
  if (t > 19.0 && t < 21.0) continue;
  shaker(t, 0.085, ((t * 7) % 1) * 0.7 - 0.35);
}
for (const c of CHORDS) {
  if (c.at < bar(2)) continue;
  let k = 0;
  for (let t = c.at; t < Math.min(c.at + c.len, 31.1); t += BEAT / 2, k++) {
    if (t > 19.0 && t < 21.0) continue;
    bassNote(t, BEAT / 2 * 0.95, c.root * (k % 4 === 3 ? 2 : 1), 0.30);
  }
}
/* sparse pentatonic motif over the chord changes */
for (const [t, i, g] of [
  [bar(2), 5, .13], [bar(2) + 1.5, 7, .10], [bar(4), 6, .13], [bar(4) + 1.0, 8, .10],
  [bar(6), 4, .12], [bar(8), 5, .12], [bar(10), 7, .11], [bar(12), 8, .12],
  [bar(14), 6, .12], [bar(15), 5, .14], [bar(15) + 2.0, 9, .11],
]) bell(t, pent(i), g, { decay: 1.5, pan: ((i % 3) - 1) * 0.35 });

/* -- sound design, cue by cue -- */
air(0.05, 1.45, 260, 700, 0.17, { shape: 1.4 });                      // the signal breathes
rise(1.20, 1.15, 220, 3200, 0.26, { shape: 1.3 });                    // playhead sweeps
air(1.45, 0.95, 900, 3600, 0.13, { shape: 2.2, pan: 0.2 });
thump(2.30, 0.80, { f0: 120, f1: 34, dur: 2.4, decay: 1.9 });         // LOGO
bell(2.30, pent(5), 0.20, { decay: 1.1 });
air(2.28, 1.30, 3400, 700, 0.14, { shape: 1.0, send: 0.7 });
bell(2.62, pent(3), 0.11, { decay: 1.8, pan: -0.25 });                // wordmark
bell(3.42, pent(6), 0.085, { decay: 2.2, pan: 0.3 });                 // tagline

air(4.60, 0.85, 1800, 420, 0.13, { shape: 1.3, send: 0.66 });         // hero out
air(5.00, 0.95, 380, 2000, 0.16, { shape: 1.8 });                     // window in
thump(5.62, 0.26, { f0: 88, f1: 44, dur: 1.0, decay: 3.2 });
bell(5.72, pent(2), 0.10, { decay: 2.4, pan: 0.35 });                 // power on
rise(5.90, 1.05, 350, 2200, 0.15, { shape: 1.5 });                    // curve draws in
for (let i = 0; i < 8; i++)                                           // eight bands
  bell(6.42 + i * 0.042, pent(i + 1), 0.075, { decay: 3.0, pan: -0.45 + i * 0.13 });
rise(6.90, 0.85, 500, 2600, 0.20, { shape: 1.2 });                    // the drag
bell(6.92, pent(2), 0.09, { decay: 2.6 });
bell(7.74, pent(4), 0.07, { decay: 2.8, pan: 0.2 });                  // settles
bell(8.12, pent(3), 0.075, { decay: 2.6, pan: -0.3 });                // auto preamp
air(8.60, 1.30, 700, 3000, 0.11, { shape: 2.0, send: 0.7 });          // spectrum rises

air(10.00, 0.95, 2200, 520, 0.16, { shape: 1.4, pan: -0.3 });         // window slides left
air(10.55, 0.80, 560, 2200, 0.11, { shape: 1.9, pan: 0.35 });         // copy arrives right
bell(11.02, pent(2), 0.10, { decay: 2.4, pan: -0.35 });               // per-app EQ on
for (let i = 0; i < 4; i++)                                           // linked apps
  bell(11.22 + i * 0.16, pent(i + 3), 0.085, { decay: 2.6, pan: -0.45 + i * 0.3 });
for (let i = 0; i < 3; i++)                                           // the other curves
  air(11.92 + i * 0.16, 1.0, 800 + i * 400, 2600, 0.075, { pan: -0.4 + i * 0.4, shape: 2.0 });

air(14.30, 0.95, 2200, 480, 0.16, { shape: 1.4 });                    // window to centre
air(14.85, 0.80, 520, 2000, 0.11, { shape: 1.9 });                    // title drops in
bell(15.22, pent(2), 0.10, { decay: 2.4, pan: 0.3 });                 // auto-switch on
air(15.70, 0.90, 1900, 600, 0.14, { shape: 1.3, send: 0.68 });        // PROFILE SWITCH
thump(16.05, 0.34, { f0: 96, f1: 40, dur: 1.4, decay: 2.6 });
bell(16.08, pent(4), 0.12, { decay: 1.9 });
bell(16.20, pent(6), 0.10, { decay: 2.1, pan: 0.25 });

air(18.30, 0.90, 1700, 440, 0.13, { shape: 1.3, send: 0.68 });        // window dims back
air(19.10, 0.90, 440, 2200, 0.15, { shape: 1.8 });                    // dialog arrives
bell(20.18, pent(3), 0.10, { decay: 2.4, pan: 0.2 });                 // goal picked
air(20.35, 1.55, 600, 2400, 0.085, { shape: 2.1, send: 0.72 });       // listening
for (let i = 0; i < 5; i++)
  bell(20.55 + i * 0.26, pent(4 + (i % 4)), 0.045, { decay: 3.2, pan: ((i % 3) - 1) * 0.5 });
thump(21.88, 0.32, { f0: 92, f1: 42, dur: 1.3, decay: 2.8 });         // result lands
bell(21.90, pent(5), 0.12, { decay: 1.8 });
bell(22.02, pent(7), 0.095, { decay: 2.0, pan: 0.25 });
rise(22.05, 0.80, 480, 2400, 0.13, { shape: 1.4 });                   // proposed curve draws

air(22.95, 0.95, 1900, 520, 0.15, { shape: 1.4 });                    // into the look beat
bell(24.00, pent(4), 0.105, { decay: 2.2, pan: -0.3 });               // theme: light
bell(25.00, pent(6), 0.105, { decay: 2.2, pan: 0.0 });                // theme: OLED
bell(26.00, pent(5), 0.105, { decay: 2.2, pan: 0.3 });                // theme: dark
bell(26.80, pent(7), 0.095, { decay: 2.4, pan: -0.2 });               // back to brand
for (const t of [24.0, 25.0, 26.0, 26.8]) air(t - 0.08, 0.55, 1400, 3000, 0.055, { shape: 2.0 });

air(27.00, 0.95, 2100, 500, 0.16, { shape: 1.4, pan: 0.25 });         // to the wizard
air(27.80, 0.85, 480, 2100, 0.13, { shape: 1.8, pan: -0.25 });
for (let i = 0; i < 3; i++) {                                         // each step completes
  const t = [28.70, 29.35, 30.00][i];
  rise(t, 0.50, 500, 1800, 0.075, { shape: 1.5 });
  bell(t + 0.48, pent(4 + i * 2), 0.10, { decay: 2.4, pan: -0.3 + i * 0.3 });
}
bell(30.58, pent(9), 0.10, { decay: 2.6 });                           // all set

air(31.00, 1.05, 2000, 380, 0.17, { shape: 1.3, send: 0.7 });         // everything clears
thump(31.50, 0.80, { f0: 128, f1: 32, dur: 3.0, decay: 1.5 });        // OUTRO
bell(31.50, pent(5), 0.17, { decay: 1.0 });
air(31.48, 1.40, 3000, 650, 0.13, { shape: 1.0, send: 0.72 });
bell(32.28, pent(3), 0.075, { decay: 2.6, pan: -0.25 });              // tagline
bell(32.64, pent(6), 0.065, { decay: 2.8, pan: 0.25 });               // sub-line
bell(33.04, pent(7), 0.095, { decay: 2.4 });                          // CTA
bell(33.16, pent(9), 0.070, { decay: 2.6, pan: 0.3 });
air(33.00, 1.90, 700, 2200, 0.075, { shape: 2.2, send: 0.72 });

/* ------------------------------------------------- reverb (Schroeder) ---- */
function reverb(src, outA, outB) {
  const combs = [1557, 1617, 1491, 1422, 1277, 1356].map(d => ({ d, buf: new Float64Array(d), i: 0, g: 0.83 }));
  const aps = [225, 556, 441].map(d => ({ d, buf: new Float64Array(d), i: 0, g: 0.5 }));
  let lpA = 0;
  for (let n = 0; n < N; n++) {
    const x = src[n] * 0.24;
    let y = 0;
    for (const c of combs) {
      const v = c.buf[c.i];
      y += v;
      lpA += 0.5 * (v - lpA);                      // darker tail
      c.buf[c.i] = x + lpA * c.g;
      if (++c.i >= c.d) c.i = 0;
    }
    y /= combs.length;
    for (const a of aps) {
      const v = a.buf[a.i], out = -a.g * y + v;
      a.buf[a.i] = y + a.g * out;
      if (++a.i >= a.d) a.i = 0;
      y = out;
    }
    outA[n] += y; outB[n] += y;
  }
}
const wetL = new Float64Array(N), wetR = new Float64Array(N);
reverb(SL, wetL, wetR);
reverb(SR_, wetR, wetL);
for (let i = 0; i < N; i++) { L[i] += wetL[i] * 0.58; R[i] += wetR[i] * 0.58; }

/* --------------------------- master: HPF, high-shelf tilt, soft limit ---- */
let p1 = 0, p2 = 0, h1 = 0, h2 = 0;
const aHP = 1 - Math.exp(-2 * Math.PI * 28 / SR);
const aHS = 1 - Math.exp(-2 * Math.PI * 5200 / SR);
for (let i = 0; i < N; i++) {
  p1 += aHP * (L[i] - p1); L[i] -= p1;             // rumble out
  p2 += aHP * (R[i] - p2); R[i] -= p2;
  h1 += aHS * (L[i] - h1); L[i] = h1 + (L[i] - h1) * 0.62;   // -4 dB above 5 kHz
  h2 += aHS * (R[i] - h2); R[i] = h2 + (R[i] - h2) * 0.62;
}
let peak = 0;
for (let i = 0; i < N; i++) peak = Math.max(peak, Math.abs(L[i]), Math.abs(R[i]));
const pre = 0.80 / peak;
let env = 0;
for (let i = 0; i < N; i++) {
  L[i] *= pre; R[i] *= pre;
  const m = Math.max(Math.abs(L[i]), Math.abs(R[i]));
  env = m > env ? m : env + (m - env) * 0.0003;
  const g = env > 0.9 ? 0.9 / env : 1;
  L[i] = Math.tanh(L[i] * g * 1.05);
  R[i] = Math.tanh(R[i] * g * 1.05);
}
for (let i = 0; i < SR * 0.04; i++) { const g = i / (SR * 0.04); L[i] *= g; R[i] *= g; }
for (let i = 0; i < SR * 0.40; i++) { const g = i / (SR * 0.40), j = N - 1 - i; L[j] *= g; R[j] *= g; }

/* ------------------------------------------------------------- write ----- */
const buf = Buffer.alloc(44 + N * 4);
buf.write('RIFF', 0); buf.writeUInt32LE(36 + N * 4, 4); buf.write('WAVE', 8);
buf.write('fmt ', 12); buf.writeUInt32LE(16, 16); buf.writeUInt16LE(1, 20);
buf.writeUInt16LE(2, 22); buf.writeUInt32LE(SR, 24); buf.writeUInt32LE(SR * 4, 28);
buf.writeUInt16LE(4, 32); buf.writeUInt16LE(16, 34);
buf.write('data', 36); buf.writeUInt32LE(N * 4, 40);
for (let i = 0; i < N; i++) {
  buf.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(L[i] * 32767))), 44 + i * 4);
  buf.writeInt16LE(Math.max(-32768, Math.min(32767, Math.round(R[i] * 32767))), 46 + i * 4);
}
fs.writeFileSync(path.join(DIR, 'audio.wav'), buf);
console.log(`audio.wav  ${DUR}s  ${kicks.length} kicks`);
