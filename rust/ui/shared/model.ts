// Dati di MinimalEQ. Il formato JSON è lo stesso della versione 1.x (chiavi in PascalCase),
// così il file settings.json esistente viene letto senza conversioni.

export interface Band {
  Freq: number;
  Gain: number;
  Q: number;
  // che filtro è (gemello di FilterKind in model.rs). Manca = campana, come nei file di sempre
  Type?: FilterKind;
}

export type FilterKind = 'peak' | 'lowshelf' | 'highshelf' | 'highpass' | 'lowpass' | 'notch';
export const FILTER_KINDS: readonly FilterKind[] = ['peak', 'lowshelf', 'highshelf', 'highpass', 'lowpass', 'notch'];

// campana e mensole hanno un guadagno; passa-alto, passa-basso e notch no
export function hasGain(kind: FilterKind | undefined): boolean {
  return kind === undefined || kind === 'peak' || kind === 'lowshelf' || kind === 'highshelf';
}

export interface Profile {
  Name: string;
  Preamp: number;
  AutoPreamp: boolean;
  Bands: Band[];
  Apps: string[];
  Off?: boolean;   // profilo spento (interruttore ON/OFF): le sue app sentono l'audio originale
  Preset?: boolean; // uno dei profili pronti creati al primo avvio («Profili default» nel menu)
}

export interface Settings {
  Profiles: Profile[];
  DefaultProfile: string;
  ManualProfile: string | null;
  AutoSwitch: boolean;
  Bypass: boolean;
  Light: boolean;
  Oled: boolean;
  Wave: string | null;
  ParkDevice: string | null; // uscita "di parcheggio" (es. VB-CABLE) dove vengono spostate le app
  Spectrum: boolean;         // spettro audio dal vivo dietro la curva
  // volume uguale: i profili col preamp automatico suonano tutti forte uguale (dsp.ts profilePreamp)
  EqualLoudness: boolean;
  Loudness: boolean;         // più bassi quando si ascolta piano (dsp.rs loudness_bands)
  LoudnessLevel: number;     // "di solito ascolto": dB più piano del volume pieno (0–40)
  Tips: boolean;             // consigli sull'equalizzazione (avviso sui medio-alti): accesi di serie
  Overlay: boolean;          // indicatore del profilo sopra le altre finestre (anche i giochi): acceso di serie
  Keys: HotKeys;             // tasti rapidi dell'overlay e dell'analisi
  // un'app può stare in più profili (la sua "famiglia"): qui quello scelto per ciascuna
  Chosen: Record<string, string>;
  // nomi dati a mano alle app che il catalogo non conosce (titolo della famiglia, chip, overlay)
  AppNames: Record<string, string>;
  // correzione delle cuffie importata da AutoEQ: vale sotto tutti i profili
  Headphones: { Name: string; On: boolean; Bands: Band[]; Bass?: number; Treble?: number } | null;
  // crossfeed per le cuffie: un po' dei bassi di ogni lato nell'altro orecchio, come con le casse
  Crossfeed: boolean;
  // l'uscita delle cuffie: correzione e crossfeed valgono solo lì (null = su tutte)
  HeadphonesOutput: { Id: string; Name: string } | null;
  // il profilo che suona per tutto il PC al posto del predefinito (null = il predefinito)
  BaseProfile: string | null;
}

/** tasti rapidi nel formato di Tauri ("F9", "Ctrl+Shift+A"); vuoto = nessun tasto */
export interface HotKeys { Panel: string; Start: string; Create: string; Cancel: string; Cycle: string; Compare: string; }
export const DEFAULT_KEYS: HotKeys = { Panel: 'F8', Start: 'F9', Create: 'F10', Cancel: 'F11', Cycle: 'F7', Compare: 'F6' };
const KEY_RE = /^[A-Za-z0-9+]{0,40}$/;
function sanitizeKeys(v: unknown): HotKeys {
  const o = (v && typeof v === 'object' ? v : {}) as Record<string, unknown>;
  const k = (name: keyof HotKeys) => typeof o[name] === 'string' && KEY_RE.test(o[name] as string) ? (o[name] as string) : DEFAULT_KEYS[name];
  return { Panel: k('Panel'), Start: k('Start'), Create: k('Create'), Cancel: k('Cancel'), Cycle: k('Cycle'), Compare: k('Compare') };
}

export const DEFAULT_FREQS = [31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000] as const;
export const DEFAULT_Q = 1.41;

// App di chiamata: MinimalEQ non ne cattura mai l'audio (né EQ per app né Analisi intelligente),
// altrimenti il loro microfono smette di funzionare. Stesso elenco in meq-core/src/model.rs.
export const CALL_APPS: ReadonlySet<string> = new Set([
  'discord.exe', 'discordptb.exe', 'discordcanary.exe', 'teams.exe', 'ms-teams.exe', 'zoom.exe',
  'skype.exe', 'slack.exe', 'whatsapp.exe', 'telegram.exe', 'signal.exe', 'webex.exe', 'ciscocollabhost.exe',
  'mumble.exe', 'teamspeak.exe', 'ts3client_win64.exe', 'element.exe',
]);

// App che si possono ascoltare/collegare dall'elenco "sta suonando" (Analisi intelligente e selettore):
// niente MinimalEQ stesso e niente app di chiamata
export function isListenableApp(exe: string): boolean {
  return exe !== 'minimaleq.exe' && !CALL_APPS.has(exe);
}

export const LIMITS = {
  gain: 12,        // il grafico va da -12 a +12 dB
  preampMin: -24,
  preampMax: 12,
  qMin: 0.3,
  qMax: 8,
  freqMin: 10,
  freqMax: 24000,
  maxBands: 31,
  maxProfiles: 200,
  maxName: 64,
  maxApps: 100,
  maxApp: 260,
} as const;

export const WAVES: ReadonlyArray<{ name: string; rgb: [number, number, number] }> = [
  { name: 'Arancione', rgb: [255, 106, 61] },
  { name: 'Rosso', rgb: [235, 64, 80] },
  { name: 'Rosa', rgb: [236, 72, 153] },
  { name: 'Viola', rgb: [139, 92, 246] },
  { name: 'Blu', rgb: [59, 130, 246] },
  { name: 'Ciano', rgb: [20, 184, 206] },
  { name: 'Verde', rgb: [34, 197, 94] },
  { name: 'Giallo', rgb: [234, 179, 8] },
];

export type ThemeName = 'dark' | 'light' | 'oled';

export function themeOf(s: Pick<Settings, 'Light' | 'Oled'>): ThemeName {
  return s.Oled ? 'oled' : s.Light ? 'light' : 'dark';
}

export function waveOf(s: Pick<Settings, 'Wave'>): string {
  return WAVES.some(w => w.name === s.Wave) ? (s.Wave as string) : WAVES[0].name;
}

export const DEFAULT_PROFILE_NAME = 'Predefinito';

export function flatProfile(name: string): Profile {
  return {
    Name: name,
    Preamp: 0,
    AutoPreamp: true,
    Bands: DEFAULT_FREQS.map(f => ({ Freq: f, Gain: 0, Q: DEFAULT_Q })),
    Apps: [],
  };
}

// Le app non vengono copiate: un'app appartiene a un solo profilo
export function cloneProfile(p: Profile, name: string): Profile {
  return { Name: name, Preamp: p.Preamp, AutoPreamp: p.AutoPreamp, Bands: p.Bands.map(b => ({ ...b })), Apps: [] };
}

export function findProfile(s: Settings, name: string | null | undefined): Profile | undefined {
  if (name == null) return undefined;
  const n = name.toLowerCase();
  return s.Profiles.find(p => p.Name.toLowerCase() === n);
}

export function uniqueName(s: Settings, base: string): string {
  if (!findProfile(s, base)) return base;
  for (let i = 2; ; i++) if (!findProfile(s, `${base} ${i}`)) return `${base} ${i}`;
}

// ---------- validazione ----------
// Tutto ciò che arriva da disco o dall'interfaccia passa da qui: tipi controllati e valori nei limiti.

const clamp = (v: number, lo: number, hi: number) => Math.min(hi, Math.max(lo, v));
const num = (v: unknown, fallback: number) => (typeof v === 'number' && Number.isFinite(v) ? v : fallback);

export function cleanName(v: unknown): string | null {
  if (typeof v !== 'string') return null;
  // niente caratteri di controllo: il nome finisce in file di testo e menu
  const n = v.replace(/[\u0000-\u001f\u007f]/g, '').trim().slice(0, LIMITS.maxName);
  return n.length > 0 ? n : null;
}

export function cleanApp(v: unknown): string | null {
  if (typeof v !== 'string') return null;
  const base = v.split(/[\\/]/).pop() ?? '';
  const a = base.replace(/[\u0000-\u001f\u007f"]/g, '').trim().toLowerCase().slice(0, LIMITS.maxApp);
  return a.length > 0 ? a : null;
}

export function cleanBand(v: unknown): Band | null {
  if (typeof v !== 'object' || v === null) return null;
  const b = v as Record<string, unknown>;
  const freq = num(b.Freq, NaN);
  if (!Number.isFinite(freq)) return null;
  let q = num(b.Q, DEFAULT_Q);
  if (q <= 0) q = DEFAULT_Q;
  // un tipo sconosciuto vale come campana (come in model.rs)
  const kind = FILTER_KINDS.includes(b.Type as FilterKind) ? b.Type as FilterKind : 'peak';
  const out: Band = {
    Freq: clamp(freq, LIMITS.freqMin, LIMITS.freqMax),
    Gain: hasGain(kind) ? Math.round(clamp(num(b.Gain, 0), -LIMITS.gain, LIMITS.gain) * 100) / 100 : 0,
    Q: Math.round(clamp(q, LIMITS.qMin, LIMITS.qMax) * 100) / 100,
  };
  if (kind !== 'peak') out.Type = kind;
  return out;
}

export function cleanBands(v: unknown): Band[] | null {
  if (!Array.isArray(v) || v.length === 0 || v.length > LIMITS.maxBands) return null;
  const out: Band[] = [];
  for (const x of v) {
    const b = cleanBand(x);
    if (!b) return null;
    out.push(b);
  }
  return out;
}

export function cleanPreamp(v: unknown): number | null {
  if (typeof v !== 'number' || !Number.isFinite(v)) return null;
  return Math.round(clamp(v, LIMITS.preampMin, LIMITS.preampMax) * 10) / 10;
}

// ---------- file .meq (condividere un profilo) ----------
// JSON leggibile, con la versione del formato: { "MinimalEQ": 1, "Name", "Preamp", "AutoPreamp", "Bands", "Apps" }

export const PROFILE_FILE_EXT = 'meq';
export const PROFILE_FILE_MAX = 64 * 1024; // un profilo vero pesa ~1 KB: oltre è un file sbagliato

export function profileFile(p: Profile): string {
  return JSON.stringify({
    MinimalEQ: 1,
    Name: p.Name,
    Preamp: p.Preamp,
    AutoPreamp: p.AutoPreamp,
    Bands: p.Bands.map(b => ({ Freq: b.Freq, Gain: b.Gain, Q: b.Q })),
    Apps: [...p.Apps],
  }, null, 2) + '\n';
}

// null = non è un profilo di MinimalEQ (o è rovinato). Valori fuori misura vengono riportati nei limiti.
export function parseProfileFile(text: string): Profile | null {
  let raw: unknown;
  try { raw = JSON.parse(text); } catch { return null; }
  if (typeof raw !== 'object' || raw === null) return null;
  const r = raw as Record<string, unknown>;
  if (r.MinimalEQ !== 1) return null;
  const name = cleanName(r.Name);
  const bands = cleanBands(r.Bands);
  if (!name || !bands) return null;
  const apps: string[] = [];
  if (Array.isArray(r.Apps)) {
    for (const a of r.Apps.slice(0, LIMITS.maxApps)) {
      const app = cleanApp(a);
      if (app && !apps.includes(app)) apps.push(app);
    }
  }
  return {
    Name: name,
    Preamp: cleanPreamp(r.Preamp) ?? 0,
    AutoPreamp: typeof r.AutoPreamp === 'boolean' ? r.AutoPreamp : true,
    Bands: bands,
    Apps: apps,
  };
}

export function sanitizeSettings(raw: unknown): Settings {
  const r = (typeof raw === 'object' && raw !== null ? raw : {}) as Record<string, unknown>;
  const s: Settings = {
    Profiles: [],
    DefaultProfile: '',
    ManualProfile: typeof r.ManualProfile === 'string' ? r.ManualProfile : null,
    AutoSwitch: typeof r.AutoSwitch === 'boolean' ? r.AutoSwitch : true,
    Bypass: r.Bypass === true,
    Light: r.Light === true,
    Oled: r.Oled === true,
    Wave: typeof r.Wave === 'string' ? r.Wave : null,
    // "PerApp" nei file vecchi si ignora: l'EQ per app è il senso stesso di MinimalEQ e ora è
    // sempre attivo dove il motore c'è (vedi `Engine.perAppOn`)
    ParkDevice: typeof r.ParkDevice === 'string' && r.ParkDevice.length < 300 ? r.ParkDevice : null,
    Spectrum: r.Spectrum === true, // spento di serie: lo accendi tu (MinimalEQ è pensato anche per giocare: zero lavoro inutile)
    EqualLoudness: r.EqualLoudness === true, // spento di serie: abbassa un po' tutti i profili
    Loudness: r.Loudness === true,
    LoudnessLevel: typeof r.LoudnessLevel === 'number' && Number.isFinite(r.LoudnessLevel) ? Math.min(40, Math.max(0, r.LoudnessLevel)) : 0,
    Tips: r.Tips !== false,
    Overlay: r.Overlay !== false,
    Keys: sanitizeKeys(r.Keys),
    Chosen: {},
    AppNames: {},
    Headphones: null,
    Crossfeed: r.Crossfeed === true,
    HeadphonesOutput: null,
    BaseProfile: null,
  };
  if (r.HeadphonesOutput && typeof r.HeadphonesOutput === 'object') {
    const o = r.HeadphonesOutput as Record<string, unknown>;
    if (typeof o.Id === 'string' && o.Id && o.Id.length < 300 && typeof o.Name === 'string') {
      s.HeadphonesOutput = { Id: o.Id, Name: o.Name.slice(0, 80) };
    }
  }
  const list = Array.isArray(r.Profiles) ? r.Profiles.slice(0, LIMITS.maxProfiles) : [];
  for (const item of list) {
    if (typeof item !== 'object' || item === null) continue;
    const p = item as Record<string, unknown>;
    const name = cleanName(p.Name);
    if (!name || findProfile(s, name)) continue;
    const apps: string[] = [];
    if (Array.isArray(p.Apps)) {
      for (const a of p.Apps.slice(0, LIMITS.maxApps)) {
        const app = cleanApp(a);
        // la stessa app può stare in più profili, ma una volta sola per profilo
        if (app && !apps.includes(app)) apps.push(app);
      }
    }
    s.Profiles.push({
      Name: name,
      Preamp: cleanPreamp(p.Preamp) ?? 0,
      AutoPreamp: typeof p.AutoPreamp === 'boolean' ? p.AutoPreamp : true,
      Bands: cleanBands(p.Bands) ?? flatProfile(name).Bands,
      Apps: apps,
      ...(p.Off === true ? { Off: true } : {}),
      ...(p.Preset === true ? { Preset: true } : {}),
    });
  }
  if (s.Profiles.length === 0) s.Profiles.push(flatProfile(DEFAULT_PROFILE_NAME));
  const def = findProfile(s, typeof r.DefaultProfile === 'string' ? r.DefaultProfile : null) ?? s.Profiles[0];
  // Le versioni precedenti chiamavano il profilo di base "Flat": diventa "Predefinito"
  if (def.Name.toLowerCase() === 'flat' && !findProfile(s, DEFAULT_PROFILE_NAME)) {
    if (s.ManualProfile?.toLowerCase() === 'flat') s.ManualProfile = DEFAULT_PROFILE_NAME;
    def.Name = DEFAULT_PROFILE_NAME;
  }
  s.DefaultProfile = def.Name;
  const man = findProfile(s, s.ManualProfile);
  s.ManualProfile = man ? man.Name : null;
  // il profilo scelto per ogni app: solo se esiste ed è davvero collegato a quell'app
  if (r.Chosen && typeof r.Chosen === 'object') {
    for (const [k, v] of Object.entries(r.Chosen as Record<string, unknown>)) {
      const exe = cleanApp(k);
      if (!exe || typeof v !== 'string') continue;
      const p = family(s, exe).find(x => x.Name.toLowerCase() === v.toLowerCase());
      if (p) s.Chosen[exe] = p.Name;
    }
  }
  const base = findProfile(s, typeof r.BaseProfile === 'string' ? r.BaseProfile : null);
  s.BaseProfile = base && base.Name !== s.DefaultProfile ? base.Name : null;
  if (r.Headphones && typeof r.Headphones === 'object') {
    const h = r.Headphones as Record<string, unknown>;
    const bands = Array.isArray(h.Bands) ? h.Bands.map(cleanBand).filter((b): b is Band => b !== null) : [];
    // bassi e acuti personali: ±3 dB a passi di mezzo dB (model.rs clean_tone)
    const tone = (v: unknown) => typeof v === 'number' && Number.isFinite(v) ? Math.round(Math.min(3, Math.max(-3, v)) * 2) / 2 : 0;
    if (typeof h.Name === 'string' && h.Name.trim() && bands.length) s.Headphones = { Name: h.Name.trim().slice(0, 64), On: h.On !== false, Bands: bands, Bass: tone(h.Bass), Treble: tone(h.Treble) };
  }
  if (r.AppNames && typeof r.AppNames === 'object') {
    for (const [k, v] of Object.entries(r.AppNames as Record<string, unknown>)) {
      const exe = cleanApp(k);
      const name = typeof v === 'string' ? v.trim().slice(0, 64) : '';
      if (exe && name) s.AppNames[exe] = name;
    }
  }
  return s;
}

/** i profili a cui è collegata un'app: la sua "famiglia", nell'ordine dell'elenco */
export function family(s: Settings, exe: string): Profile[] {
  return s.Profiles.filter(p => p.Apps.includes(exe));
}

/** il profilo che suona per un'app: quello scelto, se è ancora collegato, se no il primo */
export function appProfile(s: Settings, exe: string): Profile | null {
  const fam = family(s, exe);
  const chosen = s.Chosen[exe]?.toLowerCase();
  return fam.find(p => p.Name.toLowerCase() === chosen) ?? fam[0] ?? null;
}
