// Catalogo delle app installate, per il selettore di MinimalEQ: nome leggibile, eseguibile e icona.
//
// Le voci arrivano da due fonti, unite per nome dell'eseguibile:
//   1) i collegamenti del menu Start (utente + tutti gli utenti): hanno il nome che l'utente conosce
//      ("Counter-Strike 2" e non "cs2.exe") e coprono anche i giochi installati da Steam o Epic;
//   2) i processi aperti adesso con una finestra, cosi' si trovano anche i programmi portable che
//      non hanno nessun collegamento.
//
// L'icona viene estratta dall'eseguibile a 48x48 e inviata come PNG in base64: l'interfaccia non
// legge nessun file da sola (resta senza accesso al disco, vedi security.ts).
using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Drawing;
using System.Drawing.Imaging;
using System.IO;
using System.Reflection;
using System.Runtime.InteropServices;
using System.Text;

namespace MinimalEQHelper
{
    static class Catalog
    {
        const int MaxApps = 400;
        const int IconPx = 48;

        class Entry
        {
            public string Exe;      // nome del file, minuscolo ("cs2.exe"): la chiave usata dai profili
            public string Name;     // nome leggibile
            public string Path;     // percorso completo, per l'icona
            public bool FromStart;  // viene da un collegamento del menu Start (nome piu' affidabile)
        }

        // ---------- icone ----------

        [DllImport("user32.dll", CharSet = CharSet.Unicode)]
        static extern int PrivateExtractIcons(string file, int index, int cx, int cy, IntPtr[] icons, int[] ids, int count, int flags);

        [DllImport("user32.dll")] static extern bool DestroyIcon(IntPtr icon);

        // PNG in base64, oppure null se l'eseguibile non ha icona
        static string IconPng(string file)
        {
            var handles = new IntPtr[1];
            var ids = new int[1];
            if (PrivateExtractIcons(file, 0, IconPx, IconPx, handles, ids, 1, 0) < 1 || handles[0] == IntPtr.Zero) return null;
            try
            {
                using (var icon = Icon.FromHandle(handles[0]))
                using (var bmp = icon.ToBitmap())
                using (var ms = new MemoryStream())
                {
                    bmp.Save(ms, ImageFormat.Png);
                    return Convert.ToBase64String(ms.ToArray());
                }
            }
            catch { return null; }
            finally { DestroyIcon(handles[0]); }
        }

        // ---------- collegamenti del menu Start ----------

        // Si legge il bersaglio del .lnk con WScript.Shell, chiamato per nome (nessun riferimento
        // da aggiungere alla compilazione).
        class ShellLinkReader : IDisposable
        {
            readonly object shell;
            readonly Type type;

            public ShellLinkReader()
            {
                type = Type.GetTypeFromProgID("WScript.Shell");
                if (type != null) shell = Activator.CreateInstance(type);
            }

            public string TargetOf(string lnk)
            {
                if (shell == null) return null;
                object link = null;
                try
                {
                    link = type.InvokeMember("CreateShortcut", BindingFlags.InvokeMethod, null, shell, new object[] { lnk });
                    var t = link.GetType();
                    return (string)t.InvokeMember("TargetPath", BindingFlags.GetProperty, null, link, null);
                }
                catch { return null; }
                finally { if (link != null && Marshal.IsComObject(link)) Marshal.ReleaseComObject(link); }
            }

            public void Dispose()
            {
                if (shell != null && Marshal.IsComObject(shell)) Marshal.ReleaseComObject(shell);
            }
        }

        static readonly string[] SkipWords = {
            "uninstall", "disinstall", "unins", "readme", "leggimi", "licen", "manual", "documentation",
            "support", "help in linea", "crash", "repair", "ripristina", "setup", "config editor",
        };

        static bool Interesting(string exePath, string name)
        {
            string lower = name.ToLowerInvariant();
            foreach (var w in SkipWords) if (lower.Contains(w)) return false;
            string exe = Path.GetFileName(exePath).ToLowerInvariant();
            if (exe == "minimaleq.exe" || exe == "minimaleqhelper.exe") return false;
            // gli strumenti di Windows (cmd, regedit, powershell...) non suonano: fuori dal catalogo
            string win = Environment.GetFolderPath(Environment.SpecialFolder.Windows);
            if (exePath.StartsWith(win + Path.DirectorySeparatorChar, StringComparison.OrdinalIgnoreCase)) return false;
            return true;
        }

        static void AddStartMenu(Dictionary<string, Entry> found)
        {
            var roots = new List<string> {
                Environment.GetFolderPath(Environment.SpecialFolder.Programs),
                Environment.GetFolderPath(Environment.SpecialFolder.CommonPrograms),
                Environment.GetFolderPath(Environment.SpecialFolder.DesktopDirectory),
            };
            using (var reader = new ShellLinkReader())
            {
                foreach (var root in roots)
                {
                    if (string.IsNullOrEmpty(root) || !Directory.Exists(root)) continue;
                    string[] links;
                    try { links = Directory.GetFiles(root, "*.lnk", SearchOption.AllDirectories); }
                    catch { continue; }
                    foreach (var lnk in links)
                    {
                        if (found.Count >= MaxApps) return;
                        string target = reader.TargetOf(lnk);
                        if (target == null || !target.EndsWith(".exe", StringComparison.OrdinalIgnoreCase)) continue;
                        if (!File.Exists(target)) continue;
                        string name = Path.GetFileNameWithoutExtension(lnk);
                        if (!Interesting(target, name)) continue;
                        string exe = Path.GetFileName(target).ToLowerInvariant();
                        Entry old;
                        // il collegamento vince sempre sul nome del processo, ed e' preferito quello piu' corto
                        if (found.TryGetValue(exe, out old) && old.FromStart && old.Name.Length <= name.Length) continue;
                        found[exe] = new Entry { Exe = exe, Name = name, Path = target, FromStart = true };
                    }
                }
            }
        }

        // ---------- processi aperti adesso ----------

        // "Blocco note" invece di "notepad.exe": la descrizione scritta dentro l'eseguibile
        static string DescriptionOf(string path)
        {
            try
            {
                string d = FileVersionInfo.GetVersionInfo(path).FileDescription;
                if (!string.IsNullOrEmpty(d)) { d = d.Trim(); if (d.Length > 0 && d.Length <= 60) return d; }
            }
            catch { }
            return Path.GetFileNameWithoutExtension(path);
        }

        static void AddRunning(Dictionary<string, Entry> found, out HashSet<string> open)
        {
            open = new HashSet<string>();
            Process[] procs;
            try { procs = Process.GetProcesses(); }
            catch { return; }
            foreach (var pr in procs)
            {
                try
                {
                    if (pr.MainWindowHandle == IntPtr.Zero) continue;
                    string path = pr.MainModule.FileName;   // puo' lanciare per i processi di sistema: va bene
                    string exe = Path.GetFileName(path).ToLowerInvariant();
                    // il nome della finestra cambia di continuo ("documento - Blocco note"): si usa
                    // la descrizione dell'eseguibile, che e' quella che l'utente riconosce
                    string name = DescriptionOf(path);
                    if (!Interesting(path, Path.GetFileNameWithoutExtension(path))) continue;
                    open.Add(exe);
                    if (found.ContainsKey(exe) || found.Count >= MaxApps) continue;
                    found[exe] = new Entry { Exe = exe, Name = name, Path = path, FromStart = false };
                }
                catch { }
                finally { pr.Dispose(); }
            }
        }

        // ---------- risposta ----------

        // {"apps":[{"exe":"cs2.exe","name":"Counter-Strike 2","open":true,"playing":false,"icon":"<png base64>"}]}
        public static string Json(List<string> playing)
        {
            var found = new Dictionary<string, Entry>(StringComparer.OrdinalIgnoreCase);
            HashSet<string> open;
            try { AddStartMenu(found); } catch { }
            try { AddRunning(found, out open); } catch { open = new HashSet<string>(); }

            var sounding = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
            if (playing != null) foreach (var p in playing) sounding.Add(p);
            // un'app che sta suonando ma non ha finestra (es. un servizio musicale) resta comunque "aperta"
            foreach (var p in sounding) open.Add(p);

            var list = new List<Entry>(found.Values);
            list.Sort((a, b) => string.Compare(a.Name, b.Name, StringComparison.CurrentCultureIgnoreCase));

            var sb = new StringBuilder("{\"apps\":[");
            bool first = true;
            foreach (var e in list)
            {
                if (!first) sb.Append(',');
                first = false;
                sb.Append("{\"exe\":").Append(Program.Json(e.Exe))
                  .Append(",\"name\":").Append(Program.Json(e.Name))
                  .Append(",\"open\":").Append(open.Contains(e.Exe) ? "true" : "false")
                  .Append(",\"playing\":").Append(sounding.Contains(e.Exe) ? "true" : "false");
                string png = null;
                try { png = IconPng(e.Path); } catch { }
                if (png != null) sb.Append(",\"icon\":").Append(Program.Json(png));
                sb.Append('}');
            }
            return sb.Append("]}").ToString();
        }
    }
}
