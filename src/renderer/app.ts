// Interfaccia di MinimalEQ. Nessun accesso a Node: parla col processo principale solo tramite window.meq.
import type { AppState, MeqApi } from '../shared/api';
import { DEFAULT_Q, LIMITS, themeOf, waveOf, WAVES, type Band, type Profile, type ThemeName } from '../shared/model';
import { effectivePreamp, fmtGain } from '../shared/dsp';
import { EqGraph } from './graph';
import { AnalysisDialog } from './analysis';
import { AppPicker } from './picker';
import { AppInfo } from './appinfo';
import { MessageDialogs } from './dialog';

declare global { interface Window { meq: MeqApi } }
const meq = window.meq;

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const el = <K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string) => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
};
const svgIcon = (d: string) => {
  const ns = 'http://www.w3.org/2000/svg';
  const s = document.createElementNS(ns, 'svg');
  s.setAttribute('viewBox', '0 0 24 24');
  const p = document.createElementNS(ns, 'path');
  p.setAttribute('d', d);
  s.appendChild(p);
  return s;
};
const ICONS = {
  pen: 'M4 20h4L19 9l-4-4L4 16zM14 6l4 4',
  copy: 'M9 9h10v10H9zM5 15V5h10',
  x: 'M6 6l12 12M18 6L6 18',
  share: 'M12 15V4M8 8l4-4 4 4M5 14v5h14v-5',   // esporta: freccia che esce dal vassoio
  load: 'M12 4v11M8 11l4 4 4-4M5 14v5h14v-5',   // importa: freccia che entra nel vassoio
};

let st: AppState;
let sel: Profile;            // copia locale del profilo mostrato
let pendingState: AppState | null = null;

const graph = new EqGraph($<HTMLCanvasElement>('graph'), {
  changed(bands, final) {
    sel.Bands = bands;
    updatePreamp();
    updateReset();
    void meq.edit(sel.Name, { bands }, final);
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

function openAnalysis(): void {
  closeProfilePanel();
  closeSettingsPanel();
  analysis.show();
}

// ---------- tema ----------

function applyLook(): void {
  const root = document.documentElement;
  root.dataset.theme = themeOf(st.settings);
  const rgb = WAVES.find(w => w.name === waveOf(st.settings))!.rgb;
  root.style.setProperty('--wave', '#' + rgb.map(v => v.toString(16).padStart(2, '0')).join(''));
  graph.refreshColors();
  if (analysis.open) analysis.refreshColors();
}

// ---------- stato -> interfaccia ----------

// profilo che sta suonando adesso: quello attivo, o (con l'EQ per app) un canale con un'app che passa dal motore
function isOn(name: string): boolean {
  if (st.settings.Bypass || st.settings.Profiles.find(p => p.Name === name)?.Off) return false;
  return name === st.active || (st.settings.PerApp && st.perApp.apps.some(a => a.channel === name));
}

function render(s: AppState): void {
  // mentre trascini un punto lo stato in arrivo aspetta: l'editor non deve saltare
  if (graph.dragging) { pendingState = s; return; }
  const prevSelected = st?.selected;
  st = s;
  document.body.classList.toggle('platform-' + s.platform, true);
  $('title').textContent = `MinimalEQ ${s.edition === 'pro' ? 'Pro' : 'Lite'} ${s.version.replace(/\.0$/, '')}`;
  const p = s.settings.Profiles.find(x => x.Name === s.selected) ?? s.settings.Profiles[0];
  sel = structuredClone(p);
  applyLook();

  const nameBox = $<HTMLInputElement>('nameBox');
  if (document.activeElement !== nameBox || prevSelected !== s.selected) nameBox.value = sel.Name;
  // il profilo predefinito non si rinomina
  const isDef = sel.Name === s.settings.DefaultProfile;
  nameBox.readOnly = isDef;
  nameBox.title = isDef ? 'Il profilo di base non si rinomina' : 'Clicca per rinominare il profilo';
  $('profileName').textContent = sel.Name;
  $('profileDot').classList.toggle('on', isOn(sel.Name));
  const tAuto = $<HTMLInputElement>('tAuto');
  tAuto.checked = s.settings.AutoSwitch;
  // con l'EQ per app ogni app ha già il suo profilo: il cambio automatico non serve
  tAuto.disabled = s.settings.PerApp;
  tAuto.parentElement!.classList.toggle('disabled', s.settings.PerApp);
  tAuto.parentElement!.title = s.settings.PerApp
    ? 'Con "EQ per app" attivo ogni app usa già il suo profilo'
    : 'Attiva da solo il profilo dell\'app collegata che usi (es. Spotify) e lo tiene finché resta aperta';
  // interruttore ON/OFF del profilo mostrato (solo lui: l'EQ generale si spegne dal menu dell'icona)
  $<HTMLInputElement>('tPower').checked = !sel.Off;
  $('powerLabel').textContent = sel.Off ? 'OFF' : 'ON';
  $('graph').closest('.graph-card')!.classList.toggle('off', !!sel.Off);
  $<HTMLInputElement>('tPerApp').checked = s.settings.PerApp;
  $('perAppToggle').hidden = !s.perApp.supported;
  $('status').textContent = s.statusText;
  renderEngineNote();
  const dirty = s.dirty.includes(sel.Name);
  $('unsaved').hidden = !dirty;
  $<HTMLButtonElement>('saveBtn').disabled = !dirty;
  $<HTMLButtonElement>('revertBtn').disabled = !dirty;
  updateReset();
  $('smartBtn').hidden = !s.analysis; // solo Pro
  updateSpecIdle();
  const specBtn = $<HTMLButtonElement>('specBtn');
  specBtn.hidden = !s.spectrum;
  specBtn.setAttribute('aria-pressed', String(s.settings.Spectrum));
  specBtn.title = s.settings.Spectrum ? 'Spettro audio dal vivo: acceso (clic per spegnere)' : 'Spettro audio dal vivo: spento (clic per accendere)';
  graph.setBands(sel.Bands);
  $<HTMLInputElement>('tAutoPre').checked = sel.AutoPreamp;
  updatePreamp(true);
  renderChips();
  renderFooter();
  renderSetup();
  if (!$('profilePanel').hidden && !renaming) buildProfilePanel();
  if (!$('settingsPanel').hidden) buildSettingsPanel();
  analysis.onState();
  picker.onState();
}

function updatePreamp(force = false): void {
  const pre = effectivePreamp(sel);
  $('preLabel').textContent = `Preamp   ${fmtGain(pre)} dB`;
  const box = $<HTMLInputElement>('preNum');
  const auto = sel.AutoPreamp;
  box.disabled = auto;
  $<HTMLButtonElement>('preUp').disabled = auto;
  $<HTMLButtonElement>('preDown').disabled = auto;
  $('preWrap').classList.toggle('disabled', auto);
  if (auto || force || document.activeElement !== box) box.value = fmtNum(Math.max(-24, Math.min(12, pre)));
}

const fmtNum = (v: number) => v.toLocaleString('it-IT', { minimumFractionDigits: 1, maximumFractionDigits: 1 });

// Reset spento quando le bande sono già tutte a 0 (come annulla e salva quando non servono)
function updateReset(): void {
  $<HTMLButtonElement>('resetBtn').disabled = sel.Bands.every(b => b.Gain === 0 && b.Q === DEFAULT_Q);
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

// Motore nuovo: cosa deve sapere chi lo usa (app che non si sentirebbero, motore non disponibile)
function renderEngineNote(): void {
  const box = $('engineNote');
  const pa = st.perApp;
  let msg = '';
  if (st.settings.PerApp && st.settings.NewEngine) {
    if (pa.fallback) {
      msg = pa.engineFixed
        ? `EQ per app non disponibile: ${pa.fallback}. L'EQ su tutto l'audio resta attivo.`
        : `Motore nuovo non disponibile: ${pa.fallback}. Uso il motore di sempre (nelle dirette l'audio delle app con un profilo può sentirsi doppio).`;
    } else if (pa.mode === 'exclusive' && pa.pinned.length) {
      const names = pa.pinned.map(a => appInfo.look(a).name);
      const list = names.length === 1 ? names[0] : names.slice(0, -1).join(', ') + ' e ' + names[names.length - 1];
      msg = `${list} ${names.length === 1 ? 'suona' : 'suonano'} direttamente su «${pa.output || 'l\'uscita'}» e così non si ${names.length === 1 ? 'sente' : 'sentono'}: nelle ${names.length === 1 ? 'sue impostazioni audio' : 'loro impostazioni audio'} scegli come uscita «Predefinito».`;
    }
  }
  box.textContent = msg;
  box.hidden = !msg;
}

function renderChips(): void {
  const box = $('chips');
  box.replaceChildren();
  if (sel.Apps.length === 0) {
    box.appendChild(el('span', 'empty', sel.Name === st.settings.DefaultProfile
      ? 'Nessuna app: è il profilo predefinito, si usa quando nessuna app collegata è aperta.'
      : `Nessuna app collegata: aggiungi un gioco (${st.appHint}) per attivare questo profilo in automatico.`));
    return;
  }
  for (const app of sel.Apps) {
    const look = appInfo.look(app);
    const b = el('button', 'chip');
    b.title = `${look.name} (${app}) · clic per scollegare`;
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
    b.append(icon, el('span', 'chip-name', look.name), el('span', 'x', '✕'));
    b.addEventListener('click', () => void meq.removeApp(sel.Name, app));
    box.appendChild(b);
  }
  // EQ per app: le app che il motore lascia sull'audio normale, con il motivo
  if (st.settings.PerApp) {
    for (const sk of st.perApp.skipped) {
      if (!sel.Apps.includes(sk.app)) continue;
      const name = appInfo.look(sk.app).name;
      const why = sk.why === 'call'
        ? `${name} è un'app di chiamate: l'EQ per app non la tocca, così il microfono funziona sempre. Suona con il profilo «${st.active}».`
        : sk.why === 'mic'
          ? `${name} sta usando il microfono: finché lo usa resta sull'audio normale, con il profilo «${st.active}».`
          : `${name} manda una parte dell'audio fuori da MinimalEQ: per non sentirla doppia resta sull'audio normale.`;
      box.appendChild(el('p', 'chips-note', why));
    }
  }
  // un'app collegata che non si conosce ancora (es. aggiunta dal file): si cerca nel catalogo
  if (st.platform === 'win32') void appInfo.refresh();
}

// con la configurazione guidata (Windows) il pulsante in basso apre il wizard invece di link/download
const setupPending = () => st.setup.supported && !st.setup.ready;

function renderFooter(): void {
  const f = $('footer');
  const btn = $<HTMLButtonElement>('backendBtn');
  if (setupPending()) {
    const todo = st.setup.steps.find(x => !x.optional && x.state !== 'done');
    // un errore (es. programma di supporto mancante) si dice per quello che è, non come "da completare"
    f.textContent = '⚠  ' + (todo?.state === 'error' ? todo.detail
      : todo?.id === 'restart' ? 'Riavvia il PC per attivare l\'EQ.'
      : 'Configurazione da completare: l\'EQ non è ancora attivo su tutto l\'audio.');
    f.className = todo?.state === 'error' ? 'err' : '';
    btn.hidden = false;
    btn.textContent = 'Completa la configurazione';
    return;
  }
  f.textContent = st.backend.message;
  f.className = st.backend.kind === 'ready' ? 'ok' : st.backend.kind === 'error' ? 'err' : '';
  btn.hidden = !st.backend.action;
  if (st.backend.action) btn.textContent = st.backend.action.label;
}

// ---------- configurazione guidata ----------

let seenSetupSeq = 0;
const CHECK = 'M5 12.5l4.5 4.5L19 7.5';

function openSetup(): void {
  closeProfilePanel();
  closeSettingsPanel();
  $('setup').hidden = false;
  renderSetup();
  ($('setup').querySelector<HTMLButtonElement>('.sstep .btn') ?? $<HTMLButtonElement>('setupClose')).focus();
}

function closeSetup(): void {
  $('setup').hidden = true;
  $('graph').focus({ preventScroll: true });
}

function renderSetup(): void {
  const s = st.setup;
  if (!s.supported) return;
  // l'app chiede di mostrarla (primo avvio, nuova uscita senza EQ, EQ per app senza VB-CABLE)
  if (s.openSeq > seenSetupSeq) {
    seenSetupSeq = s.openSeq;
    if ($('setup').hidden) { openSetup(); return; }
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
      b.addEventListener('click', () => { b.disabled = true; void meq.setupAction(id); });
      li.appendChild(b);
    }
    list.appendChild(li);
  }
  $('vbLink').parentElement!.hidden = !s.steps.some(x => x.id === 'cable');
  const sum = $('setupSummary');
  const busy = s.steps.some(x => x.state === 'busy');
  sum.textContent = s.ready ? '●  Tutto pronto: l\'EQ è attivo su tutto l\'audio.' : busy ? 'Un momento…' : '';
  sum.className = 'setup-summary' + (s.ready ? ' ok' : '');
  $('setupClose').textContent = s.ready ? 'Fatto' : 'Più tardi';
}

// ---------- pannello profili ----------

let renaming: string | null = null;

function placePanel(panel: HTMLElement, anchor: HTMLElement, alignRight: boolean): void {
  const r = anchor.getBoundingClientRect();
  panel.style.top = `${r.bottom + 4}px`;
  panel.style.left = alignRight ? `${r.right - 300}px` : `${r.left + 4}px`;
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
  panel.replaceChildren(el('span', 'caps', 'PROFILI'));
  renaming = null;
  // Il predefinito (l'audio di base) sta sempre in cima e non si elimina
  const def = st.settings.DefaultProfile;
  const list = [...st.settings.Profiles.filter(p => p.Name === def), ...st.settings.Profiles.filter(p => p.Name !== def)];
  for (const p of list) {
    const row = el('div', 'row' + (p.Name === sel.Name ? ' sel' : ''));
    row.setAttribute('role', 'menuitem');
    row.tabIndex = 0;
    const dot = el('span', 'dot' + (isOn(p.Name) ? ' on' : ''));
    const label = el('span', 'label', p.Name);
    const tag = el('span', 'tag', st.dirty.includes(p.Name) ? 'non salvato' : p.Apps.length > 0 ? `${p.Apps.length} app` : '');
    const icons = el('span', 'icons');
    const mk = (d: string, title: string, fn: () => void) => {
      const b = el('button', 'icon');
      b.title = title;
      b.appendChild(svgIcon(d));
      b.addEventListener('click', ev => { ev.stopPropagation(); fn(); });
      icons.appendChild(b);
    };
    if (p.Name !== def) mk(ICONS.pen, 'Rinomina', () => startPanelRename(row, p.Name));
    mk(ICONS.copy, 'Duplica', () => void meq.duplicate(p.Name));
    if (p.Name !== def) mk(ICONS.share, 'Esporta in un file .meq da condividere', () => void meq.exportProfile(p.Name));
    if (p.Name !== def) mk(ICONS.x, 'Elimina', () => void meq.remove(p.Name));
    row.append(dot, label, tag, icons);
    const pick = () => { void meq.select(p.Name); closeProfilePanel(); };
    row.addEventListener('click', pick);
    row.addEventListener('keydown', e => { if (e.key === 'Enter' && e.target === row) pick(); });
    panel.appendChild(row);
    if (renameAfter === p.Name) queueMicrotask(() => startPanelRename(row, p.Name));
  }
  panel.appendChild(el('div', 'sep'));
  const add = el('button', 'add-row', '+   Nuovo profilo');
  add.addEventListener('click', async () => {
    const name = await meq.create();
    // lo stato aggiornato arriva subito dopo: si ricostruisce e si apre la rinomina
    setTimeout(() => buildProfilePanel(name), 40);
  });
  const imp = el('button', 'add-row');
  imp.title = 'Importa uno o più profili da file .meq';
  imp.append(svgIcon(ICONS.load), document.createTextNode('Importa profilo'));
  imp.addEventListener('click', () => { closeProfilePanel(); void meq.importProfiles(); });
  const pair = el('div', 'add-pair');
  pair.append(add, imp);
  panel.appendChild(pair);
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

function buildSettingsPanel(): void {
  const panel = $('settingsPanel');
  panel.replaceChildren(el('span', 'caps', 'IMPOSTAZIONI'));
  const wrap = el('div', 'settings-toggle');
  const lab = el('label', 'toggle');
  const cb = el('input');
  cb.type = 'checkbox';
  cb.checked = st.autostart;
  cb.addEventListener('change', () => void meq.setAutostart(cb.checked));
  lab.append(cb, el('span', 'track'), document.createTextNode(st.platform === 'darwin' ? 'Avvia al login' : st.platform === 'linux' ? 'Avvia all\'accesso' : 'Avvia con Windows'));
  wrap.appendChild(lab);
  panel.append(wrap);
  if (st.spectrum) {
    const w3 = el('div', 'settings-toggle');
    const l3 = el('label', 'toggle');
    l3.title = 'Mostra dietro la curva le frequenze di quello che stai ascoltando, già con l\'EQ';
    const c3 = el('input');
    c3.type = 'checkbox';
    c3.checked = st.settings.Spectrum;
    c3.addEventListener('change', () => void meq.setSpectrum(c3.checked));
    l3.append(c3, el('span', 'track'), document.createTextNode('Spettro audio dal vivo'));
    w3.appendChild(l3);
    panel.appendChild(w3);
  }
  if (st.setup.supported) {
    const b = el('button', 'opt', 'Configurazione audio…');
    if (setupPending()) b.appendChild(el('span', 'check', '●'));
    b.addEventListener('click', () => openSetup());
    panel.appendChild(b);
  }

  // EQ per app (l'interruttore è nella finestra principale): motore nuovo e VB-CABLE, se manca
  if (st.perApp.supported) {
    const pa = st.perApp;
    const hasCable = pa.devices.some(d => /cable input/i.test(d.name));
    panel.append(el('div', 'sep'), el('span', 'caps', 'EQ PER APP'));
    const w = el('div', 'settings-toggle');
    const l = el('label', 'toggle');
    l.title = 'Chi guarda le tue dirette o condivisioni dello schermo (es. Discord) sente l\'audio una volta sola. '
      + 'MinimalEQ suona in esclusiva sull\'uscita scelta in Windows: tutto l\'audio del PC passa da lui.';
    // versione Rust su Windows: il motore nuovo è l'unico, niente interruttore
    if (!pa.engineFixed) {
      const c = el('input');
      c.type = 'checkbox';
      c.checked = st.settings.NewEngine;
      c.addEventListener('change', () => void meq.setNewEngine(c.checked));
      l.append(c, el('span', 'track'), document.createTextNode('Motore nuovo (prova)'));
      w.appendChild(l);
      panel.appendChild(w);
    }
    if (st.settings.NewEngine && st.settings.PerApp) {
      const info = pa.fallback ? `Non disponibile su questa uscita: ${pa.fallback}.`
        : pa.mode === 'exclusive' && pa.output
          ? `Suona su «${pa.output}»${pa.format ? ' · ' + pa.format : ''}${pa.hwVolume ? ' · volume sul dispositivo' : ''}${pa.latencyMs ? ' · ritardo ~' + pa.latencyMs + ' ms' : ''}. Per cambiare uscita usa il menu del volume di Windows.`
          : 'Avvio…';
      panel.appendChild(el('p', 'panel-note', info));
    } else if (st.settings.NewEngine) {
      panel.appendChild(el('p', 'panel-note', 'Si attiva con «EQ per app».'));
    }
    if (st.settings.PerApp && !hasCable && st.setup.supported) {
      panel.appendChild(el('p', 'panel-note', 'Per un EQ diverso per ogni app serve VB-CABLE (gratuito): lo installo io.'));
      const b = el('button', 'opt', 'Installa VB-CABLE…');
      b.addEventListener('click', () => openSetup());
      panel.appendChild(b);
    }
  }
  panel.append(el('div', 'sep'), el('span', 'caps', 'TEMA'));

  const theme = themeOf(st.settings);
  const wave = waveOf(st.settings);
  for (const [id, label] of [['dark', 'Scuro'], ['light', 'Chiaro'], ['oled', 'OLED nero']] as Array<[ThemeName, string]>) {
    const b = el('button', 'opt' + (theme === id ? ' sel' : ''), label);
    if (theme === id) b.appendChild(el('span', 'check', '✓'));
    b.addEventListener('click', () => void meq.setLook(id, wave));
    panel.appendChild(b);
  }
  panel.append(el('div', 'sep'), el('span', 'caps', 'COLORE ONDE'));
  const sw = el('div', 'swatches');
  for (const w of WAVES) {
    const b = el('button', 'swatch' + (w.name === wave ? ' sel' : ''));
    b.title = w.name;
    b.setAttribute('aria-label', w.name);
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
    const t = e.target as Node;
    if (!$('profilePanel').hidden && !$('profilePanel').contains(t) && !$('profileBtn').contains(t)) closeProfilePanel();
    if (!$('settingsPanel').hidden && !$('settingsPanel').contains(t) && !$('gear').contains(t)) closeSettingsPanel();
  });
  document.addEventListener('keydown', e => {
    if (e.key !== 'Escape' || renaming || dialogs.open) return;
    if (picker.open) { picker.close(); return; }
    if (analysis.open) { analysis.close(); return; }
    if (!$('setup').hidden) { closeSetup(); return; }
    closeProfilePanel();
    closeSettingsPanel();
  });
  window.addEventListener('resize', () => { closeProfilePanel(); closeSettingsPanel(); });

  const nameBox = $<HTMLInputElement>('nameBox');
  const commitName = async () => {
    const to = nameBox.value.trim();
    if (!to || to === sel.Name || nameBox.readOnly) { nameBox.value = sel.Name; return; }
    const ok = await meq.rename(sel.Name, to);
    if (!ok) nameBox.value = sel.Name;
  };
  nameBox.addEventListener('keydown', e => {
    if (e.key === 'Enter') { e.preventDefault(); nameBox.blur(); }
    else if (e.key === 'Escape') { nameBox.value = sel.Name; nameBox.blur(); }
  });
  nameBox.addEventListener('blur', () => void commitName());

  $<HTMLInputElement>('tAuto').addEventListener('change', e => void meq.setAutoSwitch((e.target as HTMLInputElement).checked));
  $<HTMLInputElement>('tPerApp').addEventListener('change', e => void meq.setPerApp((e.target as HTMLInputElement).checked));
  $<HTMLInputElement>('tPower').addEventListener('change', e => void meq.setProfileOn(sel.Name, (e.target as HTMLInputElement).checked));

  // "Reset" azzera tutte le bande del profilo mostrato (resta da salvare: si può annullare)
  $('smartBtn').addEventListener('click', () => openAnalysis());

  $('resetBtn').addEventListener('click', () => {
    const bands: Band[] = sel.Bands.map(b => ({ ...b, Gain: 0, Q: DEFAULT_Q }));
    sel.Bands = bands;
    graph.setBands(bands);
    updatePreamp();
    updateReset();
    void meq.edit(sel.Name, { bands }, true);
  });

  $<HTMLInputElement>('tAutoPre').addEventListener('change', e => {
    const on = (e.target as HTMLInputElement).checked;
    // spegnendolo si parte dal valore che era già in uso
    const patch = on ? { autoPreamp: true } : { autoPreamp: false, preamp: Math.round(effectivePreamp(sel) * 10) / 10 };
    sel.AutoPreamp = on;
    if (patch.preamp !== undefined) sel.Preamp = patch.preamp;
    updatePreamp(true);
    void meq.edit(sel.Name, patch, true);
  });

  const preNum = $<HTMLInputElement>('preNum');
  const setPre = (v: number) => {
    if (!Number.isFinite(v) || sel.AutoPreamp) return;
    const clean = Math.round(Math.max(LIMITS.preampMin, Math.min(LIMITS.preampMax, v)) * 10) / 10;
    sel.Preamp = clean;
    preNum.value = fmtNum(clean);
    updatePreamp();
    void meq.edit(sel.Name, { preamp: clean }, true);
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
  const revert = () => { if (st.dirty.includes(sel.Name)) void meq.revertProfile(sel.Name); };
  $('saveBtn').addEventListener('click', save);
  $('revertBtn').addEventListener('click', revert);
  document.addEventListener('keydown', e => {
    if (!(e.ctrlKey || e.metaKey) || e.altKey || !$('setup').hidden || analysis.open || picker.open) return;
    const k = e.key.toLowerCase();
    if (k === 's') { e.preventDefault(); save(); }
    else if (k === 'z' && !(document.activeElement instanceof HTMLInputElement)) { e.preventDefault(); revert(); }
  });

  $('specBtn').addEventListener('click', () => void meq.setSpectrum(!st.settings.Spectrum));
  meq.onSpectrum(levels => { if (st?.settings.Spectrum && specLive()) graph.setSpectrum(levels); });
  $('backendBtn').addEventListener('click', () => {
    if (setupPending()) openSetup();
    else if (st.backend.action) void meq.backendAction(st.backend.action.id);
  });
  $('setupClose').addEventListener('click', () => closeSetup());
  $('vbLink').addEventListener('click', () => void meq.openLink('vb-cable'));
  $('setup').addEventListener('pointerdown', e => { if (e.target === $('setup')) closeSetup(); });

  window.matchMedia('(resolution: 1dppx)').addEventListener('change', () => graph.refreshColors());
}

async function init(): Promise<void> {
  wire();
  meq.onState(render);
  render(await meq.getState());
  $('graph').focus({ preventScroll: true });
}

void init();
