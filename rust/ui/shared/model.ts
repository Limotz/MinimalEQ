// Dati di MinimalEQ. I tipi nascono in Rust (meq-core/src/model.rs, chiavi in PascalCase come in
// settings.json) e arrivano generati da ts-rs in ./gen; qui restano costanti e funzioni d'aiuto.

export type { Band } from './gen/Band';
export type { FilterKind } from './gen/FilterKind';
export type { HotKeys } from './gen/HotKeys';
export type { Profile } from './gen/Profile';
export type { Settings } from './gen/Settings';
import type { FilterKind } from './gen/FilterKind';
import type { HotKeys } from './gen/HotKeys';
import type { Profile } from './gen/Profile';
import type { Settings } from './gen/Settings';
export const FILTER_KINDS: readonly FilterKind[] = ['peak', 'lowshelf', 'highshelf', 'highpass', 'lowpass', 'notch'];

// campana e mensole hanno un guadagno; passa-alto, passa-basso e notch no
export function hasGain(kind: FilterKind | undefined): boolean {
  return kind === undefined || kind === 'peak' || kind === 'lowshelf' || kind === 'highshelf';
}

/** tasti rapidi nel formato di Tauri ("F9", "Ctrl+Shift+A"); vuoto = nessun tasto */
export const DEFAULT_KEYS: HotKeys = { Panel: 'F8', Start: 'F9', Create: 'F10', Cancel: 'F11', Cycle: 'F7', Compare: 'F6' };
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

type Rgb = readonly number[];

const hex = (c: Rgb) => '#' + c.map(v => Math.round(v).toString(16).padStart(2, '0')).join('');

/** luminanza relativa di un colore sRGB (WCAG): 0 = nero, 1 = bianco */
function luminance([r, g, b]: Rgb): number {
  const lin = (c: number) => { c /= 255; return c <= 0.03928 ? c / 12.92 : ((c + 0.055) / 1.055) ** 2.4; };
  return 0.2126 * lin(r) + 0.7152 * lin(g) + 0.0722 * lin(b);
}

/** I colori CSS di un colore delle onde: le onde del grafico (`wave`) e i pulsanti pieni
 *  (`fill`) con il loro testo (`onFill`), che deve leggersi con contrasto ≥ 4,5 (WCAG AA).
 *  Sui colori chiari (Arancione, Ciano, Verde, Giallo) testo scuro; sugli altri testo bianco
 *  su una tinta più profonda del 20%. Con tutti gli 8 colori il contrasto sta tra 5,2 e 9,8. */
export function waveColors(rgb: Rgb): { wave: string; fill: string; onFill: string } {
  const light = luminance(rgb) > 0.3;
  return {
    wave: hex(rgb),
    fill: hex(light ? rgb : rgb.map(v => v * 0.8)),
    onFill: light ? '#121214' : '#ffffff',
  };
}

export type { ThemeName } from './gen/ThemeName';
import type { ThemeName } from './gen/ThemeName';

export function themeOf(s: Pick<Settings, 'Light' | 'Oled'>): ThemeName {
  return s.Oled ? 'oled' : s.Light ? 'light' : 'dark';
}

export function waveOf(s: Pick<Settings, 'Wave'>): string {
  return WAVES.some(w => w.name === s.Wave) ? (s.Wave as string) : WAVES[0].name;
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
