// Regole di sicurezza dalla guida ufficiale di Electron (electronjs.org/docs/latest/tutorial/security).
// I numeri tra parentesi sono i punti della checklist.
import { app, protocol, session, shell, type IpcMainEvent, type IpcMainInvokeEvent, type WebContents } from 'electron';
import { readFile } from 'node:fs/promises';
import path from 'node:path';

// solo questi tipi di file vengono serviti all'interfaccia
const MIME: Record<string, string> = {
  '.html': 'text/html; charset=utf-8',
  '.js': 'text/javascript; charset=utf-8',
  '.css': 'text/css; charset=utf-8',
  '.map': 'application/json; charset=utf-8',
  '.svg': 'image/svg+xml',
  '.png': 'image/png',
  '.woff2': 'font/woff2',
};

export const SCHEME = 'app';
export const HOST = 'meq';
export const APP_ORIGIN = `${SCHEME}://${HOST}`;
export const START_URL = `${APP_ORIGIN}/index.html`;

// (7) Content Security Policy rigida: solo file dell'app, niente script inline, nessuna rete
export const CSP = [
  "default-src 'none'",
  "script-src 'self'",
  "style-src 'self'",
  "img-src 'self' data:",
  "font-src 'self'",
  "connect-src 'none'",
  "object-src 'none'",
  "base-uri 'none'",
  "form-action 'none'",
  "frame-ancestors 'none'",
].join('; ');

// Siti esterni che l'app può aprire nel browser (13): solo questi, mai URL arbitrari
const EXTERNAL_ALLOW = new Set([
  'https://sourceforge.net/projects/equalizerapo/',
  'https://vb-audio.com/Cable/', // VB-CABLE: sito dell'autore (licenza donationware: va indicato e reso raggiungibile)
]);

export function openExternalSafe(url: string): void {
  if (EXTERNAL_ALLOW.has(url)) void shell.openExternal(url);
}

// Da chiamare prima di app.whenReady(): lo schema app:// è "standard" e "sicuro" come https
export function registerScheme(): void {
  protocol.registerSchemesAsPrivileged([
    { scheme: SCHEME, privileges: { standard: true, secure: true, supportFetchAPI: true } },
  ]);
}

// (18) Protocollo personalizzato al posto di file://: serve solo i file della cartella dell'interfaccia
export function serveRenderer(rendererDir: string): void {
  const root = path.resolve(rendererDir);
  protocol.handle(SCHEME, async req => {
    const url = new URL(req.url);
    if (url.host !== HOST || req.method !== 'GET') return new Response('Not found', { status: 404 });
    const rel = decodeURIComponent(url.pathname).replace(/^\/+/, '') || 'index.html';
    const file = path.resolve(root, rel);
    // niente "../": il file deve stare dentro la cartella dell'interfaccia
    if (file !== root && !file.startsWith(root + path.sep)) return new Response('Forbidden', { status: 403 });
    const type = MIME[path.extname(file).toLowerCase()];
    if (!type) return new Response('Not found', { status: 404 });
    let body: Buffer;
    try { body = await readFile(file); } catch { return new Response('Not found', { status: 404 }); }
    return new Response(new Uint8Array(body), {
      status: 200,
      headers: { 'Content-Type': type, 'Content-Security-Policy': CSP, 'X-Content-Type-Options': 'nosniff', 'Cache-Control': 'no-cache' },
    });
  });
}

export function hardenSession(): void {
  const ses = session.defaultSession;
  // (5) nessun permesso (microfono, notifiche, posizione...): l'interfaccia non ne ha bisogno
  ses.setPermissionRequestHandler((_wc, _perm, cb) => cb(false));
  ses.setPermissionCheckHandler(() => false);
  ses.setDevicePermissionHandler(() => false);
  // nessuna richiesta di rete in uscita dall'interfaccia
  ses.webRequest.onBeforeRequest((details, cb) => {
    const ok = details.url.startsWith(APP_ORIGIN + '/') || details.url.startsWith('devtools://') || details.url.startsWith('data:');
    cb({ cancel: !ok });
  });
}

// (12)(13)(14) niente navigazione, nuove finestre o webview
export function hardenContents(): void {
  app.on('web-contents-created', (_e, contents: WebContents) => {
    contents.on('will-navigate', (ev, url) => { if (!url.startsWith(APP_ORIGIN + '/')) ev.preventDefault(); });
    contents.on('will-redirect', (ev, url) => { if (!url.startsWith(APP_ORIGIN + '/')) ev.preventDefault(); });
    contents.on('will-attach-webview', ev => ev.preventDefault());
    contents.setWindowOpenHandler(() => ({ action: 'deny' }));
  });
}

// (17) ogni messaggio IPC deve arrivare dalla nostra pagina, non da altro
export function trustedSender(e: IpcMainInvokeEvent | IpcMainEvent, expected: () => WebContents | null): boolean {
  const frame = e.senderFrame;
  const wc = expected();
  return !!frame && !!wc && e.sender === wc && frame === wc.mainFrame && frame.url.startsWith(APP_ORIGIN + '/');
}
