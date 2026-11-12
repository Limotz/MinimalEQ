// Profili appena creati dall'analisi: la curva con cui sono nati (in questo computer, nella
// memoria della pagina). Finché la curva è quella, i consigli sotto il grafico tacciono: la
// proposta è dell'analisi, l'avviso serve quando sei tu ad alzare troppo. Appena la cambi, si
// dimentica e i consigli tornano.
import type { Band } from '../shared/model';

const KEY = 'meq.fromAnalysis.';

// la curva in una forma che non dipende da come è scritta (ordine delle chiavi, "Type" assente
// per le campane, decimali)
function norm(bands: readonly Band[]): string {
  const r = (v: number) => Math.round(v * 100) / 100;
  return JSON.stringify(bands.map(b => [r(b.Freq), r(b.Gain), r(b.Q), b.Type ?? 'peak']));
}

export function rememberFromAnalysis(name: string, bands: readonly Band[]): void {
  try { localStorage.setItem(KEY + name, norm(bands)); } catch { /* senza memoria: i consigli restano */ }
}

export function untouchedFromAnalysis(name: string, bands: readonly Band[]): boolean {
  let saved: string | null;
  try { saved = localStorage.getItem(KEY + name); } catch { return false; }
  if (saved === null) return false;
  if (saved === norm(bands)) return true;
  try { localStorage.removeItem(KEY + name); } catch { /* idem */ }
  return false;
}
