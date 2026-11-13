// Selettore delle app: nome leggibile e icona vera, con in cima quelle aperte adesso.
// Il percorso dell'eseguibile non serve a chi usa MinimalEQ: qui si scelgono "Counter-Strike 2"
// e "Spotify", non "C:\Program Files\...\cs2.exe". Chi ha un programma portable o fuori dal menu
// Start usa comunque il pulsante "Scegli un file .exe".
import type { AppCatalog, AppCatalogEntry, AppState, MeqApi } from '../shared/api';
import { isListenableApp } from '../shared/model';
import { prettyExe } from './appinfo';
import { shownName, t } from '../shared/i18n';

const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;
const el = <K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string) => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
};

// senza accenti e maiuscole: "pokemon" trova "Pokémon"
const fold = (s: string) => s.toLowerCase().normalize('NFD').replace(/[\u0300-\u036f]/g, '');

export class AppPicker {
  private profile = '';
  private catalog: AppCatalog | null = null;   // tenuto da un'apertura all'altra: le icone non cambiano
  private loading = false;
  private rows: HTMLElement[] = [];
  private cursor = -1;
  private playingKey = '';

  // onCatalog: il catalogo letto serve anche a mostrare nome e icona delle app già collegate
  constructor(private readonly meq: MeqApi, private readonly state: () => AppState, private readonly onCatalog: (c: AppCatalog) => void = () => {}) {
    $('pickClose').addEventListener('click', () => this.close());
    $('picker').addEventListener('pointerdown', e => { if (e.target === $('picker')) this.close(); });
    $('pickFile').addEventListener('click', () => {
      const name = this.profile;
      this.close();
      void this.meq.addApps(name);   // la finestra "apri file" la apre il processo principale
    });
    $<HTMLInputElement>('pickSearch').addEventListener('input', () => this.renderList());
    $('picker').addEventListener('keydown', e => this.onKey(e));
  }

  get open(): boolean { return !$('picker').hidden; }

  // nuovo stato: se è cambiato chi sta suonando, l'elenco si aggiorna da solo
  onState(): void {
    if (this.open && this.playingNow().join('|') !== this.playingKey) this.renderList();
  }

  // app che suonano adesso: stessa fonte e stesse regole dell'Analisi intelligente
  private playingNow(): string[] { return this.state().playing.filter(isListenableApp); }

  show(profile: string): void {
    this.profile = profile;
    this.cursor = -1;
    $('picker').hidden = false;
    $('pickSub').textContent = t('Collega un gioco o un\'app al profilo «{profile}»', { profile });
    const search = $<HTMLInputElement>('pickSearch');
    search.value = '';
    this.renderList();
    search.focus();
    void this.load();
  }

  close(): void {
    $('picker').hidden = true;
    $('graph').focus({ preventScroll: true });
  }

  // il catalogo già letto si mostra subito e si aggiorna dietro (le app aperte cambiano)
  private async load(): Promise<void> {
    if (this.loading) return;
    this.loading = true;
    try {
      const c = await this.meq.appCatalog();
      this.catalog = c;
      if (c.supported) this.onCatalog(c);
    } catch {
      this.catalog = { supported: true, apps: [], error: t('Lettura delle app non riuscita.') };
    } finally {
      this.loading = false;
      if (this.open) this.renderList();
    }
  }

  // profilo a cui l'app è già collegata (null = libera)
  private linkedTo(exe: string): string | null {
    for (const p of this.state().settings.Profiles) if (p.Apps.includes(exe)) return p.Name;
    return null;
  }

  private pick(exe: string): void {
    const name = this.profile;
    this.close();
    void this.meq.addApp(name, exe);
  }

  private row(a: AppCatalogEntry): HTMLElement {
    const b = el('button', 'pick-row');
    b.type = 'button';
    const icon = el('span', 'pick-icon');
    if (a.icon) {
      const img = el('img');
      img.src = `data:image/png;base64,${a.icon}`;
      img.alt = '';
      img.width = 32;
      img.height = 32;
      icon.appendChild(img);
    } else {
      icon.textContent = a.name.slice(0, 1).toUpperCase();
      icon.classList.add('letter');
    }
    const body = el('span', 'pick-body');
    body.append(el('span', 'pick-name', a.name), el('span', 'pick-exe', a.exe));
    b.append(icon, body);

    const where = this.linkedTo(a.exe);
    const here = this.state().settings.Profiles.some(p => p.Name === this.profile && p.Apps.includes(a.exe));
    if (here) b.appendChild(el('span', 'pick-tag here', t('già collegata')));
    else if (where) b.appendChild(el('span', 'pick-tag', t('anche in {profile}', { profile: shownName(where) })));
    else if (a.playing) b.appendChild(el('span', 'pick-tag live', t('sta suonando')));
    else if (a.open) b.appendChild(el('span', 'pick-tag', t('aperta')));

    if (here) {
      b.disabled = true;
      b.title = t('{app} è già collegata a questo profilo', { app: a.name });
    } else {
      // collegata altrove resta anche lì: i due profili diventano la sua famiglia
      b.title = where
        ? t('Collega {app} anche a «{profile}»: resta pure su «{other}», e userà questo (passi dall\'uno all\'altro col tasto «Passa al profilo successivo»)', { app: a.name, profile: this.profile, other: where })
        : t('Collega {app} a «{profile}»', { app: a.name, profile: this.profile });
      b.addEventListener('click', () => this.pick(a.exe));
    }
    return b;
  }

  private renderList(): void {
    const list = $('pickList');
    list.replaceChildren();
    this.rows = [];
    this.cursor = -1;
    const c = this.catalog;

    if (!c) { list.appendChild(el('p', 'pick-note', t('Leggo le app installate…'))); return; }
    if (!c.supported) {
      list.appendChild(el('p', 'pick-note', t('Su questo sistema il selettore non è disponibile: usa «Scegli un file».')));
      return;
    }
    if (c.error) { list.appendChild(el('p', 'pick-note err', c.error)); return; }

    const q = fold($<HTMLInputElement>('pickSearch').value.trim());
    const match = (a: AppCatalogEntry) => !q || fold(a.name).includes(q) || fold(a.exe).includes(q);
    // chi suona lo dice lo stato (aggiornato di continuo), non il catalogo letto all'apertura.
    // Un'app che suona ma non è nel catalogo (es. senza finestra) compare lo stesso.
    const now = this.playingNow();
    this.playingKey = now.join('|');
    const playing = new Set(now);
    const all: AppCatalogEntry[] = c.apps.map(a => ({ ...a, playing: playing.has(a.exe) }));
    for (const exe of now) {
      if (!all.some(a => a.exe === exe)) all.push({ exe, name: prettyExe(exe), open: true, playing: true, icon: null });
    }
    const apps = all.filter(match);
    // prima chi sta suonando, poi chi è solo aperto, il resto in ordine alfabetico
    const sounding = apps.filter(a => a.playing).sort((x, y) => x.name.localeCompare(y.name));
    const live = apps.filter(a => a.open && !a.playing);
    const rest = apps.filter(a => !a.open && !a.playing);

    if (apps.length === 0) {
      list.appendChild(el('p', 'pick-note', q
        ? t('Nessuna app trovata per «{q}». Usa «Scegli un file» per i programmi portable.', { q: $<HTMLInputElement>('pickSearch').value.trim() })
        : t('Nessuna app trovata. Usa «Scegli un file».')));
      return;
    }

    const section = (title: string, items: AppCatalogEntry[]) => {
      if (items.length === 0) return;
      list.appendChild(el('span', 'caps pick-caps', t(title)));
      for (const a of items) {
        const r = this.row(a);
        list.appendChild(r);
        if (!(r as HTMLButtonElement).disabled) this.rows.push(r);
      }
    };
    section('IN RIPRODUZIONE', sounding);
    section('APERTE ADESSO', live);
    section(live.length || sounding.length ? 'TUTTE LE APP' : 'APP INSTALLATE', rest);
  }

  private onKey(e: KeyboardEvent): void {
    if (e.key === 'Escape') { e.preventDefault(); this.close(); return; }
    if (e.key === 'ArrowDown' || e.key === 'ArrowUp') {
      if (this.rows.length === 0) return;
      e.preventDefault();
      this.cursor = (this.cursor + (e.key === 'ArrowDown' ? 1 : -1) + this.rows.length) % this.rows.length;
      const r = this.rows[this.cursor];
      r.focus();
      r.scrollIntoView({ block: 'nearest' });
      return;
    }
    // Invio dalla ricerca: se c'è una sola app che corrisponde, è quella che vuoi
    if (e.key === 'Enter' && e.target === $('pickSearch') && this.rows.length === 1) {
      e.preventDefault();
      this.rows[0].click();
    }
  }
}
