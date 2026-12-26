// Interfaccia di MinimalEQ. Nessun accesso a Node: parla col processo principale solo tramite window.meq.
import type { AppState, EditPatch, MeqApi, ProfileView, UpdateState } from '../shared/api';
import type { Headphones } from '../shared/gen/Headphones';
import { appProfile, DEFAULT_Q, LIMITS, themeOf, waveColors, waveOf, WAVES, type Band, type HotKeys, type Profile, type ThemeName } from '../shared/model';
import { fatigueWarning } from '../shared/zones';
import { untouchedFromAnalysis } from './fromAnalysis';
import { EqGraph } from './graph';
import { AnalysisDialog } from './analysis';
import { AppPicker } from './picker';
import { AppInfo } from './appinfo';
import { MessageDialogs } from './dialog';
import { Tour, tourSeen } from './tour';
import { Visitor } from './visitor';
import { DONATE_CHOICES, donateDue, donateEvery, donateInit, donateShown, setDonateEvery, STORE_REVIEW } from './donate';
import { $, el, ICONS, pill, svgIcon, type IconPath } from './ui';
import { setLang, shownName, t, translatePage } from '../shared/i18n';

declare global { interface Window { meq: MeqApi } }
const meq = window.meq;

let st: AppState;
let sel: Profile;            // copia locale del profilo mostrato
let pendingState: AppState | null = null;
// aggiornamenti: lo stato che arriva dal processo nativo, e quale versione nuova è già stata detta
let upd: UpdateState = { phase: 'idle', version: null, notes: null, percent: null, error: null, announce: 0 };
let announced = 0;
let announcePending = false;
// al prossimo stato la curva si trasforma invece di saltare (annulla le modifiche, analisi)
let morphOnce = false;
// il preamp del profilo appena ricalcolato dal motore dopo una modifica: vale finché non arriva
// lo stato completo (che durante il trascinamento aspetta il rilascio)
let livePreamp: { name: string; value: number } | null = null;
// profilo appena creato: si apre la sua rinomina quando arriva lo stato che lo contiene
let renameWhenListed: string | null = null;
let editSeq = 0;

/** le regole del profilo calcolate dal motore (bloccato, acceso, sta suonando, preamp…) */
function viewOf(name: string): ProfileView | undefined {
  return st.profiles.find(p => p.name === name);
}

/** manda una modifica al motore; della risposta (il preamp ricalcolato) conta solo l'ultima */
function sendEdit(name: string, patch: EditPatch, final: boolean): void {
  const seq = ++editSeq;
  void meq.edit(name, patch, final).then(value => {
    if (seq !== editSeq) return;
    livePreamp = { name, value };
    if (sel.Name === name) updatePreamp();
  }, () => {});
}

/** il preamp mostrato: quello manuale scelto, o quello automatico calcolato dal motore */
function shownPreamp(): number {
  if (!sel.AutoPreamp) return sel.Preamp;
  return livePreamp?.name === sel.Name ? livePreamp.value : viewOf(sel.Name)?.preamp ?? 0;
}

const graph = new EqGraph($<HTMLCanvasElement>('graph'), {
  changed(bands, final) {
    sel.Bands = bands;
    updatePreamp();
    updateReset();
    sendEdit(sel.Name, { bands }, final);
    if (final && pendingState) { const s = pendingState; pendingState = null; render(s); }
  },
});
// il grafico scrive con Quicksand: appena il font è caricato si ridisegna (prima userebbe quello di sistema)
void Promise.all([document.fonts.load('500 11px Quicksand'), document.fonts.load('600 11.5px Quicksand')]).then(() => graph.draw(), () => {});
// nome e icona delle app (collegate e nell'Analisi intelligente): si ridisegnano quando arrivano
const appInfo = new AppInfo(meq, () => st ? st.settings.Profiles.flatMap(p => p.Apps) : [], () => { if (st) { renderChips(); updateSpecIdle(); } analysis.onAppInfo(); });
const analysis = new AnalysisDialog(meq, () => st, appInfo);
const picker = new AppPicker(meq, () => st, c => appInfo.absorb(c));
const dialogs = new MessageDialogs(meq);
// l'ultimo passo della guida apre le impostazioni su «Giochi e overlay»; chiudendo torna la
// sezione che avevi aperta tu
let tourPrevSection: SettingsSection | undefined;
const tour = new Tour(() => st, {
  open: what => {
    // la finestra dell'analisi si sposta a destra: a sinistra c'è posto per la scheda della guida
    if (what === 'analysis') { $('analysis').classList.add('tour-aside'); openAnalysis(); return; }
    if (what === 'headphones') { openHpPanel(); return; }
    if (tourPrevSection === undefined) tourPrevSection = openSection;
    setOpenSection('games');
    openSettingsPanel();
  },
  close: what => {
    if (what === 'analysis') { if (analysis.open) analysis.close(); $('analysis').classList.remove('tour-aside'); return; }
    if (what === 'headphones') { closeHpPanel(); return; }
    closeSettingsPanel();
    if (tourPrevSection !== undefined) { setOpenSection(tourPrevSection); tourPrevSection = undefined; }
  },
});

function openAnalysis(): void {
  closePanels();
  analysis.show();
}

// ---------- tema ----------

function applyLook(): void {
  const root = document.documentElement;
  root.dataset.theme = themeOf(st.settings);
  const c = waveColors(WAVES.find(w => w.name === waveOf(st.settings))!.rgb);
  root.style.setProperty('--wave', c.wave);
  root.style.setProperty('--wave-fill', c.fill);
  root.style.setProperty('--on-wave', c.onFill);
  graph.refreshColors();
  if (analysis.open) analysis.refreshColors();
}

// ---------- stato -> interfaccia ----------

// profilo che sta suonando adesso: quello attivo, o (con l'EQ per app) un canale con un'app che passa dal motore
function isOn(name: string): boolean {
  return viewOf(name)?.playing ?? false;
}

// Stato dell'EQ in una parola, per il pallino accanto alla riga di stato.
function statusState(): 'ok' | 'off' | 'wait' | 'warn' {
  if (st.settings.Bypass) return 'off';
  const pa = st.perApp;
  if (pa.supported) {
    if (pa.error || pa.fallback) return 'warn';
    return pa.running ? 'ok' : 'wait';
  }
  if (st.backend.kind === 'error' || st.backend.kind === 'missing' || st.backend.kind === 'needs-link') return 'warn';
  return 'ok';
}

function render(s: AppState): void {
  appInfo.setNames(s.settings.AppNames);
  // mentre trascini un punto lo stato in arrivo aspetta: l'editor non deve saltare
  if (graph.dragging) { pendingState = s; return; }
  const prevSelected = st?.selected;
  st = s;
  livePreamp = null; // lo stato nuovo ha già il preamp aggiornato
  document.body.classList.toggle('platform-' + s.platform, true);
  $('title').textContent = `MinimalEQ ${s.version.replace(/\.0$/, '')}`;
  const p = s.settings.Profiles.find(x => x.Name === s.selected) ?? s.settings.Profiles[0];
  sel = structuredClone(p);
  applyLook();

  const nameBox = $<HTMLInputElement>('nameBox');
  if (document.activeElement !== nameBox || prevSelected !== s.selected) nameBox.value = shownName(sel.Name);
  // il profilo predefinito non si rinomina
  const isDef = sel.Name === s.settings.DefaultProfile;
  // il predefinito e i profili pronti non si rinominano (si duplicano)
  const locked = viewOf(sel.Name)?.locked ?? false;
  nameBox.readOnly = locked;
  nameBox.title = isDef ? t('Il profilo di base non si rinomina')
    : sel.Preset ? t('I profili default non si rinominano: duplicalo per crearne uno tuo')
    : t('Clicca per rinominare il profilo');
  $('profileName').textContent = shownName(sel.Name);
  $('profileDot').classList.toggle('on', isOn(sel.Name));
  $<HTMLInputElement>('tAuto').checked = s.settings.AutoSwitch;
  // Con l'EQ per app ogni app ha già il suo profilo, tutti attivi insieme: non c'è niente da
  // cambiare in automatico, e l'interruttore sparisce invece di restare lì spento per sempre.
  $('autoToggle').hidden = s.perApp.supported;
  // interruttore ON/OFF del profilo mostrato (solo lui: l'EQ generale si spegne dal menu dell'icona)
  $<HTMLInputElement>('tPower').checked = !sel.Off;
  $<HTMLInputElement>('tLoud').checked = s.settings.EqualLoudness;
  $<HTMLInputElement>('tLoudness').checked = s.settings.Loudness;
  $('loudnessToggle').title = loudnessTitle(s);
  $('powerLabel').textContent = sel.Off ? 'OFF' : 'ON';
  $('graph').closest('.graph-card')!.classList.toggle('off', !!sel.Off);
  $('status').textContent = s.statusText;
  $('status').dataset.state = statusState();
  renderEngineNote();
  const dirty = s.dirty.includes(sel.Name);
  $('unsaved').hidden = !dirty;
  $<HTMLButtonElement>('saveBtn').disabled = !dirty;
  $<HTMLButtonElement>('revertBtn').disabled = !dirty;
  updateReset();
  // profilo default: curva bloccata e il riquadro per duplicarlo
  graph.locked = locked;
  $('graph').parentElement!.classList.toggle('locked', locked);
  $('presetLock').hidden = !locked;
  $<HTMLInputElement>('tAutoPre').disabled = locked;
  $('smartBtn').hidden = !s.analysis; // solo dove l'analisi c'è (Windows)
  updateSpecIdle();
  const specBtn = $<HTMLButtonElement>('specBtn');
  specBtn.hidden = !s.spectrum;
  specBtn.setAttribute('aria-pressed', String(s.settings.Spectrum));
  specBtn.title = s.settings.Spectrum ? t('Spettro audio dal vivo: acceso (clic per spegnere)') : t('Spettro audio dal vivo: spento (clic per accendere)');
  // cambiando profilo (o tornando all'ultimo salvataggio) la curva si trasforma invece di saltare
  graph.setBands(sel.Bands, prevSelected !== s.selected || morphOnce);
  morphOnce = false;
  $<HTMLInputElement>('tAutoPre').checked = sel.AutoPreamp;
  updatePreamp(true);
  renderChips();
  renderFooter();
  renderSetup();
  if (!$('profilePanel').hidden && !renaming && !famRenaming) {
    const created = renameWhenListed && s.settings.Profiles.some(x => x.Name === renameWhenListed) ? renameWhenListed : undefined;
    if (created) renameWhenListed = null;
    buildProfilePanel(created);
  }
  if (!$('settingsPanel').hidden) buildSettingsPanel();
  if (!$('hpPanel').hidden) buildHpPanel();
  // il pulsante delle cuffie si colora quando la correzione è accesa
  $('hpBtn').classList.toggle('on', !!s.settings.Headphones?.On || s.settings.Crossfeed);
  analysis.onState();
  picker.onState();
  maybeStartTour();
}

// la guida parte una volta sola, quando non c'è niente davanti: finita la configurazione audio
// (o mentre il motore parte in sottofondo), senza analisi, selettore o messaggi aperti
function maybeStartTour(): void {
  if (tour.open || tourSeen() || !$('setup').hidden || setupDeferred) return;
  if (analysis.open || picker.open || dialogs.open || panelOpen()) return;
  // dopo il disegno: il buco si misura sugli elementi già al loro posto
  requestAnimationFrame(() => { if (!tourSeen()) tour.start(); });
}

// cosa sta facendo il loudness, in parole (fumetto dell'interruttore)
function loudnessTitle(s: AppState): string {
  const what = t('Loudness: a volume basso l\'orecchio sente meno i bassi, e MinimalEQ li restituisce (curve ISO 226). Vale per tutte le app. Quanto piano ascolti di solito si regola nelle impostazioni.');
  if (!s.settings.Loudness) return what;
  const win = s.volumeDb === null ? '' : t(' · volume di Windows {db} dB', { db: Math.round(s.volumeDb) });
  return `${what}\n\n${t('Ora compensa come se ascoltassi {db} dB più piano del massimo', { db: Math.round(s.loudnessAtten) })}${win}.`;
}

// avviso se la curva alza troppo i medio-alti o le sibilanti (si aggiorna mentre trascini).
// Niente avviso se i consigli sono spenti, né su un profilo appena creato dall'analisi finché
// resta com'è nato: la proposta è sua, l'avviso serve quando sei tu ad alzare troppo
function updateFatigue(): void {
  const asProposed = untouchedFromAnalysis(sel.Name, sel.Bands);
  const msg = st.settings.Tips && !asProposed ? fatigueWarning(sel.Bands) : null;
  const box = $('eqWarn');
  box.hidden = !msg;
  if (msg && box.textContent !== msg) box.textContent = msg;
}

function updatePreamp(force = false): void {
  updateFatigue();
  const pre = shownPreamp();
    const box = $<HTMLInputElement>('preNum');
  // automatico, oppure profilo default (si usa così com'è): il numero non si tocca
  const auto = sel.AutoPreamp || !!viewOf(sel.Name)?.locked;
  box.disabled = auto;
  $<HTMLButtonElement>('preUp').disabled = auto;
  $<HTMLButtonElement>('preDown').disabled = auto;
  $('preWrap').classList.toggle('disabled', auto);
  if (auto || force || document.activeElement !== box) box.value = fmtNum(Math.max(-24, Math.min(12, pre)));
}

const fmtNum = (v: number) => v.toLocaleString('it-IT', { minimumFractionDigits: 1, maximumFractionDigits: 1 });

// Reset spento quando le bande sono già tutte a 0 (come annulla e salva quando non servono)
function updateReset(): void {
  $<HTMLButtonElement>('resetBtn').disabled = !!viewOf(sel.Name)?.locked || sel.Bands.every(b => b.Gain === 0 && b.Q === DEFAULT_Q);
}

// Spettro di un profilo con app collegate: si muove solo mentre una di quelle app suona.
// Il predefinito (senza app) mostra sempre l'audio in uscita.
function specLive(): boolean {
  return sel.Apps.length === 0 || sel.Apps.some(a => st.playing.includes(a));
}

function updateSpecIdle(): void {
  const on = st.spectrum && st.settings.Spectrum;
  const idle = on && !specLive();
  if (!on || idle) graph.clearSpectrum();
  $('specIdle').hidden = !idle;
}

// app per cui si è appena premuto «Riporta su Predefinito»: il pulsante resta spento finché il
// motore non dice com'è andata (tornate su MinimalEQ, o con un menu dell'uscita tutto loro)
const unpinning = new Set<string>();
let engineNoteKey = '';

// Cosa deve sapere chi usa il motore: app che non si sentirebbero, motore non disponibile
function renderEngineNote(): void {
  const box = $('engineNote');
  const pa = st.perApp;
  let msg = '';
  let fix: string[] = [];
  if (pa.supported) {
    if (pa.fallback) {
      msg = `${pa.fallback} ${t('Su questa uscita MinimalEQ non può equalizzare: scegline un\'altra dal menu del volume di Windows, oppure riattiva la modalità esclusiva nelle sue proprietà audio avanzate.')}`;
    } else if (pa.mode === 'exclusive' && pa.pinned.length) {
      const own = pa.pinnedOwn ?? [];
      for (const a of [...unpinning]) if (!pa.pinned.includes(a) || own.includes(a)) unpinning.delete(a);
      // quelle che si possono riportare su Predefinito col pulsante, e quelle che scelgono da sole
      fix = pa.pinned.filter(a => !own.includes(a));
      const mine = pa.pinned.filter(a => own.includes(a));
      const listOf = (apps: string[]) => {
        const names = apps.map(a => appInfo.look(a).name);
        return names.length === 1 ? names[0] : names.slice(0, -1).join(', ') + ' ' + t('e') + ' ' + names[names.length - 1];
      };
      const out = pa.outputShort || t('l\'uscita');
      const parts: string[] = [];
      if (fix.length) {
        parts.push(fix.length === 1
          ? t('{list} suona direttamente su {out} e così non si sente.', { list: listOf(fix) ?? '', out })
          : t('{list} suonano direttamente su {out} e così non si sentono.', { list: listOf(fix) ?? '', out }));
      }
      if (mine.length) {
        // Windows ora la manda su Predefinito, ma molte app cambiano uscita solo quando si
        // riaprono; altre (Discord, OBS, giochi) la scelgono da un loro menu
        parts.push(mine.length === 1
          ? t('{list} suona ancora su {out}: chiudila e riaprila. Se ha un suo menu per l\'uscita audio (come Discord o OBS), lì scegli «Predefinito».', { list: listOf(mine) ?? '', out })
          : t('{list} suonano ancora su {out}: chiudile e riaprile. Se hanno un loro menu per l\'uscita audio (come Discord o OBS), lì scegli «Predefinito».', { list: listOf(mine) ?? '', out }));
      }
      msg = parts.join(' ');
    }
  }
  const busy = fix.length > 0 && fix.every(a => unpinning.has(a));
  // si ricostruisce solo se cambia qualcosa: lo stato arriva più volte al secondo
  const key = `${msg}|${fix.join(',')}|${busy}`;
  if (key === engineNoteKey) return;
  engineNoteKey = key;
  box.replaceChildren();
  box.classList.toggle('with-btn', fix.length > 0);
  if (msg) {
    box.appendChild(el('span', '', msg));
    if (fix.length) {
      const b = el('button', 'btn note-btn', t('Riporta su Predefinito'));
      b.type = 'button';
      b.disabled = busy;
      b.addEventListener('click', () => {
        for (const a of fix) {
          unpinning.add(a);
          void meq.unpinApp(a).catch(() => unpinning.delete(a));
        }
        renderEngineNote();
      });
      box.appendChild(b);
    }
  }
  box.hidden = !msg;
}

function renderChips(): void {
  const box = $('chips');
  box.replaceChildren();
  // Niente app: una riga sola, con l'icona, che dice la cosa giusta per questo profilo. Il
  // profilo di base non ne ha mai (copre tutto il resto) e non è una mancanza.
  if (sel.Apps.length === 0) {
    const base = sel.Name === st.settings.DefaultProfile;
    const empty = el('div', 'chips-empty');
    empty.append(
      svgIcon(base ? ICONS.wave : ICONS.app),
      el('span', '', base
        ? t('Copre tutto l\'audio che non ha un profilo suo.')
        : t('Nessuna app collegata: aggiungine una e questo profilo si attiva da solo quando la usi.')),
    );
    box.appendChild(empty);
    return;
  }
  // app che il motore lascia sull'audio originale: il motivo sta sulla sua chip (`SKIP_TAG`),
  // non in un paragrafo buttato in mezzo alle altre
  const skipped = new Map(st.perApp.supported ? st.perApp.skipped.map(s => [s.app, s.why]) : []);
  for (const app of sel.Apps) {
    const look = appInfo.look(app);
    const b = el('button', 'chip');
    const skip = skipped.get(app);
    b.title = skip
      ? `${look.name} (${app})\n${skipReason(look.name, skip)}\n${t('Clic per scollegare.')}`
      : `${look.name} (${app}) · ${t('clic per scollegare')}`;
    const icon = el('span', 'chip-icon');
    if (look.icon) {
      const img = el('img');
      img.src = `data:image/png;base64,${look.icon}`;
      img.alt = '';
      img.width = 18;
      img.height = 18;
      icon.appendChild(img);
    } else {
      icon.textContent = look.name.slice(0, 1).toUpperCase();
      icon.classList.add('letter');
    }
    b.append(icon, el('span', 'chip-name', look.name));
    if (skip) {
      b.classList.add('paused');
      b.appendChild(el('span', 'chip-tag', t(SKIP_TAG[skip])));
    }
    const x = el('span', 'x');
    x.appendChild(svgIcon(ICONS.x));
    b.appendChild(x);
    b.addEventListener('click', () => void meq.removeApp(sel.Name, app));
    box.appendChild(b);
  }
  // un'app collegata che non si conosce ancora (es. aggiunta dal file): si cerca nel catalogo
  if (st.platform === 'win32') void appInfo.refresh();
}

// Una parola sola sulla chip dell'app, e dice la cosa giusta: non è un errore, è l'EQ che si
// fa da parte per non rompere qualcosa che conta di più (il microfono, l'audio non doppio).
type SkipWhy = AppState['perApp']['skipped'][number]['why'];

const SKIP_TAG: Record<SkipWhy, string> = {
  call: 'in chiamata',
  mic: 'microfono',
  split: 'audio esterno',
};

function skipReason(name: string, why: SkipWhy): string {
  if (why === 'call') return t('{name} è un\'app di chiamate: l\'EQ si fa da parte, così il microfono funziona sempre.', { name });
  if (why === 'mic') return t('{name} sta usando il microfono: finché lo usa resta sull\'audio originale.', { name });
  return t('{name} manda una parte dell\'audio fuori da MinimalEQ: resta sull\'audio originale per non sentirla doppia.', { name });
}

// con la configurazione guidata (Windows) il pulsante in basso apre il wizard invece di link/download
const setupPending = () => st.setup.supported && !st.setup.ready;

// Il messaggio in basso: parole e un pallino che ne dice lo stato, come la riga sotto il titolo.
// Il pallino lo disegna il CSS da `data-state`: niente ● o ⚠ infilati nel testo.
function renderFooter(): void {
  const f = $('footer');
  const btn = $<HTMLButtonElement>('backendBtn');
  if (setupPending()) {
    const todo = st.setup.steps.find(x => !x.optional && x.state !== 'done');
    // un errore (es. l'esclusiva non si apre) si dice per quello che è, non come "da completare"
    const bad = todo?.state === 'error';
    f.textContent = bad && todo ? todo.detail
      : t('Configurazione da completare: l\'EQ non è ancora attivo su tutto l\'audio.');
    f.dataset.state = bad ? 'err' : 'warn';
    btn.hidden = false;
    btn.textContent = t('Completa la configurazione');
    return;
  }
  f.textContent = st.backend.message;
  // il nome completo dell'uscita non sta nella riga: sta qui, per chi lo cerca
  f.title = st.backend.kind === 'ready' && st.perApp.output ? st.perApp.output : '';
  f.dataset.state = st.backend.kind === 'ready' ? 'ok'
    : st.backend.kind === 'error' ? 'err'
      : st.backend.message ? 'wait' : 'none';
  btn.hidden = !st.backend.action;
  if (st.backend.action) btn.textContent = st.backend.action.label;
}

// ---------- configurazione guidata ----------

let seenSetupSeq = 0;
const CHECK = ICONS.check;
// aperta dall'app (controllo all'avvio) e non ancora toccata: se il controllo va a buon fine si
// richiude da sola; resta aperta se c'è un errore o qualcosa da fare
let setupAuto = false;
let setupAutoTimer = 0;
// apertura chiesta all'avvio ma rimandata: si aspetta di vedere se il motore parte
let setupDeferred = false;
const SETUP_SEEN = 'meq.setupSeen';
function setupSeenBefore(): boolean {
  try { return localStorage.getItem(SETUP_SEEN) === '1'; } catch { return false; }
}
function markSetupSeen(): void {
  try { localStorage.setItem(SETUP_SEEN, '1'); } catch { /* niente: al prossimo avvio si rivede */ }
}

function openSetup(auto = false): void {
  setupAuto = auto;
  closePanels();
  $('setup').hidden = false;
  renderSetup();
  ($('setup').querySelector<HTMLButtonElement>('.sstep .btn') ?? $<HTMLButtonElement>('setupClose')).focus();
}

function closeSetup(): void {
  setupAuto = false;
  clearTimeout(setupAutoTimer);
  $('setup').hidden = true;
  $('graph').focus({ preventScroll: true });
}

function renderSetup(): void {
  const s = st.setup;
  if (!s.supported) return;
  // l'app chiede di mostrarla (primo avvio, nuova uscita senza EQ, EQ per app senza VB-CABLE)
  if (s.openSeq > seenSetupSeq) {
    seenSetupSeq = s.openSeq;
    // Al primo avvio la configurazione si vede sempre. Dopo, il controllo resta in sottofondo: il
    // motore audio ci mette qualche secondo a partire, e se è l'unica cosa in sospeso non si apre
    // niente; la finestra compare solo se poi qualcosa va storto
    if ($('setup').hidden) {
      if (!setupSeenBefore()) { markSetupSeen(); openSetup(); return; }
      if (s.steps.every(x => x.state === 'done' || x.state === 'busy')) setupDeferred = true;
      else { openSetup(true); return; }
    }
  }
  if (setupDeferred) {
    if (s.ready) setupDeferred = false;
    else if (!s.steps.every(x => x.state === 'done' || x.state === 'busy')) {
      setupDeferred = false;
      if ($('setup').hidden) { openSetup(true); return; }
    }
  }
  if ($('setup').hidden) return;
  const list = $('setupSteps');
  list.replaceChildren();
  let n = 0;
  for (const step of s.steps) {
    n++;
    const li = el('li', `sstep ${step.state}${step.optional ? ' optional' : ''}`);
    const badge = el('span', 'badge');
    if (step.state === 'done') badge.appendChild(svgIcon(CHECK));
    else if (step.state === 'error') badge.textContent = '!';
    else if (step.state !== 'busy') badge.textContent = String(n);
    const body = el('div', 'sbody');
    const title = el('div', 'stitle', step.title);
    if (step.optional) title.appendChild(el('span', 'stag', 'FACOLTATIVO'));
    title.title = step.title;
    body.append(title, el('div', 'sdetail', step.detail));
    if (step.progress !== null) {
      const bar = el('div', 'sbar');
      const fill = el('span');
      fill.style.width = `${step.progress}%`;
      bar.appendChild(fill);
      body.appendChild(bar);
    }
    li.append(badge, body);
    if (step.action) {
      const { id, label } = step.action;
      const b = el('button', 'btn' + (step.optional ? '' : ' primary'), label);
      // un'azione alla volta: mentre una è in corso gli altri pulsanti aspettano
      b.disabled = s.steps.some(x => x.state === 'busy');
      b.addEventListener('click', () => { setupAuto = false; b.disabled = true; void meq.setupAction(id); });
      li.appendChild(b);
    }
    list.appendChild(li);
  }
  $('vbLink').parentElement!.hidden = !s.steps.some(x => x.id === 'cable');
  const sum = $('setupSummary');
  const busy = s.steps.some(x => x.state === 'busy');
  sum.replaceChildren();
  if (s.ready) sum.append(svgIcon(ICONS.check), document.createTextNode(t('Tutto pronto: l\'EQ è attivo su tutto l\'audio.')));
  else if (busy) sum.textContent = t('Un momento…');
  sum.className = 'setup-summary' + (s.ready ? ' ok' : '');
  $('setupClose').textContent = s.ready ? t('Fatto') : t('Più tardi');
  // controllo all'avvio andato bene: si vede un attimo "Tutto pronto" e si chiude
  clearTimeout(setupAutoTimer);
  if (setupAuto && s.ready && !busy && !s.steps.some(x => x.state === 'error')) {
    setupAutoTimer = window.setTimeout(() => { if (setupAuto) closeSetup(); }, 800);
  }
}

// ---------- pannello profili ----------

let renaming: string | null = null;
// titolo di una famiglia in modifica (l'app): il pannello non si ridisegna sotto le dita
let famRenaming: string | null = null;

// ---------- pannelli ----------
// Profili, impostazioni e cuffie: uno alla volta. Chi ne apre uno chiude gli altri con
// `closePanels`, e chi deve sapere se la finestra è libera (guida, Ko-fi) chiede a `panelOpen`:
// un pannello nuovo si aggiunge qui e vale per tutti
const PANELS = ['profilePanel', 'settingsPanel', 'hpPanel'] as const;

function panelOpen(): boolean {
  return PANELS.some(id => !$(id).hidden);
}

function closePanels(): void {
  closeProfilePanel();
  closeSettingsPanel();
  closeHpPanel();
}

function placePanel(panel: HTMLElement, anchor: HTMLElement, alignRight: boolean, width = 300): void {
  const r = anchor.getBoundingClientRect();
  const top = r.bottom + 4;
  panel.style.top = `${top}px`;
  panel.style.left = alignRight ? `${Math.max(8, r.right - width)}px` : `${r.left + 4}px`;
  // il pannello finisce dentro la finestra: quello che avanza lo scorre lui, non esce di sotto
  panel.style.maxHeight = `${Math.max(160, window.innerHeight - top - 12)}px`;
}

function openProfilePanel(): void {
  closePanels();
  const panel = $('profilePanel');
  buildProfilePanel();
  panel.hidden = false;
  placePanel(panel, $('profileBtn'), true, 340);
  $('profileBtn').setAttribute('aria-expanded', 'true');
}

function closeProfilePanel(): void {
  closeProfActions();
  if (renaming) commitPanelRename();
  $('profilePanel').hidden = true;
  $('profileBtn').setAttribute('aria-expanded', 'false');
}

// Menu dei profili. Due gruppi: «Tutto il PC» (il predefinito e i profili senza app: uno di loro
// suona per le app che non hanno un profilo loro) e «Per app» (i profili legati a un'app; quelli che
// ne condividono una stanno insieme sotto il suo nome). Ogni riga: icona, nome, «in uso»; con il
// mouse sopra compaiono «usa» e ⋯ (le azioni scritte per esteso). Con più di 8 profili c'è la ricerca.
const SEARCH_FROM = 9;
let profQuery = '';

function buildProfilePanel(renameAfter?: string): void {
  const panel = $('profilePanel');
  const old = panel.querySelector<HTMLInputElement>('input.prof-search');
  const typing = old !== null && document.activeElement === old;
  closeProfActions();
  renaming = null;
  const scroll = panel.scrollTop;
  panel.replaceChildren();
  const many = st.settings.Profiles.length >= SEARCH_FROM;
  if (!many) profQuery = '';
  const list = el('div', 'prof-list');
  if (many) {
    const box = el('label', 'prof-search-box');
    const input = el('input', 'prof-search');
    input.type = 'search';
    input.placeholder = t('Cerca un profilo');
    input.setAttribute('aria-label', t('Cerca un profilo'));
    input.spellcheck = false;
    input.value = profQuery;
    input.addEventListener('input', () => { profQuery = input.value; fillProfileList(list); });
    input.addEventListener('keydown', e => {
      if (e.key === 'ArrowDown') { e.preventDefault(); list.querySelector<HTMLElement>('.row')?.focus(); }
      else if (e.key === 'Enter') {
        const rows = list.querySelectorAll<HTMLElement>('.row');
        if (rows.length >= 1) { e.preventDefault(); rows[0].click(); }
      }
    });
    box.append(svgIcon(ICONS.search), input);
    panel.appendChild(box);
    if (typing) queueMicrotask(() => { input.focus(); input.setSelectionRange(input.value.length, input.value.length); });
  }
  panel.appendChild(list);
  fillProfileList(list, renameAfter);

  const foot = el('div', 'prof-foot');
  const add = el('button', 'btn primary prof-foot-btn');
  add.type = 'button';
  add.append(svgIcon(ICONS.plus), document.createTextNode(t('Nuovo profilo')));
  add.addEventListener('click', async () => {
    profQuery = '';
    const name = await meq.create();
    // lo stato col profilo nuovo arriva dal ticker: appena c'è, il menu si apre sulla rinomina
    if (st.settings.Profiles.some(x => x.Name === name)) buildProfilePanel(name);
    else renameWhenListed = name;
  });
  const imp = el('button', 'btn prof-foot-btn');
  imp.type = 'button';
  imp.title = t('Importa uno o più profili da file .meq');
  imp.append(svgIcon(ICONS.load), document.createTextNode(t('Importa…')));
  imp.addEventListener('click', () => { closeProfilePanel(); void meq.importProfiles(); });
  foot.append(add, imp);
  panel.appendChild(foot);
  panel.scrollTop = scroll;
}

// nome mostrato dentro una famiglia: senza il nome dell'app davanti ("Spotify · dance" → "dance")
function famChildName(name: string): string {
  const shown = shownName(name);
  const i = shown.indexOf(' · ');
  return i > 0 && i < shown.length - 3 ? shown.slice(i + 3) : shown;
}

function fillProfileList(list: HTMLElement, renameAfter?: string): void {
  list.replaceChildren();
  const def = st.settings.DefaultProfile;
  const all = st.settings.Profiles;
  const q = profQuery.trim().toLowerCase();
  const hit = (p: Profile) => !q || shownName(p.Name).toLowerCase().includes(q)
    || p.Apps.some(x => appInfo.look(x).name.toLowerCase().includes(q) || x.toLowerCase().includes(q));

  // «Tutto il PC»: il predefinito per primo, poi i profili pronti, poi i tuoi senza app
  const pc = [
    ...all.filter(p => p.Name === def),
    ...all.filter(p => p.Name !== def && p.Apps.length === 0 && p.Preset),
    ...all.filter(p => p.Name !== def && p.Apps.length === 0 && !p.Preset),
  ].filter(hit);
  // «Per app»: famiglie (più profili sulla stessa app) e profili singoli, nell'ordine dei profili
  const withApps = all.filter(p => p.Name !== def && p.Apps.length > 0);
  const placed = new Set<string>();
  const appEntries: Array<{ exe: string; members: Profile[]; fam: boolean }> = [];
  for (const p of withApps) {
    if (placed.has(p.Name)) continue;
    const exe = p.Apps.find(x => withApps.filter(o => o.Apps.includes(x)).length > 1);
    if (!exe) { placed.add(p.Name); if (hit(p)) appEntries.push({ exe: p.Apps[0], members: [p], fam: false }); continue; }
    const members = withApps.filter(o => o.Apps.includes(exe) && !placed.has(o.Name));
    members.forEach(m => placed.add(m.Name));
    const appHit = !q || appInfo.look(exe).name.toLowerCase().includes(q);
    const shown = appHit ? members : members.filter(hit);
    if (shown.length) appEntries.push({ exe, members: shown, fam: true });
  }

  if (pc.length) {
    list.appendChild(groupHead(t('TUTTO IL PC'), q ? '' : t('per le app senza un profilo loro')));
    for (const p of pc) list.appendChild(profileRow(p, { kind: 'pc' }, renameAfter));
  }
  if (appEntries.length) {
    if (pc.length) list.appendChild(el('div', 'sep'));
    list.appendChild(groupHead(t('PER APP'), q ? '' : t('suonano solo con la loro app')));
    for (const { exe, members, fam } of appEntries) {
      if (!fam) { list.appendChild(profileRow(members[0], { kind: 'app', exe }, renameAfter)); continue; }
      list.appendChild(famHead(exe, appInfo.look(exe).name));
      members.forEach((m, i) => list.appendChild(profileRow(m, { kind: 'fam', exe, last: i === members.length - 1 }, renameAfter)));
    }
  }
  if (!pc.length && !appEntries.length) list.appendChild(el('p', 'prof-empty', t('Nessun profilo trovato')));
}

function groupHead(title: string, hint: string): HTMLElement {
  const h = el('div', 'prof-group');
  h.appendChild(el('b', '', title));
  if (hint) h.appendChild(el('small', '', hint));
  return h;
}

type RowKind = { kind: 'pc' } | { kind: 'app'; exe: string } | { kind: 'fam'; exe: string; last: boolean };

function profileRow(p: Profile, k: RowKind, renameAfter?: string): HTMLElement {
  const def = st.settings.DefaultProfile;
  const row = el('div', 'row' + (p.Name === sel.Name ? ' sel' : '') + (k.kind === 'fam' ? ' child' + (k.last ? ' last' : '') : ''));
  row.setAttribute('role', 'menuitem');
  row.tabIndex = 0;
  if (k.kind === 'pc') {
    const ic = el('span', 'prof-ic pc');
    ic.appendChild(svgIcon(ICONS.monitor));
    row.appendChild(ic);
  }
  const label = el('span', 'label', k.kind === 'fam' ? famChildName(p.Name) : shownName(p.Name));
  if (k.kind !== 'pc') row.title = `${shownName(p.Name)}\n${p.Apps.map(x => appInfo.look(x).name).join(', ')}`;
  row.appendChild(label);
  if (st.dirty.includes(p.Name)) row.appendChild(pill(t('non salvato'), undefined, 'warn'));

  // «in uso» / «usa»: per tutto il PC sceglie il profilo di base, in una famiglia quello dell'app
  let using: boolean | null = null;
  let useTitle = '';
  let onUse: (() => void) | null = null;
  if (k.kind === 'pc') {
    using = p.Name === (st.settings.BaseProfile ?? def);
    useTitle = using ? t('Tutto il PC suona con questo profilo, tranne le app che ne hanno uno loro')
      : t('Fai suonare tutto il PC con questo profilo, tranne le app che ne hanno uno loro');
    // come scegliere il profilo: il menu si chiude e la finestra mostra quello che ora suona
    onUse = () => { void meq.setBaseProfile(p.Name); closeProfilePanel(); };
  } else if (k.kind === 'fam') {
    const app = appInfo.look(k.exe).name;
    using = appProfile(st.settings, k.exe)?.Name === p.Name;
    useTitle = using ? t('{app} suona con questo profilo', { app })
      : t('{app} suonerà con questo profilo (anche dal gioco: tasto «Passa al profilo successivo»)', { app });
    onUse = () => void meq.chooseForApp(k.exe, p.Name);
  }
  if (using) {
    const u = el('span', 'fam-use on', t('in uso'));
    u.title = useTitle;
    row.appendChild(u);
  } else if (using === false && onUse) {
    const u = el('button', 'fam-use hover-only', t('usa'));
    u.type = 'button';
    u.title = useTitle;
    const go = onUse;
    u.addEventListener('click', ev => { ev.stopPropagation(); go(); });
    row.appendChild(u);
  }
  const more = el('button', 'icon prof-more');
  more.type = 'button';
  more.title = t('Altre azioni');
  more.setAttribute('aria-label', t('Altre azioni per {name}', { name: shownName(p.Name) }));
  more.setAttribute('aria-haspopup', 'menu');
  more.appendChild(svgIcon(ICONS.dots));
  more.addEventListener('click', ev => { ev.stopPropagation(); openProfActions(more, row, p.Name); });
  row.appendChild(more);

  const pick = () => { void meq.select(p.Name); closeProfilePanel(); };
  row.addEventListener('click', pick);
  row.addEventListener('keydown', e => {
    if (e.target !== row) return;
    if (e.key === 'Enter') pick();
    else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      const rows = Array.from($('profilePanel').querySelectorAll<HTMLElement>('.prof-list .row'));
      const i = rows.indexOf(row) + (e.key === 'ArrowDown' ? 1 : -1);
      if (i >= 0 && i < rows.length) rows[i].focus();
      else if (i < 0) $('profilePanel').querySelector<HTMLInputElement>('input.prof-search')?.focus();
    }
  });
  if (renameAfter === p.Name) queueMicrotask(() => startPanelRename(row, p.Name));
  return row;
}

// ⋯: le azioni del profilo scritte per esteso. I profili default si usano così come sono: per
// cambiarli si duplicano (la copia si apre subito, pronta da modificare)
let profActions: HTMLElement | null = null;

function closeProfActions(): void {
  if (!profActions) return;
  profActions.remove();
  profActions = null;
  $('profilePanel').querySelector('.prof-more.open')?.classList.remove('open');
}

function openProfActions(btn: HTMLElement, row: HTMLElement, name: string): void {
  const again = btn.classList.contains('open');
  closeProfActions();
  if (again) return;
  const view = viewOf(name);
  const fixed = view?.locked ?? true;
  const m = el('div', 'panel prof-actions');
  m.setAttribute('role', 'menu');
  const item = (icon: IconPath, text: string, fn: () => void, cls = '') => {
    const b = el('button', 'prof-act' + cls);
    b.type = 'button';
    b.setAttribute('role', 'menuitem');
    b.append(svgIcon(icon), document.createTextNode(text));
    b.addEventListener('click', ev => { ev.stopPropagation(); closeProfActions(); fn(); });
    m.appendChild(b);
  };
  if (fixed) {
    const n = el('p', 'prof-act-note');
    n.append(svgIcon(ICONS.lock), document.createTextNode(t('Profilo default: si usa così com\'è. Per cambiarlo, duplicalo.')));
    m.appendChild(n);
    item(ICONS.copy, t('Duplica e modifica'), () => { profQuery = ''; void meq.duplicate(name); closeProfilePanel(); });
  } else {
    item(ICONS.pen, t('Rinomina'), () => startPanelRename(row, name));
    item(ICONS.copy, t('Duplica'), () => { profQuery = ''; void meq.duplicate(name); });
    item(ICONS.share, t('Esporta in un file…'), () => void meq.exportProfile(name));
    if (view?.canRemove) {
      m.appendChild(el('div', 'sep'));
      item(ICONS.trash, t('Elimina'), () => void meq.remove(name), ' danger');
    }
  }
  m.addEventListener('keydown', e => {
    e.stopPropagation();
    const items = Array.from(m.querySelectorAll<HTMLElement>('.prof-act'));
    const i = items.indexOf(document.activeElement as HTMLElement);
    if (e.key === 'Escape') { e.preventDefault(); closeProfActions(); btn.focus(); }
    else if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      e.preventDefault();
      items[(i + (e.key === 'ArrowDown' ? 1 : -1) + items.length) % items.length]?.focus();
    } else if (e.key === 'Tab') { e.preventDefault(); closeProfActions(); btn.focus(); }
  });
  document.body.appendChild(m);
  profActions = m;
  btn.classList.add('open');
  // sotto il ⋯, allineato a destra; se non ci sta sotto, sopra
  const r = btn.getBoundingClientRect();
  const h = m.offsetHeight;
  const top = r.bottom + 4 + h > window.innerHeight - 8 ? r.top - 4 - h : r.bottom + 4;
  m.style.top = `${Math.max(8, top)}px`;
  m.style.left = `${Math.max(8, r.right - m.offsetWidth)}px`;
  m.querySelector<HTMLElement>('.prof-act')?.focus();
}

// titolo di una famiglia: il nome dell'app, che si può cambiare (matita) per quelle che il
// catalogo non conosce ("Msedge" → "Microsoft Edge"). Vuoto = torna quello automatico
function famHead(exe: string, name: string): HTMLElement {
  const head = el('div', 'fam-head');
  const label = el('span', 'fam-name', name);
  const pen = el('button', 'icon fam-edit');
  pen.title = t('Rinomina {app}', { app: name });
  pen.appendChild(svgIcon(ICONS.pen));
  head.append(label, pen);
  const edit = () => {
    famRenaming = exe;
    const input = el('input', 'rename fam-rename');
    input.value = name;
    input.maxLength = LIMITS.maxName;
    input.spellcheck = false;
    input.placeholder = appInfo.autoName(exe);
    head.replaceChildren(input);
    let done = false;
    const finish = (save: boolean) => {
      if (done) return;
      done = true;
      famRenaming = null;
      const v = input.value.trim();
      const p = save && v !== name ? meq.setAppName(exe, v === appInfo.autoName(exe) ? '' : v) : Promise.resolve();
      void p.then(() => { if (!$('profilePanel').hidden) buildProfilePanel(); });
    };
    input.addEventListener('click', e => e.stopPropagation());
    input.addEventListener('keydown', e => {
      e.stopPropagation();
      if (e.key === 'Enter') { e.preventDefault(); finish(true); }
      else if (e.key === 'Escape') { e.preventDefault(); finish(false); }
    });
    input.addEventListener('blur', () => finish(true));
    input.focus();
    input.select();
  };
  pen.addEventListener('click', e => { e.stopPropagation(); edit(); });
  label.addEventListener('dblclick', e => { e.stopPropagation(); edit(); });
  return head;
}

function startPanelRename(row: HTMLElement, name: string): void {
  if (renaming) commitPanelRename();
  renaming = name;
  const input = el('input', 'rename');
  input.value = name;
  input.maxLength = LIMITS.maxName;
  input.spellcheck = false;
  const label = row.querySelector('.label')!;
  label.replaceWith(input);
  closeProfActions();
  row.querySelectorAll('.pill, .fam-use, .prof-more').forEach(x => x.remove());
  input.addEventListener('click', e => e.stopPropagation());
  input.addEventListener('keydown', e => {
    e.stopPropagation();
    if (e.key === 'Enter') { e.preventDefault(); commitPanelRename(); }
    else if (e.key === 'Escape') { e.preventDefault(); renaming = null; buildProfilePanel(); }
  });
  input.addEventListener('blur', () => commitPanelRename());
  input.focus();
  input.select();
}

function commitPanelRename(): void {
  const from = renaming;
  const input = $('profilePanel').querySelector<HTMLInputElement>('input.rename');
  renaming = null;
  if (from && input) {
    const to = input.value.trim();
    void (to && to !== from ? meq.rename(from, to) : Promise.resolve(false)).then(() => {
      if (!$('profilePanel').hidden) buildProfilePanel();
    });
  }
}

// ---------- pannello impostazioni ----------

function openSettingsPanel(): void {
  closePanels();
  buildSettingsPanel();
  $('settingsPanel').hidden = false;
  $('gear').setAttribute('aria-expanded', 'true');
  // la tastiera entra nella finestra: sulla categoria aperta
  $('setNav').querySelector<HTMLElement>('.set-nav-item.sel')?.focus();
}

function closeSettingsPanel(): void {
  if ($('settingsPanel').hidden) return;
  $('settingsPanel').hidden = true;
  $('gear').setAttribute('aria-expanded', 'false');
}

// ---------- tasti rapidi (overlay e analisi) ----------

/** il tasto premuto nel formato di Tauri ("F9", "Ctrl+Shift+A"); null = tasto non usabile */
function keyName(e: KeyboardEvent): string | null {
  let k: string | null = null;
  if (/^F([1-9]|1\d|2[0-4])$/.test(e.code)) k = e.code;
  else if (/^Key[A-Z]$/.test(e.code)) k = e.code.slice(3);
  else if (/^Digit\d$/.test(e.code)) k = e.code.slice(5);
  if (!k) return null;
  const mods = [e.ctrlKey && 'Ctrl', e.altKey && 'Alt', e.shiftKey && 'Shift'].filter(Boolean) as string[];
  // lettere e numeri da soli li scrivi in chat o nei giochi: servono Ctrl o Alt
  if (!k.startsWith('F') || k.length === 1) {
    if (!e.ctrlKey && !e.altKey) return null;
  }
  return [...mods, k].join('+');
}

function keysBox(parent: HTMLElement): void {
  const box = setGroup(parent, t('TASTI RAPIDI · ANCHE MENTRE GIOCHI'));
  const err = el('p', 'set-note warn');
  const rows: [keyof HotKeys, string][] = [
    ['Cycle', 'Passa al profilo successivo'],
    ['Compare', 'Confronto A/B (tieni premuto)'],
    ['Panel', 'Mostra / nascondi l\'analisi'], ['Start', 'Avvia l\'analisi'],
    ['Create', 'Ferma e crea il profilo'], ['Cancel', 'Annulla l\'analisi'],
  ];
  for (const [id, label] of rows) {
    const row = el('label', 'set-row keys-row');
    const b = el('button', 'keys-btn', st.settings.Keys[id] || '—');
    b.type = 'button';
    b.title = t('Clicca e premi il tasto. Canc = nessun tasto, Esc = annulla');
    // mentre si aspetta il tasto, quelli rapidi sono sospesi: altrimenti Windows li consegnerebbe
    // a MinimalEQ come comando e qui non arriverebbero mai (es. F8 se è già un tasto rapido)
    b.addEventListener('click', () => {
      if (b.classList.contains('wait')) return;
      b.textContent = t('Premi un tasto…');
      b.classList.add('wait');
      void meq.pauseKeys(true);
    });
    b.addEventListener('blur', () => {
      b.textContent = st.settings.Keys[id] || '—';
      if (b.classList.contains('wait')) { b.classList.remove('wait'); void meq.pauseKeys(false); }
    });
    b.addEventListener('keydown', e => {
      if (!b.classList.contains('wait')) return;
      e.preventDefault();
      e.stopPropagation();
      if (['Control', 'Alt', 'Shift', 'Meta'].includes(e.key)) return;
      let k: string | null;
      if (e.key === 'Escape') { b.blur(); return; }
      if (e.key === 'Delete' || e.key === 'Backspace') k = '';
      else k = keyName(e);
      if (k === null) { err.textContent = t('Usa F1–F12, oppure una lettera o un numero con Ctrl o Alt.'); return; }
      const keys = { ...st.settings.Keys, [id]: k };
      err.textContent = '';
      b.classList.remove('wait');
      b.textContent = k || '—';
      // salvando i tasti si registrano di nuovo (anche se non vanno: tornano quelli di prima)
      meq.setKeys(keys.Panel, keys.Start, keys.Create, keys.Cancel, keys.Cycle, keys.Compare).catch((x: unknown) => {
        err.textContent = typeof x === 'string' ? x : t('Tasto non disponibile');
        b.textContent = st.settings.Keys[id] || '—';
        // tasto rifiutato (es. doppio): tornano attivi quelli salvati
        void meq.pauseKeys(false);
      });
    });
    row.append(el('span', 'set-lbl', t(label)), b);
    box.appendChild(row);
  }
  parent.appendChild(err);
}

// Le impostazioni sono una finestra al centro, come quella dell'analisi: le categorie con la loro
// icona a sinistra, a destra il contenuto in gruppi, ogni voce col suo controllo sulla destra.
// Si riapre sull'ultima categoria usata.
type SettingsSection = 'general' | 'audio' | 'games' | 'look' | 'support';
const SECTIONS: Array<[SettingsSection, string, IconPath]> = [
  ['general', 'Generale', ICONS.gear],
  ['audio', 'Audio', ICONS.speaker],
  ['games', 'Giochi e overlay', ICONS.pad],
  ['look', 'Aspetto', ICONS.palette],
  ['support', 'Supporto', ICONS.heart],
];
const OPEN_KEY = 'meq.settings.open';
let openSection: SettingsSection = (() => {
  try {
    const v = localStorage.getItem(OPEN_KEY);
    return SECTIONS.find(s => s[0] === v)?.[0] ?? 'general';
  } catch { return 'general'; }
})();

/** la categoria aperta, ricordata per la prossima volta */
function setOpenSection(id: SettingsSection): void {
  openSection = id;
  try { localStorage.setItem(OPEN_KEY, id); } catch { /* resta per questa volta */ }
}

/** un gruppo di righe, col suo titolo piccolo sopra (facoltativo) */
function setGroup(parent: HTMLElement, caps?: string): HTMLElement {
  if (caps) parent.appendChild(el('span', 'caps', caps));
  const g = el('div', 'set-group');
  parent.appendChild(g);
  return g;
}

/** una riga: il nome, una spiegazione in grigio (facoltativa), poi i controlli a destra */
function setRow(group: HTMLElement, label: string, desc?: string, tag: 'div' | 'label' = 'div'): HTMLElement {
  const r = el(tag, 'set-row');
  const l = el('span', 'set-lbl', label);
  if (desc) l.appendChild(el('small', '', desc));
  r.appendChild(l);
  group.appendChild(r);
  return r;
}

/** una riga con l'interruttore: si accende cliccando anche sul nome */
function switchRow(group: HTMLElement, label: string, checked: boolean, onChange: (on: boolean) => void, desc?: string): void {
  const r = setRow(group, label, desc, 'label');
  const sw = el('span', 'toggle');
  const cb = el('input');
  cb.type = 'checkbox';
  cb.checked = checked;
  cb.addEventListener('change', () => onChange(cb.checked));
  sw.append(cb, el('span', 'track'));
  r.appendChild(sw);
}

/** una riga da scegliere in un elenco (uscita, frequenza): la scelta ha la spunta */
function pickRow(group: HTMLElement, label: string, selected: boolean, onClick: (() => void) | null, mark = selected): HTMLButtonElement {
  const b = el('button', 'set-row set-pick' + (selected ? ' sel' : ''));
  b.type = 'button';
  b.appendChild(el('span', 'set-lbl', label));
  if (mark) {
    const c = el('span', 'check');
    c.appendChild(svgIcon(ICONS.check));
    b.appendChild(c);
  }
  if (onClick) b.addEventListener('click', onClick);
  else b.disabled = true;
  group.appendChild(b);
  return b;
}

/** il pulsante di una riga, con l'icona se serve */
function rowBtn(text: string, onClick: () => void, primary = false, icon?: IconPath): HTMLButtonElement {
  const b = el('button', 'btn set-btn' + (primary ? ' primary' : ''));
  b.type = 'button';
  if (icon) b.appendChild(svgIcon(icon));
  b.appendChild(document.createTextNode(text));
  b.addEventListener('click', onClick);
  return b;
}

function buildSettingsPanel(): void {
  const pa = st.perApp;
  const hasCable = !pa.supported || pa.devices.some(d => d.cable);
  // il pallino accanto a una categoria: lì c'è qualcosa da fare
  const todo: Record<SettingsSection, boolean> = {
    general: upd.phase === 'available', audio: setupPending() || !hasCable, games: false, look: false, support: false,
  };
  const nav = $('setNav');
  nav.replaceChildren(el('div', 'set-title', t('Impostazioni')));
  nav.firstElementChild!.id = 'setTitle';
  for (const [id, title, icon] of SECTIONS) {
    const b = el('button', 'set-nav-item' + (id === openSection ? ' sel' : ''));
    b.type = 'button';
    if (id === openSection) b.setAttribute('aria-current', 'page');
    b.append(svgIcon(icon), el('span', 'set-nav-label', t(title)));
    if (todo[id]) b.appendChild(el('span', 'set-dot'));
    b.addEventListener('click', () => {
      if (id === openSection) return;
      setOpenSection(id);
      buildSettingsPanel();
      $('setMain').scrollTop = 0;
    });
    nav.appendChild(b);
  }
  nav.appendChild(el('div', 'set-ver', `MinimalEQ ${st.version}`));

  // lo stato nuovo ricostruisce la pagina: resta dov'era (scorrimento)
  const main = $('setMain');
  const keep = main.scrollTop;
  main.replaceChildren(el('h2', 'set-h', t(SECTIONS.find(s => s[0] === openSection)![1])));
  ({ general: buildGeneral, audio: buildAudio, games: buildGames, look: buildTheme, support: buildSupport })[openSection](main, hasCable);
  main.scrollTop = keep;
}

// ---- generale: avvio, consigli, aggiornamenti, aiuto ----
function buildGeneral(main: HTMLElement): void {
  const g = setGroup(main, t('AVVIO E CONSIGLI'));
  switchRow(g,
    t(st.platform === 'darwin' ? 'Avvia al login' : st.platform === 'linux' ? 'Avvia all\'accesso' : 'Avvia con Windows'),
    st.autostart, on => void meq.setAutostart(on));
  // l'avviso sui medio-alti e sulle sibilanti sotto il grafico
  switchRow(g, t('Consigli sull\'equalizzazione'), st.settings.Tips, on => void meq.setTips(on),
    t('Avvisa quando alzi troppo le zone che affaticano l\'ascolto (2–6 kHz) o fanno fischiare le "s"'));
  buildUpdates(setGroup(main, t('AGGIORNAMENTI')));
  const h = setGroup(main, t('AIUTO'));
  setRow(h, t('Diagnostica'), t('Un file con versione, impostazioni e registro, da mandare a chi ti aiuta'))
    .appendChild(rowBtn(t('Esporta…'), () => { closeSettingsPanel(); void meq.exportDiagnostics(); }));
  setRow(h, t('Guida'), t('I punti principali dell\'app, uno alla volta'))
    .appendChild(rowBtn(t('Rivedi'), () => { closeSettingsPanel(); tour.start(); }));
}

// ---- audio: dove suona, VB-CABLE e motore, loudness ----
function buildAudio(main: HTMLElement, hasCable: boolean): void {
  const pa = st.perApp;
  if (pa.supported) {
    if (pa.fallback) {
      main.appendChild(el('p', 'set-note warn', t('Non disponibile su questa uscita: {why}', { why: pa.fallback })));
    } else if (!(pa.running && pa.output)) {
      main.appendChild(el('p', 'set-note', t('Avvio…')));
    }
    // il formato non si ripete qui: si legge già in basso nella finestra, accanto all'uscita
    buildOutputs(main);
  }
  if (st.setup.supported) {
    const g = setGroup(main, t('CONFIGURAZIONE'));
    const r = setRow(g, t('VB-CABLE e motore audio'), hasCable
      ? t('Tutto l\'audio del PC passa da MinimalEQ')
      : t('Serve VB-CABLE (gratuito) perché l\'audio del PC passi da MinimalEQ: lo installo io.'));
    r.appendChild(!setupPending() && hasCable ? pill(t('Pronto'), ICONS.check, 'ok') : pill(t('Da completare'), ICONS.alert, 'warn'));
    r.appendChild(rowBtn(hasCable ? t('Apri…') : t('Installa…'), () => openSetup()));
  }
  // lo spettro dal vivo non sta qui: ha il suo pulsante sul grafico. In fondo il loudness (solo
  // se acceso): "Di solito ascolto"
  buildLoudnessLevel(main);
}

// ---- giochi e overlay: l'indicatore del profilo e i tasti rapidi ----
function buildGames(main: HTMLElement): void {
  switchRow(setGroup(main), t('Indicatore sopra i giochi'), st.settings.Overlay, on => void meq.setOverlay(on),
    t('Un quadratino in alto a destra quando suona il profilo di un gioco o di un\'app (non il predefinito): verde quando l\'EQ suona'));
  keysBox(main);
}

// ---- supporto: quante volte torna il messaggio, Ko-fi e la recensione ----
function buildSupport(main: HTMLElement): void {
  const g = setGroup(main, t('MESSAGGIO DI SUPPORTO'));
  const every = donateEvery();
  for (const [d, label] of DONATE_CHOICES) {
    pickRow(g, t(label), every === d, () => { setDonateEvery(d); armDonate(); buildSettingsPanel(); });
  }
  main.appendChild(el('p', 'set-note', t('La prima volta compare dopo 7 giorni di uso, mai all\'avvio e mai sopra un gioco.')));
  const s = setGroup(main, t('SOSTIENI MINIMALEQ'));
  setRow(s, 'Ko-fi', t('Una donazione aiuta a tenerlo aggiornato'))
    .appendChild(rowBtn(t('Dona…'), () => void meq.openLink('donate'), true, ICONS.cup));
  if (STORE_REVIEW) {
    setRow(s, 'Microsoft Store', t('Una recensione aiuta altre persone a trovarlo'))
      .appendChild(rowBtn(t('Recensione…'), () => void meq.openLink('review'), false, ICONS.star));
  }
}

// Cuffie: la correzione del proprio modello, presa da autoeq.app. MinimalEQ non contiene misure:
// il pulsante con le cuffie (accanto all'analisi) apre un pannellino con i tre passi: il sito,
// quale formato scegliere, il file da caricare. La correzione vale sotto tutti i profili
function openHpPanel(): void {
  closePanels();
  const panel = $('hpPanel');
  buildHpPanel();
  panel.hidden = false;
  placePanel(panel, $('hpBtn'), true, 340);
  $('hpBtn').setAttribute('aria-expanded', 'true');
}

function closeHpPanel(): void {
  $('hpPanel').hidden = true;
  $('hpBtn').setAttribute('aria-expanded', 'false');
}

// Pannello «Le tue cuffie», nello stile delle impostazioni: gruppi di righe con il controllo a
// destra. Con le cuffie caricate: il nome con l'interruttore, bassi e acuti personali, crossfeed e
// «Solo su …», poi «Cambia modello» e «Togli». Senza: i 3 passi di AutoEQ e il riquadro del file.
// Un file trascinato si può lasciare ovunque sul pannello.

// Bassi e acuti personali sopra la correzione: la curva di AutoEQ va bene per la media, ma
// quanti bassi e acuti piacciono cambia un po' da persona a persona (studi Harman). Così la si
// aggiusta al proprio gusto invece di spegnerla del tutto
function hpToneRows(group: HTMLElement, h: Headphones, dim: boolean): HTMLButtonElement {
  const label = (v: number) => v === 0 ? t('come la misura') : `${v > 0 ? '+' : '−'}${Math.abs(v).toFixed(1)} dB`;
  const values = { bass: h.Bass ?? 0, treble: h.Treble ?? 0 };
  const reset = el('button', 'hp-reset', t('Torna alla misura'));
  reset.type = 'button';
  const sync = () => { reset.hidden = values.bass === 0 && values.treble === 0; };
  const row = (name: string, key: 'bass' | 'treble', title: string) => {
    const rw = setRow(group, name);
    if (dim) rw.classList.add('dim');
    rw.title = title;
    const val = el('span', 'set-val', label(values[key]));
    const range = el('input');
    range.type = 'range';
    range.className = 'set-range';
    range.min = '-3'; range.max = '3'; range.step = '0.5';
    range.value = String(values[key]);
    range.setAttribute('aria-label', name);
    range.addEventListener('input', () => { values[key] = Number(range.value); val.textContent = label(values[key]); sync(); });
    range.addEventListener('change', () => void meq.setHeadphonesTone(values.bass, values.treble));
    rw.append(range, val);
  };
  row(t('Bassi'), 'bass', t('Bassi in più o in meno rispetto alla correzione delle cuffie (sotto i 105 Hz)'));
  row(t('Acuti'), 'treble', t('Acuti in più o in meno rispetto alla correzione delle cuffie (sopra i 10 kHz)'));
  reset.addEventListener('click', () => void meq.setHeadphonesTone(0, 0));
  sync();
  return reset;
}

// il file di AutoEQ: dal riquadro, o lasciato ovunque sul pannello
function hpTakeFile(dt: DataTransfer | null): void {
  const file = dt?.files[0];
  if (!file) return;
  if (file.size > 64 * 1024) { void meq.dropHeadphones(file.name, ''); return; }
  void file.text().then(text => meq.dropHeadphones(file.name, text)).catch(() => {});
}

function buildHpPanel(): void {
  const panel = $('hpPanel');
  panel.replaceChildren();
  const s = st.settings;
  const pa = st.perApp;
  const h = s.Headphones;
  // l'uscita delle cuffie: quella scelta, o quella che suona adesso (se si sa)
  const bound = s.HeadphonesOutput;
  const now = pa.outputId && pa.output ? pa.output : '';
  const outName = bound ? shortOutput(bound.Name) : now ? shortOutput(now) : t('questa uscita');
  const paused = !!h && h.On && !!bound && !!pa.outputId && pa.outputId !== bound.Id;

  const head = el('div', 'hp-head');
  const ic = el('span', 'hp-head-ic');
  ic.appendChild(svgIcon(ICONS.headphones));
  head.append(ic, el('span', 'hp-head-title', t('Le tue cuffie')));
  if (paused) head.appendChild(pill(t('in pausa'), undefined, 'warn'));
  panel.appendChild(head);

  const link = () => {
    const b = el('button', 'hp-link', 'autoeq.app');
    b.type = 'button';
    b.addEventListener('click', ev => { ev.preventDefault(); ev.stopPropagation(); void meq.openLink('autoeq'); });
    return b;
  };

  if (h) {
    const g = setGroup(panel);
    const desc = paused
      ? t('Ora suona {out}: tornano quando ricolleghi {hp}', { out: shortOutput(pa.output) || t('un\'altra uscita'), hp: outName })
      : t('Correzione AutoEQ, sotto tutti i profili');
    switchRow(g, h.Name, h.On, on => void meq.setHeadphonesOn(on), desc);
    const nameRow = g.lastElementChild as HTMLElement;
    nameRow.title = t('Raddrizza i difetti delle tue cuffie (misure di AutoEQ). Vale sotto tutti i profili: con il confronto A/B senti la differenza');
    if (paused) nameRow.classList.add('warn');
    panel.appendChild(hpToneRows(g, h, paused || !h.On));
  } else {
    panel.appendChild(el('p', 'hp-intro', t('Correggi i difetti delle tue cuffie con le misure di AutoEQ. Vale sotto tutti i profili.')));
    const g = setGroup(panel);
    const steps = el('div', 'hp-steps');
    const step = (n: string, ...body: Array<Node | string>) => {
      const rw = el('div', 'hp-step');
      const txt = el('span', 'hp-text');
      txt.append(...body);
      rw.append(el('span', 'hp-num', n), txt);
      steps.appendChild(rw);
    };
    step('1', t('Cerca il tuo modello su') + ' ', link());
    step('2', t('Scegli «EqualizerAPO ParametricEq» e scarica il profilo'));
    step('3', t('Trascinalo qui sotto, o clicca per sceglierlo'));
    const drop = el('button', 'hp-drop');
    drop.type = 'button';
    drop.title = t('Trascina qui il file scaricato, oppure clicca per sceglierlo');
    drop.append(svgIcon(ICONS.upload), el('span', '', t('Trascina qui il file')));
    drop.addEventListener('click', () => { closeHpPanel(); void meq.importHeadphones(); });
    g.append(steps, drop);
  }

  // Crossfeed e «Solo su …»: ci vuole il motore di MinimalEQ (l'audio passa da lì)
  if (pa.supported) {
    const g = setGroup(panel);
    switchRow(g, t('Crossfeed'), s.Crossfeed === true, on => void meq.setCrossfeed(on), t('Meno fatica con i brani mixati molto larghi'));
    (g.lastElementChild as HTMLElement).title = t('Un po\' dei bassi di ogni lato passa nell\'altro orecchio, come con le casse: meno fatica con i brani mixati molto larghi. Il suono al centro non cambia');
    if (h) {
      switchRow(g, t('Solo su {out}', { out: outName }), !!bound, on => void meq.setHeadphonesOnlyHere(on), t('Sulle casse si spegne da sola'));
      const only = g.lastElementChild as HTMLElement;
      only.title = t('Correzione, bassi e acuti e crossfeed valgono solo su questa uscita: sulle casse o sul monitor si spengono da soli, e tornano quando ricolleghi le cuffie');
      // senza un'uscita conosciuta non si può legare a niente
      if (!bound && !now) { only.classList.add('dim'); only.querySelector('input')!.disabled = true; }
    }
  }

  if (h) {
    const g = setGroup(panel, t('ALTRE CUFFIE'));
    const change = setRow(g, t('Cambia modello'));
    const small = el('small', '');
    small.append(t('Trascina qui il file di') + ' ', link());
    change.firstElementChild!.appendChild(small);
    change.appendChild(rowBtn(t('Carica file…'), () => { closeHpPanel(); void meq.importHeadphones(); }));
    const rm = setRow(g, t('Togli la correzione'));
    rm.classList.add('quiet');
    const x = el('button', 'hp-remove', t('Togli'));
    x.type = 'button';
    x.addEventListener('click', () => void meq.removeHeadphones());
    rm.appendChild(x);
  }

  // il file trascinato: tutto il pannello è la zona dove lasciarlo
  const over = el('div', 'hp-over');
  over.append(svgIcon(ICONS.upload), el('span', '', h ? t('Lascia qui per cambiare cuffie') : t('Lascia qui il file')));
  if (h) over.appendChild(el('small', '', t('Le regolazioni di bassi e acuti ripartono da zero')));
  panel.appendChild(over);
}

function wireHpDrop(): void {
  const panel = $('hpPanel');
  let depth = 0;
  const files = (e: DragEvent) => !!e.dataTransfer && Array.from(e.dataTransfer.types).includes('Files');
  panel.addEventListener('dragenter', e => { if (!files(e)) return; e.preventDefault(); depth++; panel.classList.add('drag'); });
  panel.addEventListener('dragover', e => { if (files(e)) e.preventDefault(); });
  panel.addEventListener('dragleave', () => { depth = Math.max(0, depth - 1); if (depth === 0) panel.classList.remove('drag'); });
  panel.addEventListener('drop', e => {
    e.preventDefault();
    depth = 0;
    panel.classList.remove('drag');
    hpTakeFile(e.dataTransfer);
  });
}

// Loudness: "di solito ascolto", per chi tiene Windows al massimo e abbassa dentro le app
// (quel volume MinimalEQ non lo vede). Vale il più alto tra questo e il volume di Windows
function buildLoudnessLevel(main: HTMLElement): void {
  if (!st.settings.Loudness) return;
  const g = setGroup(main, t('LOUDNESS'));
  const r = setRow(g, t('Di solito ascolto'));
  r.title = t('Se tieni il volume di Windows al massimo e abbassi dentro le app, dimmi qui quanto piano ascolti di solito. Se abbassi Windows, MinimalEQ lo vede da sé: vale il più piano dei due.');
  const val = el('span', 'set-val', t('{db} dB più piano', { db: Math.round(st.settings.LoudnessLevel) }));
  const range = el('input');
  range.type = 'range';
  range.className = 'set-range';
  range.min = '0'; range.max = '40'; range.step = '1';
  range.value = String(st.settings.LoudnessLevel);
  range.setAttribute('aria-label', t('Di solito ascolto: quanto più piano del volume pieno'));
  range.addEventListener('input', () => { val.textContent = t('{db} dB più piano', { db: range.value }); });
  range.addEventListener('change', () => void meq.setLoudness(true, Number(range.value)));
  r.append(range, val);
}

// ---------- aggiornamenti ----------
//
// Una riga che dice a che punto siamo e, quando serve, un bottone solo. Lo scaricamento e la
// firma li verifica il processo nativo: qui si vede soltanto il risultato.

function buildUpdates(group: HTMLElement): void {
  const busy = upd.phase === 'checking' || upd.phase === 'downloading' || upd.phase === 'installing';
  const pct = upd.percent ?? 0;
  const line: Record<UpdateState['phase'], string> = {
    idle: '',
    checking: t('Controllo…'),
    current: t('È l\'ultima'),
    available: t('Versione {v} disponibile.', { v: upd.version ?? '' }),
    downloading: t('Scarico la versione {v}… {pct}%', { v: upd.version ?? '', pct }),
    installing: t('Installo: MinimalEQ si chiude e si riapre da sé.'),
    error: upd.error ?? t('Controllo non riuscito.'),
  };
  const r = setRow(group, t('Versione {v}', { v: st.version }), line[upd.phase] || undefined);
  if (upd.phase === 'error') r.classList.add('warn');
  if (upd.phase === 'available') r.appendChild(rowBtn(t('Aggiorna ora'), () => void meq.updateInstall(), true));
  else if (!busy) r.appendChild(rowBtn(t('Controlla'), () => void meq.updateCheck()));
}

// Una versione nuova si annuncia una volta sola, e solo con la finestra davanti agli occhi: a
// finestra chiusa l'avviso lo ha già dato l'area di notifica.
function onUpdate(u: UpdateState): void {
  upd = u;
  if (!$('settingsPanel').hidden) buildSettingsPanel();
  if (u.phase === 'available' && u.announce > announced) announce();
}

function announce(): void {
  if (document.hidden) { announcePending = true; return; }
  announcePending = false;
  announced = upd.announce;
  const notes = upd.notes?.trim();
  dialogs.ask({
    title: t('Versione {v} disponibile', { v: upd.version ?? '' }),
    message: notes
      ? notes.slice(0, 400)
      : t('Scarico e installo io: MinimalEQ si chiude e si riapre come l\'hai lasciata, con i suoi profili.'),
    buttons: [t('Aggiorna ora'), t('Più tardi')],
    danger: false,
  }, i => { if (i === 0) void meq.updateInstall(); });
}

// MinimalEQ è gratis: ogni tanto (vedi donate.ts) chiede una donazione su Ko-fi. Solo con la
// finestra davanti da almeno 30 secondi e niente altro aperto: mai all'avvio, mai sopra un gioco.
const DONATE_AFTER_MS = 30_000;
let donateTimer = 0;

function armDonate(): void {
  window.clearTimeout(donateTimer);
  if (document.hidden || !donateDue()) return;
  donateTimer = window.setTimeout(askDonate, DONATE_AFTER_MS);
}

// c'è qualcosa aperto sopra la finestra principale
function uiBusy(): boolean {
  return tour.open || analysis.open || picker.open || dialogs.open || !$('setup').hidden || !$('supportAsk').hidden || panelOpen();
}

function askDonate(): void {
  if (document.hidden || !donateDue()) return;
  // occupato: si riprova fra un po', sempre a finestra davanti
  if (uiBusy()) { armDonate(); return; }
  donateShown();
  openSupportAsk();
}

// «Supporta MinimalEQ!»: Ko-fi e, quando l'app è sul Microsoft Store, la recensione. «Ho già
// donato» vale «Mai»; «Più tardi», Esc e il clic fuori la richiudono fino alla prossima volta
function openSupportAsk(): void {
  $('supText').textContent = STORE_REVIEW
    ? t('Ti piace MinimalEQ? Puoi supportare lo sviluppo donando su Ko-fi oppure lasciando una recensione.')
    : t('Ti piace MinimalEQ? Puoi supportare lo sviluppo donando su Ko-fi.');
  $('supReview').hidden = !STORE_REVIEW;
  $('supportAsk').hidden = false;
  $('supKofi').focus();
}

function closeSupportAsk(): void {
  $('supportAsk').hidden = true;
}

function wireSupportAsk(): void {
  const box = $('supportAsk');
  $('supKofi').addEventListener('click', () => { closeSupportAsk(); void meq.openLink('donate'); });
  $('supReview').addEventListener('click', () => { closeSupportAsk(); void meq.openLink('review'); });
  $('supDone').addEventListener('click', () => { setDonateEvery(0); closeSupportAsk(); });
  $('supLater').addEventListener('click', () => closeSupportAsk());
  box.addEventListener('pointerdown', e => { e.stopPropagation(); if (e.target === box) closeSupportAsk(); });
  // finché è aperta la tastiera resta dentro: Tab gira sui suoi pulsanti, Esc = «Più tardi»
  box.addEventListener('keydown', e => {
    e.stopPropagation();
    if (e.key === 'Escape') { e.preventDefault(); closeSupportAsk(); return; }
    if (e.key !== 'Tab') return;
    const btns = Array.from(box.querySelectorAll<HTMLButtonElement>('button')).filter(b => !b.hidden);
    const i = btns.indexOf(document.activeElement as HTMLButtonElement);
    const next = btns[(i + (e.shiftKey ? -1 : 1) + btns.length) % btns.length];
    if (next) { e.preventDefault(); next.focus(); }
  });
}

// Dove vuoi sentire l'audio: lo decide MinimalEQ, non più il menu del volume di Windows (che
// ormai punta al cavo). Il cavo stesso non è una scelta: l'audio tornerebbe su se stesso.
function buildOutputs(main: HTMLElement): void {
  const pa = st.perApp;
  const outs = pa.devices.filter(d => !d.cable);
  if (outs.length === 0) return;
  // con tante uscite l'elenco scorre dentro di sé
  const list = setGroup(main, t('USCITA · DOVE VUOI SENTIRE L\'AUDIO'));
  list.classList.add('out-list');
  // l'uscita scelta è staccata (DAC spento, cuffie Bluetooth sconnesse): resta in cima, segnata,
  // così sai che il suono tornerà lì appena la ricolleghi — e intanto vedi da dove esce adesso
  const gone = pa.chosenId && pa.chosenName && !outs.some(d => d.id === pa.chosenId);
  if (gone) {
    const b = pickRow(list, shortOutput(pa.chosenName), true, null, false);
    b.appendChild(pill(t('non collegata'), ICONS.alert, 'warn'));
    b.title = `${pa.chosenName}\n${t('MinimalEQ ci torna da solo appena la ricolleghi.')}`;
  }
  for (const d of outs) {
    const here = gone ? d.id === pa.outputId : d.id === (pa.chosenId || pa.outputId);
    const b = pickRow(list, shortOutput(d.name), here && !gone, () => void meq.setOutput(d.id));
    b.title = d.name;
    if (here && gone) b.appendChild(pill(t('suona qui ora'), ICONS.wave));
  }
}

// "Altoparlanti (Creative Pebble Pro)" -> "Creative Pebble Pro": stessa regola del Rust
// (`short_output_name`), perché il nome lungo lo si legge nel suggerimento.
const GENERIC_OUTPUTS = new Set([
  'altoparlanti', 'speakers', 'speaker', 'cuffie', 'cuffia', 'headphones', 'headphone',
  'headset', 'auricolari', 'earphones', 'dispositivo audio', 'audio device', 'uscita audio',
  'audio output', 'uscita linea', 'line out', 'digital output', 'uscita digitale',
]);

function shortOutput(name: string): string {
  const n = name.trim();
  const i = n.indexOf(' (');
  if (i < 0 || !n.endsWith(')')) return n;
  const head = n.slice(0, i).trim();
  const tail = n.slice(i + 2, -1).trim();
  if (!tail) return head || n;
  return !head || GENERIC_OUTPUTS.has(head.toLowerCase()) ? tail : head;
}

function buildTheme(main: HTMLElement): void {
  const theme = themeOf(st.settings);
  const wave = waveOf(st.settings);
  const seg = el('div', 'seg');
  seg.setAttribute('role', 'radiogroup');
  seg.setAttribute('aria-label', t('Tema'));
  for (const [id, label] of [['dark', 'Scuro'], ['light', 'Chiaro'], ['oled', 'OLED nero']] as Array<[ThemeName, string]>) {
    const b = el('button', 'seg-btn' + (theme === id ? ' on' : ''), t(label));
    b.type = 'button';
    b.setAttribute('role', 'radio');
    b.setAttribute('aria-checked', String(theme === id));
    b.addEventListener('click', () => void meq.setLook(id, wave));
    seg.appendChild(b);
  }
  setRow(setGroup(main, t('TEMA')), '').replaceChildren(seg);
  const sw = el('div', 'swatches');
  for (const w of WAVES) {
    const b = el('button', 'swatch' + (w.name === wave ? ' sel' : ''));
    b.type = 'button';
    b.title = t(w.name);
    b.setAttribute('aria-label', t(w.name));
    const dot = el('span');
    dot.style.background = `rgb(${w.rgb.join(',')})`;
    b.appendChild(dot);
    b.addEventListener('click', () => void meq.setLook(theme, w.name));
    sw.appendChild(b);
  }
  setGroup(main, t('COLORE DELLE ONDE')).appendChild(sw);
  main.appendChild(el('p', 'set-note', t('Il logo di MinimalEQ resta arancione con ogni colore.')));
}

// ---------- eventi ----------

function wire(): void {
  $('profileBtn').addEventListener('click', () => ($('profilePanel').hidden ? openProfilePanel() : closeProfilePanel()));
  $('gear').addEventListener('click', () => ($('settingsPanel').hidden ? openSettingsPanel() : closeSettingsPanel()));
  $('setClose').addEventListener('click', () => closeSettingsPanel());
  wireSupportAsk();
  wireHpDrop();

  // pannelli: si chiudono con clic fuori, Esc o ridimensionando la finestra
  document.addEventListener('pointerdown', e => {
    const tgt = e.target as Node;
    if (profActions && !profActions.contains(tgt) && !(tgt instanceof Element && tgt.closest('.prof-more'))) closeProfActions();
    if (!$('profilePanel').hidden && !$('profilePanel').contains(tgt) && !$('profileBtn').contains(tgt) && !profActions?.contains(tgt)) closeProfilePanel();
    // impostazioni: si chiudono cliccando sullo sfondo scurito, fuori dalla finestra
    if (tgt === $('settingsPanel')) closeSettingsPanel();
    if (!$('hpPanel').hidden && !$('hpPanel').contains(tgt) && !$('hpBtn').contains(tgt)) closeHpPanel();
  });
  document.addEventListener('keydown', e => {
    if (e.key !== 'Escape' || renaming || dialogs.open) return;
    if (picker.open) { picker.close(); return; }
    if (profActions) { closeProfActions(); return; }
    if (analysis.open) { analysis.close(); return; }
    if (!$('setup').hidden) { closeSetup(); return; }
    closePanels();
  });
  window.addEventListener('resize', () => { closeProfilePanel(); closeHpPanel(); });
  // la versione nuova trovata a finestra chiusa si annuncia quando la finestra torna davanti
  document.addEventListener('visibilitychange', () => {
    if (!document.hidden && announcePending && upd.phase === 'available') announce();
    armDonate();
  });

  const nameBox = $<HTMLInputElement>('nameBox');
  const commitName = async () => {
    const to = nameBox.value.trim();
    if (!to || to === sel.Name || nameBox.readOnly) { nameBox.value = shownName(sel.Name); return; }
    const ok = await meq.rename(sel.Name, to);
    if (!ok) nameBox.value = shownName(sel.Name);
  };
  nameBox.addEventListener('keydown', e => {
    if (e.key === 'Enter') { e.preventDefault(); nameBox.blur(); }
    else if (e.key === 'Escape') { nameBox.value = shownName(sel.Name); nameBox.blur(); }
  });
  nameBox.addEventListener('blur', () => void commitName());

  $<HTMLInputElement>('tAuto').addEventListener('change', e => void meq.setAutoSwitch((e.target as HTMLInputElement).checked));
  $<HTMLInputElement>('tPower').addEventListener('change', e => void meq.setProfileOn(sel.Name, (e.target as HTMLInputElement).checked));
  $<HTMLInputElement>('tLoud').addEventListener('change', e => void meq.setEqualLoudness((e.target as HTMLInputElement).checked));
  $<HTMLInputElement>('tLoudness').addEventListener('change', e => {
    const on = (e.target as HTMLInputElement).checked;
    void meq.setLoudness(on, st.settings.LoudnessLevel);
    // acceso il loudness, si apre il menu su Audio: lì c'è "Di solito ascolto", da regolare subito
    if (on) {
      setOpenSection('audio');
      openSettingsPanel();
    }
  });

  // "Reset" azzera tutte le bande del profilo mostrato (resta da salvare: si può annullare)
  $('smartBtn').addEventListener('click', () => openAnalysis());
  $('hpBtn').addEventListener('click', () => ($('hpPanel').hidden ? openHpPanel() : closeHpPanel()));

  // profilo default: la copia (tra i profili utente) si apre subito, pronta da modificare
  $('presetCopy').addEventListener('click', () => void meq.duplicate(sel.Name));
  $('resetBtn').addEventListener('click', () => {
    const bands: Band[] = sel.Bands.map(b => ({ ...b, Gain: 0, Q: DEFAULT_Q }));
    sel.Bands = bands;
    // la curva scende a zero sotto i tuoi occhi: si vede che cosa ha fatto il pulsante
    graph.setBands(bands, true);
    updatePreamp();
    updateReset();
    sendEdit(sel.Name, { bands }, true);
  });

  $<HTMLInputElement>('tAutoPre').addEventListener('change', e => {
    const on = (e.target as HTMLInputElement).checked;
    // spegnendolo si parte dal valore che era già in uso
    const patch: EditPatch = on ? { autoPreamp: true } : { autoPreamp: false, preamp: Math.round(shownPreamp() * 10) / 10 };
    sel.AutoPreamp = on;
    if (patch.preamp !== undefined) sel.Preamp = patch.preamp;
    updatePreamp(true);
    sendEdit(sel.Name, patch, true);
  });

  const preNum = $<HTMLInputElement>('preNum');
  const setPre = (v: number) => {
    if (!Number.isFinite(v) || sel.AutoPreamp) return;
    const clean = Math.round(Math.max(LIMITS.preampMin, Math.min(LIMITS.preampMax, v)) * 10) / 10;
    sel.Preamp = clean;
    preNum.value = fmtNum(clean);
    updatePreamp();
    sendEdit(sel.Name, { preamp: clean }, true);
  };
  const parse = (s: string) => Number.parseFloat(s.replace(',', '.'));
  preNum.addEventListener('change', () => setPre(parse(preNum.value)));
  preNum.addEventListener('keydown', e => {
    if (e.key === 'ArrowUp' || e.key === 'ArrowDown') { e.preventDefault(); setPre(sel.Preamp + (e.key === 'ArrowUp' ? 0.5 : -0.5)); }
    else if (e.key === 'Enter') preNum.blur();
  });
  $('preUp').addEventListener('click', () => setPre(sel.Preamp + 0.5));
  $('preDown').addEventListener('click', () => setPre(sel.Preamp - 0.5));

  // dove c'è il catalogo (Windows) si apre il selettore con icone; altrove la scelta del file
  $('addApp').addEventListener('click', () => {
    if (st.platform === 'win32') picker.show(sel.Name);
    else void meq.addApps(sel.Name);
  });

  // salva / annulla: anche con Ctrl+S e Ctrl+Z (se non stai scrivendo in un campo)
  const save = () => { if (st.dirty.includes(sel.Name)) void meq.saveProfile(sel.Name); };
  // annullando, la curva torna all'ultimo salvataggio trasformandosi: si vede cosa si è ripreso
  const revert = () => {
    if (!st.dirty.includes(sel.Name)) return;
    morphOnce = true;
    void meq.revertProfile(sel.Name);
  };
  $('saveBtn').addEventListener('click', save);
  $('revertBtn').addEventListener('click', revert);
  document.addEventListener('keydown', e => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey || !$('setup').hidden || analysis.open || picker.open || tour.open) return;
    const k = e.key.toLowerCase();
    if (k === 's') { e.preventDefault(); save(); }
    else if (k === 'z' && !(document.activeElement instanceof HTMLInputElement)) { e.preventDefault(); revert(); }
  });

  $('specBtn').addEventListener('click', () => void meq.setSpectrum(!st.settings.Spectrum));
  wireCompare();
  meq.onSpectrum(levels => { if (st?.settings.Spectrum && specLive()) graph.setSpectrum(levels); });
  $('backendBtn').addEventListener('click', () => {
    if (setupPending()) openSetup();
    else if (st.backend.action) void meq.backendAction(st.backend.action.id);
  });
  $('setupClose').addEventListener('click', () => closeSetup());
  $('vbLink').addEventListener('click', () => void meq.openLink('vb-cable'));
  $('setup').addEventListener('pointerdown', e => { if (e.target === $('setup')) closeSetup(); });

  window.matchMedia('(resolution: 1dppx)').addEventListener('change', () => graph.refreshColors());
  buildHint();
}

// I gesti del grafico, una pill per gesto: non cambiano mai, si disegnano una volta sola.
// Nelle prime HINT_OPENS aperture restano sempre in vista; poi compaiono solo sul grafico (CSS
// `hint-quiet`): a quel punto i gesti si conoscono e cinque pill fisse sarebbero solo rumore.
const HINT_OPENS = 10;
function buildHint(): void {
  let opens = HINT_OPENS;
  try {
    opens = Number(localStorage.getItem('meq.opens')) || 0;
    localStorage.setItem('meq.opens', String(opens + 1));
  } catch { /* senza memoria si comportano come dopo le prime aperture */ }
  document.body.classList.toggle('hint-quiet', opens >= HINT_OPENS);
  $('hint').append(
    pill(t('Trascina per alzare e abbassare'), ICONS.drag),
    pill(t('Ctrl: passi fini'), ICONS.keys),
    pill(t('Rotella: larghezza'), ICONS.wheel),
    pill(t('Doppio clic: azzera'), ICONS.tap),
    pill(t('Tasto destro: tipo di filtro'), ICONS.tap),
  );
}

async function init(): Promise<void> {
  // la lingua prima di disegnare qualsiasi cosa: i testi fissi della pagina e quelli di wire()
  const first = await meq.getState();
  setLang(first.lang);
  translatePage();
  wire();
  meq.onState(render);
  meq.onUpdate(onUpdate);
  render(first);
  // lo stato degli aggiornamenti c'è già se un controllo è passato prima che la pagina aprisse
  // (es. riaprendo la finestra dall'area di notifica)
  onUpdate(await meq.updateState());
  $('graph').focus({ preventScroll: true });
  donateInit();
  armDonate();
  new Visitor(meq, uiBusy).start();
}

void init();

// Confronto A/B: finché tieni premuto il pulsante sul grafico (o Spazio/Invio su di lui) senti
// l'audio originale; lasciando torna il profilo. Niente si salva: è solo per ascoltare la differenza
function wireCompare(): void {
  const b = $<HTMLButtonElement>('abBtn');
  let on = false;
  const set = (v: boolean) => {
    if (on === v) return;
    on = v;
    b.setAttribute('aria-pressed', String(v));
    void meq.setCompare(v);
  };
  b.addEventListener('pointerdown', e => { if (e.button !== 0) return; b.setPointerCapture(e.pointerId); set(true); });
  for (const ev of ['pointerup', 'pointercancel', 'lostpointercapture'] as const) b.addEventListener(ev, () => set(false));
  b.addEventListener('keydown', e => { if ((e.key === ' ' || e.key === 'Enter') && !e.repeat) { e.preventDefault(); set(true); } });
  b.addEventListener('keyup', e => { if (e.key === ' ' || e.key === 'Enter') { e.preventDefault(); set(false); } });
  b.addEventListener('blur', () => set(false));
  // finestra che perde il fuoco a pulsante premuto: si torna sempre al profilo
  window.addEventListener('blur', () => set(false));
}
