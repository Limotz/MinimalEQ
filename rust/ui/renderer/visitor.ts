// La sorpresa: dopo una ventina di minuti di musica una piccola cassa in pixel art con le cuffie sale
// dal fondo della finestra, balla coi bassi della canzone, saluta e scende. Non tocca né il suono né i
// profili. La musica la conta il nativo (visitor.rs); qui si sceglie il momento: una volta al
// giorno, con la finestra davanti, niente aperto sopra e un posto libero in basso.
// Chiamato senza musica, ascolta, aspetta e si addormenta; se la musica parte, si sveglia e balla.
import type { MeqApi } from '../shared/api';
import { drawVisitor, GRID_H, GRID_W, SPRITE_H, type Pose } from './visitorSprite';

const KEY = 'meq.visitor';
const CHECK_MS = 5000;
/** un pixel del disegno (px), e lo spazio che gli serve in fondo alla finestra */
const PIXEL = 3;
const W = 114;
const H = SPRITE_H * PIXEL;
const REDUCED = window.matchMedia('(prefers-reduced-motion: reduce)');

// tempi (s). Arriva: sbircia, guarda in giro, sale
const PEEK = 0.6, LOOK = 1.6, UP = 1.9;
// con la musica, da quando è su: balla 10 secondi, saluta
const DANCE = 10, WAVE = DANCE + 1.5;
// senza musica, da quando è su: tende l'orecchio, aspetta, sbadiglia, dorme
const ASK = 2.3, DOTS = ASK + 2, YAWN = DOTS + 1.4, SLEEP = YAWN + 4.8;
const WAKE = 0.6;
/** se ne va: di corsa, o piano se dorme */
const LEAVE = 0.45, LEAVE_ASLEEP = 1.5;
const HALF = 15;
/** si muove a scatti, come nei vecchi giochi */
const FPS = 12;
const HIT_MS = 150;
/** senza musica: un passo ogni tanto, al suo ritmo */
const SWAY_MS = 600;
/** livello dello spettro (0-255) sopra cui c'è suono: circa -68 dB */
const AUDIBLE = 75;

const today = () => new Date().toDateString();

/** Il tempo della canzone dai bassi (30-140 Hz): un colpo è un salto sopra la loro media. */
class Beat {
  private avg = 0;
  private last = 0;
  private heard = 0;
  private sound = -Infinity;
  private soundFrom = 0;
  hits = 0;

  push(levels: Uint8Array, now: number): void {
    if (Math.max(...levels) > AUDIBLE) {
      if (now - this.sound > 400) this.soundFrom = now;
      this.sound = now;
    }
    let v = 0;
    for (let i = 6; i < 27; i++) v += levels[i] ?? 0;
    v /= 21;
    if (v > 40) this.heard = now;
    if (v > this.avg + 7 && now - this.last > 260) { this.last = now; this.hits++; }
    this.avg += (v - this.avg) * 0.15;
  }

  /** sta suonando qualcosa (una pausa breve non conta) */
  playing(now: number): boolean { return now - this.sound < 1000; }

  /** suona da un po': un avviso di Windows non basta */
  steady(now: number): boolean { return now - this.sound < 400 && this.sound - this.soundFrom > 1200; }

  /** ms dall'ultimo colpo; senza bassi da seguire dondola piano da solo */
  since(now: number): number {
    const wait = now - this.heard > 600 ? SWAY_MS : 1200;
    if (now - this.last > wait) { this.last = now; this.hits++; }
    return now - this.last;
  }
}

export class Visitor {
  private box: HTMLDivElement | null = null;
  private stop: (() => void) | null = null;

  constructor(private readonly meq: MeqApi, private readonly busy: () => boolean) {}

  start(): void {
    window.setInterval(() => void this.check(), CHECK_MS);
    // per chiamarlo senza aspettare: scrivere "mini" fuori dai campi di testo
    let typed = '';
    document.addEventListener('keydown', e => {
      if (e.ctrlKey || e.altKey || e.metaKey || e.key.length !== 1 || document.activeElement instanceof HTMLInputElement) return;
      typed = (typed + e.key.toLowerCase()).slice(-4);
      if (typed === 'mini') { typed = ''; this.show(); }
    });
  }

  private free(): boolean {
    return !this.box && !document.hidden && document.hasFocus() && !this.busy() && !document.querySelector(':active');
  }

  private async check(): Promise<void> {
    if (!this.free()) return;
    try { if (localStorage.getItem(KEY) === today()) return; } catch { return; }
    if (!await this.meq.visitorReady() || !this.free()) return;
    if (this.show(true)) try { localStorage.setItem(KEY, today()); } catch { /* già controllato sopra */ }
  }

  /** un posto dove non copre niente: prima in basso a destra, poi verso sinistra */
  private spot(): number | null {
    const top = window.innerHeight - H;
    const taken = Array.from(document.querySelectorAll('.graph-card, #hint, .pre-row > *, #addApp, .chip, .chips-empty > *, #footer, #backendBtn'))
      .map(e => e.getBoundingClientRect())
      .filter(r => r.width > 0 && r.height > 0 && r.bottom > top);
    const fits = (x: number) => x >= 8 && x + W <= window.innerWidth - 8 && taken.every(r => r.right <= x || r.left >= x + W);
    const first = window.innerWidth * 0.69 - W / 2;
    for (let d = 0; d < window.innerWidth; d += 12) {
      if (fits(first - d)) return first - d;
      if (fits(first + d)) return first + d;
    }
    return null;
  }

  /** `false` se non c'è posto. `music` = la musica c'è di sicuro (arriva da solo) */
  private show(music = false): boolean {
    if (this.box) return false;
    const x = this.spot();
    if (x === null) return false;
    // un pixel del disegno copre sempre pixel interi dello schermo, anche con Windows al 125%
    const dpr = window.devicePixelRatio || 1;
    const unit = Math.max(1, Math.round(PIXEL * dpr)) / dpr;
    const box = document.createElement('div');
    box.className = 'visitor';
    box.setAttribute('aria-hidden', 'true');
    box.style.left = `${Math.round((x + W / 2 - GRID_W * unit / 2) * dpr) / dpr}px`;
    const canvas = document.createElement('canvas');
    canvas.width = GRID_W;
    canvas.height = GRID_H;
    canvas.style.width = `${GRID_W * unit}px`;
    canvas.style.height = `${GRID_H * unit}px`;
    // si clicca lui, non lo spazio attorno
    const hit = document.createElement('div');
    hit.className = 'visitor-hit';
    box.append(canvas, hit);
    document.body.appendChild(box);
    this.box = box;
    const css = getComputedStyle(document.body);
    const wave = css.getPropertyValue('--wave').trim(), text = css.getPropertyValue('--text').trim();
    const g = canvas.getContext('2d')!;
    const draw = (p: Pose) => drawVisitor(g, wave, text, p);
    if (REDUCED.matches) this.still(box, hit, draw); else this.play(hit, draw, music);
    return true;
  }

  private end(): void {
    this.stop?.();
    this.stop = null;
    this.box?.remove();
    this.box = null;
  }

  /** animazioni ridotte: compare fermo e poi sparisce */
  private still(box: HTMLElement, hit: HTMLElement, draw: (p: Pose) => void): void {
    box.classList.add('still');
    draw({ up: SPRITE_H, happy: true });
    const timer = window.setTimeout(() => this.end(), 5000);
    this.stop = () => window.clearTimeout(timer);
    hit.addEventListener('pointerdown', () => this.end());
  }

  private play(hit: HTMLElement, draw: (p: Pose) => void, music: boolean): void {
    const beat = new Beat();
    const offSpectrum = this.meq.onSpectrum(l => beat.push(l, performance.now()));
    void this.meq.visitorDance(true);
    let raf = 0;
    const onHide = () => { if (document.hidden) this.end(); };
    document.addEventListener('visibilitychange', onHide);
    this.stop = () => {
      cancelAnimationFrame(raf);
      document.removeEventListener('visibilitychange', onHide);
      offSpectrum();
      void this.meq.visitorDance(false);
    };

    type Scene = 'arrive' | 'dance' | 'quiet' | 'wake' | 'leave';
    let scene: Scene = 'arrive', since = performance.now(), last: Pose = { up: 0 }, asleep = false;
    const to = (s: Scene, now: number) => { scene = s; since = now; };
    const leave = (now: number, sleeping = false) => {
      if (scene === 'leave') return;
      asleep = sleeping;
      to('leave', now);
    };
    hit.addEventListener('pointerdown', () => leave(performance.now()));
    let from = SPRITE_H;

    // la posa di questo momento; `null` = è sceso del tutto
    const pose = (now: number): Pose | null => {
      let t = Math.floor(Math.max(0, now - since) / 1000 * FPS) / FPS;
      if (scene === 'arrive' && t >= UP) { to(music || beat.playing(now) ? 'dance' : 'quiet', now); t = 0; }
      if (scene === 'quiet' && beat.steady(now)) { to('wake', now); t = 0; }
      if (scene === 'wake' && t >= WAKE) { to('dance', now); t = 0; }
      if (scene === 'dance' && t >= WAVE) { leave(now); t = 0; }
      if (scene === 'quiet' && t >= SLEEP) { leave(now, true); t = 0; }
      switch (scene) {
        case 'arrive':
          if (t < PEEK) return { up: Math.round(t / PEEK * HALF) };
          if (t < LOOK) return { up: HALF, look: t < (PEEK + LOOK) / 2 ? -1 : 1 };
          return { up: HALF + Math.round((t - LOOK) / (UP - LOOK) * (SPRITE_H - HALF)) };
        case 'dance': {
          if (t >= DANCE) return { up: SPRITE_H, wave: Math.floor(t * 5) % 2 ? 1 : 0 };
          // a ogni colpo si schiaccia e cambia lato; due colpi a braccia giù e due a braccia su
          const ago = beat.since(now);
          return {
            up: SPRITE_H, happy: true, hit: ago < HIT_MS, lean: beat.hits % 2 ? 1 : -1,
            armsUp: beat.hits % 4 > 1, notes: t,
          };
        }
        case 'quiet':
          if (t < ASK) return { up: SPRITE_H, hand: true, mouth: 'small', look: t < 1.1 ? 0 : t < 1.7 ? -1 : 1, mark: 'ask', markT: t };
          if (t < DOTS) return { up: SPRITE_H, mouth: 'flat', eyes: (t - ASK) % 1 > 0.85 ? 'shut' : undefined, mark: 'dots', markT: t - ASK };
          if (t < YAWN) return { up: SPRITE_H, eyes: 'shut', mouth: 'yawn', armsUp: true };
          return { up: SPRITE_H, eyes: 'shut', mouth: 'small', lean: 1, sag: (t - YAWN) % 1.6 > 0.8, mark: 'zzz', markT: t - YAWN };
        case 'wake':
          return { up: SPRITE_H, eyes: 'wide', mouth: 'small', mark: 'bang', hit: t < 0.12 };
        case 'leave': {
          const k = t / (asleep ? LEAVE_ASLEEP : LEAVE);
          if (k >= 1) return null;
          const up = Math.round(from * (1 - k));
          return asleep ? { up, eyes: 'shut', mouth: 'small', lean: 1, mark: 'zzz', markT: SLEEP - YAWN + t } : { up };
        }
      }
    };
    const frame = (now: number) => {
      // qualcosa si è aperto sopra: se ne va
      if (this.busy()) leave(now);
      if (scene !== 'leave') from = last.up;
      const p = pose(now);
      if (!p) { this.end(); return; }
      last = p;
      draw(p);
      raf = requestAnimationFrame(frame);
    };
    raf = requestAnimationFrame(frame);
  }
}
