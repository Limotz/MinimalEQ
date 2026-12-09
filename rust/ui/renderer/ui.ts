// I pezzi di interfaccia che ricorrono ovunque: elementi, icone e le "pill".
//
// Una pill è il modo di MinimalEQ di dire una cosa sola: un'icona, due parole, un colore che ne
// dice il peso. Sostituisce le frasi lasciate a galleggiare in mezzo alla pagina — quelle che
// nessuno legge e che fanno sembrare l'app un prototipo.

export const $ = <T extends HTMLElement = HTMLElement>(id: string) => document.getElementById(id) as T;

export const el = <K extends keyof HTMLElementTagNameMap>(tag: K, cls?: string, text?: string) => {
  const e = document.createElement(tag);
  if (cls) e.className = cls;
  if (text !== undefined) e.textContent = text;
  return e;
};

const NS = 'http://www.w3.org/2000/svg';

// `d` singolo o più tracciati (le icone con due segni, es. la rotella del mouse)
export type IconPath = string | readonly string[];

export function svgIcon(d: IconPath): SVGSVGElement {
  const s = document.createElementNS(NS, 'svg');
  s.setAttribute('viewBox', '0 0 24 24');
  s.setAttribute('aria-hidden', 'true');
  for (const one of Array.isArray(d) ? d : [d]) {
    const p = document.createElementNS(NS, 'path');
    p.setAttribute('d', one);
    s.appendChild(p);
  }
  return s;
}

// Tracciati condivisi: stesso tratto e stessa griglia 24x24 delle icone già nella finestra.
export const ICONS = {
  pen: 'M4 20h4L19 9l-4-4L4 16zM14 6l4 4',
  copy: 'M9 9h10v10H9zM5 15V5h10',
  x: 'M6 6l12 12M18 6L6 18',
  share: 'M12 15V4M8 8l4-4 4 4M5 14v5h14v-5',   // esporta: freccia che esce dal vassoio
  load: 'M12 4v11M8 11l4 4 4-4M5 14v5h14v-5',   // importa: freccia che entra nel vassoio
  check: 'M5 12.5l4.5 4.5L19 7.5',
  clock: ['M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z', 'M12 7v5l3.5 2'],
  ear: 'M8.5 21a2.5 2.5 0 0 1-2.5-2.5c0-2-1.5-3-2.5-5A8.5 8.5 0 1 1 20 10c0 3-2 4.5-4 5.5s-2 2-2 3.5',
  mic: ['M12 3a3 3 0 0 1 3 3v6a3 3 0 0 1-6 0V6a3 3 0 0 1 3-3z', 'M5 11a7 7 0 0 0 14 0M12 18v3'],
  phone: 'M7 3h3l2 5-2.5 1.5a11 11 0 0 0 5 5L16 12l5 2v3a2 2 0 0 1-2.2 2A16 16 0 0 1 5 5.2 2 2 0 0 1 7 3z',
  split: ['M4 7h5l4 10h7', 'M17 4l3 3-3 3'],
  drag: ['M12 4v16', 'M8.5 7.5 12 4l3.5 3.5', 'M8.5 16.5 12 20l3.5-3.5'],
  keys: ['M4 6h16v12H4z', 'M8 10h.01M12 10h.01M16 10h.01M8 14h8'],
  wheel: ['M9 4h6a3 3 0 0 1 3 3v10a3 3 0 0 1-3 3H9a3 3 0 0 1-3-3V7a3 3 0 0 1 3-3z', 'M12 8v3'],
  tap: ['M9 11V6a2 2 0 0 1 4 0v8', 'M13 11.5a2 2 0 0 1 4 0V16a5 5 0 0 1-5 5h-1a5 5 0 0 1-5-5v-2.5a2 2 0 0 1 4 0'],
  spark: ['M12 3v4M12 17v4M3 12h4M17 12h4', 'M7.5 7.5 9 9M15 15l1.5 1.5M16.5 7.5 15 9M9 15l-1.5 1.5'],
  wave: 'M3 12h2.5l2-6 3 12 2.5-9 2 3H21',
  target: ['M12 21a9 9 0 1 0 0-18 9 9 0 0 0 0 18z', 'M12 16a4 4 0 1 0 0-8 4 4 0 0 0 0 8z', 'M12 12h.01'],
  film: ['M3 5h18v14H3z', 'M10 9.5l5 2.5-5 2.5z'],   // schermo con il triangolo del play
  music: ['M9 18V5l12-2v13', 'M9 18a3 3 0 1 1-6 0 3 3 0 0 1 6 0z', 'M21 16a3 3 0 1 1-6 0 3 3 0 0 1 6 0z'],   // due note: la playlist
  scales: ['M12 4v16', 'M6 8h12', 'M6 8 3 14h6zM18 8l-3 6h6z'],
  link: ['M10 14a4 4 0 0 1 0-5.7l2-2a4 4 0 1 1 5.7 5.7l-1 1', 'M14 10a4 4 0 0 1 0 5.7l-2 2A4 4 0 1 1 6.3 12l1-1'],
  alert: ['M12 4 2.5 20h19L12 4z', 'M12 10v4M12 17h.01'],
  app: ['M4 5h16v14H4z', 'M4 9h16'],
  plus: 'M12 5v14M5 12h14',
  // pannello cuffie
  headphones: ['M4 15v-3a8 8 0 0 1 16 0v3', 'M20 15.5a2.5 2.5 0 0 1-2.5 2.5H16v-6h1.5a2.5 2.5 0 0 1 2.5 2.5zM4 15.5A2.5 2.5 0 0 0 6.5 18H8v-6H6.5A2.5 2.5 0 0 0 4 14.5z'],
  upload: ['M12 15V4', 'M7.5 8.5 12 4l4.5 4.5', 'M4 15v3a2 2 0 0 0 2 2h12a2 2 0 0 0 2-2v-3'],
  // menu profilo
  search: 'M11 18a7 7 0 1 0 0-14 7 7 0 0 0 0 14zM20 20l-4-4',
  monitor: 'M4 5h16v11H4zM9 20h6M12 16v4',
  dots: 'M6 12h.01M12 12h.01M18 12h.01',
  lock: 'M5 11h14v10H5zM8 11V8a4 4 0 0 1 8 0v3',
  trash: 'M4 7h16M9 7V4h6v3M6 7l1 13h10l1-13',
  // categorie delle impostazioni e supporto
  gear: ['M12 15a3 3 0 1 0 0-6 3 3 0 0 0 0 6z', 'M19 12a7 7 0 0 0-.1-1.2l2-1.6-2-3.4-2.4.9a7 7 0 0 0-2-1.2L14 3h-4l-.5 2.5a7 7 0 0 0-2 1.2l-2.4-.9-2 3.4 2 1.6a7 7 0 0 0 0 2.4l-2 1.6 2 3.4 2.4-.9a7 7 0 0 0 2 1.2L10 21h4l.5-2.5a7 7 0 0 0 2-1.2l2.4.9 2-3.4-2-1.6c.1-.4.1-.8.1-1.2z'],
  speaker: ['M4 9h4l5-4v14l-5-4H4z', 'M16.5 8.5a5 5 0 0 1 0 7M19 6a8.5 8.5 0 0 1 0 12'],
  pad: ['M7 8h10a4 4 0 0 1 4 4v1.5a3 3 0 0 1-5.4 1.8L14.5 14h-5l-1.1 1.3A3 3 0 0 1 3 13.5V12a4 4 0 0 1 4-4z', 'M8 10.5v3M6.5 12h3M15.5 11h.01M17.5 13h.01'],
  palette: ['M12 3a9 9 0 1 0 0 18c1 0 1.5-.8 1.5-1.6 0-1.1-.9-1.4-.9-2.4 0-.9.7-1.5 1.6-1.5H16a5 5 0 0 0 5-5c0-4.1-4-7.5-9-7.5z', 'M7.5 12h.01M9.5 8h.01M14.5 8h.01'],
  heart: 'M12 20s-7.5-4.6-7.5-10.2A4.3 4.3 0 0 1 12 7a4.3 4.3 0 0 1 7.5 2.8C19.5 15.4 12 20 12 20z',
  cup: ['M4 9h13v5a5 5 0 0 1-5 5H9a5 5 0 0 1-5-5z', 'M17 10h1.5a2.5 2.5 0 0 1 0 5H17', 'M8 3.5c0 1 1 1 1 2M12 3.5c0 1 1 1 1 2'],
  star: 'M12 3.5l2.6 5.3 5.9.9-4.3 4.1 1 5.8L12 16.9l-5.2 2.7 1-5.8-4.3-4.1 5.9-.9z',
} as const;

export type PillTone = 'plain' | 'on' | 'ok' | 'warn' | 'err';

/** una pill: icona (facoltativa), poche parole, un tono che ne dice il peso */
export function pill(text: string, icon?: IconPath, tone: PillTone = 'plain'): HTMLSpanElement {
  const p = el('span', `pill${tone === 'plain' ? '' : ' ' + tone}`);
  if (icon) p.appendChild(svgIcon(icon));
  p.appendChild(el('span', 'pill-text', text));
  return p;
}
