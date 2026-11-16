// Nome leggibile e icona delle app collegate ai profili ("Spotify" con la sua icona invece di
// "spotify.exe"). Vengono dal catalogo dell'helper (menu Start + programmi aperti), lo stesso del
// selettore. Le voci delle app collegate restano salvate qui: al prossimo avvio si vedono subito,
// anche se nel frattempo l'app non è aperta. Per le app sconosciute: nome ripulito + iniziale.
import type { AppCatalog, MeqApi } from '../shared/api';

export interface AppLook { name: string; icon: string | null }

const KEY = 'meq.appinfo.v1';
const STALE_MS = 60_000;   // un'app sconosciuta fa rileggere il catalogo al massimo una volta al minuto

// "my_game-x64.exe" -> "My game x64"
export function prettyExe(exe: string): string {
  const base = exe.replace(/\.exe$/i, '').replace(/[_-]+/g, ' ').trim();
  return base ? base.charAt(0).toUpperCase() + base.slice(1) : exe;
}

// icona dell'app (o la sua iniziale se non ce l'ha), nello stile del selettore
export function appIconEl(look: AppLook, cls: string, size: number): HTMLSpanElement {
  const box = document.createElement("span");
  box.className = cls;
  if (look.icon) {
    const img = document.createElement("img");
    img.src = `data:image/png;base64,${look.icon}`;
    img.alt = "";
    img.width = size;
    img.height = size;
    box.appendChild(img);
  } else {
    box.textContent = look.name.slice(0, 1).toUpperCase();
    box.classList.add("letter");
  }
  return box;
}

export class AppInfo {
  private map = new Map<string, AppLook>();
  private busy = false;
  private last = 0;

  constructor(private readonly meq: MeqApi, private readonly linked: () => string[], private readonly onChange: () => void) {
    try {
      const saved = JSON.parse(localStorage.getItem(KEY) ?? '{}') as Record<string, AppLook>;
      for (const [exe, v] of Object.entries(saved)) {
        if (v && typeof v.name === 'string') this.map.set(exe, { name: v.name, icon: typeof v.icon === 'string' ? v.icon : null });
      }
    } catch { /* niente di salvato */ }
  }

  // nomi dati a mano (impostazioni «AppNames»): vincono sul catalogo
  private custom: Record<string, string> = {};
  setNames(names: Record<string, string>): void { this.custom = names; }

  look(exe: string): AppLook {
    const l = this.map.get(exe) ?? { name: prettyExe(exe), icon: null };
    const mine = this.custom[exe];
    return mine ? { name: mine, icon: l.icon } : l;
  }

  /** il nome che l'app avrebbe senza quello dato a mano */
  autoName(exe: string): string { return this.map.get(exe)?.name ?? prettyExe(exe); }

  known(exe: string): boolean { return this.map.has(exe); }

  // catalogo appena letto (anche dal selettore): si tiene e si ridisegna se cambia qualcosa
  absorb(c: AppCatalog): void {
    let changed = false;
    for (const a of c.apps) {
      const old = this.map.get(a.exe);
      // un'icona già trovata non si perde se questa volta manca
      const next = { name: a.name, icon: a.icon ?? old?.icon ?? null };
      if (!old || old.name !== next.name || old.icon !== next.icon) { this.map.set(a.exe, next); changed = true; }
    }
    if (!changed) return;
    this.save();
    this.onChange();
  }

  // legge il catalogo; con force=false solo se c'è un'app sconosciuta (collegata o tra le "extra",
  // es. quelle che suonano nell'Analisi intelligente) e non l'ha letto da poco
  async refresh(force = false, extra: readonly string[] = []): Promise<void> {
    if (this.busy) return;
    if (!force && (Date.now() - this.last < STALE_MS || [...this.linked(), ...extra].every(e => this.known(e)))) return;
    this.busy = true;
    this.last = Date.now();
    try {
      const c = await this.meq.appCatalog();
      if (c.supported) this.absorb(c);
    } catch { /* si riprova più tardi */ }
    finally { this.busy = false; }
  }

  // si salvano solo le app collegate (le icone pesano: tutto il catalogo sarebbe troppo)
  private save(): void {
    const keep: Record<string, AppLook> = {};
    for (const exe of new Set(this.linked())) { const v = this.map.get(exe); if (v) keep[exe] = v; }
    try { localStorage.setItem(KEY, JSON.stringify(keep)); } catch { /* spazio esaurito: pazienza */ }
  }
}
