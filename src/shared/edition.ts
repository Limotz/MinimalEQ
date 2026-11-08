// Edizione di MinimalEQ, decisa alla compilazione (node build.mjs --lite / --pro):
//   Pro  = tutto: EQ per app, Analisi intelligente, spettro dal vivo
//   Lite = le funzioni di base (profili, cambio automatico, bypass, Equalizer APO)
// Il valore è una costante sostituita da esbuild: nella Lite il codice Pro viene tolto dal bundle.
declare const __EDITION__: 'pro' | 'lite';

export const EDITION: 'pro' | 'lite' = typeof __EDITION__ === 'undefined' ? 'pro' : __EDITION__;
export const IS_PRO = EDITION === 'pro';
export const EDITION_NAME = IS_PRO ? 'Pro' : 'Lite';
