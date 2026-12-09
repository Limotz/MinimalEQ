// Guida al primo avvio: scurisce la finestra e illumina un pezzo dell'app vera alla volta, con una
// frase e i pulsanti Indietro / Avanti / Salta. Parte una volta sola, finita la configurazione
// audio; dalle impostazioni (Generale → «Rivedi la guida») si rivede quando vuoi.
import type { AppState } from '../shared/api';
import { t } from '../shared/i18n';
import { $, el } from './ui';

const SEEN = 'meq.tourSeen';

interface Step {
  /** elemento da illuminare (se è nascosto, il passo si salta: es. l'analisi dove non c'è) */
  target: () => HTMLElement | null;
  title: string;
  text: (s: AppState) => string;
  /** il passo apre lui quello che mostra (le impostazioni, la finestra dell'analisi) e lo
   *  richiude quando si va avanti o indietro */
  opens?: Opens;
  /** passo che apre qualcosa: c'è solo se vale (l'analisi solo dove c'è il suo pulsante) */
  when?: () => boolean;
}

export type Opens = 'games' | 'analysis' | 'headphones';

/** cosa la guida chiede all'app: aprire e richiudere le impostazioni («Giochi e overlay») o la
 *  finestra dell'analisi intelligente */
export interface TourHooks {
  open(what: Opens): void;
  close(what: Opens): void;
}

const visible = (e: HTMLElement | null) => !!e && !e.hidden && e.offsetParent !== null;

const STEPS: Step[] = [
  {
    target: () => $('profileBtn'),
    title: 'I tuoi profili',
    text: () => t('Ogni profilo è un suono. «Predefinito» vale per tutto il PC: creane altri per i giochi e le app che usi.'),
  },
  // i pulsanti accanto al nome del profilo, da sinistra a destra (quelli nascosti si saltano)
  {
    target: () => $('autoToggle'),
    title: 'Cambio automatico',
    text: () => t('Attiva da solo il profilo dell\'app collegata che stai usando, e lo tiene finché resta aperta.'),
  },
  {
    target: () => $('loudToggle'),
    title: 'Volume uguale',
    text: () => t('Tutti i profili suonano forte uguale: cambiando profilo cambia il colore del suono, non il volume. Tutto si abbassa un po\': alza il volume di Windows.'),
  },
  {
    target: () => $('loudnessToggle'),
    title: 'Loudness',
    text: () => t('Quando ascolti piano aggiunge un po\' di bassi, che a basso volume l\'orecchio sente meno. Più alzi il volume, meno interviene.'),
  },
  {
    target: () => document.querySelector<HTMLElement>('.toggle.power'),
    title: 'Acceso / spento',
    text: () => t('Accende o spegne questo profilo. Spento, le sue app suonano con l\'audio originale; gli altri profili non cambiano.'),
  },
  {
    target: () => $('abBtn'),
    title: 'Confronto A/B',
    text: s => t('Tienilo premuto per sentire l\'audio originale, lascialo per tornare al profilo: senti subito la differenza. In gioco fai lo stesso con {compare}.', { compare: s.settings.Keys.Compare || '—' }),
  },
  {
    target: () => document.querySelector<HTMLElement>('.graph-card'),
    title: 'La curva',
    text: () => t('Nei tuoi profili trascina i punti per alzare o abbassare bassi, medi e acuti; quelli default si duplicano con «Duplica e modifica». Sotto il grafico trovi tutti i gesti.'),
  },
  {
    target: () => document.querySelector<HTMLElement>('.apps-row'),
    title: 'Collega le app',
    text: () => t('Aggiungi un gioco o un\'app a questo profilo: quando suona, passa da qui da solo, senza toccare niente.'),
  },
  {
    target: () => $('smartBtn'),
    title: 'Analisi intelligente',
    text: () => t('MinimalEQ ascolta un\'app mentre la usi e crea un profilo su misura per lei.'),
  },
  {
    // la finestra dell'analisi si apre davvero: si vede cosa si sceglie
    target: () => document.querySelector<HTMLElement>('#analysis .an-card'),
    opens: 'analysis',
    when: () => visible($('smartBtn')),
    title: 'Come funziona l\'analisi',
    text: s => t('Scegli l\'app che sta suonando e cosa vuoi ottenere, oppure lascia «Intelligente», poi usala come sempre per almeno 3 minuti: alla fine MinimalEQ ti propone il profilo. In gioco basta {start} per iniziare e {create} per crearlo.', {
      start: s.settings.Keys.Start, create: s.settings.Keys.Create,
    }),
  },
  // gli obiettivi uno per uno, nell'ordine dei riquadri: cosa ottieni scegliendo ciascuno
  ...([
    ['Intelligente', () => t('Capisce da solo se è un gioco, un film, musica o voce, e sceglie l\'obiettivo giusto. Se non sai cosa scegliere, lascia questo.')],
    ['Bilanciato', () => t('Suono naturale e pulito, senza esagerare: per la musica e i video.')],
    ['Competitivo', () => t('Passi, ricariche e piccoli dettagli in risalto, bassi più asciutti: per sentire prima gli avversari.')],
    ['Cinematico', () => t('Bassi pieni e atmosfera: per film, serie e giochi di storia.')],
    ['Playlist', () => t('Ascolta almeno 5 minuti della tua musica e crea un profilo leggero che va bene per tutta, non per una canzone sola.')],
  ] as const).map(([title, text], i): Step => ({
    target: () => document.querySelectorAll<HTMLElement>('#anGoals .an-goal')[i] ?? null,
    opens: 'analysis',
    when: () => visible($('smartBtn')),
    title,
    text,
  })),
  {
    target: () => $('hpBtn'),
    title: 'Le tue cuffie',
    text: () => t('Qui carichi la correzione del tuo modello di cuffie, presa da AutoEQ: raddrizza i loro difetti, sotto tutti i profili. Il pannello ti spiega i tre passi.'),
  },
  {
    // il pannello delle cuffie si apre davvero: con le cuffie caricate si illuminano i cursori
    target: () => document.getElementById('hpTone') ?? $('hpPanel'),
    opens: 'headphones',
    title: 'Bassi e acuti delle cuffie',
    text: s => s.settings.Headphones
      ? t('La correzione porta le cuffie al suono che piace alla maggior parte delle persone. Se a te sembra un po\' troppo brillante o troppo vuota, con Bassi e Acuti la aggiusti al tuo gusto, senza spegnerla. «Torna alla misura» rimette tutto a zero.')
      : t('Caricata la correzione, qui compaiono anche Bassi e Acuti: la correzione porta le cuffie al suono che piace alla maggior parte delle persone, e con i cursori la aggiusti al tuo gusto, senza spegnerla.'),
  },
  {
    // le impostazioni si aprono davvero, sulla sezione dei giochi: si vede dove sono i tasti
    target: () => document.querySelector<HTMLElement>('#settingsPanel .set-sheet') ?? $('settingsPanel'),
    opens: 'games',
    title: 'Giochi e tasti rapidi',
    text: s => t('In gioco: {panel} apre il menu dell\'overlay, {start} avvia l\'analisi, {cycle} passa al profilo successivo. Qui cambi i tasti e accendi o spegni l\'indicatore sopra i giochi.', {
      panel: s.settings.Keys.Panel, start: s.settings.Keys.Start, cycle: s.settings.Keys.Cycle,
    }),
  },
];

export function tourSeen(): boolean {
  try { return localStorage.getItem(SEEN) === '1'; } catch { return true; } // senza memoria: non insistere
}

function markSeen(): void {
  try { localStorage.setItem(SEEN, '1'); } catch { /* si rivedrà al prossimo avvio */ }
}

export class Tour {
  private steps: Step[] = [];
  private i = 0;
  private root: HTMLElement | null = null;
  private onResize = () => this.place();
  private onKey = (e: KeyboardEvent) => this.key(e);

  constructor(private readonly state: () => AppState, private readonly hooks: TourHooks) {}

  get open(): boolean { return this.root !== null; }

  start(): void {
    if (this.root) return;
    markSeen();
    this.steps = STEPS.filter(s => (s.opens ? (s.when?.() ?? true) : visible(s.target())));
    if (this.steps.length === 0) return;
    this.i = 0;
    const root = el('div', 'tour');
    root.setAttribute('role', 'dialog');
    root.setAttribute('aria-modal', 'true');
    root.setAttribute('aria-labelledby', 'tourTitle');
    root.append(el('div', 'tour-hole'), el('div', 'tour-card'));
    // un clic sullo sfondo non fa niente: si esce da «Salta» o con Esc
    document.body.appendChild(root);
    this.root = root;
    window.addEventListener('resize', this.onResize);
    document.addEventListener('keydown', this.onKey, true);
    this.show();
  }

  close(): void {
    if (!this.root) return;
    this.leave();
    this.root.remove();
    this.root = null;
    window.removeEventListener('resize', this.onResize);
    document.removeEventListener('keydown', this.onKey, true);
    $('graph').focus({ preventScroll: true });
  }

  private go(d: number): void {
    const n = this.i + d;
    if (n >= this.steps.length) { this.close(); return; }
    if (n < 0) return;
    this.leave(this.steps[n].opens);
    this.i = n;
    this.show();
  }

  /** quello che la guida tiene aperto adesso (impostazioni o analisi) */
  private opened: Opens | null = null;

  /** richiude quello che era aperto, se il passo dopo non usa la stessa cosa (due passi di fila
   *  sull'analisi: la finestra resta lì, non si chiude e riapre) */
  private leave(next?: Opens): void {
    if (this.opened && this.opened !== next) {
      this.hooks.close(this.opened);
      this.opened = null;
    }
  }

  private key(e: KeyboardEvent): void {
    if (!this.root) return;
    if (e.key === 'Escape') this.close();
    else if (e.key === 'ArrowRight' || e.key === 'Enter') this.go(1);
    else if (e.key === 'ArrowLeft') this.go(-1);
    else if (e.key !== 'Tab') return;
    if (e.key !== 'Tab') { e.preventDefault(); e.stopPropagation(); }
  }

  private show(): void {
    const card = this.root!.querySelector<HTMLElement>('.tour-card')!;
    const step = this.steps[this.i];
    const last = this.i === this.steps.length - 1;
    if (step.opens && this.opened !== step.opens) {
      this.hooks.open(step.opens);
      this.opened = step.opens;
    }
    card.replaceChildren();
    card.append(
      el('span', 'tour-count', t('{n} di {total}', { n: String(this.i + 1), total: String(this.steps.length) })),
      Object.assign(el('h3', 'tour-title', t(step.title)), { id: 'tourTitle' }),
      el('p', 'tour-text', step.text(this.state())),
    );
    const row = el('div', 'tour-actions');
    const skip = el('button', 'btn tour-skip', t('Salta'));
    skip.addEventListener('click', () => this.close());
    row.appendChild(skip);
    if (this.i > 0) {
      const back = el('button', 'btn', t('Indietro'));
      back.addEventListener('click', () => this.go(-1));
      row.appendChild(back);
    }
    const next = el('button', 'btn primary', last ? t('Fine') : t('Avanti'));
    next.addEventListener('click', () => this.go(1));
    row.appendChild(next);
    card.appendChild(row);
    this.settle();
    next.focus();
  }

  // quello che si apre (analisi, impostazioni) entra con una piccola animazione: per mezzo
  // secondo il buco lo segue a ogni fotogramma, così combacia quando si ferma
  private settleUntil = 0;
  private settle(): void {
    const first = this.settleUntil < performance.now();
    this.settleUntil = performance.now() + 500;
    this.place();
    if (!first) return;
    const tick = () => {
      if (!this.root) return;
      this.place();
      if (performance.now() < this.settleUntil) requestAnimationFrame(tick);
    };
    requestAnimationFrame(tick);
  }

  // il buco sopra l'elemento, la scheda sotto (o sopra, se sotto non c'è posto)
  private place(): void {
    if (!this.root) return;
    const target = this.steps[this.i].target();
    const hole = this.root.querySelector<HTMLElement>('.tour-hole')!;
    const card = this.root.querySelector<HTMLElement>('.tour-card')!;
    if (!target) return;
    const r = target.getBoundingClientRect();
    const pad = 6;
    Object.assign(hole.style, {
      left: `${r.left - pad}px`, top: `${r.top - pad}px`,
      width: `${r.width + pad * 2}px`, height: `${r.height + pad * 2}px`,
    });
    const gap = 14;
    const cw = card.offsetWidth, ch = card.offsetHeight;
    const vw = window.innerWidth, vh = window.innerHeight;
    const clampX = (x: number) => Math.min(Math.max(12, x), vw - cw - 12);
    const clampY = (y: number) => Math.min(Math.max(12, y), vh - ch - 12);
    let top: number, left: number;
    if (r.bottom + pad + gap + ch <= vh - 12) { top = r.bottom + pad + gap; left = clampX(r.left + r.width / 2 - cw / 2); }
    else if (r.top - pad - gap - ch >= 12) { top = r.top - pad - gap - ch; left = clampX(r.left + r.width / 2 - cw / 2); }
    // elemento alto (le impostazioni o l'analisi aperte): la scheda gli sta accanto
    else if (r.left - pad - gap - cw >= 12) { left = r.left - pad - gap - cw; top = clampY(r.top + r.height / 2 - ch / 2); }
    else if (r.right + pad + gap + cw <= vw - 12) { left = r.right + pad + gap; top = clampY(r.top + r.height / 2 - ch / 2); }
    else {
      // finestra troppo piccola: l'angolo che copre meno l'elemento
      const spots: [number, number][] = [[12, 12], [vw - cw - 12, 12], [12, vh - ch - 12], [vw - cw - 12, vh - ch - 12]];
      const cover = ([x, y]: [number, number]) =>
        Math.max(0, Math.min(x + cw, r.right + pad) - Math.max(x, r.left - pad)) *
        Math.max(0, Math.min(y + ch, r.bottom + pad) - Math.max(y, r.top - pad));
      [left, top] = spots.reduce((a, b) => (cover(b) < cover(a) ? b : a));
    }
    Object.assign(card.style, { left: `${left}px`, top: `${top}px` });
  }
}
