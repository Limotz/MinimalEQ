// Interfacce che ogni sistema operativo implementa. Il resto dell'app (motore, interfaccia,
// profili) è identico ovunque: per supportare un nuovo sistema basta una nuova cartella qui.
import type { Profile } from '../../shared/model';
import type { AnalysisMsg, AppCatalog, BackendStatus } from '../../shared/api';

// Motore audio: applica il profilo attivo all'audio di sistema
export interface AudioBackend {
  status(): Promise<BackendStatus>;
  apply(p: Profile, bypass: boolean): Promise<void>;
  // collegamento iniziale (es. Equalizer APO); restituisce true se riuscito
  link(): Promise<boolean>;
  readonly downloadUrl: string | null;
  dispose(): Promise<void>;
}

// Istantanea delle app: cosa è in primo piano, cosa suona, quali app collegate sono aperte
export interface AppSnapshot {
  // null = nessuna finestra; '' = desktop/interfaccia di sistema o MinimalEQ stesso (da ignorare)
  foreground: string | null;
  playing: ReadonlySet<string>;
  running: ReadonlySet<string>;
}

export interface AppMonitor {
  // onSnapshot viene chiamato circa una volta al secondo
  start(onSnapshot: (s: AppSnapshot) => void): void;
  // le app collegate ai profili: solo per queste serve sapere se sono aperte
  watch(apps: readonly string[]): void;
  dispose(): void | Promise<void>;
}

export interface Autostart {
  get(): Promise<boolean>;
  set(on: boolean): Promise<void>;
}

// Motore "EQ per app": ogni canale ha le sue app, i suoi filtri e il suo guadagno
export interface EngineChannel {
  name: string;
  apps: string[];
  gain: number;                               // dB
  filters: Array<[number, number, number]>;   // [frequenza, guadagno dB, Q]
}

export interface EngineConfig {
  on: boolean;
  park: string | null;
  channels: EngineChannel[];
  // motore nuovo: il profilo di base lo applica il motore (in esclusiva Equalizer APO non agisce)
  exclusive: boolean;
  base: { gain: number; filters: Array<[number, number, number]> } | null;
}

export interface EngineStatus {
  devices: Array<{ id: string; name: string; default: boolean }>;
  running: boolean;
  latencyMs: number | null;
  error: string | null;
  apps: Array<{ app: string; channel: string; level: number }>;
  // app collegate che l'EQ per app lascia stare: 'call' = app di chiamate, 'mic' = usa il microfono,
  // 'split' = suona anche fuori dal parcheggio (si sentirebbe doppia)
  skipped: Array<{ app: string; why: SkipReason }>;
  mode: 'shared' | 'exclusive';
  output: string;
  format: string;
  hwVolume: boolean;
  fallback: string | null;
  pinned: string[];
}

export type SkipReason = 'call' | 'mic' | 'split';

export interface PerAppEngine {
  configure(cfg: EngineConfig): void;
  onStatus(cb: (s: EngineStatus) => void): void;
}

// Cosa c'è sul PC (Windows): Equalizer APO, su quali uscite è attivo, VB-CABLE
export interface SysInfo {
  apo: { installed: boolean; version: string; linked: boolean; selector: boolean };
  outputs: Array<{ id: string; name: string; default: boolean; apo: boolean; cable: boolean }>;
  cable: boolean;
}

// esito di un'installazione: 'denied' = permessi negati, 'verify' = file non autentico
export type SetupResult = 'ok' | 'denied' | 'verify' | 'network' | 'timeout' | 'error';

export interface SetupProvider {
  onSys(cb: (s: SysInfo) => void): void;
  // il programma di supporto non parte (manca o viene bloccato): niente di tutto questo può funzionare
  onFail(cb: (reason: string) => void): void;
  installApo(progress: (pct: number | null) => void): Promise<SetupResult>;
  installCable(progress: (pct: number | null) => void): Promise<SetupResult>;
  // tutto quello che manca in una sola volta, con una sola richiesta di permessi (primo avvio).
  // 'cable' può fallire da solo: l'EQ su tutto l'audio funziona comunque.
  installAll(need: { apo: boolean; cable: boolean }, progress: (pct: number | null) => void):
    Promise<{ apo: SetupResult; cable: SetupResult }>;
  openDeviceSelector(): Promise<SetupResult>;
  restartPc(): Promise<void>;
}

// Spettro: livelli 0-255 (= -96..0 dB) su 96 bande logaritmiche 20 Hz - 20 kHz, ~30 volte al secondo
export interface SpectrumSource {
  setActive(on: boolean): void;   // acceso solo quando la finestra è visibile
  // motore nuovo: mostra solo le app di questo profilo (canale), null = tutto l'audio
  setChannel?(name: string | null): void;
  onData(cb: (levels: Uint8Array) => void): void;
}

// Analisi intelligente: ascolta una sola app e propone un profilo (per ora Windows)
export interface AnalysisSource {
  start(exe: string): void;
  finish(): void;   // ferma l'ascolto e calcola
  stop(): void;     // annulla
  onData(cb: (m: AnalysisMsg) => void): void;
}

// Catalogo delle app installate per il selettore (nome leggibile + icona)
export interface AppCatalogSource {
  list(): Promise<AppCatalog>;
}

export interface Platform {
  analysis?: AnalysisSource;
  catalog?: AppCatalogSource;  // selettore app con icone (per ora Windows)
  backend: AudioBackend;
  monitor: AppMonitor;
  perApp?: PerAppEngine;  // solo dove è disponibile (per ora Windows)
  setup?: SetupProvider;  // configurazione guidata (per ora Windows)
  spectrum?: SpectrumSource; // spettro audio dal vivo (per ora Windows)
  autostart: Autostart;
  // filtri per la finestra "Aggiungi app"
  appFilters: Electron.FileFilter[];
  appHint: string;
}

export const EMPTY_SNAPSHOT: AppSnapshot = { foreground: null, playing: new Set(), running: new Set() };
