// Grafico dell'EQ su canvas: griglia, curva di risposta e punti trascinabili (uno per banda).
import { DEFAULT_Q, LIMITS, type Band } from '../shared/model';
import { fmtFreq, fmtGain, responseDb } from '../shared/dsp';

const MIN_F = 20, MAX_F = 20000, RANGE = 12;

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
  }

  get dragging(): boolean { return this.drag >= 0; }

  setBands(bands: Band[]): void {
    this.bands = bands.map(b => ({ ...b }));
    if (this.hover >= this.bands.length) this.hover = -1;
    this.draw();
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

  private hit(px: number, py: number): number {
    for (let i = 0; i < this.bands.length; i++) {
      const dx = px - this.x(this.bands[i].Freq), dy = py - this.y(this.bands[i].Gain);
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
    this.paint();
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
    g.font = '11px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif';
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
    if (this.bands.length === 0) return;

    // curva
    const n = Math.max(2, Math.floor(r.w));
    const pts: Array<[number, number]> = [];
    for (let i = 0; i < n; i++) {
      const f = MIN_F * Math.pow(MAX_F / MIN_F, i / (n - 1));
      const db = Math.max(-RANGE - 2, Math.min(RANGE + 2, responseDb(this.bands, f)));
      pts.push([this.x(f), this.y(db)]);
    }
    g.save();
    g.beginPath(); g.rect(r.l, r.t, r.w, r.h); g.clip();
    g.beginPath();
    g.moveTo(r.l, this.y(0));
    for (const [x, y] of pts) g.lineTo(x, y);
    g.lineTo(r.l + r.w, this.y(0));
    g.closePath();
    g.fillStyle = withAlpha(c.wave, 0.15);
    g.fill();
    g.beginPath();
    pts.forEach(([x, y], i) => (i ? g.lineTo(x, y) : g.moveTo(x, y)));
    g.strokeStyle = c.wave; g.lineWidth = 2.2; g.lineJoin = 'round';
    g.stroke();
    g.restore();

    // punti ed etichette
    g.textAlign = 'center'; g.textBaseline = 'top';
    this.bands.forEach((b, i) => {
      const x = this.x(b.Freq), y = this.y(b.Gain);
      const hot = i === this.hover || i === this.drag;
      const rad = hot ? 7 : 5;
      g.beginPath(); g.arc(x, y, rad, 0, Math.PI * 2);
      g.fillStyle = hot ? c.wave : c.text; g.fill();
      g.lineWidth = 2; g.strokeStyle = c.card; g.stroke();
      g.font = '11px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif';
      g.fillStyle = c.sub;
      g.fillText(fmtFreq(b.Freq), x, r.t + r.h + 8);
      g.font = '600 11.5px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif';
      g.fillStyle = Math.abs(b.Gain) < 0.05 ? c.sub : c.text;
      g.fillText(fmtGain(b.Gain), x, r.t + r.h + 24);
    });

    const idx = this.drag >= 0 ? this.drag : this.hover;
    if (idx >= 0) {
      const b = this.bands[idx];
      g.font = '600 11.5px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif';
      g.textAlign = 'right'; g.textBaseline = 'top';
      g.fillStyle = c.wave;
      g.fillText(`${fmtFreq(b.Freq)} Hz   ${fmtGain(b.Gain)} dB   Q ${b.Q.toLocaleString('it-IT', { minimumFractionDigits: 2, maximumFractionDigits: 2 })}`, r.l + r.w - 4, r.t + 6);
    }
  }

  // ---------- mouse e tastiera ----------

  private emit(final: boolean): void { this.ev.changed(this.bands.map(b => ({ ...b })), final); }

  private onDown(e: PointerEvent): void {
    if (e.button !== 0) return;
    this.canvas.focus();
    const { px, py } = this.local(e);
    this.drag = this.hit(px, py);
    if (this.drag >= 0) this.canvas.setPointerCapture(e.pointerId);
    this.draw();
  }

  private onMove(e: PointerEvent): void {
    const { px, py } = this.local(e);
    if (this.drag >= 0) {
      const b = this.bands[this.drag];
      const step = e.ctrlKey || e.metaKey ? 0.1 : 0.5;
      const v = Math.round((Math.round(Math.max(-RANGE, Math.min(RANGE, this.fromY(py))) / step) * step) * 10) / 10;
      if (Math.abs(v - b.Gain) > 1e-9) { b.Gain = v; this.emit(false); }
      this.draw();
      return;
    }
    const h = this.hit(px, py);
    if (h !== this.hover) {
      this.hover = h;
      this.canvas.style.cursor = h >= 0 ? 'ns-resize' : 'default';
      this.draw();
    }
  }

  private onUp(e: PointerEvent): void {
    if (this.drag < 0) return;
    if (this.canvas.hasPointerCapture(e.pointerId)) this.canvas.releasePointerCapture(e.pointerId);
    this.drag = -1;
    this.emit(true);
    this.draw();
  }

  private onWheel(e: WheelEvent): void {
    const i = this.drag >= 0 ? this.drag : this.hover;
    if (i < 0) return;
    e.preventDefault();
    const b = this.bands[i];
    const q = b.Q * (e.deltaY < 0 ? 1.12 : 1 / 1.12);
    b.Q = Math.round(Math.max(LIMITS.qMin, Math.min(LIMITS.qMax, q)) * 100) / 100;
    this.emit(true);
    this.draw();
  }

  private onDouble(e: MouseEvent): void {
    const { px, py } = this.local(e);
    const i = this.hit(px, py);
    if (i < 0) return;
    this.bands[i].Gain = 0;
    this.bands[i].Q = DEFAULT_Q;
    this.emit(true);
    this.draw();
  }

  // tastiera: ←/→ scelgono la banda, ↑/↓ cambiano il guadagno (Ctrl = passi fini), Canc = azzera
  private onKey(e: KeyboardEvent): void {
    if (this.bands.length === 0) return;
    let i = this.hover < 0 ? 0 : this.hover;
    const step = e.ctrlKey ? 0.1 : 0.5;
    switch (e.key) {
      case 'ArrowLeft': i = Math.max(0, i - 1); break;
      case 'ArrowRight': i = Math.min(this.bands.length - 1, i + 1); break;
      case 'ArrowUp': case 'ArrowDown': {
        const b = this.bands[i];
        b.Gain = Math.round(Math.max(-RANGE, Math.min(RANGE, b.Gain + (e.key === 'ArrowUp' ? step : -step))) * 10) / 10;
        this.emit(true);
        break;
      }
      case 'Delete': case 'Backspace':
        this.bands[i].Gain = 0; this.bands[i].Q = DEFAULT_Q; this.emit(true); break;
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
