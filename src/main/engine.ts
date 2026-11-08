// Motore di MinimalEQ: tiene le impostazioni, decide quale profilo è attivo (cambio automatico)
// e lo applica all'audio tramite il backend del sistema operativo. Nessuna dipendenza da finestre.
import { EventEmitter } from 'node:events';
import {
  isListenableApp, cloneProfile, findProfile, flatProfile, uniqueName, LIMITS,
  type Profile, type Settings,
} from '../shared/model';
import type { BackendStatus, EditPatch, PerAppState } from '../shared/api';
import { effectivePreamp } from '../shared/dsp';
import { EMPTY_SNAPSHOT, type AppSnapshot, type EngineConfig, type EngineStatus, type Platform } from './platform/types';
import type { Store } from './store';

export class Engine extends EventEmitter<{ change: []; applyError: [string] }> {
  selected: string;
  active = '';
  backendStatus: BackendStatus = { kind: 'unsupported', message: '', action: null };
  autostart = false;
  // la finestra è in primo piano: l'editor non deve saltare al profilo attivo mentre ci lavori
  windowFocused = false;

  private lastAutoTarget: string | null = null;
  private pickedProfile: string | null = null; // scelto dal menu dell'icona...
  private pickedBase: string | null = null;    // ...e profilo automatico di quel momento
  private snap: AppSnapshot = EMPTY_SNAPSHOT;
  private playingKey = '';
  private applyTimer: NodeJS.Timeout | null = null;
  private applying = Promise.resolve();
  private engineTimer: NodeJS.Timeout | null = null;
  private engineStatus: EngineStatus | null = null;
  private engineKey = '';

  constructor(readonly s: Settings, private readonly platform: Platform, private store: Store | null = null) {
    super();
    this.selected = (findProfile(s, s.ManualProfile) ?? findProfile(s, s.DefaultProfile) ?? s.Profiles[0]).Name;
  }

  attachStore(store: Store): void { this.store = store; }

  start(): void {
    this.platform.perApp?.onStatus(st => this.onEngineStatus(st));
    this.platform.monitor.start(snap => {
      this.snap = snap;
      // chi sta suonando serve all'interfaccia (spettro del profilo): si avvisa solo quando cambia
      const key = this.playing.join('|');
      if (key !== this.playingKey) { this.playingKey = key; this.changed(); }
      this.evaluate(false);
    });
    this.watchApps();
    this.evaluate(true);
    this.pushEngine();
    void this.refreshBackend();
  }

  // ---------- EQ per app ----------

  get perApp(): PerAppState {
    const st = this.engineStatus;
    return {
      supported: !!this.platform.perApp,
      devices: st?.devices ?? [],
      running: st?.running ?? false,
      latencyMs: st?.latencyMs ?? null,
      error: st?.error ?? null,
      apps: (st?.apps ?? []).map(a => ({ app: a.app, channel: a.channel })),
      skipped: st?.skipped ?? [],
      mode: st?.mode ?? 'shared',
      output: st?.output ?? '',
      format: st?.format ?? '',
      hwVolume: st?.hwVolume === true,
      fallback: st?.fallback ?? null,
      pinned: (st?.pinned ?? []).filter(a => a !== 'minimaleq.exe'),
    };
  }

  private onEngineStatus(st: EngineStatus): void {
    this.engineStatus = st;
    // si aggiorna l'interfaccia solo se cambia qualcosa di visibile (i livelli cambiano sempre: esclusi)
    const key = JSON.stringify(this.perApp);
    if (key !== this.engineKey) { this.engineKey = key; this.changed(); }
    // l'uscita di parcheggio la sceglie MinimalEQ: VB-CABLE quando c'è (l'utente non deve pensarci)
    if (this.perAppOn) {
      const cable = st.devices.find(d => !d.default && /cable input/i.test(d.name));
      if (cable && cable.id !== this.s.ParkDevice) { this.s.ParkDevice = cable.id; this.save(); this.pushEngine(); }
    }
  }

  // Ogni profilo (tranne il predefinito) con app collegate è un canale. Il suo audio passa anche da
  // Equalizer APO, che applica il profilo predefinito a tutta l'uscita: il canale applica quindi
  // il suo EQ più l'inverso di quello di APO (un filtro peaking con guadagno opposto lo annulla esattamente).
  private engineConfig(): EngineConfig {
    const s = this.s;
    const on = this.perAppOn;
    const exclusive = s.NewEngine;
    if (!on) return { on: false, park: s.ParkDevice, channels: [], exclusive, base: null };
    // un profilo spento vale come piatto: il canale annulla solo l'EQ di APO (audio originale)
    const activeP = findProfile(s, this.active);
    const base = s.Bypass || !activeP || activeP.Off ? null : activeP;
    const channels = s.Profiles
      .filter(p => p.Apps.length > 0 && p.Name !== s.DefaultProfile)
      .map(p => ({
        name: p.Name,
        apps: [...p.Apps],
        gain: s.Bypass ? 0 : Math.round(((p.Off ? 0 : effectivePreamp(p)) - (base ? effectivePreamp(base) : 0)) * 100) / 100,
        filters: s.Bypass ? [] : [
          ...(p.Off ? [] : p.Bands).filter(b => Math.abs(b.Gain) >= 0.05).map(b => [b.Freq, b.Gain, b.Q] as [number, number, number]),
          ...(base?.Bands ?? []).filter(b => Math.abs(b.Gain) >= 0.05).map(b => [b.Freq, -b.Gain, b.Q] as [number, number, number]),
        ],
      }));
    // motore nuovo: tutto passa dal motore, che applica anche il profilo di base (prima delle uscite)
    const baseCfg = base && !s.Bypass ? {
      gain: Math.round(effectivePreamp(base) * 100) / 100,
      filters: base.Bands.filter(b => Math.abs(b.Gain) >= 0.05).map(b => [b.Freq, b.Gain, b.Q] as [number, number, number]),
    } : null;
    return { on: true, park: s.ParkDevice, channels, exclusive, base: baseCfg };
  }

  // raggruppa i cambi ravvicinati (es. trascinamento): al massimo un invio ogni 50 ms
  private pushEngine(): void {
    if (!this.platform.perApp || this.engineTimer) return;
    this.engineTimer = setTimeout(() => {
      this.engineTimer = null;
      this.platform.perApp?.configure(this.engineConfig());
    }, 50);
  }

  setPerApp(on: boolean): void {
    this.s.PerApp = on && !!this.platform.perApp;
    this.lastAutoTarget = null;
    this.pickedProfile = this.pickedBase = null;
    this.evaluate(true);
    this.pushEngine();
    this.save(true);
    this.changed();
  }

  setNewEngine(on: boolean): void {
    this.s.NewEngine = on;
    this.pushEngine();
    this.save(true);
    this.changed();
  }

  setParkDevice(id: string): void {
    this.s.ParkDevice = id;
    this.pushEngine();
    this.save();
    this.changed();
  }

  async refreshBackend(): Promise<void> {
    const st = await this.platform.backend.status();
    const changed = JSON.stringify(st) !== JSON.stringify(this.backendStatus);
    this.backendStatus = st;
    if (changed) this.emit('change');
  }

  // ---------- helper ----------

  private save(now = false): void {
    if (now) { this.store?.schedule(0); } else { this.store?.schedule(); }
  }

  private changed(): void { this.emit('change'); }

  private watchApps(): void {
    this.platform.monitor.watch(this.s.Profiles.flatMap(p => p.Apps));
  }

  // EQ per app davvero in uso: l'impostazione può restare accesa da una Pro anche nella Lite
  get perAppOn(): boolean { return this.s.PerApp && !!this.platform.perApp; }

  get selectedProfile(): Profile { return findProfile(this.s, this.selected) ?? this.s.Profiles[0]; }

  get statusText(): string {
    if (this.s.Bypass) return 'EQ spento: audio originale';
    if (!this.perAppOn && findProfile(this.s, this.active)?.Off) return `Attivo ora:  ${this.active} (spento: audio originale)`;
    if (this.perAppOn) {
      const st = this.perApp;
      if (st.error) return `EQ per app: ${st.error}`;
      const apps = st.apps.map(a => `${a.channel} ← ${a.app}`);
      const out = st.mode === 'exclusive' && st.output ? `   ·   uscita: ${st.output}` : '';
      return `EQ per app${out}   ·   altre app: ${this.active}` + (apps.length ? `   ·   ${apps.join('   ·   ')}` : '');
    }
    const mode = !this.s.AutoSwitch ? 'manuale'
      : this.active === this.pickedProfile ? 'scelto a mano, poi cambio automatico' : 'cambio automatico';
    return `Attivo ora:  ${this.active}   ·   ${mode}`;
  }

  // ---------- quale profilo è attivo ----------

  private anyAppRunning(p: Profile): boolean { return p.Apps.some(a => this.snap.running.has(a)); }

  private autoTarget(): string {
    const s = this.s;
    const exe = this.snap.foreground; // '' = desktop o MinimalEQ stesso: non è un'app da seguire
    // 1) l'app collegata in primo piano (es. un gioco); 2) un'app collegata che sta suonando (es. Spotify);
    // 3) il profilo dell'ultima app collegata usata, finché resta aperta (anche in pausa o dietro altre finestre);
    // 4) se non ce n'è una recente (es. appena attivato il cambio automatico), un'app collegata già aperta
    let match = exe ? s.Profiles.find(p => p.Apps.includes(exe)) : undefined;
    if (!match) match = s.Profiles.find(p => p.Apps.some(a => this.snap.playing.has(a)));
    if (!match) {
      const last = findProfile(s, this.lastAutoTarget);
      if (last && last.Name !== s.DefaultProfile && this.anyAppRunning(last)) match = last;
    }
    if (!match && (this.lastAutoTarget === null || this.lastAutoTarget === s.DefaultProfile))
      match = s.Profiles.find(p => p.Name !== s.DefaultProfile && this.anyAppRunning(p));
    this.lastAutoTarget = match ? match.Name : s.DefaultProfile;
    return this.lastAutoTarget;
  }

  private computeTarget(): string {
    const s = this.s;
    // con l'EQ per app, Equalizer APO tiene sempre il profilo predefinito (per le app senza profilo)
    if (s.PerApp && this.platform.perApp) return s.DefaultProfile;
    if (!s.AutoSwitch) return findProfile(s, s.ManualProfile) ? (s.ManualProfile as string) : s.DefaultProfile;
    const auto = this.autoTarget();
    // profilo scelto dal menu dell'icona: resta finché il cambio automatico non vorrebbe passare ad altro
    if (this.pickedProfile !== null) {
      if (findProfile(s, this.pickedProfile) && auto === this.pickedBase) return this.pickedProfile;
      this.pickedProfile = this.pickedBase = null;
    }
    return auto;
  }

  evaluate(force: boolean): void {
    const target = findProfile(this.s, this.computeTarget()) ?? this.s.Profiles[0];
    const changed = target.Name.toLowerCase() !== this.active.toLowerCase();
    if (force || changed) {
      this.active = target.Name;
      this.applyNow();
    }
    // col cambio automatico l'editor segue il profilo attivo, se non ci stai lavorando
    if (changed && this.s.AutoSwitch && !this.windowFocused) this.selected = this.active;
    if (force || changed) this.changed();
  }

  // ---------- applicazione all'audio ----------

  private applyNow(): void {
    this.pushEngine();
    if (this.applyTimer) { clearTimeout(this.applyTimer); this.applyTimer = null; }
    const p = findProfile(this.s, this.active);
    if (!p) return;
    // una scrittura alla volta, nell'ordine: l'ultima vince sempre
    const snapshot: Profile = { ...p, Bands: p.Bands.map(b => ({ ...b })) };
    const bypass = this.s.Bypass || p.Off === true;
    this.applying = this.applying
      .then(() => this.platform.backend.apply(snapshot, bypass))
      .catch((e: unknown) => { this.emit('applyError', e instanceof Error ? e.message : String(e)); });
  }

  // durante il trascinamento: al massimo un'applicazione ogni 60 ms
  private applySoon(): void {
    if (this.applyTimer) return;
    this.applyTimer = setTimeout(() => { this.applyTimer = null; this.applyNow(); }, 60);
  }

  // ---------- azioni ----------

  select(name: string): void {
    const p = findProfile(this.s, name);
    if (!p) return;
    this.selected = p.Name;
    if (!this.s.AutoSwitch && this.s.ManualProfile !== p.Name) {
      this.s.ManualProfile = p.Name;
      this.evaluate(true);
      this.save();
    }
    this.changed();
  }

  // scelta dal menu dell'icona nell'area di notifica
  pickFromTray(name: string): void {
    const p = findProfile(this.s, name);
    if (!p) return;
    if (this.s.AutoSwitch) {
      // il cambio automatico resta acceso: la scelta vale fino al prossimo cambio automatico
      this.pickedBase = this.autoTarget();
      this.pickedProfile = p.Name === this.pickedBase ? null : p.Name;
    } else {
      this.s.ManualProfile = p.Name;
      this.save();
    }
    this.selected = p.Name;
    this.evaluate(true);
  }

  create(): string {
    const p = flatProfile(uniqueName(this.s, 'Nuovo profilo'));
    this.s.Profiles.push(p);
    this.select(p.Name);
    this.save();
    return p.Name;
  }

  duplicate(name: string): void {
    const p = findProfile(this.s, name);
    if (!p) return;
    const copy = cloneProfile(p, uniqueName(this.s, `${p.Name} copia`.slice(0, 64)));
    this.s.Profiles.splice(this.s.Profiles.indexOf(p) + 1, 0, copy);
    this.select(copy.Name);
    this.save();
  }

  // Profilo da un file .meq: nome libero (con " 2" se c'è già), mai sovrascritto niente. Le app già
  // collegate a un altro profilo restano dove sono (restituite in skipped).
  importProfile(p: Profile): { name: string; skipped: string[] } | null {
    if (this.s.Profiles.length >= LIMITS.maxProfiles) return null;
    const used = new Set(this.s.Profiles.flatMap(x => x.Apps));
    const apps = p.Apps.filter(a => !used.has(a));
    const skipped = p.Apps.filter(a => used.has(a));
    const np: Profile = { ...cloneProfile(p, uniqueName(this.s, p.Name)), Apps: apps };
    this.s.Profiles.push(np);
    if (apps.length > 0) { this.pushEngine(); this.lastAutoTarget = null; this.watchApps(); this.evaluate(false); }
    this.select(np.Name);
    this.save();
    return { name: np.Name, skipped };
  }

  // 'exists' = c'è già un profilo con quel nome
  rename(from: string, to: string): 'ok' | 'same' | 'exists' {
    const p = findProfile(this.s, from);
    if (!p || to === p.Name) return 'same';
    const other = findProfile(this.s, to);
    if (other && other !== p) return 'exists';
    const old = p.Name;
    p.Name = to;
    const orig = this.saved.get(old);
    if (orig) { this.saved.delete(old); orig.Name = to; this.saved.set(to, orig); }
    const s = this.s;
    if (s.DefaultProfile === old) s.DefaultProfile = to;
    if (s.ManualProfile === old) s.ManualProfile = to;
    if (this.lastAutoTarget === old) this.lastAutoTarget = to;
    if (this.pickedProfile === old) this.pickedProfile = to;
    if (this.pickedBase === old) this.pickedBase = to;
    if (this.selected === old) this.selected = to;
    if (this.active === old) { this.active = to; this.applyNow(); }
    this.pushEngine();
    this.save();
    this.changed();
    return 'ok';
  }

  // Il profilo predefinito non si elimina: vale per tutto l'audio senza un profilo dedicato e, se al suo
  // posto finisse un profilo collegato a un'app (es. Spotify), il suo EQ andrebbe ovunque e l'app
  // uscirebbe dall'EQ per app. Per eliminarlo, prima se ne imposta un altro come predefinito.
  canRemove(name: string): boolean {
    const p = findProfile(this.s, name);
    return !!p && p.Name !== this.s.DefaultProfile && this.s.Profiles.length > 1;
  }

  remove(name: string): void {
    const p = findProfile(this.s, name);
    if (!p || !this.canRemove(p.Name)) return;
    const s = this.s;
    const wasSelected = p.Name === this.selected;
    s.Profiles.splice(s.Profiles.indexOf(p), 1);
    this.saved.delete(p.Name);
    if (!findProfile(s, s.ManualProfile)) s.ManualProfile = s.DefaultProfile;
    this.lastAutoTarget = null;
    if (wasSelected) this.selected = s.DefaultProfile;
    this.watchApps();
    this.pushEngine();
    this.evaluate(true);
    this.save();
  }

  setDefault(name: string): void {
    const p = findProfile(this.s, name);
    if (!p) return;
    this.s.DefaultProfile = p.Name;
    this.pushEngine();
    this.evaluate(false);
    this.save();
    this.changed();
  }

  // ---------- modifiche, salvataggio e ripristino ----------

  // Le modifiche all'EQ si sentono subito ma restano "in prova" finché non premi Salva:
  // qui c'è la copia salvata di ogni profilo modificato (chiave = nome del profilo).
  private saved = new Map<string, Profile>();

  get dirty(): string[] { return [...this.saved.keys()]; }

  // quello che finisce su disco: i profili in prova vengono scritti nella versione salvata
  persistable(): Settings {
    if (this.saved.size === 0) return this.s;
    // dalla copia salvata solo l'EQ: app collegate e ON/OFF restano quelli di adesso
    return { ...this.s, Profiles: this.s.Profiles.map(p => {
      const o = this.saved.get(p.Name);
      return o ? { ...p, Preamp: o.Preamp, AutoPreamp: o.AutoPreamp, Bands: o.Bands } : p;
    }) };
  }

  private sameEq(a: Profile, b: Profile): boolean {
    return a.AutoPreamp === b.AutoPreamp && a.Preamp === b.Preamp && JSON.stringify(a.Bands) === JSON.stringify(b.Bands);
  }

  edit(name: string, patch: EditPatch, final: boolean): void {
    const p = findProfile(this.s, name);
    if (!p) return;
    const wasDirty = this.saved.has(p.Name);
    if (!wasDirty) this.saved.set(p.Name, cloneProfile(p, p.Name));
    if (patch.bands) p.Bands = patch.bands;
    if (patch.autoPreamp !== undefined) p.AutoPreamp = patch.autoPreamp;
    if (patch.preamp !== undefined) p.Preamp = patch.preamp;
    // tornato esattamente com'era salvato: non c'è più niente da salvare
    if (this.sameEq(p, this.saved.get(p.Name)!)) this.saved.delete(p.Name);
    this.pushEngine();
    if (p.Name === this.active) { if (final) this.applyNow(); else this.applySoon(); }
    if (final || wasDirty !== this.saved.has(p.Name)) this.changed();
  }

  saveProfile(name: string): void {
    const p = findProfile(this.s, name);
    if (!p || !this.saved.delete(p.Name)) return;
    this.save(true);
    this.changed();
  }

  revertProfile(name: string): void {
    const p = findProfile(this.s, name);
    const orig = p && this.saved.get(p.Name);
    if (!p || !orig) return;
    p.Bands = orig.Bands.map(b => ({ ...b }));
    p.Preamp = orig.Preamp;
    p.AutoPreamp = orig.AutoPreamp;
    this.saved.delete(p.Name);
    this.pushEngine();
    if (p.Name === this.active) this.applyNow();
    this.changed();
  }

  // app che stanno suonando adesso (per l'analisi intelligente): esclusi MinimalEQ e le app di chiamata
  // tutte le app che stanno suonando adesso (nomi dei file, in ordine)
  get playing(): string[] { return [...this.snap.playing].sort(); }

  get playingApps(): string[] {
    return this.playing.filter(isListenableApp);
  }

  // Profilo proposto dall'analisi: nuovo, già salvato, collegato all'app ascoltata e mostrato nell'editor
  createFromAnalysis(name: string, bands: Profile['Bands'], exe: string): string {
    const p = flatProfile(uniqueName(this.s, name));
    p.Bands = bands.map(b => ({ ...b }));
    this.s.Profiles.push(p);
    this.addApp(p.Name, exe);
    this.select(p.Name);
    this.save(true);
    return p.Name;
  }

  // Collega un'app a un profilo; restituisce il profilo da cui è stata spostata (se c'era)
  addApp(name: string, exe: string): string | null {
    const p = findProfile(this.s, name);
    if (!p) return null;
    let movedFrom: string | null = null;
    for (const other of this.s.Profiles) {
      if (other === p) continue;
      const i = other.Apps.indexOf(exe);
      if (i >= 0) { other.Apps.splice(i, 1); movedFrom = other.Name; }
    }
    if (!p.Apps.includes(exe)) p.Apps.push(exe);
    this.afterAppsChanged();
    return movedFrom;
  }

  removeApp(name: string, exe: string): void {
    const p = findProfile(this.s, name);
    if (!p) return;
    p.Apps = p.Apps.filter(a => a !== exe);
    this.afterAppsChanged();
  }

  private afterAppsChanged(): void {
    this.pushEngine();
    this.lastAutoTarget = null;
    this.watchApps();
    this.evaluate(false);
    this.save();
    this.changed();
  }

  setAutoSwitch(on: boolean): void {
    this.s.AutoSwitch = on;
    if (!on) this.s.ManualProfile = this.selectedProfile.Name ?? this.active;
    this.lastAutoTarget = null;
    this.pickedProfile = this.pickedBase = null;
    this.evaluate(true);
    if (on) this.selected = this.active; // mostra subito il profilo trovato
    this.save(true);
    this.changed();
  }

  // ON/OFF di un solo profilo (gli altri non cambiano); si salva subito
  setProfileOn(name: string, on: boolean): void {
    const p = findProfile(this.s, name);
    if (!p || !p.Off === on) return;
    if (on) delete p.Off; else p.Off = true;
    this.applyNow();
    this.save(true);
    this.changed();
  }

  setBypass(on: boolean): void {
    this.s.Bypass = on;
    this.evaluate(true);
    this.save(true);
  }

  setSpectrum(on: boolean): void {
    this.s.Spectrum = on;
    this.save();
    this.changed();
  }

  setLook(light: boolean, oled: boolean, wave: string): void {
    this.s.Light = light;
    this.s.Oled = oled;
    this.s.Wave = wave;
    this.save();
    this.changed();
  }

  async dispose(): Promise<void> {
    if (this.engineTimer) { clearTimeout(this.engineTimer); this.engineTimer = null; }
    // l'helper riporta le app spostate all'uscita normale prima di chiudersi (va atteso)
    const monitorDone = this.platform.monitor.dispose();
    // le modifiche in prova non salvate tornano alla versione salvata
    if (this.saved.has(this.active)) this.revertProfile(this.active);
    if (this.applyTimer) { clearTimeout(this.applyTimer); this.applyTimer = null; }
    await this.applying;
    // poi il backend lascia l'audio senza filtri (Equalizer APO) finché MinimalEQ non riparte
    await Promise.allSettled([monitorDone, this.platform.backend.dispose()]);
  }
}
