// Finestra "Analisi intelligente": scegli l'app, ascolta mentre la usi, crea il profilo su misura.
// L'ascolto e i calcoli li fa il processo principale (helper nativo): qui solo interfaccia.
import type { AnalysisGoal, AnalysisMsg, AnalysisProposal, AppState, MeqApi } from '../shared/api';
import { DEFAULT_FREQS, DEFAULT_Q, type Band } from '../shared/model';
import { fmtFreq } from '../shared/dsp';
import { EqGraph } from './graph';
import { appIconEl, type AppInfo } from './appinfo';

const MIN_SECONDS = 30;

type Phase = 'choose' | 'listen' | 'result';
type Concrete = AnalysisProposal['goal'];

const GOALS: ReadonlyArray<[AnalysisGoal, string, string]> = [
  ['smart', 'Intelligente', 'riconosce l\'audio e sceglie da solo'],
  ['balanced', 'Bilanciato', 'suono naturale, per la musica'],
  ['competitive', 'Competitivo', 'passi e dettagli in risalto'],
  ['cinematic', 'Cinematico', 'più bassi e atmosfera'],
];
const GOAL_NAME: Record<Concrete, string> = { balanced: 'Bilanciato', competitive: 'Competitivo', cinematic: 'Cinematico' };

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const el = <K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string) => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
};

const clock = (s: number) => `${Math.floor(s / 60)}:${String(Math.floor(s % 60)).padStart(2, '0')}`;

export class AnalysisDialog {
  private phase: Phase = 'choose';
  private goal: AnalysisGoal = 'smart';
  private app: string | null = null;
  private apps: string[] = [];
  private results: Partial<Record<AnalysisGoal, AnalysisProposal>> = {};
  private bands: Band[] = [];
  private poll = 0;
  private listen: Extract<AnalysisMsg, { state: 'listen' }> | null = null;
  private error = '';
  private readonly graph: EqGraph;

  constructor(private readonly meq: MeqApi, private readonly state: () => AppState, private readonly info: AppInfo) {
    this.graph = new EqGraph($<HTMLCanvasElement>('anGraph'), { changed: b => { this.bands = b; } });
    meq.onAnalysis(m => this.onMsg(m));
    $('anMain').addEventListener('click', () => void this.onMain());
    $('anSecond').addEventListener('click', () => this.onSecond());
    $('analysis').addEventListener('pointerdown', e => { if (e.target === $('analysis') && this.phase !== 'listen') this.close(); });
    $<HTMLInputElement>('anName').addEventListener('keydown', e => { if (e.key === 'Enter') void this.onMain(); });
    new ResizeObserver(() => this.drawBars()).observe($('anBars'));
  }

  get open(): boolean { return !$('analysis').hidden; }

  show(): void {
    this.goal = 'smart';
    this.error = '';
    this.setPhase('choose');
    $('analysis').hidden = false;
    this.refreshColors();
    $<HTMLButtonElement>('anMain').focus();
  }

  close(): void {
    if (this.phase === 'listen') void this.meq.analysisStop();
    this.stopPoll();
    $('analysis').hidden = true;
    this.phase = 'choose';
    $('graph').focus({ preventScroll: true });
  }

  refreshColors(): void {
    this.graph.refreshColors();
    this.drawBars();
  }

  // "Spotify" (dal catalogo delle app) al posto di "spotify.exe"
  private niceName(exe: string): string { return this.info.look(exe).name; }

  // sono arrivati nomi e icone nuovi dal catalogo
  onAppInfo(): void { if (this.open && this.phase === 'choose') { this.renderApps(); this.renderStatus(); } }

  // il profilo a cui l'app è già collegata può cambiare mentre la finestra è aperta
  onState(): void { if (this.open && this.phase === 'result') this.renderStatus(); }

  // ---------- fasi ----------

  private setPhase(p: Phase): void {
    this.phase = p;
    $('anSub').textContent = p === 'choose' ? 'Ascolta l\'audio di un\'app mentre la usi e crea un profilo su misura per lei.'
      : p === 'listen' ? 'Continua a giocare o ascoltare normalmente: più audio sente, più il risultato è preciso. Puoi anche ridurre MinimalEQ a icona.'
        : 'Ecco il profilo proposto. Puoi ritoccare i punti, cambiare obiettivo o ripetere l\'analisi.';
    $('anChoose').hidden = p !== 'choose';
    $('anListen').hidden = p !== 'listen';
    $('anResult').hidden = p !== 'result';
    $('anMain').textContent = p === 'choose' ? 'Avvia analisi' : p === 'listen' ? 'Ferma e calcola' : 'Crea profilo';
    $('anSecond').textContent = p === 'choose' ? 'Chiudi' : p === 'listen' ? 'Annulla' : 'Ripeti';
    if (p === 'choose') { this.listen = null; void this.refreshApps(); this.startPoll(); } else this.stopPoll();
    if (p === 'listen') this.drawBars();
    this.renderGoals();
    this.renderStatus();
  }

  private async onMain(): Promise<void> {
    if ($<HTMLButtonElement>('anMain').disabled) return;
    if (this.phase === 'choose') {
      if (!this.app) return;
      this.error = '';
      try { await this.meq.analysisStart(this.app); } catch { this.error = 'L\'app ha smesso di suonare: falla ripartire e riprova.'; this.renderStatus(); return; }
      this.setPhase('listen');
    } else if (this.phase === 'listen') {
      if ((this.listen?.useful ?? 0) < MIN_SECONDS) return;
      $<HTMLButtonElement>('anMain').disabled = true;
      void this.meq.analysisFinish();
    } else if (this.app) {
      const name = $<HTMLInputElement>('anName').value.trim() || this.niceName(this.app);
      await this.meq.analysisCreate(name, this.bands, this.app);
      this.close();
    }
  }

  private onSecond(): void {
    if (this.phase === 'choose') { this.close(); return; }
    if (this.phase === 'listen') void this.meq.analysisStop();
    this.results = {};
    this.setPhase('choose');
  }

  // ---------- scelta dell'app ----------

  private startPoll(): void { if (!this.poll) this.poll = window.setInterval(() => void this.refreshApps(), 1500); }
  private stopPoll(): void { if (this.poll) { clearInterval(this.poll); this.poll = 0; } }

  private async refreshApps(): Promise<void> {
    const list = await this.meq.analysisApps().catch(() => [] as string[]);
    if (this.phase !== 'choose') return;
    const same = list.join('|') === this.apps.join('|');
    this.apps = list;
    if (this.app && !list.includes(this.app)) this.app = null;
    if (!this.app && list.length) this.app = list[0];
    if (!same || !$('anApps').childElementCount) this.renderApps();
    void this.info.refresh(false, list);
    this.renderStatus();
  }

  private renderApps(): void {
    const box = $('anApps');
    box.replaceChildren();
    if (this.apps.length === 0) {
      box.appendChild(el('p', 'an-empty', 'Nessuna app sta suonando. Avvia il gioco o la musica: comparirà qui da sola.'));
      return;
    }
    for (const exe of this.apps.slice(0, 6)) {
      const b = this.appOption(exe, exe === this.app);
      b.addEventListener('click', () => { this.app = exe; this.error = ''; this.renderApps(); this.renderStatus(); });
      box.appendChild(b);
    }
  }

  // riga di un'app: icona e nome come nel selettore delle app, senza il nome del file
  private appOption(exe: string, selected: boolean): HTMLButtonElement {
    const look = this.info.look(exe);
    const b = el('button', 'an-opt an-app' + (selected ? ' sel' : ''));
    b.setAttribute('aria-pressed', String(selected));
    b.title = look.name;
    b.append(el('span', 'radio'), appIconEl(look, 'an-app-icon', 24), el('span', 'an-opt-title', look.name));
    return b;
  }

  private option(title: string, detail: string, selected: boolean): HTMLButtonElement {
    const b = el('button', 'an-opt' + (selected ? ' sel' : ''));
    b.setAttribute('aria-pressed', String(selected));
    b.append(el('span', 'radio'), el('span', 'an-opt-title', title), el('span', 'an-opt-detail', detail));
    return b;
  }

  // ---------- obiettivo ----------

  private renderGoals(): void {
    const box = $('anGoals');
    box.replaceChildren();
    for (const [id, name, detail] of GOALS) {
      const chosen = id === 'smart' && this.phase === 'result' ? this.results.smart : undefined;
      const b = this.option(name, chosen ? `ha scelto ${GOAL_NAME[chosen.goal]}` : detail, id === this.goal);
      b.addEventListener('click', () => this.pickGoal(id));
      box.appendChild(b);
    }
  }

  // stessa misura, nuovo obiettivo: i profili per tutti gli obiettivi sono già calcolati
  private pickGoal(g: AnalysisGoal): void {
    this.goal = g;
    if (this.phase === 'result') this.applyResult();
    this.renderGoals();
  }

  // ---------- ascolto ----------

  private onMsg(m: AnalysisMsg): void {
    if (!this.open) return;
    if (m.state === 'error') {
      this.error = `Non riesco ad ascoltare questa app: ${m.msg}`;
      this.setPhase('choose');
      return;
    }
    if (this.phase !== 'listen') return;
    if (m.state === 'listen') {
      this.listen = m;
      this.drawBars();
      this.renderStatus();
      return;
    }
    this.results = m.results;
    if (!this.results[this.goal]) { this.error = 'Audio insufficiente per l\'analisi: riprova.'; this.setPhase('choose'); return; }
    $<HTMLInputElement>('anName').value = `${this.niceName(this.app ?? '')} · analisi`.slice(0, 64);
    this.setPhase('result');
    this.applyResult();
  }

  private applyResult(): void {
    const r = this.results[this.goal];
    if (!r) return;
    this.bands = DEFAULT_FREQS.map((f, i) => ({ Freq: f, Gain: r.gains[i] ?? 0, Q: DEFAULT_Q }));
    this.graph.setBands(this.bands);
    $('anRecognized').textContent = this.goal === 'smart' && r.recognized
      ? `Riconosciuto: ${r.recognized}   →   ${GOAL_NAME[r.goal]}`
      : `Obiettivo: ${GOAL_NAME[r.goal]}`;
    this.renderStatus();
  }

  private renderStatus(): void {
    const s = $('anStatus');
    const main = $<HTMLButtonElement>('anMain');
    s.classList.toggle('err', !!this.error && this.phase === 'choose');
    if (this.phase === 'choose') {
      s.textContent = this.error || (this.app ? `Pronto ad ascoltare ${this.niceName(this.app)}. Servono almeno ${MIN_SECONDS} secondi di audio.` : '');
      main.disabled = !this.app;
    } else if (this.phase === 'listen') {
      const useful = this.listen?.useful ?? 0, total = this.listen?.total ?? 0;
      s.textContent = `In ascolto: ${this.niceName(this.app ?? '')}   ·   audio utile ${clock(useful)} su ${clock(total)}\n`
        + (useful < MIN_SECONDS ? `Ancora ${Math.ceil(MIN_SECONDS - useful)} s di audio prima di poter calcolare.`
          : 'Puoi fermare quando vuoi (si ferma da solo dopo 10 minuti).');
      main.disabled = useful < MIN_SECONDS;
    } else {
      const app = this.app ?? '';
      const old = this.state().settings.Profiles.find(p => p.Apps.includes(app));
      s.textContent = `Il profilo verrà collegato a ${app}: si attiverà da solo quando lo usi.`
        + (old ? `\nOra ${app} è collegata a "${old.Name}": passerà a questo profilo nuovo.` : '');
      main.disabled = false;
    }
  }

  // ---------- barre dal vivo ----------

  // livello attuale per banda e, sopra, la media misurata finora (dB relativi al totale)
  private drawBars(): void {
    const c = $<HTMLCanvasElement>('anBars');
    if (!this.open || this.phase !== 'listen') return;
    const r = c.getBoundingClientRect();
    if (r.width < 10) return;
    const dpr = window.devicePixelRatio || 1;
    if (c.width !== Math.round(r.width * dpr) || c.height !== Math.round(r.height * dpr)) {
      c.width = Math.round(r.width * dpr);
      c.height = Math.round(r.height * dpr);
    }
    const g = c.getContext('2d')!;
    g.setTransform(dpr, 0, 0, dpr, 0, 0);
    g.clearRect(0, 0, r.width, r.height);
    const cs = getComputedStyle(document.documentElement);
    const v = (n: string) => cs.getPropertyValue(n).trim();
    const left = 18, right = r.width - 18, top = 16, bottom = r.height - 30;
    const slot = (right - left) / 10, bw = Math.min(30, slot * 0.55);
    const y = (db: number) => bottom - (bottom - top) * Math.max(0, Math.min(1, (db + 36) / 36));
    const live = this.listen?.live ?? new Array<number>(10).fill(-60);
    let avg = this.listen?.avg ?? null;
    if (avg) {
      // allinea la media alle barre
      const off = live.reduce((a, b) => a + b, 0) / 10 - avg.reduce((a, b) => a + b, 0) / 10;
      avg = avg.map(x => x + off);
    }
    g.font = '11px "Segoe UI Variable Text", "Segoe UI", system-ui, sans-serif';
    g.textAlign = 'center';
    for (let i = 0; i < 10; i++) {
      const cx = left + slot * (i + 0.5);
      g.fillStyle = v('--hover');
      g.beginPath(); g.roundRect(cx - bw / 2, top, bw, bottom - top, 4); g.fill();
      const yl = y(live[i]);
      if (bottom - yl > 2) {
        g.fillStyle = v('--wave');
        g.globalAlpha = 0.75;
        g.beginPath(); g.roundRect(cx - bw / 2, yl, bw, bottom - yl, 4); g.fill();
        g.globalAlpha = 1;
      }
      if (avg) {
        g.strokeStyle = v('--text');
        g.lineWidth = 2;
        g.lineCap = 'round';
        const ya = y(avg[i]);
        g.beginPath(); g.moveTo(cx - bw / 2 - 3, ya); g.lineTo(cx + bw / 2 + 3, ya); g.stroke();
      }
      g.fillStyle = v('--sub');
      g.fillText(fmtFreq(DEFAULT_FREQS[i]), cx, bottom + 18);
    }
  }
}
