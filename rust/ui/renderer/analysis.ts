// Finestra "Analisi intelligente": scegli l'app, ascolta mentre la usi, crea il profilo su misura.
// L'ascolto e i calcoli li fa il processo principale (helper nativo): qui solo interfaccia.
import type { AnalysisGoal, AnalysisMsg, AnalysisProposal, AppState, MeqApi } from '../shared/api';
import { DEFAULT_FREQS, DEFAULT_Q, type Band } from '../shared/model';
import { fmtFreq } from '../shared/dsp';
import { EqGraph } from './graph';
import { rememberFromAnalysis } from './fromAnalysis';
import { appIconEl, type AppInfo } from './appinfo';
import { $, el, ICONS, pill, svgIcon, type IconPath } from './ui';
import { t } from '../shared/i18n';

/** almeno 3 minuti di audio prima di poter creare il profilo: scene diverse (combattimento,
 *  esplorazione, dialoghi), curva stabile. A 15 minuti l'ascolto si ferma e il profilo si crea da sé */
const MIN_SECONDS = 180;
/** Playlist: tanti brani diversi, ognuno mixato a modo suo. Il profilo è la loro media: servono
 *  almeno 5 minuti */
const PLAYLIST_SECONDS = 300;
const PLAYLIST_HINT = 'Metti la tua playlist preferita e lasciami ascoltare 5-15 minuti: ti creo il profilo.';

type Phase = 'choose' | 'listen' | 'result';
type Concrete = AnalysisProposal['goal'];

// obiettivo: icona, nome, una riga che dice a chi serve
const GOALS: ReadonlyArray<[AnalysisGoal, IconPath, string, string]> = [
  ['smart', ICONS.spark, 'Intelligente', 'Riconosce l\'audio e sceglie da solo'],
  ['balanced', ICONS.scales, 'Bilanciato', 'Suono naturale, per la musica'],
  ['competitive', ICONS.target, 'Competitivo', 'Passi e dettagli in risalto'],
  ['cinematic', ICONS.film, 'Cinematico', 'Più bassi e atmosfera'],
  ['playlist', ICONS.music, 'Playlist', 'Un profilo per tutta la tua musica'],
];
const GOAL_NAME: Record<Concrete, string> = { balanced: 'Bilanciato', competitive: 'Competitivo', cinematic: 'Cinematico', playlist: 'Playlist' };

// i tre passi, come li vede chi li fa
const STEPS: ReadonlyArray<[Phase, string]> = [
  ['choose', 'Scegli'],
  ['listen', 'Ascolta'],
  ['result', 'Profilo'],
];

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

  /** secondi di audio utile prima di poter creare il profilo: la playlist ne vuole di più */
  private get need(): number { return this.goal === 'playlist' ? PLAYLIST_SECONDS : MIN_SECONDS; }

  /** hai premuto "Ferma": il risultato che arriva è il tuo. Se arriva senza, l'ascolto si è
   *  fermato da solo ai 15 minuti e il profilo si crea subito */
  private stopping = false;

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
    $('anSub').textContent = p === 'choose' ? t('Ascolta l\'audio di un\'app mentre la usi e crea un profilo su misura per lei.')
      : p === 'listen' ? t('Continua a giocare o ascoltare normalmente: più audio sente, più il risultato è preciso. Puoi anche ridurre MinimalEQ a icona.')
        : t('Ecco il profilo proposto. Puoi ritoccare i punti, cambiare obiettivo o ripetere l\'analisi.');
    $('anChoose').hidden = p !== 'choose';
    $('anListen').hidden = p !== 'listen';
    $('anResult').hidden = p !== 'result';
    $('anMain').textContent = t(p === 'choose' ? 'Avvia analisi' : p === 'listen' ? 'Ferma e calcola' : 'Crea profilo');
    $('anSecond').textContent = t(p === 'choose' ? 'Chiudi' : p === 'listen' ? 'Annulla' : 'Ripeti');
    if (p === 'choose') { this.listen = null; void this.refreshApps(); this.startPoll(); } else this.stopPoll();
    if (p === 'listen') this.drawBars();
    this.renderSteps();
    this.renderGoals();
    this.renderStatus();
  }

  // ---------- i tre passi ----------

  private renderSteps(): void {
    const box = $('anSteps');
    box.replaceChildren();
    const now = STEPS.findIndex(([p]) => p === this.phase);
    STEPS.forEach(([, name], i) => {
      const state = i < now ? 'done' : i === now ? 'now' : 'todo';
      const li = el('li', `an-step ${state}`);
      const badge = el('span', 'an-step-badge');
      if (state === 'done') badge.appendChild(svgIcon(ICONS.check));
      else badge.textContent = String(i + 1);
      li.append(badge, el('span', 'an-step-name', t(name)));
      box.appendChild(li);
    });
  }

  private async onMain(): Promise<void> {
    if ($<HTMLButtonElement>('anMain').disabled) return;
    if (this.phase === 'choose') {
      if (!this.app) return;
      this.error = '';
      try { await this.meq.analysisStart(this.app); } catch { this.error = t('L\'app ha smesso di suonare: falla ripartire e riprova.'); this.renderStatus(); return; }
      this.setPhase('listen');
    } else if (this.phase === 'listen') {
      if ((this.listen?.useful ?? 0) < this.need) return;
      $<HTMLButtonElement>('anMain').disabled = true;
      this.stopping = true;
      void this.meq.analysisFinish();
    } else if (this.app) {
      const name = $<HTMLInputElement>('anName').value.trim() || this.niceName(this.app);
      const created = await this.meq.analysisCreate(name, this.bands, this.app);
      if (created) rememberFromAnalysis(created, this.bands);
      this.close();
    }
  }

  private onSecond(): void {
    if (this.phase === 'choose') { this.close(); return; }
    if (this.phase === 'listen') void this.meq.analysisStop();
    this.stopping = false;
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
      const empty = el('div', 'an-empty');
      empty.append(svgIcon(ICONS.ear), el('span', '', t('Nessuna app sta suonando: avvia il gioco o la musica e comparirà qui da sola.')));
      box.appendChild(empty);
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

  // ---------- obiettivo ----------

  // Una scheda per obiettivo: icona, nome, una riga. Si sceglie guardando, non leggendo.
  private renderGoals(): void {
    const box = $('anGoals');
    box.replaceChildren();
    for (const [id, icon, name, detail] of GOALS) {
      const chosen = id === 'smart' && this.phase === 'result' ? this.results.smart : undefined;
      const b = el('button', 'an-goal' + (id === this.goal ? ' sel' : ''));
      b.type = 'button';
      b.setAttribute('aria-pressed', String(id === this.goal));
      const head = el('span', 'an-goal-head');
      head.append(svgIcon(icon), el('span', 'an-goal-name', t(name)));
      b.append(head, el('span', 'an-goal-detail', chosen ? t('Ha scelto {goal}', { goal: t(GOAL_NAME[chosen.goal]) }) : t(detail)));
      b.addEventListener('click', () => this.pickGoal(id));
      box.appendChild(b);
    }
  }

  // stessa misura, nuovo obiettivo: i profili per tutti gli obiettivi sono già calcolati
  private pickGoal(g: AnalysisGoal): void {
    this.goal = g;
    if (this.phase === 'result') this.applyResult();
    this.renderGoals();
    // la playlist ha il suo messaggio e i suoi minuti: si ridice sotto
    if (this.phase !== 'result') this.renderStatus();
  }

  // ---------- ascolto ----------

  private onMsg(m: AnalysisMsg): void {
    if (!this.open) return;
    if (m.state === 'error') {
      this.error = t('Non riesco ad ascoltare questa app: {why}', { why: m.msg });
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
    const auto = !this.stopping;
    this.stopping = false;
    if (!this.results[this.goal]) { this.error = t('Audio insufficiente per l\'analisi: riprova.'); this.setPhase('choose'); return; }
    $<HTMLInputElement>('anName').value = `${this.niceName(this.app ?? '')} · ${t('analisi')}`.slice(0, 64);
    this.setPhase('result');
    this.applyResult();
    // fermata da sola ai 15 minuti: il profilo si crea subito, come premendo "Crea profilo"
    if (auto) void this.onMain();
  }

  private applyResult(): void {
    const r = this.results[this.goal];
    if (!r) return;
    // il profilo proposto con i suoi filtri (mensole, passa-alto, notch); da una versione vecchia
    // del motore senza `bands`, le campane di sempre
    this.bands = r.bands?.length
      ? r.bands.map(b => ({ ...b }))
      : DEFAULT_FREQS.map((f, i) => ({ Freq: f, Gain: r.gains[i] ?? 0, Q: DEFAULT_Q }));
    // cambiando obiettivo la curva proposta si trasforma: si vede la differenza tra uno e l'altro
    this.graph.setBands(this.bands, true);
    // cosa ha capito e cosa ne è uscito: due pill, non una frase con le frecce dentro
    const box = $('anRecognized');
    box.replaceChildren();
    if (this.goal === 'smart' && r.recognized) {
      box.append(pill(t('Riconosciuto: {what}', { what: r.recognized }), ICONS.spark, 'on'));
    }
    const icon = GOALS.find(([id]) => id === r.goal)?.[1] ?? ICONS.target;
    box.append(pill(t(GOAL_NAME[r.goal]), icon));
    // i filtri scelti oltre alle campane: una pill ciascuno
    for (const f of r.filters ?? []) {
      const p = pill(f.charAt(0).toUpperCase() + f.slice(1), ICONS.spark);
      p.title = t('Scelto dall\'analisi al posto delle campane: col tasto destro sul punto puoi cambiarlo.');
      box.append(p);
    }
    this.renderStatus();
  }

  // Lo stato in pill: un'icona e due parole per fatto, invece di due righe di testo con dentro
  // punti e a capo. Un problema non è uno stato: ha il suo posto, sopra (`anError`).
  private renderStatus(): void {
    const s = $('anStatus');
    const main = $<HTMLButtonElement>('anMain');
    s.replaceChildren();
    this.renderError();
    if (this.phase === 'choose') {
      if (this.goal === 'playlist') {
        // il messaggio della playlist: cosa fare, prima ancora di scegliere l'app
        s.append(el('p', 'an-hint', t(PLAYLIST_HINT)));
        if (this.app) s.append(pill(t('Servono almeno 5 minuti di musica'), ICONS.clock));
      } else if (this.app) {
        s.append(pill(t('Servono almeno 3 minuti di audio'), ICONS.clock));
      }
      main.disabled = !this.app;
      return;
    }
    if (this.phase === 'listen') {
      const useful = this.listen?.useful ?? 0;
      const left = Math.ceil(this.need - useful);
      s.append(left > 0
        ? pill(left > 60
          ? t(this.goal === 'playlist' ? 'Ancora {time} di musica' : 'Ancora {time} di audio', { time: clock(left) })
          : t('Ancora {n} s di audio', { n: left }), ICONS.clock)
        : pill(t('Pronto: puoi fermare quando vuoi (a 15 minuti crea il profilo da solo)'), ICONS.check, 'ok'));
      main.disabled = useful < this.need;
      this.renderMeter();
      return;
    }
    const app = this.app ?? '';
    const name = this.niceName(app);
    const old = this.state().settings.Profiles.find(p => p.Apps.includes(app));
    const link = pill(t('Si collega a {app}', { app: name }), ICONS.link);
    link.title = t('Il profilo nuovo si attiverà da solo quando usi {app}.', { app: name });
    s.append(link);
    if (old) {
      // resta anche sul profilo di prima: si aggiunge alla sua famiglia (con F7 passi dall'uno all'altro)
      const fam = pill(t('Si aggiunge a {profile}', { profile: old.Name }), ICONS.link);
      fam.title = t('{app} resta collegata anche a «{profile}»: questo nuovo diventa quello in uso, e con il tasto «Passa al profilo successivo» passi dall\'uno all\'altro.', { app: name, profile: old.Name });
      s.append(fam);
    }
    main.disabled = false;
  }

  private renderError(): void {
    const box = $('anError');
    const show = !!this.error && this.phase === 'choose';
    box.replaceChildren();
    box.hidden = !show;
    if (show) box.append(svgIcon(ICONS.alert), el('span', '', this.error));
  }

  // Quanto manca, visto: la barra si riempie fino ai 30 secondi di audio utile e poi diventa
  // verde. È l'unica cosa che conta mentre l'app ascolta.
  private renderMeter(): void {
    const useful = this.listen?.useful ?? 0, total = this.listen?.total ?? 0;
    const k = Math.max(0, Math.min(1, useful / this.need));
    const fill = $('anMeterFill');
    fill.style.width = `${(k * 100).toFixed(1)}%`;
    fill.classList.toggle('ok', k >= 1);
    $('anMeterLabel').textContent = t('In ascolto: {app}', { app: this.niceName(this.app ?? '') });
    $('anMeterTime').textContent = t('{useful} di audio utile · {total} in tutto', { useful: clock(useful), total: clock(total) });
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
