// Salvataggio delle impostazioni: asincrono (non blocca mai l'interfaccia), raggruppato
// (una scrittura ogni 600 ms al massimo) e atomico (file temporaneo + rinomina: un crash
// a metà scrittura non lascia mai un settings.json rovinato).
import { mkdir, readFile, rename, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { sanitizeSettings, type Settings } from '../shared/model';

export class Store {
  private timer: NodeJS.Timeout | null = null;
  private writing: Promise<void> = Promise.resolve();
  private dirty = false;

  constructor(private readonly file: string, private readonly get: () => Settings) {}

  static async load(file: string): Promise<Settings> {
    try {
      // la versione 1.x scriveva UTF-8 senza BOM; il BOM viene comunque tollerato
      const txt = (await readFile(file, 'utf8')).replace(/^﻿/, '');
      return sanitizeSettings(JSON.parse(txt));
    } catch {
      return sanitizeSettings(null);
    }
  }

  schedule(delayMs = 600): void {
    this.dirty = true;
    if (this.timer) clearTimeout(this.timer);
    this.timer = setTimeout(() => { this.timer = null; void this.flush(); }, delayMs);
  }

  get pending(): boolean { return this.dirty; }

  flush(): Promise<void> {
    if (this.timer) { clearTimeout(this.timer); this.timer = null; }
    if (!this.dirty) return this.writing;
    this.dirty = false;
    const json = JSON.stringify(this.get());
    this.writing = this.writing.then(async () => {
      await mkdir(path.dirname(this.file), { recursive: true });
      const tmp = this.file + '.tmp';
      await writeFile(tmp, json, 'utf8');
      await rename(tmp, this.file);
    }).catch(() => { this.dirty = true; });
    return this.writing;
  }
}
