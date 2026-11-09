/* MinimalEQ reveal — sound design + music bed, synthesized to a WAV.
   Every cue is locked to the timestamps in scene.html's render(t).            */
import fs from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';
const DIR = path.dirname(fileURLToPath(import.meta.url));

const SR = 48000, DUR = 20.6, N = (SR * DUR) | 0;
const L = new Float64Array(N), R = new Float64Array(N);     // dry
const SL = new Float64Array(N), SR_ = new Float64Array(N);  // reverb send

/* deterministic noise, so a re-render is bit-identical */
let _s = 0x2f6e2b1;
const rnd = () => { _s ^= _s << 13; _s ^= _s >>> 17; _s ^= _s << 5; return (_s >>> 0) / 2147483648 - 1; };

const pan2 = p => [Math.cos((p + 1) * Math.PI / 4), Math.sin((p + 1) * Math.PI / 4)];
function add(i, l, r, send = 0) {
  if (i < 0 || i >= N) return;
  L[i] += l; R[i] += r;
  if (send) { SL[i] += l * send; SR_[i] += r * send; }
}

/* ---------------------------------------------------------------- SFX ---- */

/* band-swept noise: whooshes, risers, air */
function whoosh(t0, dur, f0, f1, gain, { q = 1.6, pan = 0, send = 0.3, shape = 1.5 } = {}) {
  const n = (dur * SR) | 0, s0 = (t0 * SR) | 0, [gl, gr] = pan2(pan);
  let lp = 0, bp = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n;
    const f = f0 * Math.pow(f1 / f0, p);
    const F = 2 * Math.sin(Math.PI * Math.min(f, SR * 0.45) / SR), Q = 1 / q;
    const hp = rnd() - lp - Q * bp; bp += F * hp; lp += F * bp;
    const env = Math.pow(Math.sin(Math.PI * p), shape);
    const v = bp * env * gain;
    add(s0 + i, v * gl, v * gr, send);
  }
}

/* sine with a pitch drop — impacts and sub hits */
function sub(t0, dur, f0, f1, gain, { curve = 2.6, bend = 0.35, send = 0.18 } = {}) {
  const n = (dur * SR) | 0, s0 = (t0 * SR) | 0; let ph = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n;
    ph += 2 * Math.PI * (f0 + (f1 - f0) * Math.pow(p, bend)) / SR;
    const env = Math.pow(1 - p, curve) * Math.min(1, p * 400);
    const v = (Math.sin(ph) + 0.12 * Math.sin(ph * 2)) * env * gain;
    add(s0 + i, v, v, send);
  }
}

/* short pitched tick — UI clicks, point pops, chips */
function tick(t0, freq, gain, { dur = 0.085, pan = 0, decay = 26, noise = 0.22, send = 0.35 } = {}) {
  const n = (dur * SR) | 0, s0 = (t0 * SR) | 0, [gl, gr] = pan2(pan); let ph = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n, env = Math.exp(-p * decay) * Math.min(1, p * 800);
    ph += 2 * Math.PI * freq / SR;
    const v = (Math.sin(ph) * (1 - noise) + rnd() * noise * Math.exp(-p * 70)) * env * gain;
    add(s0 + i, v * gl, v * gr, send);
  }
}

/* resonant filter sweep — the "drag the band" gesture */
function sweep(t0, dur, f0, f1, gain, { q = 9, send = 0.4, shape = 1.0 } = {}) {
  const n = (dur * SR) | 0, s0 = (t0 * SR) | 0;
  let lp = 0, bp = 0, ph = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n;
    const f = f0 * Math.pow(f1 / f0, p);
    const F = 2 * Math.sin(Math.PI * Math.min(f, SR * 0.45) / SR), Q = 1 / q;
    ph += 2 * Math.PI * 70 / SR;
    const src = (rnd() * 0.5 + (ph % (2 * Math.PI)) / Math.PI - 1) * 0.6;  // noise + saw
    const hp = src - lp - Q * bp; bp += F * hp; lp += F * bp;
    const env = Math.pow(Math.sin(Math.PI * p), shape) * 0.6 + 0.4 * Math.sin(Math.PI * p);
    const v = bp * env * gain;
    add(s0 + i, v, v, send);
  }
}

/* --------------------------------------------------------------- MUSIC --- */
/* 120 BPM, grid offset so the downbeat lands on the logo impact at 2.15 s    */
const T0 = 2.15, BEAT = 0.5, BAR = 4 * BEAT;
const bar = n => T0 + n * BAR;

const CHORDS = [                       // vi - IV - I - V - vi
  { at: bar(0), len: BAR * 2,   notes: [110.00, 130.81, 164.81], root: 55.00 },  // Am
  { at: bar(2), len: BAR * 2,   notes: [ 87.31, 130.81, 174.61], root: 43.65 },  // F
  { at: bar(4), len: BAR * 2,   notes: [ 98.00, 130.81, 164.81], root: 65.41 },  // C
  { at: bar(6), len: BAR * 1,   notes: [ 98.00, 123.47, 146.83], root: 49.00 },  // G
  { at: bar(7), len: BAR * 2.3, notes: [110.00, 130.81, 164.81], root: 55.00 },  // Am
];

/* duck envelope so pad+bass breathe around the kick */
const kicks = [];
function duck(t) {
  let d = 1;
  for (const k of kicks) { const x = t - k; if (x >= -0.01 && x < 0.42) d = Math.min(d, 0.38 + 0.62 * Math.pow(Math.max(0, x) / 0.42, 0.55)); }
  return d;
}

function pad(c, gain, openFrom, openTo) {
  const n = (c.len * SR) | 0, s0 = (c.at * SR) | 0;
  const phs = c.notes.flatMap(f => [[f, 0.997], [f, 1.003], [f * 2, 1]].map(([ff, d]) => ({ f: ff * d, ph: rnd() * 6.28, g: ff > 200 ? 0.35 : 1 })));
  let lp = 0, lp2 = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n, t = c.at + i / SR;
    const env = Math.min(1, p * 9) * Math.min(1, (1 - p) * 7);
    let s = 0;
    for (const o of phs) { o.ph += 2 * Math.PI * o.f / SR; s += (Math.sin(o.ph) + 0.22 * Math.sin(o.ph * 3)) * o.g; }
    s /= phs.length;
    const cut = openFrom * Math.pow(openTo / openFrom, p);
    const aa = 1 - Math.exp(-2 * Math.PI * cut / SR);
    lp += aa * (s - lp); lp2 += aa * (lp - lp2);
    const v = lp2 * env * gain * duck(t);
    add(s0 + i, v * 0.92, v * 1.08, 0.5);
  }
}

function bass(t0, dur, f, gain) {
  const n = (dur * SR) | 0, s0 = (t0 * SR) | 0; let ph = 0, lp = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n, t = t0 + i / SR;
    ph += 2 * Math.PI * f / SR;
    const sawish = Math.sin(ph) + 0.3 * Math.sin(ph * 2) + 0.12 * Math.sin(ph * 3);
    const aa = 1 - Math.exp(-2 * Math.PI * 180 / SR);
    lp += aa * (sawish - lp);
    const v = lp * Math.min(1, p * 60) * Math.pow(1 - p, 0.8) * gain * duck(t);
    add(s0 + i, v, v, 0.05);
  }
}

function kick(t0, gain) {
  const n = (0.42 * SR) | 0, s0 = (t0 * SR) | 0; let ph = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n;
    ph += 2 * Math.PI * (48 + 110 * Math.exp(-p * 38)) / SR;
    const v = (Math.sin(ph) + rnd() * Math.exp(-p * 420) * 0.35) * Math.exp(-p * 7.5) * Math.min(1, p * 900) * gain;
    add(s0 + i, v, v, 0.05);
  }
}

function hat(t0, gain) {
  const n = (0.055 * SR) | 0, s0 = (t0 * SR) | 0;
  let hp = 0, prev = 0;
  for (let i = 0; i < n; i++) {
    const p = i / n, x = rnd();
    hp = 0.82 * (hp + x - prev); prev = x;
    const v = hp * Math.exp(-p * 42) * gain;
    add(s0 + i, v * 0.75, v, 0.3);
  }
}

/* ======================= arrangement ======================= */

/* -- music -- */
for (let t = bar(1); t < 16.95; t += BEAT) kicks.push(t);
kicks.push(17.50);                                                       // outro hit
for (const c of CHORDS) pad(c, 0.30, c.at < 3 ? 320 : 900, 2400);
for (const k of kicks) kick(k, k === 17.50 ? 0.95 : 0.80);
for (let t = bar(2) + BEAT / 2; t < 16.9; t += BEAT) hat(t, 0.13);
for (const c of CHORDS) {
  if (c.at < bar(1)) continue;
  let k = 0;
  for (let t = c.at; t < Math.min(c.at + c.len, 17.05); t += BEAT / 2, k++)
    bass(t, BEAT / 2 * 0.92, c.root * (k % 4 === 3 ? 2 : 1), 0.34);
}
pad({ at: 0, len: 2.4, notes: [110.00, 164.81], root: 55 }, 0.16, 180, 700);

/* -- sound design, cue by cue (timings mirror scene.html render(t)) -- */
whoosh(0.05, 1.45, 300, 900, 0.16, { q: 0.9, send: 0.5, shape: 1.2 });   // signal alive
sweep(1.10, 1.05, 180, 5200, 0.30, { q: 7 });                            // playhead sweep
whoosh(1.30, 0.90, 700, 7000, 0.26, { q: 1.1, shape: 2.2 });
sub(2.15, 1.9, 150, 36, 0.95, { curve: 2.2 });                           // LOGO IMPACT
whoosh(2.13, 0.75, 9000, 1200, 0.22, { q: 0.8, send: 0.6, shape: 0.9 });
tick(2.15, 1760, 0.16, { decay: 30, noise: 0.5 });
whoosh(2.40, 1.10, 1400, 420, 0.10, { q: 0.9, send: 0.55 });             // wordmark
tick(3.05, 2640, 0.05, { decay: 34, noise: 0.6, pan: 0.3 });             // tagline

whoosh(3.95, 0.70, 2600, 500, 0.15, { q: 1.0, send: 0.5 });              // hero out
whoosh(4.25, 0.75, 400, 2800, 0.19, { q: 1.2, shape: 1.8 });             // window in
sub(4.85, 0.55, 110, 48, 0.34);
tick(4.86, 880, 0.17, { pan: 0.45 });                                    // power on
tick(5.00, 1320, 0.11, { pan: 0.45, decay: 30 });
sweep(5.05, 1.00, 400, 3000, 0.16, { q: 6 });                            // curve draws
tick(5.46, 990, 0.10, { pan: 0.4, decay: 30 });                          // preamp auto
for (let i = 0; i < 8; i++)                                              // 8 control points
  tick(5.57 + i * 0.042, 520 * Math.pow(2, i / 7), 0.085, { decay: 34, noise: 0.35, pan: -0.5 + i * 0.14 });
tick(5.52, 660, 0.06, { decay: 40, noise: 0.5, pan: 0.2 });              // cursor arrives
sweep(5.95, 0.80, 700, 4200, 0.30, { q: 11 });                           // DRAG the band up
tick(5.95, 440, 0.12, { decay: 24 });
sweep(6.65, 0.45, 4200, 2600, 0.14, { q: 9 });                           // settle

whoosh(7.35, 0.75, 2400, 520, 0.17, { q: 1.0, send: 0.55 });             // window slides LEFT
whoosh(7.95, 0.55, 700, 2200, 0.11, { q: 1.2, shape: 2.0 });             // copy arrives right
tick(8.36, 880, 0.17, { pan: -0.4 });                                    // "EQ per app"
tick(8.50, 1320, 0.11, { pan: -0.4, decay: 30 });
for (let i = 0; i < 4; i++)                                              // chips
  tick(8.57 + i * 0.16, 700 * Math.pow(2, i / 4), 0.13, { decay: 22, noise: 0.3, pan: -0.5 + i * 0.3 });
for (let i = 0; i < 3; i++)                                              // ghost curves
  whoosh(9.07 + i * 0.16, 0.85, 900 + i * 500, 3200, 0.09, { q: 1.4, pan: -0.4 + i * 0.4, send: 0.55 });

whoosh(10.55, 0.80, 2400, 480, 0.17, { q: 1.0, send: 0.6 });             // window to CENTRE
tick(10.91, 880, 0.17, { pan: 0.2 });                                    // "Cambio automatico"
tick(11.05, 1320, 0.11, { pan: 0.2, decay: 30 });
whoosh(11.00, 0.60, 600, 2400, 0.11, { q: 1.2, shape: 2.0 });            // title drops in
sweep(11.45, 0.50, 2600, 520, 0.20, { q: 8 });                           // PROFILE SWITCH
sub(11.90, 0.90, 120, 44, 0.42);
sweep(11.90, 0.55, 520, 3000, 0.22, { q: 8 });
tick(11.92, 1174, 0.12, { decay: 20 });
tick(12.00, 1568, 0.10, { decay: 20 });
whoosh(12.35, 1.00, 300, 4500, 0.16, { q: 0.9, shape: 2.0, send: 0.45 });// spectrum rises
for (let i = 0; i < 8; i++)
  tick(12.40 + i * 0.09, 2200 + rnd() * 1800, 0.042, { decay: 46, noise: 0.7, pan: rnd() * 0.8 });

tick(13.58, 1480, 0.10, { decay: 26, noise: 0.4 });                      // smart button pulses
tick(13.78, 1976, 0.08, { decay: 26, noise: 0.4, pan: 0.2 });
whoosh(13.90, 0.70, 1800, 480, 0.14, { q: 1.0, send: 0.55 });            // window recedes + dims
whoosh(14.25, 0.70, 500, 2600, 0.18, { q: 1.2, shape: 1.8 });            // DIALOG IN
sub(14.80, 0.50, 104, 46, 0.26);
tick(14.78, 1046, 0.12, { decay: 24, pan: 0.15 });                       // goal selected
whoosh(14.95, 1.10, 420, 2800, 0.13, { q: 1.0, shape: 1.6, send: 0.45 });// listening
for (let i = 0; i < 11; i++)
  tick(15.00 + i * 0.095, 1500 + rnd() * 2200, 0.040, { decay: 48, noise: 0.75, pan: rnd() * 0.85 });
sub(16.05, 0.80, 130, 48, 0.40);                                         // RESULT lands
tick(16.05, 1318, 0.13, { decay: 22 });
tick(16.14, 1760, 0.11, { decay: 22, pan: 0.2 });
sweep(16.15, 0.70, 600, 3400, 0.17, { q: 8 });                           // proposed curve draws

whoosh(17.00, 0.85, 2200, 380, 0.19, { q: 1.0, send: 0.6 });             // everything out
sub(17.50, 2.60, 160, 32, 0.85, { curve: 1.8 });                         // OUTRO IMPACT
whoosh(17.48, 0.90, 8000, 900, 0.20, { q: 0.8, send: 0.65, shape: 0.9 });
tick(17.50, 1760, 0.13, { decay: 26, noise: 0.5 });
tick(18.12, 1046, 0.06, { decay: 30, noise: 0.5, pan: -0.25 });          // tagline
tick(18.37, 1318, 0.05, { decay: 30, noise: 0.5, pan: 0.25 });           // sub-line
tick(18.68, 1318, 0.09, { decay: 24, pan: -0.2 });                       // CTA
tick(18.76, 1976, 0.07, { decay: 24, pan: 0.2 });
whoosh(18.60, 1.20, 600, 2600, 0.09, { q: 1.3, send: 0.6, shape: 2.2 });

/* ------------------------------------------------- reverb (Schroeder) ---- */
function reverb(src, outA, outB) {
  const combs = [1557, 1617, 1491, 1422, 1277, 1356].map(d => ({ d, buf: new Float64Array(d), i: 0, g: 0.80 }));
  const aps = [225, 556, 441].map(d => ({ d, buf: new Float64Array(d), i: 0, g: 0.5 }));
  let lpA = 0;
  for (let n = 0; n < N; n++) {
    const x = src[n] * 0.22;
    let y = 0;
    for (const c of combs) {
      const v = c.buf[c.i];
      y += v;
      lpA += 0.42 * (v - lpA);                       // damping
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
    outA[n] += y * 0.9; outB[n] += y * 0.9;
  }
}
const wetL = new Float64Array(N), wetR = new Float64Array(N);
reverb(SL, wetL, wetR);
reverb(SR_, wetR, wetL);                              // cross-fed for width
for (let i = 0; i < N; i++) { L[i] += wetL[i] * 0.5; R[i] += wetR[i] * 0.5; }

/* ------------------------------------------------- master: HPF + limit --- */
let hp1 = 0, hp2 = 0, p1 = 0, p2 = 0;
const a = 1 - Math.exp(-2 * Math.PI * 28 / SR);
for (let i = 0; i < N; i++) {
  p1 += a * (L[i] - p1); L[i] -= p1;                  // rumble out
  p2 += a * (R[i] - p2); R[i] -= p2;
}
let peak = 0;
for (let i = 0; i < N; i++) peak = Math.max(peak, Math.abs(L[i]), Math.abs(R[i]));
const pre = 0.82 / peak;
let env = 0;
for (let i = 0; i < N; i++) {
  L[i] *= pre; R[i] *= pre;
  const m = Math.max(Math.abs(L[i]), Math.abs(R[i]));
  env = m > env ? m : env + (m - env) * 0.00035;      // slow release
  const g = env > 0.9 ? 0.9 / env : 1;
  L[i] = Math.tanh(L[i] * g * 1.08);
  R[i] = Math.tanh(R[i] * g * 1.08);
}
/* 30 ms fade in / 250 ms fade out */
for (let i = 0; i < SR * 0.03; i++) { const g = i / (SR * 0.03); L[i] *= g; R[i] *= g; }
for (let i = 0; i < SR * 0.25; i++) { const g = i / (SR * 0.25), j = N - 1 - i; L[j] *= g; R[j] *= g; }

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
console.log(`audio.wav  ${DUR}s  peak ${(20 * Math.log10(peak * pre)).toFixed(1)} dBFS pre-limit`);
