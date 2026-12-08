// Interfaccia di MinimalEQ. Nessun accesso a Node: parla col processo principale solo tramite window.meq.
import type { AppState, EditPatch, MeqApi, ProfileView, UpdateState } from '../shared/api';
import { appProfile, DEFAULT_Q, LIMITS, themeOf, waveColors, waveOf, WAVES, type Band, type HotKeys, type Profile, type ThemeName } from '../shared/model';
import { fmtGain } from '../shared/dsp';
import { fatigueWarning } from '../shared/zones';
import { untouchedFromAnalysis } from './fromAnalysis';
import { EqGraph } from './graph';
import { AnalysisDialog } from './analysis';
import { AppPicker } from './picker';
import { AppInfo } from './appinfo';
import { MessageDialogs } from './dialog';
import { Tour, tourSeen } from './tour';
import { donateDone, donateDue, donateInit, donateShown } from './donate';
import { $, el, ICONS, pill, svgIcon } from './ui';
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
let tourPrevSection: SettingsSection | null | undefined;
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
  closeProfilePanel();
  closeSettingsPanel();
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
  if (analysis.open || picker.open || dialogs.open || !$('profilePanel').hidden || !$('settingsPanel').hidden) return;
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
  $('preLabel').textContent = `Preamp   ${fmtGain(pre)} dB`;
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
    b.appendChild(el('span', 'x', '✕'));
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
  closeProfilePanel();
  closeSettingsPanel();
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
  sum.textContent = s.ready ? `●  ${t('Tutto pronto: l\'EQ è attivo su tutto l\'audio.')}` : busy ? t('Un momento…') : '';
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

function placePanel(panel: HTMLElement, anchor: HTMLElement, alignRight: boolean): void {
  const r = anchor.getBoundingClientRect();
  const top = r.bottom + 4;
  panel.style.top = `${top}px`;
  panel.style.left = alignRight ? `${r.right - 300}px` : `${r.left + 4}px`;
  // il pannello finisce dentro la finestra: quello che avanza lo scorre lui, non esce di sotto
  panel.style.maxHeight = `${Math.max(160, window.innerHeight - top - 12)}px`;
}

function openProfilePanel(): void {
  closeSettingsPanel();
  const panel = $('profilePanel');
  buildProfilePanel();
  panel.hidden = false;
  placePanel(panel, $('profileBtn'), true);
  $('profileBtn').setAttribute('aria-expanded', 'true');
}

function closeProfilePanel(): void {
  if (renaming) commitPanelRename();
  $('profilePanel').hidden = true;
  $('profileBtn').setAttribute('aria-expanded', 'false');
}

function buildProfilePanel(renameAfter?: string): void {
  const panel = $('profilePanel');
  // due parti: i profili default (il predefinito e quelli pronti) e, sotto, i profili utente
  panel.replaceChildren(el('span', 'caps', t('PROFILI DEFAULT')));
  renaming = null;
  // Il predefinito (l'audio di base) sta sempre in cima e non si elimina
  const def = st.settings.DefaultProfile;
  // Famiglie: i profili che condividono un'app (es. Gray Zone · PvE e · PvP) stanno insieme,
  // sotto il nome dell'app; accanto a ciascuno, "in uso" o il pulsante per usarlo
  const others = st.settings.Profiles.filter(p => p.Name !== def);
  const placed = new Set<string>();
  const entries: Array<{ p: Profile; fam?: string; head?: string; group?: boolean }> = [];
  // «Profili default»: il predefinito per primo, poi i profili pronti (finché restano senza app)
  const presets = others.filter(p => p.Preset && p.Apps.length === 0);
  for (const p of st.settings.Profiles.filter(x => x.Name === def)) entries.push({ p, group: true });
  for (const p of presets) { placed.add(p.Name); entries.push({ p, group: true }); }
  for (const p of others) {
    if (placed.has(p.Name)) continue;
    const exe = p.Apps.find(a => others.filter(x => x.Apps.includes(a)).length > 1);
    if (!exe) { placed.add(p.Name); entries.push({ p }); continue; }
    const members = others.filter(x => x.Apps.includes(exe) && !placed.has(x.Name));
    members.forEach((m, i) => { placed.add(m.Name); entries.push({ p: m, fam: exe, head: i === 0 ? appInfo.look(exe).name : undefined }); });
  }
  let userShown = false;
  for (const { p, fam, head, group } of entries) {
    if (!group && !userShown) {
      userShown = true;
      panel.append(el('div', 'sep'), el('span', 'caps', t('PROFILI UTENTE')));
    }
    if (head && fam) panel.appendChild(famHead(fam, head));
    const row = el('div', 'row' + (p.Name === sel.Name ? ' sel' : '') + (fam ? ' fam' : ''));
    row.setAttribute('role', 'menuitem');
    row.tabIndex = 0;
    const dot = el('span', 'dot' + (isOn(p.Name) ? ' on' : ''));
    const label = el('span', 'label', shownName(p.Name));
    const tag = el('span', 'tag', st.dirty.includes(p.Name) ? t('non salvato') : p.Apps.length > 0 ? `${p.Apps.length} app` : '');
    const icons = el('span', 'icons');
    const mk = (d: string, title: string, fn: () => void) => {
      const b = el('button', 'icon');
      b.title = title;
      b.appendChild(svgIcon(d));
      b.addEventListener('click', ev => { ev.stopPropagation(); fn(); });
      icons.appendChild(b);
    };
    // il predefinito e i profili pronti restano come sono: si usano e si duplicano
    const view = viewOf(p.Name);
    const fixed = view?.locked ?? true;
    if (!fixed) mk(ICONS.pen, t('Rinomina'), () => startPanelRename(row, p.Name));
    mk(ICONS.copy, t('Duplica'), () => void meq.duplicate(p.Name));
    if (!fixed) mk(ICONS.share, t('Esporta in un file .meq da condividere'), () => void meq.exportProfile(p.Name));
    if (view?.canRemove) mk(ICONS.x, t('Elimina'), () => void meq.remove(p.Name));
    row.append(dot, label, tag);
    if (fam) {
      const using = appProfile(st.settings, fam)?.Name === p.Name;
      if (using) {
        const u = el('span', 'fam-use on', t('in uso'));
        u.title = t('{app} suona con questo profilo', { app: appInfo.look(fam).name });
        row.appendChild(u);
      } else {
        const u = el('button', 'fam-use', t('usa'));
        u.title = t('{app} suonerà con questo profilo (anche dal gioco: tasto «Passa al profilo successivo»)', { app: appInfo.look(fam).name });
        u.addEventListener('click', ev => { ev.stopPropagation(); void meq.chooseForApp(fam, p.Name); });
        row.appendChild(u);
      }
    } else if (p.Name === def || p.Apps.length === 0) {
      // il predefinito e i profili senza app: uno di loro suona per tutto il PC (le app senza un
      // profilo loro); «usa» sceglie quale
      const base = st.settings.BaseProfile ?? def;
      if (p.Name === base) {
        const u = el('span', 'fam-use on', t('in uso'));
        u.title = t('Tutto il PC suona con questo profilo, tranne le app che ne hanno uno loro');
        row.appendChild(u);
      } else {
        const u = el('button', 'fam-use', t('usa'));
        u.title = t('Fai suonare tutto il PC con questo profilo, tranne le app che ne hanno uno loro');
        // come scegliere il profilo: il menu si chiude e la finestra mostra quello che ora suona
        u.addEventListener('click', ev => { ev.stopPropagation(); void meq.setBaseProfile(p.Name); closeProfilePanel(); });
        row.appendChild(u);
      }
    }
    row.appendChild(icons);
    const pick = () => { void meq.select(p.Name); closeProfilePanel(); };
    row.addEventListener('click', pick);
    row.addEventListener('keydown', e => { if (e.key === 'Enter' && e.target === row) pick(); });
    panel.appendChild(row);
    if (renameAfter === p.Name) queueMicrotask(() => startPanelRename(row, p.Name));
  }
  panel.appendChild(el('div', 'sep'));
  const add = el('button', 'add-row', `+   ${t('Nuovo profilo')}`);
  add.addEventListener('click', async () => {
    const name = await meq.create();
    // lo stato col profilo nuovo arriva dal ticker: appena c'è, il pannello si apre sulla rinomina
    if (st.settings.Profiles.some(x => x.Name === name)) buildProfilePanel(name);
    else renameWhenListed = name;
  });
  const imp = el('button', 'add-row');
  imp.title = t('Importa uno o più profili da file .meq');
  imp.append(svgIcon(ICONS.load), document.createTextNode(t('Importa profilo')));
  imp.addEventListener('click', () => { closeProfilePanel(); void meq.importProfiles(); });
  const pair = el('div', 'add-pair');
  pair.append(add, imp);
  panel.appendChild(pair);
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
  row.querySelector('.tag')?.remove();
  row.querySelector('.icons')?.remove();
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
  closeProfilePanel();
  const panel = $('settingsPanel');
  buildSettingsPanel();
  panel.hidden = false;
  placePanel(panel, $('gear'), false);
  $('gear').setAttribute('aria-expanded', 'true');
}

function closeSettingsPanel(): void {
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

function keysBox(): HTMLElement {
  const box = el('div', 'keys');
  box.appendChild(el('div', 'keys-head', t('Tasti rapidi (anche mentre giochi)')));
  const err = el('div', 'keys-err');
  const rows: [keyof HotKeys, string][] = [
    ['Cycle', 'Passa al profilo successivo'],
    ['Compare', 'Confronto A/B (tieni premuto)'],
    ['Panel', 'Mostra / nascondi l\'analisi'], ['Start', 'Avvia l\'analisi'],
    ['Create', 'Ferma e crea il profilo'], ['Cancel', 'Annulla l\'analisi'],
  ];
  for (const [id, label] of rows) {
    const row = el('label', 'keys-row');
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
    row.append(el('span', '', t(label)), b);
    box.appendChild(row);
  }
  box.appendChild(err);
  return box;
}

// Il menu è diviso in quattro sezioni richiudibili, una aperta alla volta (si ricorda quale):
// così le voci che si toccano di rado non riempiono il menu.
type SettingsSection = 'general' | 'audio' | 'games' | 'look';
const OPEN_KEY = 'meq.settings.open';
let openSection: SettingsSection | null = (() => {
  try {
    const v = localStorage.getItem(OPEN_KEY);
    return v === 'general' || v === 'audio' || v === 'games' || v === 'look' ? v : v === 'none' ? null : 'general';
  } catch { return 'general'; }
})();

/** la sezione aperta (null = tutte chiuse), ricordata per la prossima volta */
function setOpenSection(id: SettingsSection | null): void {
  openSection = id;
  try { localStorage.setItem(OPEN_KEY, id ?? 'none'); } catch { /* resta per questa volta */ }
}

/** un interruttore del menu, con la spiegazione nel fumetto */
function toggleRow(label: string, checked: boolean, onChange: (on: boolean) => void, title?: string): HTMLElement {
  const wrap = el('div', 'settings-toggle');
  const lab = el('label', 'toggle');
  if (title) lab.title = title;
  const cb = el('input');
  cb.type = 'checkbox';
  cb.checked = checked;
  cb.addEventListener('change', () => onChange(cb.checked));
  lab.append(cb, el('span', 'track'), document.createTextNode(label));
  wrap.appendChild(lab);
  return wrap;
}

/** l'intestazione di una sezione (si apre e si chiude) e, se aperta, il suo contenuto */
function settingsSection(
  panel: HTMLElement, id: SettingsSection, title: string, hint: string, badge: boolean, build: (body: HTMLElement) => void,
): void {
  const open = openSection === id;
  const head = el('button', 'set-sec' + (open ? ' open' : ''));
  head.type = 'button';
  head.setAttribute('aria-expanded', String(open));
  head.append(el('span', 'set-sec-title', t(title)));
  if (badge) head.appendChild(el('span', 'check', '●'));
  head.append(el('span', 'set-sec-hint', open ? '' : hint), el('span', 'set-sec-arrow', '›'));
  head.addEventListener('click', () => {
    setOpenSection(open ? null : id);
    buildSettingsPanel();
    placePanel($('settingsPanel'), $('gear'), false);
  });
  panel.appendChild(head);
  if (!open) return;
  const body = el('div', 'set-body');
  build(body);
  panel.appendChild(body);
}

function buildSettingsPanel(): void {
  const panel = $('settingsPanel');
  panel.replaceChildren();
  const pa = st.perApp;
  const hasCable = !pa.supported || pa.devices.some(d => d.cable);
  const themeName: Record<ThemeName, string> = { dark: t('Scuro'), light: t('Chiaro'), oled: t('OLED nero') };

  // ---- generale: avvio, consigli, aggiornamenti ----
  settingsSection(panel, 'general', 'Generale', t('Versione {v}', { v: st.version }), upd.phase === 'available', body => {
    body.appendChild(toggleRow(
      t(st.platform === 'darwin' ? 'Avvia al login' : st.platform === 'linux' ? 'Avvia all\'accesso' : 'Avvia con Windows'),
      st.autostart, on => void meq.setAutostart(on),
    ));
    // l'avviso sui medio-alti e sulle sibilanti sotto il grafico
    body.appendChild(toggleRow(t('Consigli sull\'equalizzazione'), st.settings.Tips, on => void meq.setTips(on),
      t('Avvisi sotto il grafico quando alzi troppo le zone che affaticano l\'ascolto (2–6 kHz) o fanno fischiare le "s"')));
    body.appendChild(el('span', 'caps', t('AGGIORNAMENTI')));
    buildUpdates(body);
    // in fondo, sotto gli aggiornamenti: la diagnostica (per chi ti aiuta) e la guida
    const diag = el('button', 'opt', t('Esporta diagnostica…'));
    diag.title = t('Salva un file di testo con versione, impostazioni e registro di MinimalEQ: mandalo a chi ti aiuta quando qualcosa non va');
    diag.addEventListener('click', () => { closeSettingsPanel(); void meq.exportDiagnostics(); });
    body.appendChild(diag);
    const guide = el('button', 'opt', t('Rivedi la guida'));
    guide.addEventListener('click', () => { closeSettingsPanel(); tour.start(); });
    body.appendChild(guide);
    // MinimalEQ è gratis: chi vuole sostenerlo lo trova sempre qui, senza aspettare l'avviso
    const donate = el('button', 'opt', t('Sostieni MinimalEQ su Ko-fi…'));
    donate.title = t('MinimalEQ è gratis: una donazione aiuta a tenerlo aggiornato');
    donate.addEventListener('click', () => { closeSettingsPanel(); void meq.openLink('donate'); });
    body.appendChild(donate);
  });

  // ---- audio: dove suona, VB-CABLE, spettro, loudness, configurazione ----
  const outHint = pa.supported && pa.output ? shortOutput(pa.chosenName || pa.output) : '';
  settingsSection(panel, 'audio', 'Audio', outHint, setupPending() || !hasCable, body => {
    // Dove vuoi sentire l'audio: l'elenco delle uscite (uscita e formato in uso si leggono già
    // in basso nella finestra, in verde)
    if (pa.supported) {
      if (pa.fallback) {
        body.appendChild(el('p', 'panel-note warn', t('Non disponibile su questa uscita: {why}', { why: pa.fallback })));
      } else if (!(pa.running && pa.output)) {
        body.appendChild(el('p', 'panel-note', t('Avvio…')));
      }
      // il formato non si ripete qui: si legge già in basso nella finestra, accanto all'uscita
      buildOutputs(body);
      if (!hasCable && st.setup.supported) {
        body.appendChild(el('p', 'panel-note', t('Serve VB-CABLE (gratuito) perché l\'audio del PC passi da MinimalEQ: lo installo io.')));
        const b = el('button', 'opt', t('Installa VB-CABLE…'));
        b.addEventListener('click', () => openSetup());
        body.appendChild(b);
      }
    }
    if (st.setup.supported) {
      const b = el('button', 'opt', t('Configurazione audio…'));
      if (setupPending()) b.appendChild(el('span', 'check', '●'));
      b.addEventListener('click', () => openSetup());
      body.appendChild(b);
    }
    // lo spettro dal vivo non sta qui: ha il suo pulsante sul grafico. In fondo, col suo titolo,
    // il loudness (solo se acceso): "Di solito ascolto"
    buildLoudnessLevel(body);
  });

  // ---- giochi e overlay: l'indicatore del profilo e i tasti rapidi dell'analisi ----
  settingsSection(panel, 'games', 'Giochi e overlay', st.settings.Overlay ? t('Indicatore acceso') : t('Indicatore spento'), false, body => {
    body.appendChild(toggleRow(t('Indicatore sopra i giochi'), st.settings.Overlay, on => void meq.setOverlay(on),
      t('Un quadratino in alto a destra quando suona il profilo di un gioco o di un\'app (non il predefinito), sopra le finestre e i giochi in finestra senza bordi: verde quando l\'EQ suona')));
    body.appendChild(keysBox());
  });

  // ---- aspetto: tema e colore delle onde ----
  settingsSection(panel, 'look', 'Aspetto', themeName[themeOf(st.settings)], false, body => {
    body.appendChild(el('span', 'caps', t('TEMA')));
    buildTheme(body);
  });
}

// Cuffie: la correzione del proprio modello, presa da autoeq.app. MinimalEQ non contiene misure:
// il pulsante con le cuffie (accanto all'analisi) apre un pannellino con i tre passi: il sito,
// quale formato scegliere, il file da caricare. La correzione vale sotto tutti i profili
function openHpPanel(): void {
  closeProfilePanel();
  closeSettingsPanel();
  const panel = $('hpPanel');
  buildHpPanel();
  panel.hidden = false;
  placePanel(panel, $('hpBtn'), true);
  $('hpBtn').setAttribute('aria-expanded', 'true');
}

function closeHpPanel(): void {
  $('hpPanel').hidden = true;
  $('hpBtn').setAttribute('aria-expanded', 'false');
}

// Bassi e acuti personali sopra la correzione: la curva di AutoEQ va bene per la media, ma
// quanti bassi e acuti piacciono cambia un po' da persona a persona (studi Harman). Così la si
// aggiusta al proprio gusto invece di spegnerla del tutto
function buildHpTone(bass: number, treble: number, on: boolean): HTMLElement {
  const box = el('div', on ? 'hp-tone' : 'hp-tone off');
  box.id = 'hpTone';
  const label = (v: number) => v === 0 ? t('come la misura') : `${v > 0 ? '+' : '−'}${Math.abs(v).toFixed(1)} dB`;
  const reset = el('button', 'hp-tone-reset', t('Torna alla misura'));
  reset.type = 'button';
  const values = { bass, treble };
  const sync = () => { reset.hidden = values.bass === 0 && values.treble === 0; };
  const slider = (name: string, key: 'bass' | 'treble', title: string) => {
    const head = el('div', 'loud-level-head');
    const val = el('span', 'loud-level-val', label(values[key]));
    head.append(el('span', '', name), val);
    const range = el('input');
    range.type = 'range';
    range.min = '-3'; range.max = '3'; range.step = '0.5';
    range.value = String(values[key]);
    range.title = title;
    range.setAttribute('aria-label', name);
    range.addEventListener('input', () => { values[key] = Number(range.value); val.textContent = label(values[key]); sync(); });
    range.addEventListener('change', () => void meq.setHeadphonesTone(values.bass, values.treble));
    const ends = el('div', 'loud-level-ends');
    ends.append(el('span', '', t('meno')), el('span', '', t('più')));
    box.append(head, range, ends);
  };
  slider(t('Bassi'), 'bass', t('Bassi in più o in meno rispetto alla correzione delle cuffie (sotto i 105 Hz)'));
  slider(t('Acuti'), 'treble', t('Acuti in più o in meno rispetto alla correzione delle cuffie (sopra i 10 kHz)'));
  reset.addEventListener('click', () => void meq.setHeadphonesTone(0, 0));
  sync();
  box.appendChild(reset);
  return box;
}

// Crossfeed e «Solo su …»: ci vuole il motore di MinimalEQ (l'audio passa da lì)
function buildHpOptions(panel: HTMLElement): void {
  const pa = st.perApp;
  if (!pa.supported) return;
  const s = st.settings;
  const opt = (label: string, on: boolean, title: string, change: (on: boolean) => void, disabled = false) => {
    const row = el('label', 'hp-opt toggle');
    row.title = title;
    const input = el('input');
    input.type = 'checkbox';
    input.checked = on;
    input.disabled = disabled;
    input.addEventListener('change', () => change(input.checked));
    row.append(input, el('span', 'track'), el('span', 'hp-opt-label', label));
    panel.appendChild(row);
  };
  opt(t('Crossfeed'), s.Crossfeed === true,
    t('Un po\' dei bassi di ogni lato passa nell\'altro orecchio, come con le casse: meno fatica con i brani mixati molto larghi. Il suono al centro non cambia'),
    on => void meq.setCrossfeed(on));
  // l'uscita delle cuffie: quella scelta, o quella che suona adesso (se si sa)
  const bound = s.HeadphonesOutput;
  const now = pa.outputId && pa.output ? pa.output : '';
  const name = bound ? shortOutput(bound.Name) : now ? shortOutput(now) : t('questa uscita');
  opt(t('Solo su {out}', { out: name }), !!bound,
    t('Correzione, bassi e acuti e crossfeed valgono solo su questa uscita: sulle casse o sul monitor si spengono da soli, e tornano quando ricolleghi le cuffie'),
    on => void meq.setHeadphonesOnlyHere(on), !bound && !now);
  if (bound && pa.outputId && pa.outputId !== bound.Id) {
    panel.appendChild(el('p', 'panel-note', t('Ora suona {out}: cuffie in pausa', { out: shortOutput(pa.output) || t('un\'altra uscita') })));
  }
}

function buildHpPanel(): void {
  const panel = $('hpPanel');
  panel.replaceChildren(el('span', 'caps', t('LE TUE CUFFIE')));
  const h = st.settings.Headphones;
  if (h) {
    // le cuffie caricate: interruttore, nome e (passando sopra) la ✕ per toglierle
    const row = el('div', 'hp-current');
    const sw = el('label', 'toggle');
    sw.title = t('Raddrizza i difetti delle tue cuffie (misure di AutoEQ). Vale sotto tutti i profili: con il confronto A/B senti la differenza');
    const input = el('input');
    input.type = 'checkbox';
    input.checked = h.On;
    input.addEventListener('change', () => void meq.setHeadphonesOn(input.checked));
    sw.append(input, el('span', 'track'));
    const x = el('button', 'hp-x', '✕');
    x.type = 'button';
    x.title = t('Togli la correzione');
    x.setAttribute('aria-label', t('Togli la correzione'));
    x.addEventListener('click', () => void meq.removeHeadphones());
    row.append(sw, el('span', 'hp-name', h.Name), x);
    panel.append(row, buildHpTone(h.Bass ?? 0, h.Treble ?? 0, h.On));
  } else {
    panel.appendChild(el('p', 'panel-note', t('Correggi i difetti delle tue cuffie con le misure di AutoEQ. La correzione vale sotto tutti i profili.')));
  }
  buildHpOptions(panel);
  panel.appendChild(el('div', 'hp-sep'));
  const step = (n: string, body: HTMLElement) => {
    const row = el('div', 'hp-step');
    row.append(el('span', 'hp-num', n), body);
    panel.appendChild(row);
  };
  // 1: il sito, come link dentro la frase
  const s1 = el('span', 'hp-text');
  const link = el('button', 'hp-link', 'autoeq.app');
  link.type = 'button';
  link.addEventListener('click', () => void meq.openLink('autoeq'));
  s1.append(t('Cerca il tuo modello su') + ' ', link);
  step('1', s1);
  step('2', el('span', 'hp-text', t('Scegli «EqualizerAPO ParametricEq» e scarica il profilo')));
  // 3: il riquadro: ci si trascina il file, o si clicca per sceglierlo
  const drop = el('button', 'hp-drop');
  drop.type = 'button';
  drop.title = t('Trascina qui il file scaricato, oppure clicca per sceglierlo');
  drop.append(svgIcon(['M12 15V4', 'M7.5 8.5 12 4l4.5 4.5', 'M4 15v3a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3']), el('span', '', t('Trascina qui')));
  drop.addEventListener('click', () => { closeHpPanel(); void meq.importHeadphones(); });
  drop.addEventListener('dragover', e => { e.preventDefault(); drop.classList.add('over'); });
  drop.addEventListener('dragleave', () => drop.classList.remove('over'));
  drop.addEventListener('drop', e => {
    e.preventDefault();
    drop.classList.remove('over');
    const f = e.dataTransfer?.files[0];
    if (!f) return;
    if (f.size > 64 * 1024) { void meq.dropHeadphones(f.name, ''); return; }
    void f.text().then(text => meq.dropHeadphones(f.name, text)).catch(() => {});
  });
  step('3', drop);
}

// Loudness: "di solito ascolto", per chi tiene Windows al massimo e abbassa dentro le app
// (quel volume MinimalEQ non lo vede). Vale il più alto tra questo e il volume di Windows
function buildLoudnessLevel(panel: HTMLElement): void {
  if (st.settings.Loudness) {
    panel.appendChild(el('span', 'caps', t('LOUDNESS')));
    const box = el('div', 'loud-level');
    box.title = t('Se tieni il volume di Windows al massimo e abbassi dentro le app, dimmi qui quanto piano ascolti di solito. Se abbassi Windows, MinimalEQ lo vede da sé: vale il più piano dei due.');
    const head = el('div', 'loud-level-head');
    head.append(el('span', '', t('Di solito ascolto')), el('span', 'loud-level-val', t('{db} dB più piano', { db: Math.round(st.settings.LoudnessLevel) })));
    const range = el('input');
    range.type = 'range';
    range.min = '0'; range.max = '40'; range.step = '1';
    range.value = String(st.settings.LoudnessLevel);
    range.setAttribute('aria-label', t('Di solito ascolto: quanto più piano del volume pieno'));
    range.addEventListener('input', () => { head.lastElementChild!.textContent = `${range.value} dB più piano`; });
    range.addEventListener('change', () => void meq.setLoudness(true, Number(range.value)));
    const ends = el('div', 'loud-level-ends');
    ends.append(el('span', '', 'forte'), el('span', '', 'piano'));
    box.append(head, range, ends);
    panel.appendChild(box);
  }
}

// ---------- aggiornamenti ----------
//
// Una riga che dice a che punto siamo e, quando serve, un bottone solo. Lo scaricamento e la
// firma li verifica il processo nativo: qui si vede soltanto il risultato.

function buildUpdates(panel: HTMLElement): void {
  const busy = upd.phase === 'checking' || upd.phase === 'downloading' || upd.phase === 'installing';
  const pct = upd.percent ?? 0;
  const line: Record<UpdateState['phase'], string> = {
    idle: t('Versione {v}', { v: st.version }),
    checking: t('Controllo…'),
    current: t('Versione {v}: è l\'ultima.', { v: st.version }),
    available: t('Versione {v} disponibile.', { v: upd.version ?? '' }),
    downloading: t('Scarico la versione {v}… {pct}%', { v: upd.version ?? '', pct }),
    installing: t('Installo: MinimalEQ si chiude e si riapre da sé.'),
    error: upd.error ?? t('Controllo non riuscito.'),
  };
  panel.appendChild(el('p', upd.phase === 'error' ? 'panel-note warn' : 'panel-note', line[upd.phase]));
  if (upd.phase === 'available') {
    const b = el('button', 'opt', t('Aggiorna ora'));
    b.appendChild(el('span', 'check', '●'));
    b.addEventListener('click', () => void meq.updateInstall());
    panel.appendChild(b);
  } else if (!busy) {
    const b = el('button', 'opt', t('Controlla aggiornamenti'));
    b.addEventListener('click', () => void meq.updateCheck());
    panel.appendChild(b);
  }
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

function askDonate(): void {
  if (document.hidden || !donateDue()) return;
  const busy = tour.open || analysis.open || picker.open || dialogs.open || !$('setup').hidden
    || !$('profilePanel').hidden || !$('settingsPanel').hidden || !$('hpPanel').hidden;
  // occupato: si riprova fra un po', sempre a finestra davanti
  if (busy) { armDonate(); return; }
  donateShown();
  dialogs.ask({
    title: t('Ti piace MinimalEQ?'),
    message: t('MinimalEQ è gratis e lo resterà. Se ti è utile, puoi offrirmi un caffè su Ko-fi: aiuta a tenerlo aggiornato. Te lo chiedo al massimo una volta al mese.'),
    buttons: [t('Dona su Ko-fi'), t('Ho già donato'), t('Più tardi')],
    danger: false,
  }, i => {
    if (i === 0) void meq.openLink('donate');
    else if (i === 1) donateDone();
  });
}

// Dove vuoi sentire l'audio: lo decide MinimalEQ, non più il menu del volume di Windows (che
// ormai punta al cavo). Il cavo stesso non è una scelta: l'audio tornerebbe su se stesso.
function buildOutputs(panel: HTMLElement): void {
  const pa = st.perApp;
  const outs = pa.devices.filter(d => !d.cable);
  if (outs.length === 0) return;
  panel.append(el('span', 'caps', t('USCITA')));
  // con tante uscite l'elenco scorre dentro di sé: il pannello resta della sua altezza
  const list = el('div', 'out-list');
  // l'uscita scelta è staccata (DAC spento, cuffie Bluetooth sconnesse): resta in cima, segnata,
  // così sai che il suono tornerà lì appena la ricolleghi — e intanto vedi da dove esce adesso
  const gone = pa.chosenId && pa.chosenName && !outs.some(d => d.id === pa.chosenId);
  if (gone) {
    const b = el('button', 'opt sel');
    b.disabled = true;
    b.append(el('span', 'opt-label', shortOutput(pa.chosenName)), pill(t('non collegata'), ICONS.alert, 'warn'));
    b.title = `${pa.chosenName}\n${t('MinimalEQ ci torna da solo appena la ricolleghi.')}`;
    list.appendChild(b);
  }
  for (const d of outs) {
    const here = gone ? d.id === pa.outputId : d.id === (pa.chosenId || pa.outputId);
    const b = el('button', 'opt' + (here && !gone ? ' sel' : ''));
    b.append(el('span', 'opt-label', shortOutput(d.name)));
    b.title = d.name;
    if (here) b.appendChild(gone ? pill(t('suona qui ora'), ICONS.wave) : el('span', 'check', '✓'));
    b.addEventListener('click', () => void meq.setOutput(d.id));
    list.appendChild(b);
  }
  panel.appendChild(list);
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

function buildTheme(panel: HTMLElement): void {

  const theme = themeOf(st.settings);
  const wave = waveOf(st.settings);
  for (const [id, label] of [['dark', 'Scuro'], ['light', 'Chiaro'], ['oled', 'OLED nero']] as Array<[ThemeName, string]>) {
    const b = el('button', 'opt' + (theme === id ? ' sel' : ''), t(label));
    if (theme === id) b.appendChild(el('span', 'check', '✓'));
    b.addEventListener('click', () => void meq.setLook(id, wave));
    panel.appendChild(b);
  }
  panel.append(el('span', 'caps', t('COLORE ONDE')));
  const sw = el('div', 'swatches');
  for (const w of WAVES) {
    const b = el('button', 'swatch' + (w.name === wave ? ' sel' : ''));
    b.title = t(w.name);
    b.setAttribute('aria-label', t(w.name));
    const dot = el('span');
    dot.style.background = `rgb(${w.rgb.join(',')})`;
    b.appendChild(dot);
    b.addEventListener('click', () => void meq.setLook(theme, w.name));
    sw.appendChild(b);
  }
  panel.appendChild(sw);
}

// ---------- eventi ----------

function wire(): void {
  $('profileBtn').addEventListener('click', () => ($('profilePanel').hidden ? openProfilePanel() : closeProfilePanel()));
  $('gear').addEventListener('click', () => ($('settingsPanel').hidden ? openSettingsPanel() : closeSettingsPanel()));

  // pannelli: si chiudono con clic fuori, Esc o ridimensionando la finestra
  document.addEventListener('pointerdown', e => {
    const tgt = e.target as Node;
    if (!$('profilePanel').hidden && !$('profilePanel').contains(tgt) && !$('profileBtn').contains(tgt)) closeProfilePanel();
    if (!$('settingsPanel').hidden && !$('settingsPanel').contains(tgt) && !$('gear').contains(tgt)) closeSettingsPanel();
    if (!$('hpPanel').hidden && !$('hpPanel').contains(tgt) && !$('hpBtn').contains(tgt)) closeHpPanel();
  });
  document.addEventListener('keydown', e => {
    if (e.key !== 'Escape' || renaming || dialogs.open) return;
    if (picker.open) { picker.close(); return; }
    if (analysis.open) { analysis.close(); return; }
    if (!$('setup').hidden) { closeSetup(); return; }
    closeProfilePanel();
    closeSettingsPanel();
    closeHpPanel();
  });
  window.addEventListener('resize', () => { closeProfilePanel(); closeSettingsPanel(); closeHpPanel(); });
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
function buildHint(): void {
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
