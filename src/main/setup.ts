// Configurazione guidata: trasforma quello che l'helper vede sul PC (Equalizer APO, uscite,
// VB-CABLE) in una lista di passi chiari, ed esegue le azioni (download, installazione, riavvio).
// L'utente non deve cercare nulla sul web né configurare a mano.
import { EventEmitter } from 'node:events';
import { readFile, writeFile } from 'node:fs/promises';
import os from 'node:os';
import path from 'node:path';
import type { SetupActionId, SetupState, SetupStep } from '../shared/api';
import { IS_PRO } from '../shared/edition';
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
  private apoSeen = new Map<string, boolean>(); // uscite viste da quando è aperta: id -> EQ attivo
  private key = '';
  private failure: string | null = null;   // il programma di supporto non risponde
  // prima configurazione automatica: 'idle' = da fare, 'running' = in corso, 'done' = già tentata
  private auto: 'idle' | 'running' | 'done' = 'idle';
  private linker: (() => Promise<boolean>) | null = null;
  // Motore nuovo (EQ per app in esclusiva): l'uscita predefinita di Windows è VB-CABLE e quella che
  // senti è un'altra. Restituisce il suo nome, '' se non si sa ancora, null se il motore nuovo è spento.
  private realOutput: (() => string | null) | null = null;

  setRealOutput(fn: () => string | null): void { this.realOutput = fn; }

  // uscita che stai usando davvero; skip = motore nuovo appena partito, non si sa ancora quale
  private usedOutput(s: SysInfo): { def: SysInfo['outputs'][number] | null; skip: boolean } {
    const def = s.outputs.find(o => o.default) ?? null;
    const real = this.realOutput?.() ?? null;
    if (!def?.cable || real === null) return { def, skip: false };
    const out = s.outputs.find(o => o.name === real) ?? null;
    return { def: out, skip: out === null };
  }

  constructor(private readonly provider: SetupProvider | undefined, private readonly file: string) {
    super();
  }

  async start(link: () => Promise<boolean>): Promise<void> {
    this.linker = link;
    try {
      const j = JSON.parse(await readFile(this.file, 'utf8')) as { restartAfter?: unknown; autoDone?: unknown };
      if (typeof j.restartAfter === 'number') this.restartAfter = j.restartAfter;
      if (j.autoDone === true) this.auto = 'done';
    } catch { /* primo avvio */ }
    this.provider?.onSys(s => this.onSys(s));
    this.provider?.onFail(reason => {
      if (this.failure === reason) return;
      this.failure = reason;
      this.key = '';
      this.emit('change');
    });
  }

  private bootTime(): number { return Date.now() - os.uptime() * 1000; }
  private get restartNeeded(): boolean { return this.restartAfter > this.bootTime(); }

  private async save(): Promise<void> {
    try {
      await writeFile(this.file, JSON.stringify({ restartAfter: this.restartAfter, autoDone: this.auto === 'done' }), 'utf8');
    } catch { /* non grave */ }
  }

  private async markRestart(): Promise<void> {
    this.restartAfter = Date.now();
    await this.save();
  }

  // ---------- prima configurazione automatica ----------

  // Al primo avvio MinimalEQ installa da solo quello che manca: una sola richiesta di permessi,
  // nessun pulsante da premere. Si tenta UNA volta sola nella vita dell'installazione: se va male
  // (permessi negati, rete, antivirus) restano i passi manuali con il loro "Riprova".
  private maybeAuto(): void {
    const s = this.sys;
    if (this.auto !== 'idle' || !s || this.busy || !this.provider) return;
    const needInstall = !s.apo.installed || (IS_PRO && !s.cable); // VB-CABLE serve solo alla Pro
    const needLink = s.apo.installed && !s.apo.linked;
    if (!needInstall && !needLink) { this.auto = 'done'; void this.save(); return; }
    this.auto = 'running';
    void (async () => {
      // la finestra si apre: l'utente vede cosa sta succedendo mentre succede
      this.requestOpen();
      if (needInstall) await this.run('install-all');
      else if (needLink) await this.run('link');
      this.auto = 'done';
      await this.save();
      this.emit('change');
    })();
  }

  private onSys(s: SysInfo): void {
    const first = this.sys === null;
    this.failure = null;   // l'helper risponde: l'eventuale errore precedente non vale più
    const { def, skip } = this.usedOutput(s);
    // Equalizer APO appena attivato su un'uscita (dalla sua finestra): Windows lo carica dopo il riavvio
    // Solo un'uscita già vista SENZA EQ che ora lo ha: un DAC ricollegato o cuffie riconnesse
    // ricompaiono con l'EQ già attivo, e non serve riavviare.
    if (!first && s.outputs.some(o => o.apo && this.apoSeen.get(o.id) === false)) void this.markRestart();
    for (const o of s.outputs) this.apoSeen.set(o.id, o.apo);
    this.sys = s;

    // si apre la configurazione: al primo controllo se manca qualcosa, e quando passi a un'uscita senza EQ
    if (first && !this.state.ready) this.openSeq++;
    else if (!first && !skip && def && def.id !== this.lastDefault && s.apo.installed && !def.apo) this.openSeq++;
    if (!skip) this.lastDefault = def?.id ?? null;

    const k = JSON.stringify(this.state);
    if (k !== this.key) { this.key = k; this.emit('change'); }
    this.maybeAuto();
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
    if (!supported) return { supported, checked: false, ready: true, steps: [], openSeq: this.openSeq };
    // Nessun controllo ancora arrivato: NON si può dire che tutto è pronto (prima si diceva, e la
    // configurazione guidata si apriva vuota con scritto "l'EQ è attivo su tutto l'audio").
    if (!s) {
      return {
        supported, checked: false, ready: false, openSeq: this.openSeq,
        steps: [{
          id: 'apo', state: this.failure ? 'error' : 'busy', title: 'Controllo del sistema',
          detail: this.failure ?? 'Sto leggendo la configurazione audio di Windows…',
          progress: null, optional: false, action: null,
        }],
      };
    }
    const steps: SetupStep[] = [];
    const busy = this.busy;
    const step = (x: Omit<SetupStep, 'progress' | 'optional'> & Partial<Pick<SetupStep, 'progress' | 'optional'>>) =>
      steps.push({ progress: null, optional: false, ...x });
    const err = (id: SetupActionId) => this.errors.get(id);

    // 0) configurazione automatica in corso: un passo solo, niente pulsanti da premere
    if (busy?.id === 'install-all') {
      step({
        id: 'apo', state: 'busy', title: 'Configurazione automatica', action: null, progress: busy.progress,
        detail: busy.progress !== null
          ? `Scarico Equalizer APO${IS_PRO ? ' e VB-CABLE' : ''}… ${busy.progress}%`
          : 'Installazione in corso. Se Windows chiede il permesso premi Sì; alla fine Equalizer APO '
            + 'apre la scelta delle uscite: spunta quella che usi e premi OK.',
      });
      return { supported, checked: true, ready: false, steps, openSeq: this.openSeq };
    }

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

    // 2) Equalizer APO attivo sull'uscita che usi (con il motore nuovo: quella dove suona MinimalEQ)
    const { def, skip } = this.usedOutput(s);
    if (skip) { /* motore nuovo appena partito: l'uscita vera arriva tra un attimo */ }
    else if (!def) {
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

    // 4) VB-CABLE (facoltativo: solo per l'EQ per app, quindi solo nella Pro)
    if (!IS_PRO) { /* la Lite non lo usa */ }
    else if (busy?.id === 'install-cable') {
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

  async run(id: SetupActionId): Promise<void> {
    const p = this.provider;
    if (!p || this.busy) return;
    this.errors.delete(id);
    if (id === 'install-all') { this.errors.delete('install-apo'); this.errors.delete('install-cable'); }
    this.busy = { id, progress: null };
    this.emit('change');
    const progress = (pct: number | null) => {
      if (this.busy) { this.busy = { id, progress: pct }; this.emit('change'); }
    };
    let r: SetupResult = 'ok';
    try {
      if (id === 'install-apo') { r = await p.installApo(progress); if (r === 'ok') { await this.markRestart(); this.emit('installed'); } }
      else if (id === 'install-cable' && IS_PRO) { r = await p.installCable(progress); if (r === 'ok') this.emit('cableInstalled'); }
      else if (id === 'install-all') {
        const need = { apo: !this.sys?.apo.installed, cable: IS_PRO && !this.sys?.cable };
        const res = await p.installAll(need, progress);
        if (need.apo && res.apo === 'ok') { await this.markRestart(); this.emit('installed'); }
        if (need.cable && res.cable === 'ok') this.emit('cableInstalled');
        // l'esito si registra sui singoli passi: ognuno mostra il suo errore e il suo "Riprova"
        if (need.apo && res.apo !== 'ok') this.errors.set('install-apo', FAIL[res.apo]);
        if (need.cable && res.cable !== 'ok') this.errors.set('install-cable', FAIL[res.cable]);
      }
      else if (id === 'select-device') r = await p.openDeviceSelector();
      else if (id === 'link') r = (await this.linker!()) ? 'ok' : 'denied';
      else if (id === 'restart') await p.restartPc();
    } catch { r = 'error'; }
    if (r !== 'ok') this.errors.set(id, FAIL[r]);
    this.busy = null;
    this.emit('change');
  }
}

const short = (v: string) => v.replace(/(\.0)+$/, '') || '?';

export const setupFile = (userData: string) => path.join(userData, 'setup.json');
