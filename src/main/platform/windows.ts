// Windows: audio tramite Equalizer APO, app tramite il piccolo helper nativo MinimalEQHelper.exe
// (sessioni audio di Windows, finestra in primo piano, processi aperti). L'helper parla con l'app
// su stdin/stdout con righe di testo: nessuna porta di rete, nessun modulo nativo dentro Electron.
import { app } from 'electron';
import { spawn, type ChildProcess } from 'node:child_process';
import { createInterface } from 'node:readline';
import { access, readFile, rename, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { cleanApp, type Profile } from '../../shared/model';
import { effectivePreamp } from '../../shared/dsp';
import type { AnalysisMsg, AppCatalog, AppCatalogEntry, BackendStatus } from '../../shared/api';
import type {
  AnalysisSource, AppCatalogSource, AppMonitor, AppSnapshot, AudioBackend, EngineConfig, EngineStatus,
  PerAppEngine, Platform, SetupProvider, SetupResult, SpectrumSource, SysInfo,
} from './types';
import { run } from './common';
import { downloadFile, fetchText } from '../download';

const ACTIVE_FILE = 'minimaleq-active.txt';
const APO_DOWNLOAD = 'https://sourceforge.net/projects/equalizerapo/';

function helperPath(): string {
  return app.isPackaged
    ? path.join(process.resourcesPath, 'native', 'MinimalEQHelper.exe')
    : path.join(app.getAppPath(), 'native', 'windows', 'bin', 'MinimalEQHelper.exe');
}

const exists = (p: string) => access(p).then(() => true, () => false);

// ---------- Equalizer APO ----------

async function apoConfigDir(): Promise<string | null> {
  for (const key of ['HKLM\\SOFTWARE\\EqualizerAPO', 'HKLM\\SOFTWARE\\EQAPO\\Child APO']) {
    const r = await run('reg.exe', ['query', key, '/v', 'ConfigPath', '/reg:64'], 4000);
    if (r.code !== 0) continue;
    const m = /ConfigPath\s+REG_(?:EXPAND_)?SZ\s+(.+)/i.exec(r.stdout);
    const dir = m?.[1]?.trim();
    if (dir && await exists(dir)) return dir;
  }
  const fallback = 'C:\\Program Files\\EqualizerAPO\\config';
  return (await exists(fallback)) ? fallback : null;
}

// Equalizer APO rilegge la configurazione appena il file cambia. Con una scrittura diretta può
// leggerlo a metà (vuoto, o con l'ultima riga tagliata, es. "Q 0." = filtro instabile = suono
// distorto) e restare così finché non cambia di nuovo. Si scrive quindi un file a parte e lo si
// mette al posto di quello vero in un colpo solo; se Windows non lo permette, scrittura diretta.
async function writeApoFile(file: string, text: string): Promise<void> {
  const tmp = file + '.tmp';
  try {
    await writeFile(tmp, text, 'utf8');
    for (let i = 0; ; i++) {
      try { await rename(tmp, file); return; }
      catch (e) { if (i >= 4) throw e; await new Promise(r => setTimeout(r, 15)); }
    }
  } catch {
    await rm(tmp, { force: true }).catch(() => undefined);
    await writeFile(file, text, 'utf8');
  }
}

export function renderApo(p: Profile, bypass: boolean): string {
  const lines = [`# MinimalEQ - ${bypass ? 'bypass' : 'profilo: ' + p.Name}`];
  if (!bypass) {
    lines.push(`Preamp: ${effectivePreamp(p).toFixed(1)} dB`);
    let i = 1;
    for (const b of p.Bands) {
      if (Math.abs(b.Gain) < 0.05) continue;
      lines.push(`Filter ${i++}: ON PK Fc ${Math.round(b.Freq)} Hz Gain ${b.Gain.toFixed(1)} dB Q ${b.Q.toFixed(2)}`);
    }
  }
  return lines.join('\r\n') + '\r\n';
}

class EqualizerApo implements AudioBackend {
  readonly downloadUrl = APO_DOWNLOAD;
  private dir: string | null | undefined; // undefined = non ancora cercata

  private async configDir(refresh = false): Promise<string | null> {
    if (refresh || this.dir === undefined) this.dir = await apoConfigDir();
    return this.dir;
  }

  private async linked(dir: string): Promise<boolean> {
    try {
      const txt = await readFile(path.join(dir, 'config.txt'), 'utf8');
      return txt.toLowerCase().includes(('Include: ' + path.join(dir, ACTIVE_FILE)).toLowerCase());
    } catch { return false; }
  }

  async status(): Promise<BackendStatus> {
    const dir = await this.configDir(true);
    if (!dir) return {
      kind: 'missing',
      message: '⚠  Equalizer APO non installato: i profili vengono salvati ma non applicati all\'audio.',
      action: { id: 'download', label: 'Scarica Equalizer APO' },
    };
    if (!(await this.linked(dir))) return {
      kind: 'needs-link',
      message: 'Equalizer APO trovato, ma non ancora collegato a MinimalEQ.',
      action: { id: 'link', label: 'Collega a Equalizer APO' },
    };
    return { kind: 'ready', message: '●  Equalizer APO collegato: i profili vengono applicati in tempo reale.', action: null };
  }

  async apply(p: Profile, bypass: boolean): Promise<void> {
    const dir = await this.configDir();
    if (!dir) return;
    try {
      await writeApoFile(path.join(dir, ACTIVE_FILE), renderApo(p, bypass));
    } catch (e) {
      // prima del collegamento la cartella di Equalizer APO di solito non è scrivibile: è previsto
      if (await this.linked(dir)) throw e;
    }
  }

  // Il collegamento lo fa l'helper: prova direttamente e, se servono, chiede i permessi di
  // amministratore (finestra UAC di Windows). Così l'app Electron non gira mai come amministratore.
  async link(): Promise<boolean> {
    const dir = await this.configDir(true);
    if (!dir) return false;
    await run(helperPath(), ['link', dir], 5 * 60_000);
    return this.linked(dir);
  }

  // Uscendo da MinimalEQ l'audio torna "normale": Equalizer APO resta installato ma non applica
  // più nessun filtro finché MinimalEQ non riparte (all'avvio riscrive il profilo attivo).
  async dispose(): Promise<void> {
    const dir = await this.configDir();
    if (!dir) return;
    try { await writeApoFile(path.join(dir, ACTIVE_FILE), '# MinimalEQ - chiuso: nessun filtro\r\n'); } catch { /* cartella non scrivibile */ }
  }
}

// ---------- monitor delle app (helper nativo) ----------

// Lo stesso helper fa da monitor delle app e da motore "EQ per app"
class HelperMonitor implements AppMonitor, PerAppEngine, SpectrumSource {
  private proc: ChildProcess | null = null;
  private apps: readonly string[] = [];
  private onSnap: ((s: AppSnapshot) => void) | null = null;
  private onEngine: ((s: EngineStatus) => void) | null = null;
  private onSysCb: ((s: SysInfo) => void) | null = null;
  private engineCfg: string | null = null;
  private restarts = 0;
  private disposed = false;

  start(onSnapshot: (s: AppSnapshot) => void): void {
    this.onSnap = onSnapshot;
    this.spawn();
  }

  private spawn(): void {
    if (this.disposed) return;
    // detached: se MinimalEQ crasha, Windows non deve chiudere l'helper insieme a lui (Node mette i
    // figli in un job che muore col padre). Così l'helper vede la pipe chiusa, riporta le app spostate
    // all'uscita normale e si chiude da solo.
    const p = spawn(helperPath(), ['serve', String(process.pid)], { windowsHide: true, detached: true, stdio: ['pipe', 'pipe', 'ignore'] });
    this.proc = p;
    // Senza helper si fermano cambio automatico, EQ per app, spettro, analisi e configurazione
    // guidata: non è un dettaglio da ignorare, va detto all'utente.
    p.on('error', (e: NodeJS.ErrnoException) => {
      this.fail(e.code === 'ENOENT'
        ? 'Il programma di supporto (MinimalEQHelper.exe) non è presente in questa installazione: reinstalla MinimalEQ.'
        : 'Il programma di supporto non parte: controlla che l\'antivirus non lo stia bloccando.');
    });
    p.on('exit', () => {
      if (this.proc === p) this.proc = null;
      // l'analisi in corso si perde con l'helper: lo si dice all'interfaccia
      if (this.analyzing) { this.analyzing = false; this.onAn?.({ state: 'error', msg: 'il programma di supporto si è riavviato' }); }
      // chi aspetta il catalogo non deve restare appeso
      if (this.catalogWait.length) this.settleCatalog({ supported: true, apps: [], error: 'Lettura delle app interrotta: riprova.' });
      // se l'helper si chiude da solo lo si riavvia, con calma (max 5 volte)
      if (!this.disposed && this.restarts++ < 5) setTimeout(() => this.spawn(), 2000);
      else if (!this.disposed) this.fail('Il programma di supporto si chiude subito dopo l\'avvio: reinstalla MinimalEQ.');
    });
    createInterface({ input: p.stdout! }).on('line', line => this.onLine(line));
    this.sendWatch();
    if (this.engineCfg) this.write('engine\t' + this.engineCfg); // dopo un riavvio dell'helper
    if (this.spectrumOn) this.write('spectrum\ton');
    if (this.specChannel) this.write('specchannel\t' + this.specChannel);
  }

  private write(line: string): void {
    try { this.proc?.stdin?.write(line + '\n'); } catch { /* helper chiuso: riparte da solo */ }
  }

  configure(cfg: EngineConfig): void {
    // JSON su una riga: nomi e app sono già ripuliti (niente a capo né tabulazioni)
    this.engineCfg = JSON.stringify(cfg);
    this.write('engine\t' + this.engineCfg);
  }

  onStatus(cb: (s: EngineStatus) => void): void { this.onEngine = cb; }

  private parseEngine(v: unknown): EngineStatus | null {
    if (typeof v !== 'object' || v === null) return null;
    const e = v as Record<string, unknown>;
    const arr = (x: unknown) => (Array.isArray(x) ? x : []) as Array<Record<string, unknown>>;
    return {
      devices: arr(e.devices).filter(d => typeof d.id === 'string')
        .map(d => ({ id: d.id as string, name: typeof d.name === 'string' ? d.name : (d.id as string), default: d.default === true })),
      running: e.running === true,
      latencyMs: typeof e.latencyMs === 'number' ? e.latencyMs : null,
      error: typeof e.error === 'string' ? e.error : null,
      apps: arr(e.apps).filter(a => typeof a.app === 'string')
        .map(a => ({ app: a.app as string, channel: String(a.channel ?? ''), level: typeof a.level === 'number' ? a.level : -120 })),
      skipped: arr(e.skipped).filter(a => typeof a.app === 'string' && (a.why === 'call' || a.why === 'mic' || a.why === 'split'))
        .map(a => ({ app: a.app as string, why: a.why as 'call' | 'mic' | 'split' })),
      mode: e.mode === 'exclusive' ? 'exclusive' : 'shared',
      output: typeof e.output === 'string' ? e.output.slice(0, 120) : '',
      format: typeof e.format === 'string' ? e.format.slice(0, 60) : '',
      hwVolume: e.hwVolume === true,
      fallback: typeof e.fallback === 'string' ? e.fallback.slice(0, 300) : null,
      pinned: (Array.isArray(e.pinned) ? e.pinned : []).filter((x): x is string => typeof x === 'string').slice(0, 20),
    };
  }

  onSys(cb: (s: SysInfo) => void): void { this.onSysCb = cb; }

  private onFailCb: ((reason: string) => void) | null = null;
  private failed = false;

  onFail(cb: (reason: string) => void): void { this.onFailCb = cb; }

  // si segnala una volta sola: i tentativi di riavvio non devono riempire l'interfaccia di errori
  private fail(reason: string): void {
    if (this.failed) return;
    this.failed = true;
    this.onFailCb?.(reason);
  }

  private parseSys(v: unknown): SysInfo | null {
    if (typeof v !== 'object' || v === null) return null;
    const s = v as Record<string, unknown>;
    const apo = (typeof s.apo === 'object' && s.apo !== null ? s.apo : {}) as Record<string, unknown>;
    const outs = Array.isArray(s.outputs) ? s.outputs as Array<Record<string, unknown>> : [];
    return {
      apo: { installed: apo.installed === true, version: typeof apo.version === 'string' ? apo.version : '', linked: apo.linked === true, selector: apo.selector === true },
      outputs: outs.filter(o => typeof o.id === 'string').map(o => ({
        id: o.id as string, name: typeof o.name === 'string' ? o.name : (o.id as string),
        default: o.default === true, apo: o.apo === true, cable: o.cable === true,
      })),
      cable: s.cable === true,
    };
  }

  // ---------- spettro ----------

  private spectrumOn = false;
  private onSpec: ((l: Uint8Array) => void) | null = null;

  setActive(on: boolean): void {
    if (on === this.spectrumOn) return;
    this.spectrumOn = on;
    this.write('spectrum\t' + (on ? 'on' : 'off'));
  }

  onData(cb: (levels: Uint8Array) => void): void { this.onSpec = cb; }

  private specChannel = '';
  setChannel(name: string | null): void {
    const v = (name ?? '').replace(/[\t\r\n]/g, ' ');
    if (v === this.specChannel) return;
    this.specChannel = v;
    this.write('specchannel\t' + v);
  }

  // ---------- analisi intelligente ----------

  private onAn: ((m: AnalysisMsg) => void) | null = null;
  private analyzing = false;

  readonly analysis: AnalysisSource = {
    // nome già ripulito da cleanApp (niente a capo né tabulazioni)
    start: exe => { this.analyzing = true; this.write('analyze\tstart\t' + exe); },
    finish: () => this.write('analyze\tfinish'),
    stop: () => { this.analyzing = false; this.write('analyze\tstop'); },
    onData: cb => { this.onAn = cb; },
  };

  // ---------- catalogo delle app installate ----------

  // una richiesta alla volta: chi arriva mentre l'helper sta ancora leggendo il menu Start
  // aspetta la stessa risposta invece di farne partire un'altra
  private catalogWait: Array<(c: AppCatalog) => void> = [];
  private catalogTimer: NodeJS.Timeout | null = null;

  readonly catalog: AppCatalogSource = {
    list: () => new Promise<AppCatalog>(resolve => {
      if (!this.proc) { resolve({ supported: true, apps: [], error: 'Il programma di supporto non è in esecuzione.' }); return; }
      this.catalogWait.push(resolve);
      if (this.catalogWait.length > 1) return;
      this.write('apps');
      // l'helper non risponde (chiuso nel frattempo): non si resta in attesa per sempre
      this.catalogTimer = setTimeout(() => this.settleCatalog({
        supported: true, apps: [], error: 'Lettura delle app non riuscita: riprova.',
      }), 45_000);
    }),
  };

  private settleCatalog(c: AppCatalog): void {
    if (this.catalogTimer) { clearTimeout(this.catalogTimer); this.catalogTimer = null; }
    const waiting = this.catalogWait;
    this.catalogWait = [];
    for (const r of waiting) r(c);
  }

  private parseCatalog(json: string): AppCatalog {
    let v: unknown;
    try { v = JSON.parse(json); } catch { return { supported: true, apps: [], error: 'Risposta non valida.' }; }
    if (typeof v !== 'object' || v === null) return { supported: true, apps: [], error: 'Risposta non valida.' };
    const m = v as Record<string, unknown>;
    if (typeof m.error === 'string') return { supported: true, apps: [], error: m.error.slice(0, 200) };
    const raw = Array.isArray(m.apps) ? m.apps as Array<Record<string, unknown>> : [];
    const apps: AppCatalogEntry[] = [];
    for (const a of raw) {
      const exe = cleanApp(a.exe);
      if (!exe) continue;
      apps.push({
        exe,
        name: typeof a.name === 'string' && a.name.trim() ? a.name.trim().slice(0, 80) : exe,
        open: a.open === true,
        playing: a.playing === true,
        // base64 e nulla più: finisce in un src="data:image/png;base64,…" nella pagina
        icon: typeof a.icon === 'string' && /^[A-Za-z0-9+/=]+$/.test(a.icon) ? a.icon : null,
      });
    }
    return { supported: true, apps, error: null };
  }

  private parseAnalysis(json: string): AnalysisMsg | null {
    let v: unknown;
    try { v = JSON.parse(json); } catch { return null; }
    if (typeof v !== 'object' || v === null) return null;
    const m = v as Record<string, unknown>;
    const nums = (x: unknown, n: number) => Array.isArray(x) && x.length === n && x.every(y => typeof y === 'number' && Number.isFinite(y)) ? x as number[] : null;
    const num = (x: unknown) => (typeof x === 'number' && Number.isFinite(x) ? x : 0);
    if (m.state === 'error') return { state: 'error', msg: typeof m.msg === 'string' ? m.msg.slice(0, 200) : 'errore' };
    if (m.state === 'listen') {
      const live = nums(m.live, 10);
      return live ? { state: 'listen', useful: num(m.useful), total: num(m.total), live, avg: nums(m.avg, 10) } : null;
    }
    if (m.state === 'result' && typeof m.results === 'object' && m.results !== null) {
      const out: Extract<AnalysisMsg, { state: 'result' }>['results'] = {};
      const goals = ['balanced', 'competitive', 'cinematic'] as const;
      for (const id of ['smart', ...goals] as const) {
        const r = (m.results as Record<string, unknown>)[id] as Record<string, unknown> | undefined;
        const gains = nums(r?.gains, 10);
        const goal = goals.find(g => g === r?.goal);
        if (!r || !gains || !goal) continue;
        out[id] = { gains, goal, recognized: typeof r.recognized === 'string' ? r.recognized.slice(0, 80) : null };
      }
      return { state: 'result', useful: num(m.useful), results: out };
    }
    return null;
  }

  private onLine(line: string): void {
    // righe dello spettro: "S\t<base64>" (tante al secondo: niente JSON)
    if (line.startsWith('S\t')) {
      if (!this.spectrumOn || !this.onSpec) return;
      const b = Buffer.from(line.slice(2), 'base64');
      if (b.length === 96) this.onSpec(new Uint8Array(b));
      return;
    }
    // catalogo delle app: "C\t<json>" (una riga grande, arriva una volta per richiesta)
    if (line.startsWith('C\t')) {
      this.settleCatalog(this.parseCatalog(line.slice(2)));
      return;
    }
    if (line.startsWith('A\t')) {
      if (!this.analyzing) return;
      const m = this.parseAnalysis(line.slice(2));
      if (!m) return;
      if (m.state !== 'listen') this.analyzing = false;
      this.onAn?.(m);
      return;
    }
    let msg: unknown;
    try { msg = JSON.parse(line); } catch { return; }
    if (typeof msg !== 'object' || msg === null) return;
    const m = msg as { fg?: unknown; playing?: unknown; running?: unknown; engine?: unknown; sys?: unknown };
    const eng = this.parseEngine(m.engine);
    if (eng) this.onEngine?.(eng);
    const sys = this.parseSys(m.sys);
    if (sys) this.onSysCb?.(sys);
    const list = (v: unknown) => new Set(Array.isArray(v) ? v.filter((x): x is string => typeof x === 'string').map(x => x.toLowerCase()) : []);
    this.restarts = 0;
    this.onSnap?.({
      foreground: typeof m.fg === 'string' ? m.fg.toLowerCase() : null,
      playing: list(m.playing),
      running: list(m.running),
    });
  }

  watch(apps: readonly string[]): void {
    this.apps = apps;
    this.sendWatch();
  }

  private sendWatch(): void {
    // nomi già ripuliti (niente a capo né tabulazioni) da cleanApp
    this.write('watch\t' + this.apps.join('\t'));
  }

  // Uscendo l'helper deve avere il tempo di riportare le app spostate su CABLE all'uscita
  // normale: si chiede "quit" e si aspetta che finisca (al massimo 2 secondi, poi continua da solo).
  async dispose(): Promise<void> {
    this.disposed = true;
    const p = this.proc;
    this.proc = null;
    if (!p || p.exitCode !== null) return;
    const exited = new Promise<boolean>(res => {
      p.once('exit', () => res(true));
      setTimeout(() => res(false), 2000);
    });
    try { p.stdin?.end('quit\n'); } catch { /* già chiuso */ }
    // se ci mette di più non lo si chiude a forza: è staccato da MinimalEQ e finisce il lavoro da solo
    if (!(await exited)) p.unref();
  }
}

// ---------- configurazione guidata ----------

// Equalizer APO 1.4.2 (x64) dal progetto ufficiale su SourceForge; l'MD5 è quello pubblicato nel
// feed dei file del progetto e viene ricontrollato dall'helper prima di eseguire l'installazione.
const APO_URL = 'https://downloads.sourceforge.net/project/equalizerapo/1.4.2/EqualizerAPO-x64-1.4.2.exe';
const APO_MD5 = '410aab9749ae4673b950bc29a4eb226f';
// VB-CABLE (VB-Audio, donationware): si cerca l'ultimo pacchetto sulla pagina ufficiale; la firma
// digitale di VB-Audio sul programma di installazione la controlla l'helper.
const CABLE_PAGE = 'https://vb-audio.com/Cable/';
const CABLE_FALLBACK = 'https://download.vb-audio.com/Download_CABLE/VBCABLE_Driver_Pack46.zip';

function resultOf(code: number): SetupResult {
  return code === 0 ? 'ok' : code === 3 ? 'denied' : code === 4 ? 'verify' : code === 5 ? 'timeout' : 'error';
}

async function latestCableUrl(): Promise<string> {
  try {
    const html = await fetchText(CABLE_PAGE);
    const found = [...html.matchAll(/https:\/\/download\.vb-audio\.com\/Download_CABLE\/VBCABLE_Driver_Pack(\d+)\.zip/g)];
    found.sort((a, b) => Number(b[1]) - Number(a[1]));
    if (found[0]) return found[0][0];
  } catch { /* pagina non raggiungibile: si prova il pacchetto noto */ }
  return CABLE_FALLBACK;
}

class WindowsSetup implements SetupProvider {
  constructor(private readonly helper: HelperMonitor) {}

  onSys(cb: (s: SysInfo) => void): void { this.helper.onSys(cb); }

  onFail(cb: (reason: string) => void): void { this.helper.onFail(cb); }

  private dir(): string { return path.join(app.getPath('temp'), 'MinimalEQ-setup'); }

  async installApo(progress: (pct: number | null) => void): Promise<SetupResult> {
    const file = path.join(this.dir(), 'EqualizerAPO-x64-1.4.2.exe');
    try {
      const md5 = await downloadFile(APO_URL, file, progress);
      if (md5 !== APO_MD5) { await rm(file, { force: true }); return 'verify'; }
    } catch { return 'network'; }
    progress(null);
    // l'installazione aspetta che l'utente chiuda la scelta dei dispositivi: tempo abbondante
    const r = await run(helperPath(), ['setup-apo', file], 35 * 60_000);
    await rm(file, { force: true });
    return resultOf(r.code);
  }

  async installCable(progress: (pct: number | null) => void): Promise<SetupResult> {
    const file = path.join(this.dir(), 'VBCABLE_Driver_Pack.zip');
    try { await downloadFile(await latestCableUrl(), file, progress); } catch { return 'network'; }
    progress(null);
    const r = await run(helperPath(), ['setup-cable', file], 12 * 60_000);
    await rm(file, { force: true });
    return resultOf(r.code);
  }

  // Prima configurazione automatica: si scarica tutto quello che manca, poi l'helper si eleva
  // UNA volta sola e installa Equalizer APO e VB-CABLE di fila.
  async installAll(need: { apo: boolean; cable: boolean }, progress: (pct: number | null) => void):
    Promise<{ apo: SetupResult; cable: SetupResult }> {
    const apoFile = path.join(this.dir(), 'EqualizerAPO-x64-1.4.2.exe');
    const cableFile = path.join(this.dir(), 'VBCABLE_Driver_Pack.zip');
    // due download in uno: la barra va da 0 a 100 una volta sola
    const slice = (from: number, to: number) => (pct: number | null) =>
      progress(pct === null ? null : from + Math.round((pct / 100) * (to - from)));
    const both = need.apo && need.cable;
    try {
      if (need.apo) {
        const md5 = await downloadFile(APO_URL, apoFile, both ? slice(0, 50) : slice(0, 100));
        if (md5 !== APO_MD5) { await rm(apoFile, { force: true }); return { apo: 'verify', cable: 'error' }; }
      }
      if (need.cable) await downloadFile(await latestCableUrl(), cableFile, both ? slice(50, 100) : slice(0, 100));
    } catch {
      await Promise.all([rm(apoFile, { force: true }), rm(cableFile, { force: true })]);
      return { apo: need.apo ? 'network' : 'ok', cable: 'network' };
    }
    progress(null);
    const r = await run(helperPath(),
      ['setup-all', need.apo ? apoFile : '-', need.cable ? cableFile : '-'], 40 * 60_000);
    await Promise.all([rm(apoFile, { force: true }), rm(cableFile, { force: true })]);
    // 10 = Equalizer APO installato, VB-CABLE no (succede, e non blocca l'EQ su tutto l'audio)
    if (r.code === 10) return { apo: 'ok', cable: 'error' };
    const res = resultOf(r.code);
    return { apo: need.apo ? res : 'ok', cable: need.cable ? res : 'ok' };
  }

  async openDeviceSelector(): Promise<SetupResult> {
    return resultOf((await run(helperPath(), ['devsel'], 60_000)).code);
  }

  async restartPc(): Promise<void> {
    // riavvio normale di Windows (le app possono ancora chiedere di salvare)
    await run('shutdown.exe', ['/r', '/t', '5', '/d', 'p:4:2', '/c', 'MinimalEQ: riavvio per attivare Equalizer APO'], 8000);
  }
}

export function createWindowsPlatform(): Platform {
  const helper = new HelperMonitor();
  return {
    backend: new EqualizerApo(),
    monitor: helper,
    perApp: helper,
    setup: new WindowsSetup(helper),
    spectrum: helper,
    analysis: helper.analysis,
    catalog: helper.catalog,
    autostart: {
      async get() { return app.getLoginItemSettings({ args: ['--hidden'] }).openAtLogin; },
      async set(on) { app.setLoginItemSettings({ openAtLogin: on, args: ['--hidden'] }); },
    },
    appFilters: [{ name: 'Programmi', extensions: ['exe'] }],
    appHint: 'file .exe',
  };
}
