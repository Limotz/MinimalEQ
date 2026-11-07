// Configurazione guidata: trasforma quello che l'helper vede sul PC (Equalizer APO, uscite,
// VB-CABLE) in una lista di passi chiari, ed esegue le azioni (download, installazione, riavvio).
// L'utente non deve cercare nulla sul web né configurare a mano.
import { EventEmitter } from 'node:events';
import { readFile, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import type { SetupActionId, SetupState, SetupStep } from '../shared/api';
import type { SetupProvider, SetupResult, SysInfo } from './platform/types';

const FAIL: Record<Exclude<SetupResult, 'ok'>, string> = {
  denied: 'Serve il permesso di Windows (finestra "Consentire modifiche?"): riprova e premi Sì.',
  verify: 'Il file scaricato non è quello originale: non è stato installato. Riprova più tardi.',
  network: 'Download non riuscito: controlla la connessione a internet e riprova.',
  timeout: 'L\'installazione non si è conclusa. Riprova.',
  error: 'Installazione non riuscita. Riprova.',
};

type Busy = { id: SetupActionId; progress: number | null } | null;

export class SetupManager extends EventEmitter<{ change: []; installed: []; cableInstalled: [] }> {
  private sys: SysInfo | null = null;
  private busy: Busy = null;
  private errors = new Map<SetupActionId, string>();
  private restartAfter = 0;          // ms: momento dell'ultima configurazione che richiede un riavvio
  private openSeq = 0;
  private lastDefault: string | null = null;
  private apoDevices = new Set<string>();
  private key = '';

  constructor(private readonly provider: SetupProvider | undefined, private readonly file: string) {
    super();
  }

  async start(): Promise<void> {
    try {
      const j = JSON.parse(await readFile(this.file, 'utf8')) as { restartAfter?: unknown };
      if (typeof j.restartAfter === 'number') this.restartAfter = j.restartAfter;
    } catch { /* primo avvio */ }
    this.provider?.onSys(s => this.onSys(s));
  }

  private bootTime(): number { return Date.now() - os.uptime() * 1000; }
  private get restartNeeded(): boolean { return this.restartAfter > this.bootTime(); }

  private async markRestart(): Promise<void> {
    this.restartAfter = Date.now();
    try { await writeFile(this.file, JSON.stringify({ restartAfter: this.restartAfter }), 'utf8'); } catch { /* non grave */ }
  }

  private onSys(s: SysInfo): void {
    const first = this.sys === null;
    const def = s.outputs.find(o => o.default) ?? null;
    // Equalizer APO appena attivato su un'uscita (dalla sua finestra): Windows lo carica dopo il riavvio
    const nowApo = new Set(s.outputs.filter(o => o.apo).map(o => o.id));
    if (!first && [...nowApo].some(id => !this.apoDevices.has(id))) void this.markRestart();
    this.apoDevices = nowApo;
    this.sys = s;

    // si apre la configurazione: al primo controllo se manca qualcosa, e quando passi a un'uscita senza EQ
    if (first && !this.state.ready) this.openSeq++;
    else if (!first && def && def.id !== this.lastDefault && s.apo.installed && !def.apo) this.openSeq++;
    this.lastDefault = def?.id ?? null;

    const k = JSON.stringify(this.state);
    if (k !== this.key) { this.key = k; this.emit('change'); }
  }

  // l'interfaccia chiede di mostrare la configurazione (es. EQ per app senza VB-CABLE)
  requestOpen(): void { this.openSeq++; this.emit('change'); }

  get hasCable(): boolean { return this.sys?.cable ?? false; }

  // l'uscita stereo di VB-CABLE ("CABLE Input"), da usare come parcheggio per l'EQ per app
  get cableId(): string | null {
    const outs = this.sys?.outputs.filter(o => o.cable) ?? [];
    return (outs.find(o => /^cable input/i.test(o.name)) ?? outs[0])?.id ?? null;
  }

  get state(): SetupState {
    const supported = !!this.provider;
    const s = this.sys;
    if (!supported || !s) return { supported, checked: false, ready: true, steps: [], openSeq: this.openSeq };
    const steps: SetupStep[] = [];
    const busy = this.busy;
    const step = (x: Omit<SetupStep, 'progress' | 'optional'> & Partial<Pick<SetupStep, 'progress' | 'optional'>>) =>
      steps.push({ progress: null, optional: false, ...x });
    const err = (id: SetupActionId) => this.errors.get(id);

    // 1) Equalizer APO
    if (busy?.id === 'install-apo') {
      step({
        id: 'apo', state: 'busy', title: 'Equalizer APO', action: null, progress: busy.progress,
        detail: busy.progress !== null ? `Download in corso… ${busy.progress}%`
          : s.apo.selector ? 'Installato. Ora scegli l\'uscita nella finestra di Equalizer APO (passo qui sotto).'
          : 'Installazione in corso… se Windows chiede il permesso, premi Sì.',
      });
    } else if (!s.apo.installed) {
      step({
        id: 'apo', state: err('install-apo') ? 'error' : 'todo', title: 'Equalizer APO',
        detail: err('install-apo') ?? 'Il motore gratuito e open source che applica l\'EQ a tutto l\'audio di Windows. Lo scarico e lo installo io.',
        action: { id: 'install-apo', label: err('install-apo') ? 'Riprova' : 'Installa' },
      });
    } else if (!s.apo.linked) {
      step({
        id: 'apo', state: err('link') ? 'error' : 'todo', title: 'Equalizer APO',
        detail: err('link') ?? `Installato (versione ${short(s.apo.version)}), manca solo il collegamento a MinimalEQ.`,
        action: { id: 'link', label: 'Collega' },
      });
    } else {
      step({ id: 'apo', state: 'done', title: 'Equalizer APO', detail: `Installato e collegato · versione ${short(s.apo.version)}`, action: null });
    }

    // 2) Equalizer APO attivo sull'uscita che usi
    const def = s.outputs.find(o => o.default);
    if (!def) {
      step({ id: 'device', state: 'error', title: 'Uscita audio', detail: 'Nessuna uscita audio attiva: collega cuffie, casse o DAC.', action: null });
    } else if (!s.apo.installed) {
      step({ id: 'device', state: 'waiting', title: `EQ su «${def.name}»`, detail: 'Dopo l\'installazione scegli su quale uscita usare l\'EQ.', action: null });
    } else if (def.apo) {
      step({ id: 'device', state: 'done', title: `EQ su «${def.name}»`, detail: 'Equalizer APO è attivo sull\'uscita che stai usando.', action: null });
    } else if (s.apo.selector) {
      step({
        id: 'device', state: 'busy', title: `EQ su «${def.name}»`, action: null,
        detail: `Nella finestra di Equalizer APO spunta «${def.name}», poi premi OK.`,
      });
    } else {
      step({
        id: 'device', state: err('select-device') ? 'error' : 'todo', title: `EQ su «${def.name}»`,
        detail: err('select-device') ?? 'Equalizer APO non è ancora attivo su questa uscita: si apre la sua finestra, spunti l\'uscita e premi OK.',
        action: { id: 'select-device', label: 'Attiva' },
      });
    }

    // 3) riavvio, solo se serve
    if (this.restartNeeded) {
      step({
        id: 'restart', state: 'todo', title: 'Riavvia il PC',
        detail: 'Windows attiva Equalizer APO sulla nuova uscita dopo il riavvio.',
        action: { id: 'restart', label: 'Riavvia ora' },
      });
    }

    // 4) VB-CABLE (facoltativo: solo per l'EQ per app)
    if (busy?.id === 'install-cable') {
      step({
        id: 'cable', state: 'busy', optional: true, title: 'VB-CABLE', action: null, progress: busy.progress,
        detail: busy.progress !== null ? `Download in corso… ${busy.progress}%` : 'Installazione in corso… premi Sì / Installa se Windows lo chiede.',
      });
    } else if (s.cable) {
      step({ id: 'cable', state: 'done', optional: true, title: 'VB-CABLE', detail: 'Installato · usato per l\'EQ diverso per ogni app.', action: null });
    } else {
      step({
        id: 'cable', state: err('install-cable') ? 'error' : 'todo', optional: true, title: 'VB-CABLE',
        detail: err('install-cable') ?? 'Serve solo per avere un EQ diverso per ogni app. Lo installo io, in silenzio.',
        action: { id: 'install-cable', label: err('install-cable') ? 'Riprova' : 'Installa' },
      });
    }

    const ready = steps.filter(x => !x.optional).every(x => x.state === 'done');
    return { supported, checked: true, ready, steps, openSeq: this.openSeq };
  }

  async run(id: SetupActionId, link: () => Promise<boolean>): Promise<void> {
    const p = this.provider;
    if (!p || this.busy) return;
    this.errors.delete(id);
    this.busy = { id, progress: null };
    this.emit('change');
    const progress = (pct: number | null) => {
      if (this.busy) { this.busy = { id, progress: pct }; this.emit('change'); }
    };
    let r: SetupResult = 'ok';
    try {
      if (id === 'install-apo') { r = await p.installApo(progress); if (r === 'ok') { await this.markRestart(); this.emit('installed'); } }
      else if (id === 'install-cable') { r = await p.installCable(progress); if (r === 'ok') this.emit('cableInstalled'); }
      else if (id === 'select-device') r = await p.openDeviceSelector();
      else if (id === 'link') r = (await link()) ? 'ok' : 'denied';
      else if (id === 'restart') await p.restartPc();
    } catch { r = 'error'; }
    if (r !== 'ok') this.errors.set(id, FAIL[r]);
    this.busy = null;
    this.emit('change');
  }
}

const short = (v: string) => v.replace(/(\.0)+$/, '') || '?';

export const setupFile = (userData: string) => path.join(userData, 'setup.json');
