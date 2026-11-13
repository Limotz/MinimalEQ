// Lingua dell'interfaccia: italiano o inglese, la stessa del lato nativo (che la legge da Windows:
// italiano se Windows è in italiano, inglese in tutti gli altri casi).
//
// I testi nel codice restano in italiano e sono anche la chiave: t('Avvia con Windows') dà
// 'Start with Windows' in inglese. Per un'altra lingua basta un altro dizionario come EN
// (i18n.en.ts); un testo che manca resta in italiano invece di sparire.
import { EN } from './i18n.en';

export type Lang = 'it' | 'en';

let lang: Lang = 'it';

export function setLang(l: Lang): void { lang = l; }
export function getLang(): Lang { return lang; }

/** il testo nella lingua dell'app; i segnaposto {nome} si riempiono da `vars` */
export function t(it: string, vars?: Record<string, string | number>): string {
  let s = lang === 'en' ? (EN[it] ?? it) : it;
  if (vars) for (const [k, v] of Object.entries(vars)) s = s.split(`{${k}}`).join(String(v));
  return s;
}

// I testi scritti direttamente nelle pagine (index.html, overlay.html): si traducono una volta,
// all'avvio. Si cambiano solo i testi che il dizionario conosce: il resto (nomi, numeri) resta
const ATTRS = ['title', 'aria-label', 'placeholder'] as const;

export function translatePage(root: ParentNode = document): void {
  if (lang === 'it') return;
  const walker = document.createTreeWalker(root as Node, NodeFilter.SHOW_TEXT);
  for (let n = walker.nextNode(); n; n = walker.nextNode()) {
    const raw = n.nodeValue ?? '';
    const key = raw.trim();
    if (!key || !(key in EN)) continue;
    n.nodeValue = raw.replace(key, EN[key]!);
  }
  const els = (root as Element | Document).querySelectorAll?.('[title],[aria-label],[placeholder]') ?? [];
  for (const e of Array.from(els)) {
    for (const a of ATTRS) {
      const v = e.getAttribute(a);
      if (v && v in EN) e.setAttribute(a, EN[v]!);
    }
  }
  document.documentElement.lang = lang;
}

/** Il nome di un profilo come si mostra: quello di base si chiama "Predefinito" nelle impostazioni
 *  (è il suo nome vero, e non si rinomina) ma in inglese si vede "Default" */
export function shownName(name: string): string {
  return name === 'Predefinito' ? t('Predefinito') : name;
}
