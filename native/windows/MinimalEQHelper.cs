// MinimalEQHelper - piccolo programma di supporto per MinimalEQ (Electron) su Windows.
//
//   MinimalEQHelper serve <pid>   legge comandi da stdin e scrive una riga JSON al secondo su stdout:
//                                 {"fg":"gioco.exe","playing":["spotify.exe"],"running":["gioco.exe"]}
//                                 fg = app in primo piano ("" = desktop/interfaccia di Windows o MinimalEQ)
//                                 comando "watch\t<app1>\t<app2>..." = app di cui dire se sono aperte
//                                 si chiude da solo quando MinimalEQ chiude stdin
//   MinimalEQHelper link <dir>    collega Equalizer APO; se servono, chiede i permessi di amministratore (UAC)
//
// Compilare con build.ps1 (compilatore C# incluso in Windows / .NET Framework 4).

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Security.AccessControl;
using System.Security.Principal;
using System.Text;
using System.Threading;

[assembly: System.Reflection.AssemblyTitle("MinimalEQ Helper")]
[assembly: System.Reflection.AssemblyProduct("MinimalEQ")]
[assembly: System.Reflection.AssemblyVersion("2.0.0.0")]
[assembly: System.Reflection.AssemblyFileVersion("2.0.0.0")]

namespace MinimalEQHelper
{
    // ---------- sessioni audio di Windows (mixer volume) ----------

    [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumeratorCom { }

    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceEnumerator
    {
        [PreserveSig] int EnumAudioEndpoints(int dataFlow, int stateMask, out IMMDeviceCollection devices);
        [PreserveSig] int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice device);
        [PreserveSig] int GetDevice([MarshalAs(UnmanagedType.LPWStr)] string id, out IMMDevice device);
    }

    [ComImport, Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceCollection
    {
        [PreserveSig] int GetCount(out int count);
        [PreserveSig] int Item(int index, out IMMDevice device);
    }

    [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDevice
    {
        [PreserveSig] int Activate(ref Guid iid, int clsCtx, IntPtr activationParams, [MarshalAs(UnmanagedType.IUnknown)] out object itf);
        [PreserveSig] int OpenPropertyStore(int access, out IPropertyStore store);
        [PreserveSig] int GetId([MarshalAs(UnmanagedType.LPWStr)] out string id);
        [PreserveSig] int GetState(out int state);
    }

    [ComImport, Guid("77AA99A0-1BD6-484F-8BC7-2C654C9A9B6F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioSessionManager2
    {
        [PreserveSig] int GetAudioSessionControl(IntPtr a, int b, out IntPtr c);
        [PreserveSig] int GetSimpleAudioVolume(IntPtr a, int b, out IntPtr c);
        [PreserveSig] int GetSessionEnumerator(out IAudioSessionEnumerator sessions);
    }

    [ComImport, Guid("E2F5BB11-0570-40CA-ACDD-3AA01277DEE8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioSessionEnumerator
    {
        [PreserveSig] int GetCount(out int count);
        [PreserveSig] int GetSession(int index, out IAudioSessionControl2 session);
    }

    [ComImport, Guid("BFB7FF88-7239-4FC9-8FA2-07C950BE9C6D"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioSessionControl2
    {
        [PreserveSig] int GetState(out int state);
        [PreserveSig] int GetDisplayName(out IntPtr s);
        [PreserveSig] int SetDisplayName(IntPtr s, IntPtr g);
        [PreserveSig] int GetIconPath(out IntPtr s);
        [PreserveSig] int SetIconPath(IntPtr s, IntPtr g);
        [PreserveSig] int GetGroupingParam(out Guid g);
        [PreserveSig] int SetGroupingParam(IntPtr g, IntPtr c);
        [PreserveSig] int RegisterAudioSessionNotification(IntPtr n);
        [PreserveSig] int UnregisterAudioSessionNotification(IntPtr n);
        [PreserveSig] int GetSessionIdentifier(out IntPtr s);
        [PreserveSig] int GetSessionInstanceIdentifier(out IntPtr s);
        [PreserveSig] int GetProcessId(out int pid);
    }

    [ComImport, Guid("C02216F6-8C67-4B5B-9D00-D008E73E0064"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioMeterInformation
    {
        [PreserveSig] int GetPeakValue(out float peak);
    }

    // Un'app resta "in riproduzione" per qualche secondo dopo l'ultimo suono,
    // così le pause tra un brano e l'altro non fanno saltare il profilo.
    class AudioMonitor
    {
        static readonly TimeSpan Hold = TimeSpan.FromSeconds(8);
        readonly Dictionary<string, DateTime> lastHeard = new Dictionary<string, DateTime>();
        readonly Dictionary<string, int> pids = new Dictionary<string, int>(); // processo che suona, per l'analisi
        readonly int ownPid;

        // processo dell'ultima sessione audio udita di quell'app (0 = nessuno ancora vivo)
        public int PidOf(string exe)
        {
            int pid;
            lock (pids) if (!pids.TryGetValue(exe, out pid)) return 0;
            try { using (var pr = Process.GetProcessById(pid)) return pr.HasExited ? 0 : pid; }
            catch { return 0; }
        }
        IMMDeviceEnumerator enumerator;

        public AudioMonitor(int ownPid) { this.ownPid = ownPid; }

        public List<string> Playing()
        {
            var now = DateTime.UtcNow;
            try { Scan(now); }
            catch { enumerator = null; } // servizio audio riavviato o dispositivo sparito: si riprova al giro dopo
            var list = new List<string>();
            foreach (var kv in lastHeard) if (now - kv.Value < Hold) list.Add(kv.Key);
            return list;
        }

        void Scan(DateTime now)
        {
            if (enumerator == null) enumerator = (IMMDeviceEnumerator)new MMDeviceEnumeratorCom();
            IMMDeviceCollection devices;
            if (enumerator.EnumAudioEndpoints(0 /* uscita */, 1 /* attivi */, out devices) != 0) return;
            try
            {
                int n; devices.GetCount(out n);
                for (int i = 0; i < n; i++)
                {
                    IMMDevice dev;
                    if (devices.Item(i, out dev) != 0) continue;
                    try { ScanDevice(dev, now); }
                    finally { Marshal.ReleaseComObject(dev); }
                }
            }
            finally { Marshal.ReleaseComObject(devices); }
        }

        void ScanDevice(IMMDevice dev, DateTime now)
        {
            var iid = typeof(IAudioSessionManager2).GUID;
            object o;
            if (dev.Activate(ref iid, 0x17 /* CLSCTX_ALL */, IntPtr.Zero, out o) != 0) return;
            var mgr = (IAudioSessionManager2)o;
            IAudioSessionEnumerator sessions = null;
            try
            {
                if (mgr.GetSessionEnumerator(out sessions) != 0) return;
                int n; sessions.GetCount(out n);
                for (int i = 0; i < n; i++)
                {
                    IAudioSessionControl2 s;
                    if (sessions.GetSession(i, out s) != 0) continue;
                    try
                    {
                        int state, pid; float peak;
                        if (s.GetState(out state) != 0 || state != 1) continue; // 1 = attiva
                        if (s.GetProcessId(out pid) != 0 || pid == 0 || pid == ownPid) continue;
                        if (((IAudioMeterInformation)s).GetPeakValue(out peak) != 0 || peak < 0.0001f) continue; // aperta ma muta
                        string exe = Program.ExeOf(pid);
                        if (exe != null) { lastHeard[exe] = now; lock (pids) pids[exe] = pid; }
                    }
                    finally { Marshal.ReleaseComObject(s); }
                }
            }
            finally
            {
                if (sessions != null) Marshal.ReleaseComObject(sessions);
                Marshal.ReleaseComObject(mgr);
            }
        }
    }

    static class Program
    {
        [DllImport("user32.dll")] static extern IntPtr GetForegroundWindow();
        [DllImport("user32.dll")] static extern uint GetWindowThreadProcessId(IntPtr hWnd, out uint pid);
        [DllImport("user32.dll", CharSet = CharSet.Unicode)] static extern int GetClassName(IntPtr hWnd, StringBuilder name, int max);

        // Desktop, barra delle applicazioni, Start, ricerca, Alt+Tab e widget non sono "app"
        static readonly HashSet<string> ShellClasses = new HashSet<string> {
            "Progman", "WorkerW", "Shell_TrayWnd", "Shell_SecondaryTrayWnd", "NotifyIconOverflowWindow",
            "TopLevelWindowForOverflowXamlIsland", "MultitaskingViewFrame", "XamlExplorerHostIslandWindow", "ForegroundStaging" };
        static readonly HashSet<string> ShellExes = new HashSet<string> {
            "startmenuexperiencehost.exe", "searchhost.exe", "searchapp.exe", "shellexperiencehost.exe",
            "shellhost.exe", "lockapp.exe", "widgets.exe" };

        static readonly object Gate = new object();
        static string[] watched = new string[0];
        static EngineRouter engine;

        [MTAThread]
        static int Main(string[] args)
        {
            if (args.Length >= 2 && args[0] == "serve") return Serve(int.Parse(args[1]));
            if (args.Length >= 1 && args[0] == "restore") return Restore();
            if (args.Length >= 2 && args[0] == "link") return Link(args[1]);
            if (args.Length >= 3 && args[0] == "link-admin") return LinkAdmin(args[1], args[2]);
            if (args.Length >= 1 && args[0] == "check") { Console.WriteLine(Setup.Json()); return 0; }
            if (args.Length >= 2 && args[0] == "setup-apo") return Setup.SetupApo(args[1]);
            if (args.Length >= 3 && args[0] == "setup-apo-admin") return Setup.SetupApoAdmin(args[1], args[2]);
            if (args.Length >= 2 && args[0] == "setup-cable") return Setup.SetupCable(args[1]);
            if (args.Length >= 3 && args[0] == "setup-cable-admin") return Setup.SetupCableAdmin(args[1], args[2]);
            if (args.Length >= 3 && args[0] == "setup-all") return Setup.SetupAll(args[1], args[2]);
            if (args.Length >= 5 && args[0] == "setup-all-admin") return Setup.SetupAllAdmin(args[1], args[2], args[3], args[4]);
            if (args.Length >= 1 && args[0] == "devsel") return Setup.OpenDeviceSelector();
            if (args.Length >= 2 && args[0] == "signer") return Setup.PrintSigner(args[1]);
            return 2;
        }

        public static string ExeOf(int pid)
        {
            try { using (var pr = Process.GetProcessById(pid)) return pr.ProcessName.ToLowerInvariant() + ".exe"; }
            catch { return null; }
        }

        // null = nessuna finestra; "" = desktop, interfaccia di Windows o MinimalEQ stesso (da ignorare)
        static string ForegroundExe(int ownPid)
        {
            try
            {
                IntPtr h = GetForegroundWindow();
                if (h == IntPtr.Zero) return null;
                var cls = new StringBuilder(256);
                GetClassName(h, cls, cls.Capacity);
                if (ShellClasses.Contains(cls.ToString())) return "";
                uint pid;
                GetWindowThreadProcessId(h, out pid);
                if (pid == 0) return null;
                if (pid == ownPid) return "";
                string exe = ExeOf((int)pid);
                if (exe == null) return null;
                return ShellExes.Contains(exe) ? "" : exe;
            }
            catch { return null; }
        }

        static bool Running(string exe)
        {
            var procs = Process.GetProcessesByName(Path.GetFileNameWithoutExtension(exe));
            bool any = procs.Length > 0;
            foreach (var pr in procs) pr.Dispose();
            return any;
        }

        // Segnale "MinimalEQ è aperto": il ripristino all'accesso si ferma e lascia fare a lui
        const string ServeMutex = @"Local\MinimalEQHelperServe";
        static Mutex serveMutex;

        // Avviato da Windows (RunOnce) al primo accesso dopo un crash del PC: riporta all'uscita normale
        // le app che MinimalEQ aveva spostato su CABLE, man mano che suonano. Si chiude quando non ne
        // restano, o appena si apre MinimalEQ (che fa lo stesso lavoro da solo).
        static int Restore()
        {
            bool created;
            using (var single = new Mutex(true, @"Local\MinimalEQHelperRestore", out created))
            {
                if (!created) return 0; // ce n'è già uno
                ExclEngine.RestoreDefaults(); // uscita predefinita rimasta su CABLE (motore nuovo)
                var eng = new ChannelEngine();
                while (true)
                {
                    Mutex open;
                    if (Mutex.TryOpenExisting(ServeMutex, out open)) { open.Dispose(); return 0; }
                    if (eng.RestoreStep()) return 0;
                    Thread.Sleep(3000);
                }
            }
        }

        // Uscita dell'helper: le app spostate tornano all'uscita normale. Quelle che ora non suonano
        // (app chiusa) le riporta indietro un "restore" separato, appena risuonano.
        static readonly object finishGate = new object();
        static void Finish()
        {
            lock (finishGate)
            {
                engine.Shutdown();
                // MinimalEQ chiuso (anche di colpo): se il motore nuovo (in Rust) aveva messo l'uscita
                // predefinita su CABLE, torna quella di prima. Chiusura normale: l'ha già fatto lui.
                ExclEngine.RestoreDefaults();
                if (!engine.HasLeftovers) return;
                try
                {
                    serveMutex.Dispose(); // altrimenti il restore vede MinimalEQ ancora aperto e si ferma
                    var psi = new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName, "restore") { UseShellExecute = true, WindowStyle = ProcessWindowStyle.Hidden }; // senza ereditare le pipe di MinimalEQ
                    Process.Start(psi).Dispose();
                }
                catch { }
            }
        }

        static int Serve(int ownPid)
        {
            serveMutex = new Mutex(false, ServeMutex);
            // senza console (winexe) si usano direttamente le pipe di stdin/stdout, in UTF-8
            var stdin = new StreamReader(Console.OpenStandardInput(), new UTF8Encoding(false));
            var stdout = new StreamWriter(Console.OpenStandardOutput(), new UTF8Encoding(false));
            // più thread scrivono (stato ogni secondo, spettro 30 volte al secondo): una riga alla volta
            var outGate = new object();
            Func<string, bool> writeLine = s =>
            {
                lock (outGate)
                {
                    try { stdout.WriteLine(s); stdout.Flush(); return true; }
                    catch { return false; } // pipe chiusa
                }
            };
            var spectrum = new SpectrumCapture(s => writeLine(s));
            SpectrumCapture.Current = spectrum; // il motore nuovo gli passa direttamente il suono finale
            var audio = new AudioMonitor(ownPid);
            var analysis = new AnalysisSession(writeLine, audio.PidOf);
            var input = new Thread(() =>
            {
                try
                {
                    string line;
                    while ((line = stdin.ReadLine()) != null)
                    {
                        if (line == "quit") break;
                        if (line.StartsWith("watch"))
                        {
                            var parts = line.Split('\t');
                            var list = new List<string>();
                            for (int i = 1; i < parts.Length; i++) if (parts[i].Length > 0) list.Add(parts[i].ToLowerInvariant());
                            lock (Gate) watched = list.ToArray();
                        }
                        else if (line.StartsWith("spectrum\t"))
                        {
                            spectrum.SetActive(line.Substring(9) == "on");
                        }
                        else if (line.StartsWith("specchannel\t"))
                        {
                            // profilo con app mostrato nella finestra: lo spettro fa vedere solo le sue app ("" = tutto)
                            var name = line.Substring(12);
                            SpectrumCapture.Channel = name.Length > 0 ? name : null;
                        }
                        else if (line.StartsWith("analyze\t"))
                        {
                            try { analysis.Command(line.Substring(8)); }
                            catch { }
                        }
                        else if (line.StartsWith("engine\t"))
                        {
                            try { engine.Configure(line.Substring(7)); }
                            catch { }
                        }
                        // catalogo delle app installate: la risposta arriva su un thread a parte
                        // (leggere i collegamenti del menu Start ed estrarre le icone richiede un attimo)
                        else if (line == "apps")
                        {
                            var worker = new Thread(() =>
                            {
                                string json;
                                try { json = Catalog.Json(audio.Playing()); }
                                catch (Exception ex) { json = "{\"error\":" + Json(ex.Message) + "}"; }
                                writeLine("C\t" + json);
                            });
                            worker.IsBackground = true;
                            worker.SetApartmentState(ApartmentState.STA); // WScript.Shell per i .lnk
                            worker.Start();
                        }
                    }
                }
                catch { }
                // MinimalEQ si è chiuso: le app spostate tornano all'uscita normale, poi si chiude anche l'helper
                Finish();
                Environment.Exit(0);
            });
            input.IsBackground = true;
            engine = new EngineRouter();
            input.Start();

            int tick = 0;
            while (true)
            {
                string[] w;
                lock (Gate) w = watched;
                var running = new List<string>();
                foreach (var a in w) { try { if (Running(a)) running.Add(a); } catch { } }
                string fg = ForegroundExe(ownPid);
                var sb = new StringBuilder(256);
                sb.Append("{\"fg\":").Append(fg == null ? "null" : Json(fg));
                sb.Append(",\"playing\":").Append(JsonList(audio.Playing()));
                sb.Append(",\"running\":").Append(JsonList(running));
                string eng;
                try { eng = engine.Tick(); } catch (Exception ex) { eng = "{\"error\":" + Json(ex.Message) + "}"; }
                sb.Append(",\"engine\":").Append(eng);
                // stato della configurazione (Equalizer APO, uscite, VB-CABLE): ogni 2 secondi
                if (tick++ % 2 == 0)
                {
                    try { sb.Append(",\"sys\":").Append(Setup.Json()); } catch { }
                }
                sb.Append('}');
                // pipe chiusa = MinimalEQ si è chiuso (anche per un crash): prima di uscire le app
                // spostate tornano all'uscita normale
                if (!writeLine(sb.ToString())) { Finish(); return 0; }
                Thread.Sleep(1000);
            }
        }

        public static string Json(string s)
        {
            var sb = new StringBuilder(s.Length + 2).Append('"');
            foreach (char c in s)
            {
                if (c == '"' || c == '\\') sb.Append('\\').Append(c);
                else if (c < 0x20) sb.Append("\\u").Append(((int)c).ToString("x4"));
                else sb.Append(c);
            }
            return sb.Append('"').ToString();
        }

        static string JsonList(List<string> items)
        {
            var sb = new StringBuilder("[");
            for (int i = 0; i < items.Count; i++) { if (i > 0) sb.Append(','); sb.Append(Json(items[i])); }
            return sb.Append(']').ToString();
        }

        // ---------- collegamento a Equalizer APO ----------

        static string ActiveFile(string dir) { return Path.Combine(dir, "minimaleq-active.txt"); }

        internal static bool Linked(string dir)
        {
            try
            {
                string f = Path.Combine(dir, "config.txt");
                return File.Exists(f) && File.ReadAllText(f).IndexOf("Include: " + ActiveFile(dir), StringComparison.OrdinalIgnoreCase) >= 0;
            }
            catch { return false; }
        }

        // Prova direttamente; se la cartella non è scrivibile si riavvia come amministratore (UAC)
        static int Link(string dir)
        {
            if (!Directory.Exists(dir)) return 1;
            string sid = WindowsIdentity.GetCurrent().User.Value;
            try { DoLink(sid, dir); if (Linked(dir)) return 0; }
            catch (UnauthorizedAccessException) { }
            catch (IOException) { }
            catch (InvalidOperationException) { }
            try
            {
                var psi = new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName, "link-admin " + sid + " \"" + dir + "\"");
                psi.Verb = "runas";
                psi.UseShellExecute = true;
                psi.WindowStyle = ProcessWindowStyle.Hidden;
                using (var pr = Process.Start(psi)) pr.WaitForExit();
            }
            catch { return 1; } // anche: l'utente ha annullato la richiesta UAC
            return Linked(dir) ? 0 : 1;
        }

        static int LinkAdmin(string sid, string dir)
        {
            try { DoLink(sid, dir); return 0; }
            catch { return 1; }
        }

        // config.txt viene salvato come backup e sostituito con un rimando al file di MinimalEQ;
        // l'utente (sid) riceve il permesso di modificare solo quel file.
        internal static void DoLink(string sid, string configDir)
        {
            string f = Path.Combine(configDir, "config.txt");
            string active = ActiveFile(configDir);
            string backup = f + ".backup-minimaleq";
            if (File.Exists(f) && !File.Exists(backup)) File.Copy(f, backup);
            if (!File.Exists(active)) File.WriteAllText(active, "# MinimalEQ\r\n", Encoding.ASCII);

            var acl = File.GetAccessControl(active);
            acl.AddAccessRule(new FileSystemAccessRule(new SecurityIdentifier(sid), FileSystemRights.Modify, AccessControlType.Allow));
            File.SetAccessControl(active, acl);

            File.WriteAllText(f, "# Gestito da MinimalEQ (backup: config.txt.backup-minimaleq)\r\nInclude: " + active + "\r\n", Encoding.ASCII);
        }
    }
}
