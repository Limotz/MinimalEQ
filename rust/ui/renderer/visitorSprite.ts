// Il personaggio di visitor.ts: una piccola cassa con le cuffie in pixel art, disegnata a mano su
// una griglia (una lettera per colore). Ogni posa è un disegno intero: niente mezzi pixel.

/** la griglia: la cassa sta in 34 × 32, attorno c'è il posto per inclinarsi e per le note */
export const GRID_W = 46;
export const GRID_H = 46;
export const SPRITE_H = 32;
const LEFT = 6;

export interface Pose {
  /** quante righe sporgono dal fondo (0-32) */
  up: number;
  look?: number;
  /** -1 = di qua, 1 = di là */
  lean?: number;
  /** colpo di basso: si schiaccia e il cono si allarga */
  hit?: boolean;
  happy?: boolean;
  armsUp?: boolean;
  /** saluta: le due posizioni del braccio */
  wave?: 0 | 1;
  /** secondi di ballo, per le note */
  notes?: number;
}

type Paint = string[];   // colori uno sopra l'altro (il secondo è una luce o un'ombra)
const INK: Paint = ['#17171b'];
const CHEEK: Paint = ['#f0626a'];

const CONE = [
  '...EEEEEE...', '.EEEEEEEEEE.', '.EEEEEEEEEE.', 'EEEEEEEEEEEE', 'EEEEEEEEEEEE',
  'EEEEEEEEEEEE', 'EEEEEEEEEEEE', '.EEEEEEEEEE.', '.EEEEEEEEEE.', '...EEEEEE...',
];
const RING_REST = ['..LLLL..', '.L....L.', 'L..WW..L', 'L..WW..L', '.L....L.', '..LLLL..'];
const RING_HIT = [
  '..WWWWWW..', '.W......W.', 'W........W', 'W...HH...W', 'W..HHHH..W', 'W...HH...W', '.W......W.', '..WWWWWW..',
];
const HEADBAND = [
  '.....TTTTTTTTTTTT.....', '...TTTTTTTTTTTTTTTT...', '..TT..............TT..',
  '.TT................TT.', '.T..................T.', '.T..................T.',
];
const NOTE = ['..WW.', '..W.W', '..W..', '..W..', 'WWW..', 'WWW..'];

export function drawVisitor(g: CanvasRenderingContext2D, wave: string, text: string, p: Pose): void {
  const pal: Record<string, Paint> = {
    W: [wave], H: [wave, 'rgba(255,255,255,.38)'], L: [wave, 'rgba(0,0,0,.28)'],
    T: [text], S: [text, 'rgba(128,128,140,.55)'], E: INK, C: CHEEK, B: ['#fff'],
  };
  const dot = (x: number, y: number, paint: Paint) => {
    for (const c of paint) { g.fillStyle = c; g.fillRect(x, y, 1, 1); }
  };
  g.clearRect(0, 0, GRID_W, GRID_H);
  const oy = GRID_H - p.up;

  if (p.notes !== undefined) {
    for (const [x, late] of [[2, 0], [39, 0.5]] as const) {
      const k = (p.notes * 0.8 + late) % 1;
      g.globalAlpha = k < 0.15 ? 0.5 : Math.max(0.15, 1 - k);
      NOTE.forEach((r, j) => [...r].forEach((ch, i) => { if (ch === 'W') dot(x + i, oy + 2 - Math.floor(k * 11) + j, [wave]); }));
    }
    g.globalAlpha = 1;
  }

  // inclinarsi: la testa si sposta di più, il cono (15-24) resta intero, i piedi fermi
  const lean = p.lean ?? 0;
  const px = (x: number, y: number, ch: string) => {
    const paint = pal[ch];
    if (paint) dot(LEFT + x + (y < 15 ? lean * 2 : y < 26 ? lean : 0), oy + y + (p.hit && y < 26 ? 1 : 0), paint);
  };
  const box = (x: number, y: number, w: number, h: number, ch: string) => {
    for (let j = 0; j < h; j++) for (let i = 0; i < w; i++) px(x + i, y + j, ch);
  };
  const map = (x: number, y: number, rows: string[]) => rows.forEach((r, j) => [...r].forEach((ch, i) => px(x + i, y + j, ch)));

  // gambe e scarpe
  box(11, 27, 2, 3, 'L'); box(21, 27, 2, 3, 'L'); box(9, 30, 4, 2, 'T'); box(21, 30, 4, 2, 'T');
  // braccia
  if (p.armsUp) {
    map(3, 14, ['W..', 'W..', '.W.', '.WW']); map(28, 14, ['..W', '..W', '.W.', 'WW.']);
  } else {
    map(5, 18, ['.WW', 'W..', 'W..', 'W..']);
    if (p.wave === undefined) map(26, 18, ['WW.', '..W', '..W', '..W']);
    else map(26, 12, p.wave ? ['.....WW', '.....WW', '....W..', '...W...', '..W....', 'WW.....']
      : ['...WW..', '...WW..', '...W...', '...W...', '..W....', 'WW.....']);
  }
  // la cassa, con la luce da in alto a sinistra
  box(9, 6, 16, 22, 'W'); box(8, 7, 18, 20, 'W');
  box(9, 6, 16, 1, 'H'); box(8, 7, 1, 19, 'H'); px(9, 7, 'H');
  box(25, 8, 1, 19, 'L'); box(9, 27, 16, 1, 'L'); px(24, 26, 'L');
  // faccia
  for (const x of p.happy ? [11, 19] : [12, 20]) {
    if (p.happy) map(x, 10, ['.EE.', 'E..E']); else map(x + (p.look ?? 0), 9, ['BE', 'EE', 'EE']);
  }
  map(15, 12, p.happy ? ['EEEE', '.EE.'] : ['E..E', '.EE.']);
  box(10, 13, 2, 1, 'C'); box(22, 13, 2, 1, 'C');
  // il cono
  map(11, 15, CONE);
  if (p.hit) map(12, 16, RING_HIT); else map(13, 17, RING_REST);
  // cuffie
  map(6, 2, HEADBAND);
  box(5, 8, 3, 6, 'T'); box(26, 8, 3, 6, 'T');
  box(7, 9, 1, 4, 'S'); box(26, 9, 1, 4, 'S'); box(4, 9, 1, 4, 'W'); box(29, 9, 1, 4, 'W');
}
