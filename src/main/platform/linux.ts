// Linux: audio tramite PipeWire. MinimalEQ avvia un suo "filter-chain" (un processo pipewire con
// la propria configurazione) che crea l'uscita virtuale "MinimalEQ": una catena di filtri bq_peaking
// identici a quelli di Equalizer APO. I valori si cambiano al volo con pw-cli, senza interruzioni.
// Le app che suonano si leggono con pactl (pipewire-pulse), la finestra in primo piano con xdotool (X11).
import { app } from 'electron';
import { spawn, type ChildProcess } from 'node:child_process';
import { mkdir, readFile, readdir, readlink, rm, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import type { Profile } from '../../shared/model';
import { effectivePreamp } from '../../shared/dsp';
import type { BackendStatus } from '../../shared/api';
import type { AppMonitor, AppSnapshot, AudioBackend, Platform } from './types';
import { hasCommand, run } from './common';

const SINK = 'minimaleq_eq';          // nome del nodo d'ingresso (l'uscita audio che vedi nel sistema)
const OUT = 'minimaleq_eq_out';       // nodo d'uscita verso le cuffie/casse vere

interface PwNode { id: number; info?: { props?: Record<string, unknown> } }

async function pwNodes(): Promise<PwNode[]> {
  const r = await run('pw-dump', [], 6000);
  if (r.code !== 0) return [];
  try {
    const all = JSON.parse(r.stdout) as Array<{ id: number; type: string; info?: { props?: Record<string, unknown> } }>;
    return all.filter(o => o.type === 'PipeWire:Interface:Node');
  } catch { return []; }
}

async function defaultSinkName(): Promise<string | null> {
  const r = await run('pactl', ['get-default-sink'], 3000);
  const name = r.stdout.trim();
  return r.code === 0 && name ? name : null;
}

function chainConfig(bandCount: number, target: string | null): string {
  // preamp = filtro shelf a 0 Hz (sposta tutta la curva), poi una bq_peaking per banda
  const nodes = ['{ type = builtin name = pre label = bq_highshelf control = { "Freq" = 0 "Q" = 1.0 "Gain" = 0.0 } }'];
  const links: string[] = [];
  let prev = 'pre';
  for (let i = 1; i <= bandCount; i++) {
    nodes.push(`{ type = builtin name = b${i} label = bq_peaking control = { "Freq" = 1000 "Q" = 1.41 "Gain" = 0.0 } }`);
    links.push(`{ output = "${prev}:Out" input = "b${i}:In" }`);
    prev = `b${i}`;
  }
  const targetLine = target ? `target.object = "${target.replace(/["\\]/g, '')}"` : '';
  return `context.properties = { log.level = 0 }
context.spa-libs = { audio.convert.* = audioconvert/libspa-audioconvert support.* = support/libspa-support }
context.modules = [
  { name = libpipewire-module-rt flags = [ ifexists nofail ] }
  { name = libpipewire-module-protocol-native }
  { name = libpipewire-module-client-node }
  { name = libpipewire-module-adapter }
  { name = libpipewire-module-filter-chain
    args = {
      node.description = "MinimalEQ"
      media.name = "MinimalEQ"
      filter.graph = {
        nodes = [ ${nodes.join('\n          ')} ]
        links = [ ${links.join(' ')} ]
      }
      audio.channels = 2
      audio.position = [ FL FR ]
      capture.props = { node.name = "${SINK}" media.class = Audio/Sink }
      playback.props = { node.name = "${OUT}" node.passive = true ${targetLine} }
    }
  }
]
`;
}

class PipeWireBackend implements AudioBackend {
  readonly downloadUrl = null;
  private proc: ChildProcess | null = null;
  private bands = 0;
  private nodeId: number | null = null;
  private starting: Promise<void> | null = null;
  private available: boolean | null = null;
  private lastError = '';

  async status(): Promise<BackendStatus> {
    if (this.available === null) this.available = (await hasCommand('pw-cli')) && (await hasCommand('pipewire'));
    if (!this.available) return {
      kind: 'missing',
      message: '⚠  PipeWire non trovato: i profili vengono salvati ma non applicati all\'audio.',
      action: null,
    };
    if (this.lastError) return { kind: 'error', message: 'Errore PipeWire: ' + this.lastError, action: null };
    return { kind: 'ready', message: '●  PipeWire attivo: scegli "MinimalEQ" come uscita audio (lo fa da solo all\'avvio).', action: null };
  }

  private async ensureChain(bandCount: number): Promise<void> {
    if (this.proc && this.bands === bandCount && this.nodeId !== null) return;
    if (this.starting) return this.starting;
    this.starting = (async () => {
      await this.stopChain();
      const realSink = await defaultSinkName();
      const dir = path.join(app.getPath('userData'), 'pipewire');
      await mkdir(dir, { recursive: true });
      const conf = path.join(dir, 'minimaleq-filter-chain.conf');
      await writeFile(conf, chainConfig(bandCount, realSink && realSink !== SINK ? realSink : null), 'utf8');
      const p = spawn('pipewire', ['-c', conf], { stdio: 'ignore' });
      this.proc = p;
      this.bands = bandCount;
      p.on('error', e => { this.lastError = e.message; });
      p.on('exit', () => { if (this.proc === p) { this.proc = null; this.nodeId = null; } });
      // attende che il nodo compaia (max ~3 s), poi lo rende l'uscita predefinita
      for (let i = 0; i < 15 && this.nodeId === null; i++) {
        await new Promise(r => setTimeout(r, 200));
        const n = (await pwNodes()).find(x => x.info?.props?.['node.name'] === SINK);
        if (n) this.nodeId = n.id;
      }
      if (this.nodeId === null) { this.lastError = 'il filtro non si è avviato'; return; }
      this.lastError = '';
      await run('wpctl', ['set-default', String(this.nodeId)], 3000);
    })().finally(() => { this.starting = null; });
    return this.starting;
  }

  async apply(p: Profile, bypass: boolean): Promise<void> {
    if (this.available === null) await this.status();
    if (!this.available) return;
    await this.ensureChain(p.Bands.length);
    if (this.nodeId === null) return;
    const params: string[] = [`"pre:Gain" ${bypass ? 0 : effectivePreamp(p).toFixed(1)}`];
    p.Bands.forEach((b, i) => {
      params.push(`"b${i + 1}:Freq" ${Math.round(b.Freq)}`, `"b${i + 1}:Q" ${b.Q.toFixed(2)}`, `"b${i + 1}:Gain" ${bypass ? 0 : b.Gain.toFixed(1)}`);
    });
    const r = await run('pw-cli', ['set-param', String(this.nodeId), 'Props', `{ params = [ ${params.join(' ')} ] }`], 3000);
    this.lastError = r.code === 0 ? '' : (r.stderr.trim() || 'pw-cli non ha risposto');
  }

  async link(): Promise<boolean> { return true; }

  private async stopChain(): Promise<void> {
    const p = this.proc;
    this.proc = null;
    this.nodeId = null;
    if (p && p.exitCode === null) {
      await new Promise<void>(res => { p.once('exit', () => res()); p.kill('SIGTERM'); setTimeout(res, 1500); });
    }
  }

  async dispose(): Promise<void> {
    // chiudendo il filtro WirePlumber torna da solo all'uscita audio precedente
    await this.stopChain();
  }
}

// ---------- monitor delle app ----------

async function runningBinaries(): Promise<Set<string>> {
  const out = new Set<string>();
  let pids: string[] = [];
  try { pids = (await readdir('/proc')).filter(d => /^\d+$/.test(d)); } catch { return out; }
  await Promise.all(pids.map(async pid => {
    try { out.add(path.basename(await readlink(`/proc/${pid}/exe`)).toLowerCase()); } catch { /* processo di un altro utente */ }
    try { out.add((await readFile(`/proc/${pid}/comm`, 'utf8')).trim().toLowerCase()); } catch { /* terminato */ }
  }));
  return out;
}

async function binaryOfPid(pid: number): Promise<string | null> {
  try { return path.basename(await readlink(`/proc/${pid}/exe`)).toLowerCase(); } catch { return null; }
}

class LinuxMonitor implements AppMonitor {
  private timer: NodeJS.Timeout | null = null;
  private apps = new Set<string>();
  private xdotool: boolean | null = null;
  private busy = false;
  private readonly heard = new Map<string, number>(); // ultima volta che un'app ha suonato
  private static readonly HOLD_MS = 8000;

  start(onSnapshot: (s: AppSnapshot) => void): void {
    const tick = async () => {
      if (this.busy) return;
      this.busy = true;
      try { onSnapshot(await this.snapshot()); } catch { /* si riprova al giro dopo */ } finally { this.busy = false; }
    };
    this.timer = setInterval(tick, 1000);
    void tick();
  }

  private async foreground(): Promise<string | null> {
    // Wayland non permette di sapere la finestra attiva: la regola "app in primo piano" viene saltata
    if (process.env.XDG_SESSION_TYPE === 'wayland' && !process.env.DISPLAY) return null;
    if (this.xdotool === null) this.xdotool = await hasCommand('xdotool', ['version']);
    if (!this.xdotool) return null;
    const r = await run('xdotool', ['getactivewindow', 'getwindowpid'], 1500);
    const pid = Number.parseInt(r.stdout.trim(), 10);
    if (r.code !== 0 || !Number.isFinite(pid)) return null;
    if (pid === process.pid) return '';
    return binaryOfPid(pid);
  }

  private async playing(): Promise<Set<string>> {
    const now = Date.now();
    const r = await run('pactl', ['-f', 'json', 'list', 'sink-inputs'], 2000);
    if (r.code === 0) {
      try {
        const list = JSON.parse(r.stdout) as Array<{ corked?: boolean; properties?: Record<string, string> }>;
        for (const s of list) {
          if (s.corked) continue;
          const props = s.properties ?? {};
          const pid = Number.parseInt(props['application.process.id'] ?? '', 10);
          if (pid === process.pid) continue;
          const bin = (props['application.process.binary'] ?? '').toLowerCase();
          if (bin) this.heard.set(bin, now);
        }
      } catch { /* risposta non valida */ }
    }
    const set = new Set<string>();
    for (const [k, t] of this.heard) if (now - t < LinuxMonitor.HOLD_MS) set.add(k);
    return set;
  }

  private async snapshot(): Promise<AppSnapshot> {
    const [foreground, playing, all] = await Promise.all([
      this.foreground(), this.playing(), this.apps.size > 0 ? runningBinaries() : Promise.resolve(new Set<string>()),
    ]);
    const running = new Set([...this.apps].filter(a => all.has(a)));
    return { foreground, playing, running };
  }

  watch(apps: readonly string[]): void { this.apps = new Set(apps); }

  dispose(): void { if (this.timer) clearInterval(this.timer); this.timer = null; }
}

// ---------- avvio automatico (file .desktop in ~/.config/autostart) ----------

function autostartFile(): string {
  const base = process.env.XDG_CONFIG_HOME || path.join(os.homedir(), '.config');
  return path.join(base, 'autostart', 'minimaleq.desktop');
}

export function createLinuxPlatform(): Platform {
  return {
    backend: new PipeWireBackend(),
    monitor: new LinuxMonitor(),
    autostart: {
      async get() {
        try { await readFile(autostartFile(), 'utf8'); return true; } catch { return false; }
      },
      async set(on) {
        const f = autostartFile();
        if (!on) { await rm(f, { force: true }); return; }
        const exe = process.env.APPIMAGE || process.execPath; // in un AppImage execPath punta a una cartella temporanea
        await mkdir(path.dirname(f), { recursive: true });
        await writeFile(f, `[Desktop Entry]\nType=Application\nName=MinimalEQ\nExec="${exe.replace(/"/g, '')}" --hidden\nX-GNOME-Autostart-enabled=true\n`, 'utf8');
      },
    },
    appFilters: [],
    appHint: 'programma',
  };
}
