// Interfaccia di MinimalEQ: la pagina (`renderer/`) più i dati e il contratto condivisi col
// nativo (`shared/`), compilati da esbuild in `dist/`. Accanto ci va il ponte `bridge.ts`, che
// ricrea `window.meq` sopra i comandi di Tauri.
//
//   node build.mjs           sviluppo (sourcemap)
//   node build.mjs --prod    pacchetto (minificato)
import { build } from 'esbuild';
import { cp, mkdir, readFile, rm, writeFile } from 'node:fs/promises';
import path from 'node:path';
import { fileURLToPath } from 'node:url';

const here = path.dirname(fileURLToPath(import.meta.url));
const repo = path.resolve(here, '..', '..');
const renderer = path.join(here, 'renderer');
const out = path.join(here, 'dist');

const prod = process.argv.includes('--prod');
console.log('MinimalEQ (Rust) - interfaccia');

const common = {
  bundle: true,
  minify: prod,
  sourcemap: prod ? false : 'linked',
  legalComments: 'none',
  logLevel: 'info',
  define: {
    'process.env.NODE_ENV': JSON.stringify(prod ? 'production' : 'development'),
  },
};

await rm(out, { recursive: true, force: true });
await mkdir(out, { recursive: true });

await Promise.all([
  // il ponte per primo nella pagina: `window.meq` deve esistere prima dell'interfaccia
  build({ ...common, entryPoints: [path.join(here, 'bridge.ts')], outfile: path.join(out, 'bridge.js'), platform: 'browser', format: 'esm', target: 'chrome120' }),
  build({ ...common, entryPoints: [path.join(renderer, 'app.ts')], outfile: path.join(out, 'app.js'), platform: 'browser', format: 'esm', target: 'chrome120' }),
  // l'overlay sopra i giochi: pagina a sé, nella sua finestra trasparente
  build({ ...common, entryPoints: [path.join(renderer, 'overlay.ts')], outfile: path.join(out, 'overlay.js'), platform: 'browser', format: 'esm', target: 'chrome120' }),
  build({ ...common, entryPoints: [path.join(renderer, 'overlay.css')], outfile: path.join(out, 'overlay.css'), loader: { '.css': 'css' } }),
  // i font restano file a parte (fonts/*.woff2): il CSS li indica per nome
  build({ ...common, entryPoints: [path.join(renderer, 'styles.css')], outfile: path.join(out, 'styles.css'), loader: { '.css': 'css' }, external: ['fonts/*'] }),
]);

await cp(path.join(renderer, 'fonts'), path.join(out, 'fonts'), {
  recursive: true,
  filter: f => !f.endsWith('.txt') || f.endsWith('OFL.txt'),
});

// ---------- la pagina ----------
// `renderer/index.html` resta leggibile da sola; tre righe le mette il contenitore:
//  1. la CSP la mette Tauri nell'intestazione (con il suo nonce): il <meta> va tolto
//  2. il ponte si carica prima dell'interfaccia
//  3. la barra del titolo diventa trascinabile con l'attributo di Tauri
let html = await readFile(path.join(renderer, 'index.html'), 'utf8');

const before = html;
html = html.replace(/\s*<meta http-equiv="Content-Security-Policy"[^>]*>/, '');
if (html === before) throw new Error('CSP <meta> non trovato in index.html: controlla la pagina');

html = html.replace(
  '<script type="module" src="app.js"></script>',
  '<script type="module" src="bridge.js"></script>\n  <script type="module" src="app.js"></script>',
);
if (!html.includes('bridge.js')) throw new Error('script app.js non trovato in index.html');

html = html.replace('<header class="titlebar">', '<header class="titlebar" data-tauri-drag-region>');
if (!html.includes('data-tauri-drag-region')) throw new Error('barra del titolo non trovata in index.html');

html = html.replace('<link rel="stylesheet" href="styles.css">', '<link rel="stylesheet" href="styles.css">\n  <link rel="stylesheet" href="window.css">');

await writeFile(path.join(out, 'index.html'), html, 'utf8');

// l'overlay: stessa CSP dall'intestazione, il ponte prima della pagina
{
  let o = await readFile(path.join(renderer, 'overlay.html'), 'utf8');
  const b = o;
  o = o.replace(/\s*<meta http-equiv="Content-Security-Policy"[^>]*>/, '');
  if (o === b) throw new Error('CSP <meta> non trovato in overlay.html');
  o = o.replace(
    '<script type="module" src="overlay.js"></script>',
    '<script type="module" src="bridge.js"></script>\n  <script type="module" src="overlay.js"></script>',
  );
  if (!o.includes('bridge.js')) throw new Error('script overlay.js non trovato in overlay.html');
  await writeFile(path.join(out, 'overlay.html'), o, 'utf8');
}

// I tre pulsanti della finestra li disegniamo noi: stessi colori del tema, stessa altezza
// della barra (36 px).
await writeFile(
  path.join(out, 'window.css'),
  `/* pulsanti della finestra (generati da rust/ui/build.mjs) */
.titlebar { padding-right: 0; }
/* i pulsanti non trascinano: Tauri guarda l'elemento sotto il puntatore, e loro non hanno
   l'attributo data-tauri-drag-region. In più vanno tolti dalla zona "app-region: drag" della
   barra: lì WebView2 tratta il puntatore come sulla cornice della finestra e la pagina non
   riceve il passaggio del mouse, così i pulsanti non si illuminavano (o a scatti) */
.winbtns { margin-left: auto; display: flex; align-self: stretch; -webkit-app-region: no-drag; app-region: no-drag; }
.winbtn {
  width: 46px; border: 0; background: transparent; color: var(--sub);
  display: grid; place-items: center; padding: 0; transition: background-color .12s, color .12s;
}
.winbtn svg { width: 10px; height: 10px; fill: none; stroke: currentColor; stroke-width: 1.2; }
.winbtn:hover { background: var(--hover); color: var(--text); }
.winbtn.close:hover { background: var(--danger); color: #fff; }
.winbtn:focus-visible { outline-offset: -2px; }
`,
  'utf8',
);

console.log(`interfaccia pronta in ${path.relative(repo, out)}`);
