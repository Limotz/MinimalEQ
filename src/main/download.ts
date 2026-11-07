// Download dei componenti esterni (Equalizer APO, VB-CABLE) dal processo principale.
// Si usa node:https e non la sessione di Electron: l'interfaccia resta senza rete (vedi security.ts).
// Solo https, redirect limitati, dimensione massima, timeout di inattività. La verifica del file
// (impronta o firma digitale) la fa poi l'helper, da amministratore, sulla sua copia protetta.
import { get } from 'node:https';
import { createHash } from 'node:crypto';
import { createWriteStream } from 'node:fs';
import { mkdir, rm } from 'node:fs/promises';
import path from 'node:path';

const MAX_BYTES = 64 * 1024 * 1024;
const IDLE_MS = 30_000;
const UA = 'MinimalEQ-Setup/2.0';

export class DownloadError extends Error {}

function open(url: string, redirects = 0): Promise<import('node:http').IncomingMessage> {
  return new Promise((resolve, reject) => {
    const u = new URL(url);
    if (u.protocol !== 'https:') { reject(new DownloadError('indirizzo non sicuro')); return; }
    const req = get(u, { headers: { 'User-Agent': UA, Accept: '*/*' }, timeout: IDLE_MS }, res => {
      const code = res.statusCode ?? 0;
      if (code >= 300 && code < 400 && res.headers.location) {
        res.resume();
        if (redirects >= 8) { reject(new DownloadError('troppi reindirizzamenti')); return; }
        resolve(open(new URL(res.headers.location, u).toString(), redirects + 1));
        return;
      }
      if (code !== 200) { res.resume(); reject(new DownloadError(`il server ha risposto ${code}`)); return; }
      resolve(res);
    });
    req.on('timeout', () => req.destroy(new DownloadError('il server non risponde')));
    req.on('error', e => reject(e instanceof DownloadError ? e : new DownloadError('connessione non riuscita')));
  });
}

// Scarica in un file; restituisce l'MD5 (per un primo controllo veloce prima di chiedere i permessi)
export async function downloadFile(url: string, file: string, progress: (pct: number | null) => void): Promise<string> {
  await mkdir(path.dirname(file), { recursive: true });
  const res = await open(url);
  const total = Number(res.headers['content-length']) || 0;
  if (total > MAX_BYTES) { res.destroy(); throw new DownloadError('file troppo grande'); }
  const md5 = createHash('md5');
  let got = 0;
  let lastPct = -1;
  await new Promise<void>((resolve, reject) => {
    const out = createWriteStream(file);
    const fail = (e: unknown) => { res.destroy(); out.destroy(); reject(e instanceof DownloadError ? e : new DownloadError('download interrotto')); };
    res.setTimeout(IDLE_MS, () => fail(new DownloadError('download bloccato')));
    res.on('data', (chunk: Buffer) => {
      got += chunk.length;
      if (got > MAX_BYTES) { fail(new DownloadError('file troppo grande')); return; }
      md5.update(chunk);
      const pct = total ? Math.floor((got / total) * 100) : null;
      if (pct !== lastPct) { lastPct = pct ?? -1; progress(pct); }
    });
    res.on('error', fail);
    out.on('error', fail);
    out.on('finish', () => resolve());
    res.pipe(out);
  }).catch(async e => { await rm(file, { force: true }); throw e; });
  return md5.digest('hex');
}

// Testo di una pagina (piccola): serve per trovare il nome dell'ultimo pacchetto di VB-CABLE
export async function fetchText(url: string, maxBytes = 2 * 1024 * 1024): Promise<string> {
  const res = await open(url);
  return new Promise((resolve, reject) => {
    const parts: Buffer[] = [];
    let got = 0;
    res.setTimeout(IDLE_MS, () => { res.destroy(); reject(new DownloadError('il server non risponde')); });
    res.on('data', (c: Buffer) => {
      got += c.length;
      if (got > maxBytes) { res.destroy(); reject(new DownloadError('pagina troppo grande')); return; }
      parts.push(c);
    });
    res.on('end', () => resolve(Buffer.concat(parts).toString('utf8')));
    res.on('error', () => reject(new DownloadError('connessione non riuscita')));
  });
}
