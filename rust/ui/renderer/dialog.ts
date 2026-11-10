// Finestre di messaggio di MinimalEQ (stile "essenziale"): titolo, testo e bottoni, con i colori del
// tema. Le chiede il processo principale, oppure l'interfaccia stessa con `ask()` (es. "c'è una
// versione nuova"); qui si mostrano e si risponde col bottone scelto.
// Esc o clic fuori = annulla (ultimo bottone). Per le azioni distruttive il focus parte da "Annulla".
import type { DialogRequest, MeqApi } from '../shared/api';

/** una finestra in attesa e chi aspetta la risposta: il processo principale o l'interfaccia */
interface Pending { d: DialogRequest; reply: (button: number) => void }

export class MessageDialogs {
  private queue: Pending[] = [];
  private current: Pending | null = null;
  private readonly root: HTMLElement;
  private readonly title: HTMLElement;
  private readonly text: HTMLElement;
  private readonly buttons: HTMLElement;

  constructor(meq: MeqApi) {
    this.root = document.createElement('div');
    this.root.className = 'msg-overlay';
    this.root.hidden = true;
    const card = document.createElement('section');
    card.className = 'msg-card';
    card.setAttribute('role', 'alertdialog');
    card.setAttribute('aria-modal', 'true');
    card.setAttribute('aria-labelledby', 'msgTitle');
    card.setAttribute('aria-describedby', 'msgText');
    this.title = document.createElement('h2');
    this.title.id = 'msgTitle';
    this.title.className = 'msg-title';
    this.text = document.createElement('p');
    this.text.id = 'msgText';
    this.text.className = 'msg-text';
    this.buttons = document.createElement('div');
    this.buttons.className = 'msg-buttons';
    card.append(this.title, this.text, this.buttons);
    this.root.appendChild(card);
    document.body.appendChild(this.root);

    // il resto dell'app non deve reagire mentre la finestra è aperta (pannelli, scorciatoie)
    this.root.addEventListener('pointerdown', e => {
      e.stopPropagation();
      if (e.target === this.root) this.answer(this.cancelIndex());
    });
    this.root.addEventListener('keydown', e => {
      e.stopPropagation();
      if (e.key === 'Escape') { e.preventDefault(); this.answer(this.cancelIndex()); }
      else if (e.key === 'Tab') this.trapTab(e);
    });

    meq.onDialog(d => this.push({ d, reply: i => void meq.dialogReply(d.id, i) }));
  }

  get open(): boolean { return this.current !== null; }

  /** una finestra chiesta dall'interfaccia: la risposta va al callback, non al processo principale */
  ask(d: Omit<DialogRequest, 'id'>, reply: (button: number) => void): void {
    this.push({ d: { id: 0, ...d }, reply });
  }

  private push(p: Pending): void {
    this.queue.push(p);
    if (!this.current) this.next();
  }

  private cancelIndex(): number { return this.current ? this.current.d.buttons.length - 1 : 0; }

  private next(): void {
    const p = this.queue.shift();
    if (!p) { this.current = null; this.root.hidden = true; return; }
    this.current = p;
    const d = p.d;
    this.title.textContent = d.title;
    this.text.textContent = d.message;
    this.text.hidden = !d.message;
    // in basso a destra: prima "Annulla", poi l'azione principale
    const btns = d.buttons.map((label, i) => {
      const b = document.createElement('button');
      b.className = 'msg-btn' + (i === 0 ? (d.danger ? ' danger' : ' primary') : '');
      b.textContent = label;
      b.addEventListener('click', () => this.answer(i));
      return b;
    });
    this.buttons.replaceChildren(...btns.slice(1).reverse(), btns[0]);
    this.root.hidden = false;
    const focus = d.danger && btns.length > 1 ? btns[btns.length - 1] : btns[0];
    focus.focus();
  }

  private answer(i: number): void {
    const p = this.current;
    if (!p) return;
    p.reply(i);
    this.next();
  }

  private trapTab(e: KeyboardEvent): void {
    const list = Array.from(this.buttons.querySelectorAll<HTMLButtonElement>('button'));
    if (list.length === 0) return;
    const at = list.indexOf(document.activeElement as HTMLButtonElement);
    const to = e.shiftKey ? (at <= 0 ? list.length - 1 : at - 1) : (at + 1) % list.length;
    e.preventDefault();
    list[to].focus();
  }
}
