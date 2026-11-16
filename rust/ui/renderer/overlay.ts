// Overlay sopra i giochi, comandato solo dai tasti rapidi (la finestra non prende mai il focus).
//
//   F8   apre/chiude il menu dell'analisi (a menu aperto l'indicatore non si vede)
//   F9   avvia l'analisi sul gioco: il menu si chiude, compare il pallino rosso che lampeggia col tempo
//   F10  ferma e crea il profilo: pallino verde fisso e il nome del profilo per qualche secondo
//   F11  annulla l'analisi avviata per errore
//
// Fuori dall'analisi l'indicatore c'è solo quando suona il profilo di un'app (non il predefinito):
// ogni volta che si attiva mostra il nome per qualche secondo, poi resta il quadratino. Il pallino
// è verde quando il profilo suona, grigio quando è spento.
import type { AnalysisMsg, AppState, HotkeyAction, MeqApi } from '../shared/api';
import { appProfile as profileForApp, DEFAULT_FREQS, family, type Band } from '../shared/model';
import { prettyExe } from './appinfo';
import { setLang, t, translatePage } from '../shared/i18n';

const meq = (window as unknown as { meq: MeqApi }).meq;
const $ = (id: string) => document.getElementById(id)!;

/** secondi utili prima di poter creare il profilo: come nella finestra principale */
const MIN_SECONDS = 180;
/** quanto resta il nome accanto al pallino */
const SHOW_MS = 3000;

type Phase = 'idle' | 'listen' | 'finishing';

let st: AppState | null = null;
let phase: Phase = 'idle';
let app = '';
let useful = 0;
/** nota breve accanto al tempo (es. "ancora 12 s") */
let recNote = '';
let recNoteTimer = 0;
/** messaggio nel menu (es. "Nessun gioco sta suonando") */
let note = '';
let noteTimer = 0;
/** l'ultimo profilo mostrato col nome: si rimostra quando cambia, o quando torna attivo */
let shownKey = '';
let collapseTimer = 0;
/** il profilo appena creato: nome e pallino verde subito, anche prima che diventi attivo */
let created = '';

const menuOpen = () => $('panel').hidden !== true;
/** nomi veri delle app (dal catalogo: "Ready Or Not" invece di "readyornotsteam-win64-shipping.exe") */
const names = new Map<string, string>();
const niceName = (exe: string): string => st?.settings.AppNames[exe] ?? names.get(exe) ?? prettyExe(exe);
async function learnName(exe: string): Promise<void> {
  if (names.has(exe)) return;
  try {
    const c = await meq.appCatalog();
    for (const a of c.apps) if (a.name) names.set(a.exe, a.name);
  } catch { /* resta il nome ripulito */ }
}
const fmt = (s: number): string => `${String(Math.floor(s / 60)).padStart(2, '0')}:${String(Math.floor(s % 60)).padStart(2, '0')}`;
const log = (msg: string) => void meq.overlayNote(msg).catch(() => {});

/**
 * Il profilo da mostrare: quello dell'app in primo piano (il gioco), se ne ha uno. Con l'EQ per app
 * il profilo del gioco suona sul suo canale mentre quello "attivo" resta il predefinito: per questo
 * conta l'app in primo piano, non `active`. Il predefinito non si mostra mai: è sempre attivo
 */
function appProfile(s: AppState): string | null {
  const fg = s.foreground;
  if (fg) {
    const p = profileForApp(s.settings, fg); // quello scelto della sua famiglia (es. PvE o PvP)
    if (p && p.Name !== s.settings.DefaultProfile) return p.Name;
  }
  return s.active !== s.settings.DefaultProfile ? s.active : null;
}

function profileOn(s: AppState, name: string): boolean {
  if (s.settings.Bypass) return false;
  const p = s.settings.Profiles.find(x => x.Name === name);
  return !p?.Off && s.backend.kind === 'ready';
}

// ---------- indicatore ----------

/** il nome per qualche secondo, poi solo il quadratino (e la lista della famiglia sparisce) */
function expand(): void {
  const ind = $('ind');
  ind.classList.remove('mini');
  clearTimeout(collapseTimer);
  collapseTimer = window.setTimeout(() => {
    created = '';
    famFor = '';
    ind.classList.add('mini');
    renderIndicator();
  }, SHOW_MS);
}

/** F7 o profilo appena creato: per qualche secondo, sotto il nome, i profili della famiglia di
 *  quest'app (se ne ha più di uno) */
let famFor = '';
function showFamily(exe: string): void {
  famFor = exe;
  expand();
  renderIndicator();
}

function renderFamily(current: string | null): void {
  const box = $('fam');
  const fam = st && famFor && current ? family(st.settings, famFor) : [];
  if (fam.length < 2 || menuOpen() || phase !== 'idle') { box.hidden = true; return; }
  box.replaceChildren(...fam.map(p => {
    const row = document.createElement('div');
    row.className = 'fam-row' + (p.Name === current ? ' on' : '');
    const d = document.createElement('span');
    d.className = 'd';
    row.append(d, document.createTextNode(p.Name));
    return row;
  }));
  box.hidden = false;
}

function renderIndicator(): void {
  renderFamily(drawIndicator());
}

/** disegna l'indicatore; restituisce il profilo mostrato col pallino verde (o null) */
function drawIndicator(): string | null {
  if (!st) return null;
  const ind = $('ind');
  const dot = $('dot');
  // a menu aperto c'è solo il menu
  if (menuOpen()) { ind.hidden = true; return null; }

  // analisi in corso: pallino rosso che lampeggia e il tempo accanto
  if (phase === 'listen' || phase === 'finishing') {
    ind.hidden = false;
    ind.classList.remove('mini');
    clearTimeout(collapseTimer);
    dot.className = 'dot rec blink';
    const tm = fmt(useful);
    $('name').textContent = phase === 'finishing' ? `${tm} · ${t('salvo…')}` : recNote ? `${tm} · ${recNote}` : tm;
    ind.title = t('Analisi di {app}', { app: niceName(app) });
    shownKey = '';
    return null;
  }

  // profilo appena creato: verde fisso e il suo nome
  if (created) {
    ind.hidden = false;
    dot.className = 'dot';
    $('name').textContent = created;
    ind.title = created;
    shownKey = `${created}|true`;
    return created;
  }

  // solo quando suona il profilo di un'app (il gioco): il predefinito è sempre attivo, vederlo
  // non direbbe niente. Chiusa l'app si torna al predefinito e l'indicatore sparisce
  const prof = st.settings.Overlay ? appProfile(st) : null;
  ind.hidden = !prof;
  if (!prof) { shownKey = ''; return null; }
  const on = profileOn(st, prof);
  dot.className = 'dot' + (on ? '' : ' off');
  $('name').textContent = prof;
  ind.title = prof;
  // ogni volta che il profilo si attiva (o si accende/spegne): di nuovo il nome
  const key = `${prof}|${on}`;
  if (key !== shownKey) {
    shownKey = key;
    expand();
  }
  return prof;
}

// ---------- menu ----------

function renderKeys(): void {
  if (!st) return;
  const k = st.settings.Keys;
  for (const [id, key] of [['kCycle', k.Cycle], ['kCompare', k.Compare], ['kStart', k.Start], ['kCreate', k.Create], ['kCancel', k.Cancel], ['kPanel', k.Panel]] as const) {
    $(id).textContent = key;
    $(id).parentElement!.classList.toggle('none', key === '');
  }
}

function renderPanel(): void {
  $('ptitle').textContent = app ? `${t('Analisi')} · ${niceName(app)}` : t('Analisi intelligente');
  $('time').textContent = fmt(useful);
  const dot = $('pdot');
  let status: string;
  if (phase === 'listen') {
    dot.className = 'dot rec blink';
    const left = Math.ceil(MIN_SECONDS - useful);
    status = left > 0 ? t('Sto ascoltando · ancora {time}', { time: fmt(left) }) : t('Sto ascoltando · puoi creare il profilo');
  } else if (phase === 'finishing') {
    dot.className = 'dot wait';
    status = t('Creo il profilo…');
  } else {
    dot.className = 'dot off';
    status = t('Pronta: avvia mentre giochi');
  }
  $('status').textContent = note || status;
}

function setMenu(open: boolean): void {
  $('panel').hidden = !open;
  if (open) { renderKeys(); renderPanel(); }
  renderIndicator();
}

function say(text: string): void {
  note = text;
  clearTimeout(noteTimer);
  noteTimer = window.setTimeout(() => { note = ''; renderPanel(); }, 3500);
  setMenu(true);
}

function recSay(text: string): void {
  recNote = text;
  clearTimeout(recNoteTimer);
  recNoteTimer = window.setTimeout(() => { recNote = ''; renderIndicator(); }, 3000);
  renderIndicator();
}

function reset(): void {
  phase = 'idle';
  app = '';
  useful = 0;
  recNote = '';
}

// ---------- azioni ----------

async function start(): Promise<void> {
  if (phase !== 'idle') return;
  try {
    app = await meq.analysisStartForeground();
    void learnName(app);
    phase = 'listen';
    useful = 0;
    note = '';
    created = '';
    setMenu(false);
  } catch (e) {
    say(typeof e === 'string' ? t(e) : t('Nessun gioco sta suonando'));
  }
}

async function create(): Promise<void> {
  if (phase === 'finishing') return;
  if (phase !== 'listen') {
    say(t('Prima avvia l\'analisi ({key})', { key: st?.settings.Keys.Start || t('tasto avvia') }));
    return;
  }
  if (useful < MIN_SECONDS) {
    recSay(t('ancora {time}', { time: fmt(Math.ceil(MIN_SECONDS - useful)) }));
    return;
  }
  phase = 'finishing';
  renderIndicator();
  if (menuOpen()) renderPanel();
  await meq.analysisFinish();
}

async function cancel(): Promise<void> {
  if (phase === 'idle') return;
  await meq.analysisStop();
  log(`analisi annullata (${app})`);
  reset();
  setMenu(false);
}

async function onResult(m: Extract<AnalysisMsg, { state: 'result' }>): Promise<void> {
  const r = m.results.smart ?? m.results.balanced;
  if (!r) {
    log('analisi finita senza risultato');
    reset();
    say(t('Audio insufficiente'));
    return;
  }
  const bands: Band[] = r.bands?.length
    ? r.bands
    : r.gains.map((g, i) => ({ Freq: DEFAULT_FREQS[i] ?? 1000, Gain: g, Q: 1.41 }));
  const exe = app;
  try {
    const name = await meq.analysisCreate(`${niceName(exe)} · ${t('analisi')}`.slice(0, 64), bands, exe);
    reset();
    // pallino verde fisso e il nome del profilo nuovo, poi il quadratino
    created = name ?? `${niceName(exe)} · ${t('analisi')}`;
    shownKey = '';
    setMenu(false);
    // se il gioco aveva già altri profili, sotto il nome la famiglia: si vede che si è aggiunto
    showFamily(exe);
  } catch (e) {
    log(`profilo non creato: ${typeof e === 'string' ? e : 'errore'}`);
    reset();
    say(t('Profilo non creato'));
  }
}

function onAnalysis(m: AnalysisMsg): void {
  // l'analisi avviata dalla finestra principale non riguarda l'overlay
  if (phase === 'idle') return;
  if (m.state === 'listen') {
    useful = m.useful;
    renderIndicator();
    if (menuOpen()) renderPanel();
  } else if (m.state === 'error') {
    log(`analisi interrotta: ${m.msg}`);
    reset();
    say(m.msg);
  } else if (m.state === 'result') {
    // F10, oppure l'ascolto si è fermato da solo ai 15 minuti: in tutti e due i casi il profilo si crea
    void onResult(m);
  }
}

function onHotkey(a: HotkeyAction): void {
  if (a === 'panel') setMenu(!menuOpen());
  else if (a === 'start') void start();
  else if (a === 'create') void create();
  else if (a === 'cancel') void cancel();
  // F7: il profilo l'ha già cambiato il nativo (arriva con lo stato): qui la famiglia sotto il nome
  else if (st?.foreground) showFamily(st.foreground);
}

// ---------- avvio ----------

meq.onState(s => { st = s; renderIndicator(); if (menuOpen()) renderKeys(); });
meq.onAnalysis(onAnalysis);
meq.onHotkey(onHotkey);
void meq.getState().then(s => { setLang(s.lang); translatePage(); st = s; renderIndicator(); void meq.overlayReady(); });
