import { execFile } from 'node:child_process';

export interface RunResult { code: number; stdout: string; stderr: string }

// Avvia un programma senza shell (gli argomenti non vengono mai interpretati) e senza finestra.
export function run(file: string, args: readonly string[], timeoutMs = 8000): Promise<RunResult> {
  return new Promise(resolve => {
    execFile(file, [...args], { windowsHide: true, timeout: timeoutMs, maxBuffer: 8 * 1024 * 1024, encoding: 'utf8' },
      (err, stdout, stderr) => {
        // err.code è il codice di uscita (numero) oppure un errore di sistema come 'ENOENT'
        const raw = err ? (err as { code?: unknown }).code : 0;
        resolve({ code: typeof raw === 'number' ? raw : -1, stdout: stdout ?? '', stderr: stderr ?? '' });
      });
  });
}

export async function hasCommand(cmd: string, args: readonly string[] = ['--version']): Promise<boolean> {
  const r = await run(cmd, args, 4000);
  return r.code === 0;
}
