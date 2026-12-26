// La sorpresa: dopo una ventina di minuti di musica una piccola cassa in pixel art con le cuffie sale
// dal fondo della finestra, balla coi bassi della canzone, saluta e scende. Non tocca né il suono né i
// profili. La musica la conta il nativo (visitor.rs); qui si sceglie il momento: una volta al
// giorno, con la finestra davanti, niente aperto sopra e un posto libero in basso.
import type { MeqApi } from '../shared/api';
import { drawVisitor, GRID_H, GRID_W, SPRITE_H, type Pose } from './visitorSprite';

const KEY = 'meq.visitor';
const CHECK_MS = 5000;
/** un pixel del disegno (px), e lo spazio che gli serve in fondo alla finestra */
const PIXEL = 3;
const W = 114;
const H = SPRITE_H * PIXEL;
const REDUCED = window.matchMedia('(prefers-reduced-motion: reduce)');

// tempi della visita (s): sbircia, guarda in giro, sale, balla 10 secondi, saluta, scende
const PEEK = 0.6, LOOK = 1.6, UP = 1.9, DANCE = UP + 10, WAVE = DANCE + 1.5, GONE = WAVE + 0.45;
const HALF = 15;
/** si muove a scatti, come nei vecchi giochi */
const FPS = 12;
const HIT_MS = 150;

const today = () => new Date().toDateString();

/** Il tempo della canzone dai bassi (30-140 Hz): un colpo è un salto sopra la loro media. */
class Beat {
  private avg = 0;
  private last = 0;
  private heard = 0;
  hits = 0;

  push(levels: Uint8Array, now: number): void {
    let v = 0;
    for (let i = 6; i < 27; i++) v += levels[i] ?? 0;
    v /= 21;
    if (v > 40) this.heard = now;
    if (v > this.avg + 7 && now - this.last > 260) { this.last = now; this.hits++; }
    this.avg += (v - this.avg) * 0.15;
  }

  /** ms dall'ultimo colpo; senza bassi da seguire dondola piano da solo */
  since(now: number): number {
    if (now - this.heard > 600 || now - this.last > 1200) { this.last = now; this.hits++; }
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
    if (this.show()) try { localStorage.setItem(KEY, today()); } catch { /* già controllato sopra */ }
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

  /** `false` se non c'è posto */
  private show(): boolean {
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
    if (REDUCED.matches) this.still(box, hit, draw); else this.play(hit, draw);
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

  private play(hit: HTMLElement, draw: (p: Pose) => void): void {
    const beat = new Beat();
    const offSpectrum = this.meq.onSpectrum(l => beat.push(l, performance.now()));
    void this.meq.visitorDance(true);
    const start = performance.now();
    let leave = 0, raf = 0, up = 0, from = SPRITE_H;
    const go = () => { if (!leave) { leave = performance.now(); from = up; } };
    const onHide = () => { if (document.hidden) this.end(); };
    document.addEventListener('visibilitychange', onHide);
    this.stop = () => {
      cancelAnimationFrame(raf);
      document.removeEventListener('visibilitychange', onHide);
      offSpectrum();
      void this.meq.visitorDance(false);
    };
    hit.addEventListener('pointerdown', go);

    const pose = (t: number, now: number): Pose => {
      if (t < PEEK) return { up: Math.round(t / PEEK * HALF) };
      if (t < LOOK) return { up: HALF, look: t < (PEEK + LOOK) / 2 ? -1 : 1 };
      if (t < UP) return { up: HALF + Math.round((t - LOOK) / (UP - LOOK) * (SPRITE_H - HALF)) };
      if (t < DANCE) {
        // a ogni colpo si schiaccia e cambia lato; due colpi a braccia giù e due a braccia su
        const since = beat.since(now);
        return {
          up: SPRITE_H, happy: true, hit: since < HIT_MS, lean: beat.hits % 2 ? 1 : -1,
          armsUp: beat.hits % 4 > 1, notes: t - UP,
        };
      }
      if (t < WAVE) return { up: SPRITE_H, wave: Math.floor(t * 5) % 2 ? 1 : 0 };
      return { up: Math.max(0, Math.round(from * (1 - (t - WAVE) / (GONE - WAVE)))) };
    };
    const frame = (now: number) => {
      // qualcosa si è aperto sopra: se ne va
      if (this.busy()) go();
      const t = leave ? WAVE + Math.max(0, now - leave) / 1000 : Math.max(0, now - start) / 1000;
      if (t >= GONE) { this.end(); return; }
      const step = Math.floor(t * FPS) / FPS;
      const p = pose(leave ? Math.max(WAVE, step) : step, now);
      up = p.up;
      draw(p);
      raf = requestAnimationFrame(frame);
    };
    raf = requestAnimationFrame(frame);
  }
}
