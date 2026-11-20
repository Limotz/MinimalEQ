// Grafico dell'EQ su canvas: griglia, curva di risposta e punti trascinabili (uno per banda).
import { DEFAULT_FREQS, DEFAULT_Q, FILTER_KINDS, hasGain, LIMITS, type Band, type FilterKind } from '../shared/model';
import { bandDb, fmtFreq, fmtGain, responseDb } from '../shared/dsp';
import { describe, KIND_NAME, KIND_Q, KIND_SHORT, KIND_WHAT, ZONES } from '../shared/zones';
import { t } from '../shared/i18n';

const MIN_F = 20, MAX_F = 20000, RANGE = 12;
// la curva passa da un profilo all'altro in questo tempo (chi ha ridotto le animazioni: subito)
const MORPH_MS = 260;
const REDUCED = window.matchMedia('(prefers-reduced-motion: reduce)');
// livelli dello spettro mostrati dal fondo (in basso) alla cima del grafico
const SPEC_MIN_DB = -80, SPEC_MAX_DB = -10;

export interface GraphEvents {
  // final = modifica conclusa; false = trascinamento in corso
  changed(bands: Band[], final: boolean): void;
}

export class EqGraph {
  private bands: Band[] = [];
  private hover = -1;
  private drag = -1;
  private w = 0;
  private h = 0;
  private colors = { card: '', line: '', sub: '', text: '', wave: '' };
  private raf = 0;
  private readonly ctx: CanvasRenderingContext2D;

  constructor(private readonly canvas: HTMLCanvasElement, private readonly ev: GraphEvents) {
    this.ctx = canvas.getContext('2d')!;
    new ResizeObserver(() => this.resize()).observe(canvas);
    canvas.addEventListener('pointerdown', e => this.onDown(e));
    canvas.addEventListener('pointermove', e => this.onMove(e));
    canvas.addEventListener('pointerup', e => this.onUp(e));
    canvas.addEventListener('pointercancel', e => this.onUp(e));
    canvas.addEventListener('pointerleave', () => { if (this.drag < 0 && this.hover >= 0) { this.hover = -1; this.draw(); } });
    canvas.addEventListener('wheel', e => this.onWheel(e), { passive: false });
    canvas.addEventListener('dblclick', e => this.onDouble(e));
    canvas.addEventListener('keydown', e => this.onKey(e));
    // tasto destro su un punto: il menu per scegliere il tipo di filtro
    canvas.addEventListener('contextmenu', e => this.onMenu(e));
    document.addEventListener('pointerdown', e => { if (this.menu && !this.menu.contains(e.target as Node)) this.closeMenu(); }, true);
    document.addEventListener('keydown', e => { if (e.key === 'Escape') this.closeMenu(); });
    window.addEventListener('blur', () => this.closeMenu());
  }

  // ---------- tipo di filtro (tasto destro) ----------

  private menu: HTMLElement | null = null;

  private closeMenu(): void {
    this.menu?.remove();
    this.menu = null;
  }

  private onMenu(e: MouseEvent): void {
    if (this.locked) { e.preventDefault(); return; }
    const { px, py } = this.local(e);
    const i = this.hit(px, py);
    if (i < 0) return;
    e.preventDefault();
    this.closeMenu();
    const current: FilterKind = this.bands[i].Type ?? 'peak';
    const m = document.createElement('div');
    m.className = 'panel band-menu';
    m.setAttribute('role', 'menu');
    const caps = document.createElement('span');
    caps.className = 'caps';
    caps.textContent = `FILTRO · ${fmtFreq(this.bands[i].Freq)} Hz`;
    m.appendChild(caps);
    for (const k of FILTER_KINDS) {
      const row = document.createElement('div');
      row.className = 'row' + (k === current ? ' sel' : '');
      row.setAttribute('role', 'menuitem');
      row.tabIndex = 0;
      row.title = t(KIND_WHAT[k]);
      const label = document.createElement('span');
      label.className = 'label';
      label.textContent = t(KIND_NAME[k]);
      row.appendChild(label);
      const pick = () => { this.closeMenu(); this.setKind(i, k); };
      row.addEventListener('click', pick);
      row.addEventListener('keydown', ev => { if (ev.key === 'Enter') pick(); });
      m.appendChild(row);
    }
    document.body.appendChild(m);
    // vicino al mouse, ma dentro la finestra
    const r = m.getBoundingClientRect();
    m.style.left = `${Math.max(6, Math.min(window.innerWidth - r.width - 6, e.clientX))}px`;
    m.style.top = `${Math.max(6, Math.min(window.innerHeight - r.height - 6, e.clientY))}px`;
    this.menu = m;
  }

  // Cambia il tipo di una banda. Il Q riparte da quello adatto al tipo (le mensole a 0,71 non fanno
  // gobbe, il notch è stretto); i filtri senza guadagno (passa-alto, passa-basso, notch) vanno a 0 dB
  private setKind(i: number, kind: FilterKind): void {
    const b = this.bands[i];
    if ((b.Type ?? 'peak') === kind) return;
    this.stopMorph();
    if (kind === 'peak') delete b.Type; else b.Type = kind;
    b.Q = KIND_Q[kind];
    if (!hasGain(kind)) b.Gain = 0;
    this.emit(true);
    this.draw();
  }

  // Torna una campana a 0 dB, come una banda nuova. Con le 10 bande standard torna anche alla sua
  // frequenza (31, 62, 125… Hz): un passa-alto o un notch spostato in orizzontale, tornando
  // campana, resterebbe altrimenti dove l'hai lasciato, e una campana non si sposta in orizzontale
  private resetBand(i: number): void {
    const b = this.bands[i];
    delete b.Type;
    b.Gain = 0;
    b.Q = DEFAULT_Q;
    if (this.bands.length === DEFAULT_FREQS.length) b.Freq = DEFAULT_FREQS[i];
  }

  get dragging(): boolean { return this.drag >= 0; }

  // ---------- spettro dal vivo ----------

  // Lo spettro ha un suo canvas sotto quello della curva: a ogni dato (30 al secondo) si ridisegna
  // solo lui, una forma sola. Griglia, testi, curva e punti restano fermi: costo minimo.
  private spec = new Float32Array(0);        // dB mostrati (già ammorbiditi)
  private specRaf = 0;
  private specCanvas: HTMLCanvasElement | null = null;
  private specCtx: CanvasRenderingContext2D | null = null;

  private ensureSpecCanvas(): CanvasRenderingContext2D {
    if (!this.specCanvas) {
      const s = document.createElement('canvas');
      s.className = 'spec-layer';
      s.setAttribute('aria-hidden', 'true');
      this.canvas.parentElement!.insertBefore(s, this.canvas);
      this.specCanvas = s;
      this.specCtx = s.getContext('2d', { alpha: true })!;
      this.sizeSpecCanvas();
    }
    return this.specCtx!;
  }

  private sizeSpecCanvas(): void {
    const s = this.specCanvas;
    if (!s) return;
    const dpr = window.devicePixelRatio || 1;
    s.width = Math.round(this.w * dpr);
    s.height = Math.round(this.h * dpr);
    this.specCtx!.setTransform(dpr, 0, 0, dpr, 0, 0);
  }

  // livelli 0-255 = -96..0 dB, bande logaritmiche 20 Hz - 20 kHz.
  // Sale svelto e scende piano (come un analizzatore vero), calcolato a ogni dato: niente animazioni extra.
  setSpectrum(levels: Uint8Array): void {
    if (this.spec.length !== levels.length) this.spec = new Float32Array(levels.length).fill(-96);
    for (let i = 0; i < levels.length; i++) {
      const t = (levels[i] / 255) * 96 - 96, v = this.spec[i];
      this.spec[i] = t > v ? v + (t - v) * 0.7 : v + (t - v) * 0.22;
    }
    if (!this.specRaf) this.specRaf = requestAnimationFrame(() => { this.specRaf = 0; this.paintSpectrum(); });
  }

  clearSpectrum(): void {
    if (this.spec.length === 0) return;
    this.spec = new Float32Array(0);
    if (this.specCanvas) { this.specCanvas.remove(); this.specCanvas = null; this.specCtx = null; }
  }

  private paintSpectrum(): void {
    const n = this.spec.length;
    if (n === 0 || !this.colors.wave) return;
    const g = this.ensureSpecCanvas(), c = this.colors, r = this.plot;
    g.clearRect(0, 0, this.w, this.h);
    const bottom = r.t + r.h;
    const y = (db: number) => bottom - r.h * Math.max(0, Math.min(1, (db - SPEC_MIN_DB) / (SPEC_MAX_DB - SPEC_MIN_DB)));
    const pts: Array<[number, number]> = [];
    for (let i = 0; i < n; i++) {
      // leggera media con le bande vicine: forma più morbida, senza perdere i picchi
      const v = (this.spec[Math.max(0, i - 1)] + 2 * this.spec[i] + this.spec[Math.min(n - 1, i + 1)]) / 4;
      pts.push([this.x(MIN_F * Math.pow(MAX_F / MIN_F, (i + 0.5) / n)), y(v)]);
    }
    if (pts.some(p => p[1] < bottom - 0.5)) {
      g.save();
      g.beginPath(); g.rect(r.l, r.t, r.w, r.h); g.clip();
      const path = new Path2D();
      path.moveTo(r.l, pts[0][1]);
      path.lineTo(pts[0][0], pts[0][1]);
      for (let i = 1; i < n; i++) {
        const [x0, y0] = pts[i - 1], [x1, y1] = pts[i];
        path.quadraticCurveTo(x0, y0, (x0 + x1) / 2, (y0 + y1) / 2);
      }
      path.lineTo(r.l + r.w, pts[n - 1][1]);
      const area = new Path2D(path);
      area.lineTo(r.l + r.w, bottom); area.lineTo(r.l, bottom); area.closePath();
      const grad = g.createLinearGradient(0, r.t, 0, bottom);
      grad.addColorStop(0, withAlpha(c.wave, 0.34));
      grad.addColorStop(1, withAlpha(c.wave, 0.02));
      g.fillStyle = grad;
      g.fill(area);
      g.strokeStyle = withAlpha(c.wave, 0.5);
      g.lineWidth = 1.2;
      g.stroke(path);
      g.restore();
    }
  }

  // Cambiando profilo la curva si trasforma invece di saltare: in mezzo secondo scarso si capisce
  // che è la stessa curva ad essere cambiata, e di quanto. Mentre trascini non succede mai: lì la
  // curva deve stare esattamente sotto il mouse.
  setBands(bands: Band[], morph = false): void {
    const from = this.bands;
    this.bands = bands.map(b => ({ ...b }));
    if (this.hover >= this.bands.length) this.hover = -1;
    const same = from.length === this.bands.length && from.every((b, i) => b.Freq === this.bands[i].Freq);
    if (morph && same && !this.dragging && !REDUCED.matches && from.some((b, i) => b.Gain !== this.bands[i].Gain || b.Q !== this.bands[i].Q)) {
      this.morphFrom(from);
      return;
    }
    this.stopMorph();
    this.draw();
  }

  // ---------- trasformazione della curva ----------

  private morph: { from: Band[]; to: Band[]; t0: number; raf: number } | null = null;

  // La trasformazione finisce subito e la curva è quella vera: chi tocca il grafico deve trovarci
  // i valori del profilo, mai un fotogramma di passaggio.
  private stopMorph(): void {
    if (!this.morph) return;
    cancelAnimationFrame(this.morph.raf);
    this.bands = this.morph.to.map(b => ({ ...b }));
    this.morph = null;
  }

  private morphFrom(from: Band[]): void {
    this.stopMorph();
    const to = this.bands.map(b => ({ ...b }));
    this.morph = { from: from.map(b => ({ ...b })), to, t0: performance.now(), raf: 0 };
    const step = () => {
      const m = this.morph;
      if (!m) return;
      // stessa curva di accelerazione dei pannelli: parte decisa, si posa piano
      const k = Math.min(1, (performance.now() - m.t0) / MORPH_MS);
      const e = 1 - Math.pow(1 - k, 3);
      this.bands = m.to.map((b, i) => ({
        Freq: b.Freq,
        Gain: m.from[i].Gain + (b.Gain - m.from[i].Gain) * e,
        Q: m.from[i].Q + (b.Q - m.from[i].Q) * e,
      }));
      this.paint();
      if (k >= 1) {
        this.bands = m.to.map(b => ({ ...b }));
        this.morph = null;
        this.paint();
        return;
      }
      m.raf = requestAnimationFrame(step);
    };
    this.morph.raf = requestAnimationFrame(step);
  }

  refreshColors(): void {
    const cs = getComputedStyle(document.documentElement);
    const v = (n: string) => cs.getPropertyValue(n).trim();
    this.colors = { card: v('--card'), line: v('--line'), sub: v('--sub'), text: v('--text'), wave: v('--wave') };
    this.draw();
  }

  // ---------- geometria ----------

  private get plot() { return { l: 46, t: 18, w: Math.max(10, this.w - 66), h: Math.max(10, this.h - 66) }; }
  private x(f: number) { const r = this.plot; return r.l + (r.w * Math.log(f / MIN_F)) / Math.log(MAX_F / MIN_F); }
  private y(db: number) { const r = this.plot; return r.t + (r.h * (RANGE - db)) / (2 * RANGE); }
  private fromY(py: number) { const r = this.plot; return RANGE - ((py - r.t) / r.h) * 2 * RANGE; }
  private fromX(px: number) { const r = this.plot; return MIN_F * Math.pow(MAX_F / MIN_F, (px - r.l) / r.w); }

  // Il pallino sta sulla curva: la risposta totale alla frequenza della banda (la sua banda più
  // quello che aggiungono le vicine), non il solo guadagno della banda. Se la somma supera la scala
  // (±12 dB) il pallino resta sul bordo della griglia, dove la curva viene tagliata: mai fuori.
  private dotDb(i: number): number {
    return Math.max(-RANGE, Math.min(RANGE, responseDb(this.bands, this.bands[i].Freq)));
  }

  // quanto aggiungono le altre bande alla frequenza della banda i (i dB dei filtri in serie si sommano)
  private othersDb(i: number): number {
    const f = this.bands[i].Freq;
    let s = 0;
    this.bands.forEach((b, j) => { if (j !== i) s += bandDb(f, b); });
    return s;
  }

  private hit(px: number, py: number): number {
    for (let i = 0; i < this.bands.length; i++) {
      const dx = px - this.x(this.bands[i].Freq), dy = py - this.y(this.dotDb(i));
      if (dx * dx + dy * dy <= 13 * 13) return i;
    }
    return -1;
  }

  private local(e: MouseEvent) {
    const r = this.canvas.getBoundingClientRect();
    return { px: e.clientX - r.left, py: e.clientY - r.top };
  }

  // ---------- disegno ----------

  private resize(): void {
    const r = this.canvas.getBoundingClientRect();
    const dpr = window.devicePixelRatio || 1;
    this.w = r.width; this.h = r.height;
    this.canvas.width = Math.round(r.width * dpr);
    this.canvas.height = Math.round(r.height * dpr);
    this.ctx.setTransform(dpr, 0, 0, dpr, 0, 0);
    this.sizeSpecCanvas();
    this.paint();
    this.paintSpectrum();
  }

  // ridisegna al prossimo fotogramma (più eventi ravvicinati = un solo disegno)
  draw(): void {
    if (this.raf) return;
    this.raf = requestAnimationFrame(() => { this.raf = 0; this.paint(); });
  }

  private paint(): void {
    const g = this.ctx, c = this.colors, r = this.plot;
    if (!c.card) return;
    g.clearRect(0, 0, this.w, this.h);
    g.font = '500 11px Quicksand, "Segoe UI", system-ui, sans-serif';
    g.lineWidth = 1;

    // griglia
    g.strokeStyle = c.line;
    g.beginPath();
    for (const f of [50, 100, 200, 500, 1000, 2000, 5000, 10000]) {
      const x = Math.round(this.x(f)) + 0.5;
      g.moveTo(x, r.t); g.lineTo(x, r.t + r.h);
    }
    g.stroke();
    g.textAlign = 'right'; g.textBaseline = 'middle';
    for (let db = -12; db <= 12; db += 6) {
      const y = Math.round(this.y(db)) + 0.5;
      g.strokeStyle = db === 0 ? withAlpha(c.sub, 0.47) : c.line;
      g.beginPath(); g.moveTo(r.l, y); g.lineTo(r.l + r.w, y); g.stroke();
      g.fillStyle = c.sub;
      g.fillText(db > 0 ? `+${db}` : String(db), r.l - 8, y);
    }

    // le zone, in cima: il nome al centro della zona e un trattino al confine. Una zona troppo
    // stretta per il suo nome (finestra piccola) resta senza, invece di accavallarsi
    g.font = '600 10.5px Quicksand, "Segoe UI", system-ui, sans-serif';
    g.textAlign = 'center'; g.textBaseline = 'top';
    for (const z of ZONES) {
      const x0 = this.x(Math.max(MIN_F, z.from)), x1 = this.x(Math.min(MAX_F, z.to));
      if (z.from > MIN_F) {
        g.strokeStyle = withAlpha(c.sub, 0.35);
        g.beginPath(); g.moveTo(Math.round(x0) + 0.5, r.t); g.lineTo(Math.round(x0) + 0.5, r.t + 7); g.stroke();
      }
      const zl = t(z.label);
      if (g.measureText(zl).width + 8 > x1 - x0) continue;
      g.fillStyle = withAlpha(c.sub, 0.75);
      g.fillText(zl, (x0 + x1) / 2, r.t + 3);
    }
    if (this.bands.length === 0) return;

    // curva
    const n = Math.max(2, Math.floor(r.w));
    const pts: Array<[number, number]> = [];
    for (let i = 0; i < n; i++) {
      const f = MIN_F * Math.pow(MAX_F / MIN_F, i / (n - 1));
      const db = Math.max(-RANGE - 2, Math.min(RANGE + 2, responseDb(this.bands, f)));
      pts.push([this.x(f), this.y(db)]);
    }
    // solo la linea: l'area colorata sotto la curva si tagliava di netto sul bordo quando un
    // passa-alto, un passa-basso o un notch portano la curva molto sotto i -12 dB
    g.save();
    g.beginPath(); g.rect(r.l, r.t, r.w, r.h); g.clip();
    g.beginPath();
    pts.forEach(([x, y], i) => (i ? g.lineTo(x, y) : g.moveTo(x, y)));
    g.strokeStyle = c.wave; g.lineWidth = 2.2; g.lineJoin = 'round';
    g.stroke();
    g.restore();

    // Punti ed etichette. Mentre la curva si trasforma i numeri sono già quelli del profilo
    // nuovo: un numero che scorre per due decimi di secondo non si legge, si nota soltanto.
    const shown = this.morph ? this.morph.to : this.bands;
    g.textAlign = 'center'; g.textBaseline = 'top';
    this.bands.forEach((b, i) => {
      const x = this.x(b.Freq), y = this.y(this.dotDb(i));
      const hot = i === this.hover || i === this.drag;
      const rad = hot ? 7 : 5;
      g.beginPath(); g.arc(x, y, rad, 0, Math.PI * 2);
      g.fillStyle = hot ? c.wave : c.text; g.fill();
      g.lineWidth = 2; g.strokeStyle = c.card; g.stroke();
      g.font = '500 11px Quicksand, "Segoe UI", system-ui, sans-serif';
      g.fillStyle = c.sub;
      g.fillText(fmtFreq(b.Freq), x, r.t + r.h + 8);
      g.font = '600 11.5px Quicksand, "Segoe UI", system-ui, sans-serif';
      // senza guadagno, al suo posto il tipo (PA, PB, notch)
      const kind = shown[i]?.Type ?? 'peak';
      if (!hasGain(kind)) {
        g.fillStyle = c.wave;
        g.fillText(t(KIND_SHORT[kind]), x, r.t + r.h + 24);
      } else {
        g.fillStyle = Math.abs(shown[i].Gain) < 0.05 ? c.sub : c.text;
        g.fillText(fmtGain(shown[i].Gain), x, r.t + r.h + 24);
      }
    });

    // valore del punto attivo in un fumetto sopra il punto (sotto, se in cima non c'è spazio)
    const idx = this.drag >= 0 ? this.drag : this.hover;
    if (idx >= 0) {
      const b = this.bands[idx];
      const q = b.Q.toLocaleString('it-IT', { minimumFractionDigits: 2, maximumFractionDigits: 2 });
      const kind = b.Type ?? 'peak';
      // la campana come sempre; gli altri dicono anche che filtro sono
      const txt = kind === 'peak' ? `${fmtFreq(b.Freq)} Hz   ${fmtGain(b.Gain)} dB   Q ${q}`
        : hasGain(kind) ? `${t(KIND_NAME[kind])}   ${fmtFreq(b.Freq)} Hz   ${fmtGain(b.Gain)} dB   Q ${q}`
          : `${t(KIND_NAME[kind])}   ${fmtFreq(b.Freq)} Hz   Q ${q}`;
      // seconda riga: cosa fa questa frequenza (campana) o questo filtro (gli altri)
      const what = kind === 'peak' ? describe(b.Freq) : t(KIND_WHAT[kind]);
      const bold = '600 11.5px Quicksand, "Segoe UI", system-ui, sans-serif';
      const light = '500 10.5px Quicksand, "Segoe UI", system-ui, sans-serif';
      g.font = bold;
      const w1 = g.measureText(txt).width;
      g.font = light;
      const w2 = g.measureText(what).width;
      const x = this.x(b.Freq), y = this.y(this.dotDb(idx));
      const bw = Math.ceil(Math.max(w1, w2)) + 18, bh = 38;
      const bx = Math.max(2, Math.min(this.w - bw - 2, x - bw / 2));
      let by = y - bh - 14;
      if (by < 2) by = y + 14;
      g.beginPath();
      g.roundRect(bx, by, bw, bh, 7);
      g.fillStyle = c.wave;
      g.fill();
      g.fillStyle = '#ffffff';
      g.textAlign = 'left'; g.textBaseline = 'middle';
      g.font = bold;
      g.fillText(txt, bx + 9, by + 12.5);
      g.font = light;
      g.globalAlpha = 0.9;
      g.fillText(what, bx + 9, by + 27);
      g.globalAlpha = 1;
    }
  }

  // ---------- mouse e tastiera ----------

  private emit(final: boolean): void { this.ev.changed(this.bands.map(b => ({ ...b })), final); }

  /** curva bloccata (profili default): si guarda, non si modifica */
  locked = false;

  private onDown(e: PointerEvent): void {
    if (this.locked) return;
    if (e.button !== 0) return;
    this.canvas.focus();
    // tocchi il grafico: la curva è subito quella vera, non una in viaggio
    this.stopMorph();
    const { px, py } = this.local(e);
    this.drag = this.hit(px, py);
    if (this.drag >= 0) this.canvas.setPointerCapture(e.pointerId);
    this.setDraggingClass();
    this.draw();
  }

  // mentre trascini un punto i suggerimenti sotto il grafico si fanno da parte
  private setDraggingClass(): void {
    document.body.classList.toggle('dragging', this.drag >= 0);
  }

  private onMove(e: PointerEvent): void {
    const { px, py } = this.local(e);
    if (this.drag >= 0) {
      const b = this.bands[this.drag];
      // senza guadagno (passa-alto, passa-basso, notch) il punto si sposta in orizzontale: la
      // frequenza. Arrotondata come si legge: 1 Hz sotto i 1000, 10 Hz sopra
      if (!hasGain(b.Type)) {
        const raw = Math.max(LIMITS.freqMin, Math.min(LIMITS.freqMax, this.fromX(px)));
        const f = raw < 1000 ? Math.round(raw) : Math.round(raw / 10) * 10;
        if (f !== b.Freq) { b.Freq = f; this.emit(false); }
        this.draw();
        return;
      }
      const step = e.ctrlKey || e.metaKey ? 0.1 : 0.5;
      // la curva deve passare dal mouse: guadagno della banda = punto voluto - contributo delle altre
      const target = Math.max(-RANGE, Math.min(RANGE, this.fromY(py)));
      const want = Math.max(-RANGE, Math.min(RANGE, target - this.othersDb(this.drag)));
      const v = Math.round((Math.round(want / step) * step) * 10) / 10;
      if (Math.abs(v - b.Gain) > 1e-9) { b.Gain = v; this.emit(false); }
      this.draw();
      return;
    }
    const h = this.hit(px, py);
    if (h !== this.hover) {
      this.hover = h;
      this.canvas.style.cursor = h < 0 ? 'default' : hasGain(this.bands[h].Type) ? 'ns-resize' : 'ew-resize';
      this.draw();
    }
  }

  private onUp(e: PointerEvent): void {
    if (this.drag < 0) return;
    if (this.canvas.hasPointerCapture(e.pointerId)) this.canvas.releasePointerCapture(e.pointerId);
    this.drag = -1;
    this.setDraggingClass();
    this.emit(true);
    this.draw();
  }

  private onWheel(e: WheelEvent): void {
    if (this.locked) return;
    const i = this.drag >= 0 ? this.drag : this.hover;
    if (i < 0) return;
    e.preventDefault();
    this.stopMorph();
    const b = this.bands[i];
    const q = b.Q * (e.deltaY < 0 ? 1.12 : 1 / 1.12);
    b.Q = Math.round(Math.max(LIMITS.qMin, Math.min(LIMITS.qMax, q)) * 100) / 100;
    this.emit(true);
    this.draw();
  }

  private onDouble(e: MouseEvent): void {
    if (this.locked) return;
    this.stopMorph();
    const { px, py } = this.local(e);
    const i = this.hit(px, py);
    if (i < 0) return;
    this.resetBand(i);
    this.emit(true);
    this.draw();
  }

  // tastiera: ←/→ scelgono la banda, ↑/↓ cambiano il guadagno (Ctrl = passi fini), Canc = azzera
  private onKey(e: KeyboardEvent): void {
    if (this.locked) return;
    if (this.bands.length === 0) return;
    this.stopMorph();
    let i = this.hover < 0 ? 0 : this.hover;
    const step = e.ctrlKey ? 0.1 : 0.5;
    switch (e.key) {
      case 'ArrowLeft': i = Math.max(0, i - 1); break;
      case 'ArrowRight': i = Math.min(this.bands.length - 1, i + 1); break;
      case 'ArrowUp': case 'ArrowDown': {
        const b = this.bands[i];
        if (!hasGain(b.Type)) break; // niente guadagno da cambiare
        b.Gain = Math.round(Math.max(-RANGE, Math.min(RANGE, b.Gain + (e.key === 'ArrowUp' ? step : -step))) * 10) / 10;
        this.emit(true);
        break;
      }
      case 'Delete': case 'Backspace':
        this.resetBand(i); this.emit(true); break;
      default: return;
    }
    e.preventDefault();
    this.hover = i;
    this.draw();
  }
}

function withAlpha(color: string, a: number): string {
  const m = /^#([0-9a-f]{6})$/i.exec(color);
  if (!m) return color;
  const n = parseInt(m[1], 16);
  return `rgba(${(n >> 16) & 255}, ${(n >> 8) & 255}, ${n & 255}, ${a})`;
}
