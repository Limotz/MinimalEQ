// Processo principale di MinimalEQ (Electron).
import { app, BrowserWindow, Menu, nativeImage, Tray, type NativeImage } from 'electron';
import path from 'node:path';
import { themeOf, waveOf } from '../shared/model';
import { CH, type AppState } from '../shared/api';
import { EDITION, EDITION_NAME } from '../shared/edition';
import { hardenContents, hardenSession, registerScheme, serveRenderer, START_URL } from './security';
import { Store } from './store';
import { Engine } from './engine';
import { loadPlatform } from './platform';
import { registerIpc } from './ipc';
import { SetupManager, setupFile } from './setup';
import type { AnalysisSource, SpectrumSource } from './platform/types';

// Prestazioni: niente menu dell'applicazione (si evita di costruirlo all'avvio)
Menu.setApplicationMenu(null);
registerScheme();
hardenContents();

const BG: Record<string, string> = { dark: '#121214', light: '#f6f6f8', oled: '#000000' };
const FG: Record<string, string> = { dark: '#ededf0', light: '#18181c', oled: '#ffffff' };
const startHidden = process.argv.includes('--hidden') || process.argv.includes('--tray');

let win: BrowserWindow | null = null;
let tray: Tray | null = null;
let engine: Engine | null = null;
let store: Store | null = null;
let setup: SetupManager | null = null;
let spectrum: SpectrumSource | null = null;
let analysis: AnalysisSource | null = null;

// lo spettro gira solo con la finestra aperta e visibile (in area di notifica o ridotta a icona: fermo)
function updateSpectrum(): void {
  const on = !!engine?.s.Spectrum && !!win && !win.isDestroyed() && win.isVisible() && !win.isMinimized();
  spectrum?.setActive(on);
  // motore nuovo attivo: un profilo con app mostra lo spettro delle sole sue app
  const e = engine;
  const p = e?.selectedProfile;
  const own = !!e && !!p && e.perAppOn && e.s.NewEngine && e.perApp.mode === 'exclusive' && !e.perApp.fallback
    && p.Apps.length > 0 && p.Name !== e.s.DefaultProfile;
  spectrum?.setChannel?.(own ? p!.Name : null);
}
let quitting = false;
let balloonShown = false;

const resDir = () => (app.isPackaged ? process.resourcesPath : path.join(app.getAppPath(), 'resources'));

if (!app.requestSingleInstanceLock()) {
  app.quit();
} else {
  app.on('second-instance', () => showMain());
  app.whenReady().then(start).catch(err => {
    console.error(err);
    app.exit(1);
  });
}

function state(): AppState {
  const e = engine!;
  return {
    version: app.getVersion(),
    platform: process.platform === 'win32' || process.platform === 'linux' || process.platform === 'darwin' ? process.platform : 'other',
    // nella Lite l'EQ per app risulta spento (l'impostazione salvata resta per un ritorno alla Pro)
    settings: e.perAppOn === e.s.PerApp ? e.s : { ...e.s, PerApp: false },
    selected: e.selectedProfile.Name,
    active: e.active,
    statusText: e.statusText,
    backend: e.backendStatus,
    autostart: e.autostart,
    appHint: platformHint,
    perApp: e.perApp,
    setup: setup!.state,
    dirty: e.dirty,
    analysis: !!analysis,
    spectrum: !!spectrum,
    playing: e.playing,
    edition: EDITION,
  };
}
let platformHint = '';

async function start(): Promise<void> {
  hardenSession();
  serveRenderer(path.join(__dirname, '..', 'renderer'));

  // impostazioni nella stessa cartella della versione 1.x: %APPDATA%\MinimalEQ\settings.json su Windows
  const settingsFile = path.join(app.getPath('userData'), 'settings.json');
  const [settings, platform] = await Promise.all([Store.load(settingsFile), loadPlatform()]);
  platformHint = platform.appHint;
  engine = new Engine(settings, platform);
  // su disco vanno solo i profili salvati: le modifiche "in prova" restano in memoria finché non premi Salva
  store = new Store(settingsFile, () => engine!.persistable());
  engine.attachStore(store);

  let pushTimer: NodeJS.Timeout | null = null;
  // spettro: arriva ~30 volte al secondo e va dritto all'interfaccia (non passa dallo stato)
  spectrum = platform.spectrum ?? null;
  spectrum?.onData(levels => { if (win && !win.isDestroyed() && win.isVisible()) win.webContents.send(CH.spectrum, levels); });
  // analisi intelligente: lo stato va alla finestra anche se è ridotta a icona (intanto giochi)
  analysis = platform.analysis ?? null;
  analysis?.onData(m => { if (win && !win.isDestroyed()) win.webContents.send(CH.analysis, m); });

  engine.on('change', () => {
    updateSpectrum();
    updateTray();
    // più cambi ravvicinati = un solo aggiornamento dell'interfaccia
    if (pushTimer) return;
    pushTimer = setTimeout(() => {
      pushTimer = null;
      if (win && !win.isDestroyed()) win.webContents.send(CH.state, state());
      applyWindowTheme();
    }, 16);
  });
  engine.on('applyError', msg => {
    engine!.backendStatus = { kind: 'error', message: 'Errore nello scrivere il profilo: ' + msg, action: null };
    engine!.emit('change');
  });

  setup = new SetupManager(platform.setup, setupFile(app.getPath('userData')));
  let sysTimer: NodeJS.Timeout | null = null;
  // VB-CABLE appena installato dal wizard: diventa l'uscita di parcheggio appena Windows la mostra
  let parkOnCable = false;
  setup.on('cableInstalled', () => { parkOnCable = true; });
  setup.on('change', () => {
    const cable = parkOnCable ? setup!.cableId : null;
    if (cable) { parkOnCable = false; engine!.setParkDevice(cable); }
    engine!.emit('change');
    // Equalizer APO installato/collegato da fuori (o dal wizard): si aggiorna il messaggio in basso
    if (!sysTimer) sysTimer = setTimeout(() => { sysTimer = null; void engine!.refreshBackend(); }, 500);
  });
  setup.on('installed', () => engine!.evaluate(true));
  setup.setRealOutput(() => {
    const e = engine!;
    return e.perAppOn && e.s.NewEngine && !e.perApp.fallback ? e.perApp.output : null;
  });
  // la prima configurazione la fa SetupManager da solo: gli serve anche il collegamento a APO
  await setup.start(() => platform.backend.link());

  registerIpc({ engine, setup, platform, getWindow: () => win, state, onLook: () => { updateTray(); applyWindowTheme(); } });

  createTray();
  createWindow();
  engine.start();
  engine.autostart = await platform.autostart.get().catch(() => false);
}

function createWindow(): void {
  const theme = themeOf(engine!.s);
  win = new BrowserWindow({
    width: 1040,
    height: 756,
    minWidth: 900,
    minHeight: 700,
    show: false, // si mostra quando la pagina è pronta: niente lampo bianco
    backgroundColor: BG[theme],
    title: `MinimalEQ ${EDITION_NAME}`,
    icon: windowImage(),
    autoHideMenuBar: true,
    titleBarStyle: process.platform === 'darwin' ? 'hiddenInset' : 'hidden',
    ...(process.platform === 'darwin' ? {} : { titleBarOverlay: { color: BG[theme], symbolColor: FG[theme], height: 36 } }),
    webPreferences: {
      preload: path.join(__dirname, '..', 'preload', 'preload.js'),
      // (2)(3)(4) isolamento del contesto, sandbox, nessun accesso a Node dalla pagina
      contextIsolation: true,
      sandbox: true,
      nodeIntegration: false,
      nodeIntegrationInWorker: false,
      webSecurity: true,
      allowRunningInsecureContent: false,
      experimentalFeatures: false,
      spellcheck: false,
      devTools: !app.isPackaged,
    },
  });

  win.once('ready-to-show', () => { if (!startHidden) win?.show(); });
  win.on('focus', () => { engine!.windowFocused = true; void engine!.refreshBackend(); });
  win.on('blur', () => { engine!.windowFocused = false; });
  for (const ev of ['show', 'hide', 'minimize', 'restore'] as const) win.on(ev as 'show', () => updateSpectrum());
  win.on('close', e => {
    if (quitting) return;
    // chiudendo la finestra MinimalEQ resta nell'area di notifica
    e.preventDefault();
    win?.hide();
    void store?.flush();
    if (!balloonShown && process.platform === 'win32') {
      balloonShown = true;
      tray?.displayBalloon({ title: 'MinimalEQ', content: 'Continuo a funzionare qui. Clic sull\'icona per riaprire, clic destro per i profili.', iconType: 'info' });
    }
  });
  win.on('closed', () => { win = null; updateSpectrum(); analysis?.stop(); });
  // ricaricando la pagina l'analisi in corso resterebbe senza nessuno che la guarda
  win.webContents.on('did-start-navigation', (_e, _url, inPlace, isMainFrame) => { if (isMainFrame && !inPlace) analysis?.stop(); });
  void win.loadURL(START_URL);
}

function applyWindowTheme(): void {
  if (!win || win.isDestroyed()) return;
  const theme = themeOf(engine!.s);
  win.setBackgroundColor(BG[theme]);
  if (process.platform !== 'darwin') {
    try { win.setTitleBarOverlay({ color: BG[theme], symbolColor: FG[theme], height: 36 }); } catch { /* non supportato */ }
  }
  win.setIcon(windowImage());
}

function showMain(): void {
  if (!win) createWindow();
  if (!win) return;
  if (win.isMinimized()) win.restore();
  win.show();
  win.focus();
}

// ---------- icona nell'area di notifica ----------

const iconCache = new Map<string, NativeImage>();
function windowImage(): NativeImage {
  const wave = waveOf(engine!.s).toLowerCase();
  const key = 'win-' + wave;
  let img = iconCache.get(key);
  if (!img) { img = nativeImage.createFromPath(path.join(resDir(), 'icons', `window-${wave}.png`)); iconCache.set(key, img); }
  return img;
}

function trayImage(): NativeImage {
  const wave = waveOf(engine!.s);
  let img = iconCache.get(wave);
  if (!img) {
    img = nativeImage.createFromPath(path.join(resDir(), 'icons', `tray-${wave.toLowerCase()}.png`));
    const x2 = path.join(resDir(), 'icons', `tray-${wave.toLowerCase()}@2x.png`);
    const big = nativeImage.createFromPath(x2);
    if (!big.isEmpty()) img.addRepresentation({ scaleFactor: 2, buffer: big.toPNG() });
    iconCache.set(wave, img);
  }
  return img;
}

function createTray(): void {
  tray = new Tray(trayImage());
  tray.on('click', () => showMain());
  tray.on('double-click', () => showMain());
  updateTray();
}

function updateTray(): void {
  if (!tray || !engine) return;
  const e = engine;
  const tip = `MinimalEQ ${EDITION_NAME} — ${e.s.Bypass ? 'EQ spento' : e.active}`;
  tray.setToolTip(tip.length > 63 ? tip.slice(0, 63) : tip);
  tray.setImage(trayImage());
  tray.setContextMenu(Menu.buildFromTemplate([
    { label: 'Apri MinimalEQ', click: () => showMain() },
    { type: 'separator' },
    ...e.s.Profiles.map(p => ({
      label: p.Name.replace(/&/g, '&&'),
      type: 'radio' as const,
      checked: p.Name === e.active,
      click: () => e.pickFromTray(p.Name),
    })),
    { type: 'separator' },
    { label: 'Cambio automatico', type: 'checkbox', checked: e.s.AutoSwitch, click: () => e.setAutoSwitch(!e.s.AutoSwitch) },
    { label: 'EQ acceso', type: 'checkbox', checked: !e.s.Bypass, click: () => e.setBypass(!e.s.Bypass) },
    { type: 'separator' },
    { label: 'Esci', click: () => quit() },
  ]));
}

// ---------- uscita ----------

function quit(): void {
  quitting = true;
  app.quit();
}

app.on('before-quit', () => { quitting = true; });

let cleaned = false;
app.on('will-quit', e => {
  if (cleaned) return;
  e.preventDefault();
  cleaned = true;
  const done = Promise.allSettled([store?.flush(), engine?.dispose()]);
  // al massimo 3 secondi, poi si esce comunque
  void Promise.race([done, new Promise(r => setTimeout(r, 3000))]).finally(() => {
    tray?.destroy();
    app.exit(0);
  });
});

// con la finestra chiusa l'app resta nell'area di notifica (anche su Linux/Windows)
app.on('window-all-closed', () => { /* resta attiva */ });
app.on('activate', () => showMain());
