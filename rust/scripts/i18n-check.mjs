// Controllo delle traduzioni: raccoglie i testi italiani usati come chiave (t('…') nell'interfaccia,
// t("…") / tf("…") nel lato nativo, i testi fissi delle pagine e quelli elencati sotto) e dice
// quali mancano nei dizionari inglesi.
//
//   node rust/scripts/i18n-check.mjs            elenco di quelli che mancano (esce con 1 se ce ne sono)
//   node rust/scripts/i18n-check.mjs --json     gli stessi, come oggetto JSON da completare
import { readFileSync, readdirSync, statSync } from 'node:fs';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const rust = path.resolve(here, '..');

function walk(dir, ext, out = []) {
  for (const n of readdirSync(dir)) {
    const p = path.join(dir, n);
    if (n === 'node_modules' || n === 'target' || n === 'dist' || n === 'examples') continue;
    if (statSync(p).isDirectory()) walk(p, ext, out);
    else if (ext.some(e => n.endsWith(e))) out.push(p);
  }
  return out;
}

// ---------- interfaccia ----------
const uiKeys = new Set();
const unq = s => s.replace(/\\'/g, "'").replace(/\\"/g, '"').replace(/\\n/g, '\n');
for (const f of walk(path.join(rust, 'ui'), ['.ts'])) {
  if (f.endsWith('i18n.en.ts')) continue;
  const src = readFileSync(f, 'utf8');
  // tutto il primo argomento di t(…), fino alla virgola o alla parentesi che lo chiude: dentro ci
  // può essere una scelta (t(x ? 'a' : 'b')), e ogni testo tra apici è una chiave
  for (const m of src.matchAll(/\bt\(/g)) {
    let i = m.index + 2, depth = 0, q = '';
    const start = i;
    for (; i < src.length; i++) {
      const c = src[i];
      if (q) { if (c === '\\') i++; else if (c === q) q = ''; continue; }
      if (c === "'" || c === '`') { q = c; continue; }
      if (c === '(' || c === '[' || c === '{') depth++;
      else if (c === ')' || c === ']' || c === '}') { if (depth === 0) break; depth--; }
      else if (c === ',' && depth === 0) break;
    }
    const arg = src.slice(start, i);
    for (const s of arg.matchAll(/'((?:[^'\\]|\\.)*)'/g)) {
      // un confronto (p === 'choose') è codice, non un testo
      if (/[!=]==\s*$/.test(arg.slice(0, s.index))) continue;
      if (/[a-zà-ù]/i.test(s[1])) uiKeys.add(unq(s[1]));
    }
  }
}
// testi che arrivano a t() da una costante (obiettivi, passi, zone, tipi di filtro, sezioni…)
const CONST_FILES = ['ui/renderer/analysis.ts', 'ui/renderer/app.ts', 'ui/renderer/picker.ts', 'ui/renderer/tour.ts', 'ui/shared/zones.ts', 'ui/shared/model.ts'];
const CONST_PATTERNS = [
  /\['(?:smart|balanced|competitive|cinematic|playlist)', ICONS\.\w+, '([^']*)', '((?:[^'\\]|\\.)*)'\]/g,
  /\['(?:choose|listen|result)', '([^']*)'\]/g,
  /(?:balanced|competitive|cinematic|playlist): '([^']*)'/g,
  /(?:call|mic|split): '([^']*)'/g,
  /\['(?:Cycle|Compare|Panel|Start|Create|Cancel)', '((?:[^'\\]|\\.)*)'\]/g,
  /settingsSection\(panel, '\w+', '([^']*)'/g,
  /section\('([^']*)'/g,
  /\['(?:dark|light|oled)', '([^']*)'\]/g,
  /\{ name: '([^']*)', rgb:/g,
  /(?:peak|lowshelf|highshelf|highpass|lowpass|notch): '([^']+)'/g,
  /label: '([^']*)' \}/g,
  /const PLAYLIST_HINT = '([^']*)'/g,
  /^\s+title: '((?:[^'\\]|\\.)*)',\r?$/gm,
  /'(Avvia al login|Avvia all\\'accesso|Avvia con Windows)'/g,
  /'(TUTTE LE APP|APP INSTALLATE)'/g,
];
for (const f of CONST_FILES) {
  const src = readFileSync(path.join(rust, f), 'utf8');
  for (const re of CONST_PATTERNS) for (const m of src.matchAll(re)) for (const g of m.slice(1)) if (g) uiKeys.add(unq(g));
}
// testi fissi delle pagine (si traducono all'avvio)
for (const page of ['ui/renderer/index.html', 'ui/renderer/overlay.html']) {
  const html = readFileSync(path.join(rust, page), 'utf8').replace(/<script[\s\S]*?<\/script>|<style[\s\S]*?<\/style>|<svg[\s\S]*?<\/svg>/g, '');
  for (const m of html.matchAll(/>([^<>]+)</g)) {
    const s = m[1].trim();
    if (s && /[a-zà-ù]{2}/i.test(s) && s !== 'MinimalEQ') uiKeys.add(s);
  }
  for (const m of html.matchAll(/(?:title|aria-label|placeholder)="([^"]+)"/g)) uiKeys.add(m[1]);
}
// i testi che il lato nativo manda già tradotti non servono qui; quelli che l'overlay ripassa a t()
// (errori dei comandi) sono già nel dizionario nativo

// ---------- lato nativo ----------
const nativeKeys = new Set();
for (const f of walk(path.join(rust, 'crates'), ['.rs']).concat(walk(path.join(rust, 'src-tauri', 'src'), ['.rs']))) {
  if (f.endsWith('i18n_en.rs')) continue;
  const src = readFileSync(f, 'utf8');
  for (const m of src.matchAll(/\b(?:t|tf)\(\s*"((?:[^"\\]|\\.)*)"/g)) nativeKeys.add(m[1].replace(/\\"/g, '"').replace(/\\\\/g, '\\'));
}
// riconoscimento dell'analisi e messaggi del motore audio (passano da t() o tr() già fatti)
for (const s of ['musica', 'voce', 'voce o podcast', 'film o serie', "gioco d'azione", 'gioco', 'audio', 'Predefinito']) nativeKeys.add(s);
// i nomi dei profili pronti (model.rs, preset_profiles): passano da t() come variabile
{
  const src = readFileSync(path.join(rust, 'crates', 'meq-core', 'src', 'model.rs'), 'utf8');
  const block = src.slice(src.indexOf('pub fn preset_profiles'), src.indexOf('pub fn clone_profile'));
  for (const m of block.matchAll(/\("([^"]+)", \[/g)) nativeKeys.add(m[1]);
}
const engineFiles = ['crates/meq-platform/src/windows/excl/control.rs', 'crates/meq-platform/src/windows/excl/render.rs'];
for (const f of engineFiles) {
  const src = readFileSync(path.join(rust, f), 'utf8');
  for (const m of src.matchAll(/status\(Some\("((?:[^"\\]|\\.)*)"\.into\(\)\)|Err\("((?:[^"\\]|\\.)*)"\.into\(\)\)/g)) nativeKeys.add(m[1] ?? m[2]);
}

// ---------- confronto ----------
const uiEn = await import(new URL('file:///' + path.join(rust, 'ui', 'shared', 'i18n.en.ts').replace(/\\/g, '/'))).catch(() => null);
let EN_UI = {};
{
  // il dizionario è TypeScript: si legge come testo (le chiavi sono tra apici singoli)
  const src = readFileSync(path.join(rust, 'ui', 'shared', 'i18n.en.ts'), 'utf8');
  for (const m of src.matchAll(/^\s*'((?:[^'\\]|\\.)*)':\s*'((?:[^'\\]|\\.)*)',?\s*$/gm)) EN_UI[unq(m[1])] = unq(m[2]);
}
void uiEn;
const EN_NATIVE = {};
{
  const src = readFileSync(path.join(rust, 'crates', 'meq-core', 'src', 'i18n_en.rs'), 'utf8');
  for (const m of src.matchAll(/\(\s*"((?:[^"\\]|\\.)*)",\s*"((?:[^"\\]|\\.)*)"\s*\)/g)) EN_NATIVE[m[1].replace(/\\"/g, '"')] = m[2];
}
// una traduzione non perde né inventa i {segnaposto} dell'italiano
const ph = s => (s.match(/\{\w+\}/g) ?? []).sort().join();
const badPh = [...Object.entries(EN_UI), ...Object.entries(EN_NATIVE)].filter(([it, en]) => ph(it) !== ph(en));
for (const [it] of badPh) console.log('  segnaposto diversi:', JSON.stringify(it));
const missUi = [...uiKeys].filter(k => !(k in EN_UI)).sort();
const missNative = [...nativeKeys].filter(k => !(k in EN_NATIVE)).sort();
if (process.argv.includes('--json')) {
  console.log(JSON.stringify({ ui: missUi, native: missNative }, null, 1));
} else {
  console.log(`interfaccia: ${uiKeys.size} testi, ${missUi.length} senza inglese`);
  for (const k of missUi) console.log('  ui     ', JSON.stringify(k));
  console.log(`nativo: ${nativeKeys.size} testi, ${missNative.length} senza inglese`);
  for (const k of missNative) console.log('  nativo ', JSON.stringify(k));
}
process.exit(missUi.length + missNative.length + badPh.length ? 1 : 0);
