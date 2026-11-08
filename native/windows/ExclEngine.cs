// Motore "EQ per app" nuovo (in prova): niente audio doppio nelle dirette e condivisioni dello schermo.
// Progetto e misure: docs/motore-esclusivo.md
//
// Come funziona:
//   1. l'uscita predefinita di Windows diventa VB-CABLE: tutte le app suonano lì, dove nessuno ascolta;
//   2. TUTTO = una cattura "tutti i processi tranne MinimalEQ", più una cattura per ogni app con un profilo;
//   3. mix = Base( TUTTO + Σ (Corr_i(X_i) − X_i) ), Corr = profilo dell'app + inverso del profilo di base;
//   4. il mix va sull'uscita vera (cuffie, casse, DAC...) in modalità ESCLUSIVA, che le catture per
//      processo (es. Discord quando condivide lo schermo) non vedono: chi guarda sente tutto una volta sola.
// Il volume di Windows (che ora regola CABLE) viene applicato al mix. Equalizer APO non serve: in
// esclusiva non viene applicato, il profilo di base lo applica il motore.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;

namespace MinimalEQHelper
{
    [ComImport, Guid("5CDF2C82-841E-4546-9722-0CF74078229A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioEndpointVolume
    {
        [PreserveSig] int RegisterControlChangeNotify(IntPtr n);
        [PreserveSig] int UnregisterControlChangeNotify(IntPtr n);
        [PreserveSig] int GetChannelCount(out int c);
        [PreserveSig] int SetMasterVolumeLevel(float l, IntPtr g);
        [PreserveSig] int SetMasterVolumeLevelScalar(float l, IntPtr g);
        [PreserveSig] int GetMasterVolumeLevel(out float l);
        [PreserveSig] int GetMasterVolumeLevelScalar(out float l);
        [PreserveSig] int SetChannelVolumeLevel(int c, float l, IntPtr g);
        [PreserveSig] int SetChannelVolumeLevelScalar(int c, float l, IntPtr g);
        [PreserveSig] int GetChannelVolumeLevel(int c, out float l);
        [PreserveSig] int GetChannelVolumeLevelScalar(int c, out float l);
        [PreserveSig] int SetMute([MarshalAs(UnmanagedType.Bool)] bool m, IntPtr g);
        [PreserveSig] int GetMute([MarshalAs(UnmanagedType.Bool)] out bool m);
        [PreserveSig] int GetVolumeStepInfo(out uint step, out uint count);
        [PreserveSig] int VolumeStepUp(IntPtr g);
        [PreserveSig] int VolumeStepDown(IntPtr g);
        [PreserveSig] int QueryHardwareSupport(out uint mask);
        [PreserveSig] int GetVolumeRange(out float min, out float max, out float inc);
    }

    // Servizio "multimedia" di Windows (MMCSS): i thread audio hanno la precedenza anche quando un gioco
    // carica la CPU, così le catture non arrivano in ritardo e basta meno anticipo (meno ritardo)
    static class Mmcss
    {
        [DllImport("avrt.dll", CharSet = CharSet.Unicode)] static extern IntPtr AvSetMmThreadCharacteristics(string task, ref int index);
        public static void Join(string task) { try { int i = 0; AvSetMmThreadCharacteristics(task, ref i); } catch { } }
    }

    // Registro degli eventi del motore (%APPDATA%\MinimalEQ\engine.log): scatti, app che si sganciano o
    // si riallineano, volume, riavvii dell'uscita. Serve a capire un disturbo sapendo solo l'ora.
    // I thread audio mettono in coda (niente file nel thread in tempo reale); scrive Tick, ogni secondo.
    // pid -> pid del processo padre (istantanea dei processi di Windows)
    static class ProcTree
    {
        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct PROCESSENTRY32W
        {
            public int dwSize, cntUsage, th32ProcessID; public IntPtr th32DefaultHeapID; public int th32ModuleID, cntThreads, th32ParentProcessID, pcPriClassBase, dwFlags;
            [MarshalAs(UnmanagedType.ByValTStr, SizeConst = 260)] public string szExeFile;
        }
        [DllImport("kernel32.dll", SetLastError = true)] static extern IntPtr CreateToolhelp32Snapshot(int flags, int pid);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32FirstW(IntPtr snap, ref PROCESSENTRY32W e);
        [DllImport("kernel32.dll", CharSet = CharSet.Unicode)] static extern bool Process32NextW(IntPtr snap, ref PROCESSENTRY32W e);
        [DllImport("kernel32.dll")] static extern bool CloseHandle(IntPtr h);

        public static Dictionary<int, int> Parents()
        {
            var r = new Dictionary<int, int>();
            IntPtr snap = CreateToolhelp32Snapshot(2, 0);
            if (snap == IntPtr.Zero || snap == new IntPtr(-1)) return r;
            try
            {
                var e = new PROCESSENTRY32W { dwSize = Marshal.SizeOf(typeof(PROCESSENTRY32W)) };
                for (bool ok = Process32FirstW(snap, ref e); ok; ok = Process32NextW(snap, ref e))
                    if (e.th32ParentProcessID != e.th32ProcessID) r[e.th32ProcessID] = e.th32ParentProcessID;
            }
            finally { CloseHandle(snap); }
            return r;
        }
    }

    static class EngineLog
    {
        static readonly string FilePath = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "MinimalEQ", "engine.log");
        static readonly System.Collections.Concurrent.ConcurrentQueue<string> queue = new System.Collections.Concurrent.ConcurrentQueue<string>();
        public static void Add(string msg) { if (queue.Count < 500) queue.Enqueue(DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss.fff", CultureInfo.InvariantCulture) + "  " + msg); }
        public static void Flush()
        {
            if (queue.IsEmpty) return;
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(FilePath));
                var fi = new FileInfo(FilePath);
                if (fi.Exists && fi.Length > 512 * 1024) { File.Copy(FilePath, FilePath + ".old", true); File.Delete(FilePath); } // tiene ~1 MB in tutto
                var sb = new StringBuilder(); string m;
                while (queue.TryDequeue(out m)) sb.Append(m).Append("\r\n");
                File.AppendAllText(FilePath, sb.ToString());
            }
            catch { }
        }
    }

    // Catena di filtri con il suo stato (uno per ogni flusso che filtra)
    class Eq
    {
        FilterSet fs;
        double[] st = new double[0];

        // si riparte da zero (filtro rimasto fermo: lo stato vecchio darebbe uno scatto)
        public void Reset() { fs = null; st = new double[0]; }

        public void Run(FilterSet f, float[] s, int frames)
        {
            if (f != fs) { if (fs == null || fs.Stages != f.Stages) st = new double[f.Stages * 4]; fs = f; }
            var c = f.C; float g = f.Gain;
            for (int i = 0; i < frames * 2; i += 2)
            {
                double l = s[i], r = s[i + 1];
                for (int k = 0; k < f.Stages; k++)
                {
                    int o = k * 5, z = k * 4;
                    double b0 = c[o], b1 = c[o + 1], b2 = c[o + 2], a1 = c[o + 3], a2 = c[o + 4];
                    double yl = b0 * l + st[z]; st[z] = b1 * l - a1 * yl + st[z + 1]; st[z + 1] = b2 * l - a2 * yl; l = yl;
                    double yr = b0 * r + st[z + 2]; st[z + 2] = b1 * r - a1 * yr + st[z + 3]; st[z + 3] = b2 * r - a2 * yr; r = yr;
                }
                s[i] = (float)(l * g); s[i + 1] = (float)(r * g);
            }
        }
    }

    // ---------- cattura per processo su una linea del tempo comune ----------
    // TUTTO scrive di seguito; le app si agganciano a TUTTO con l'orario (qpc) del primo pacchetto e poi
    // proseguono di seguito: così l'audio di un'app sta esattamente dove sta dentro TUTTO e si può sottrarre.
    class LoopCap
    {
        [StructLayout(LayoutKind.Sequential)] struct ActivationParams { public int Type; public int ProcessId; public int Mode; }
        [StructLayout(LayoutKind.Sequential)] struct BlobVariant { public ushort Vt; public ushort R1, R2, R3; public int Size; public IntPtr Data; }
        [DllImport("Mmdevapi.dll", ExactSpelling = true, PreserveSig = false)]
        static extern void ActivateAudioInterfaceAsync([MarshalAs(UnmanagedType.LPWStr)] string path,
            [MarshalAs(UnmanagedType.LPStruct)] Guid iid, IntPtr activationParams,
            IActivateAudioInterfaceCompletionHandler handler, out IActivateAudioInterfaceAsyncOperation op);

        public readonly int Size;                     // frame di storia (4 s)
        public readonly float[] Buf;
        public long Head = -1;                        // indice (frame) dopo l'ultimo campione scritto
        public readonly int Pid, Rate;
        public readonly string Exe;
        readonly bool exclude;
        public volatile string Error;
        public volatile Channel Channel;              // solo app
        public Func<long, long> IndexOf;              // solo app: orario del pacchetto -> indice su TUTTO
        public readonly Queue<long[]> Times = new Queue<long[]>(); // solo TUTTO: (qpc, indice) dei pacchetti recenti
        public long LastQpc, Offset, PendingOff = long.MinValue, Gaps;
        public double LastCancel = double.NaN;        // ultima verifica: di quanti dB sparisce l'app sottratta da TUTTO
        public int LowCancelTick = -100000;           // ultima riga "annullamento scarso" nel registro
        public int FineTick = -100000;
        public int LostTick = -100000;                // ultima ricerca fine senza risultato
        // allineamento confermato dal controllo: finché non lo è (appena agganciata o riagganciata dopo un
        // buco) l'app non si corregge e suona com'è, invece di una sottrazione sfasata (suono metallico)
        public volatile bool Trusted;
        public readonly Eq Corr = new Eq();           // filtro di correzione (usato solo dal thread di uscita)
        volatile bool stop;
        Thread th;

        public LoopCap(int pid, bool exclude, string exe, int rate)
        {
            Pid = pid; this.exclude = exclude; Exe = exe; Rate = rate;
            Size = rate * 4; Buf = new float[Size * 2];
        }

        public bool Alive { get { return th != null && th.IsAlive; } }
        public void Start() { th = new Thread(Run) { IsBackground = true, Priority = ThreadPriority.AboveNormal, Name = "cattura " + Exe }; th.SetApartmentState(ApartmentState.MTA); th.Start(); }
        public void Stop() { stop = true; if (th != null) th.Join(1000); }

        // n frame dall'indice idx (zeri dove non c'è audio)
        public void Read(long idx, float[] dst, int frames) { Read(idx, dst, frames, long.MinValue); }

        // off = spostamento da provare (controllo di allineamento) senza toccare quello in uso:
        // il thread di uscita legge nello stesso momento e non deve mai vedere uno spostamento di prova
        public void Read(long idx, float[] dst, int frames, long off)
        {
            lock (this)
            {
                long o = off == long.MinValue ? Offset : off;
                for (int f = 0; f < frames; f++)
                {
                    long i = idx + f - o;
                    if (Head < 0 || i < 0 || i >= Head || i < Head - Size + 1) { dst[f * 2] = 0; dst[f * 2 + 1] = 0; continue; }
                    int p = (int)(i % Size); dst[f * 2] = Buf[p * 2]; dst[f * 2 + 1] = Buf[p * 2 + 1];
                }
            }
        }

        // indice su TUTTO del pacchetto con l'orario più vicino (entro 15 ms), -1 se non c'è
        public long IndexOfQpc(long qpc)
        {
            lock (this)
            {
                long best = -1, bestD = long.MaxValue;
                foreach (var t in Times) { long d = Math.Abs(t[0] - qpc); if (d < bestD) { bestD = d; best = t[1]; } }
                return bestD <= 150000 ? best : -1;
            }
        }

        void Run()
        {
            Mmcss.Join("Audio");
            IntPtr prm = IntPtr.Zero, var = IntPtr.Zero, fmt = IntPtr.Zero;
            IAudioClient cl = null; IAudioCaptureClient cap = null;
            var ev = new AutoResetEvent(false);
            try
            {
                prm = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(ActivationParams)));
                Marshal.StructureToPtr(new ActivationParams { Type = 1, ProcessId = Pid, Mode = exclude ? 1 : 0 }, prm, false);
                var = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(BlobVariant)));
                Marshal.StructureToPtr(new BlobVariant { Vt = 65, Size = Marshal.SizeOf(typeof(ActivationParams)), Data = prm }, var, false);
                var h = new ActivationHandler(); IActivateAudioInterfaceAsyncOperation op;
                ActivateAudioInterfaceAsync("VAD\\Process_Loopback", typeof(IAudioClient).GUID, var, h, out op);
                if (!h.Done.WaitOne(5000)) throw new Exception("Windows non ha risposto");
                if (h.Result != 0 || h.Client == null) throw new Exception("cattura non disponibile (0x" + h.Result.ToString("X8") + ")");
                cl = (IAudioClient)h.Client;
                fmt = Wave.Format(Rate);
                int hr = cl.Initialize(0, 0x00020000 | 0x00040000 | unchecked((int)0x80000000) | 0x08000000, 1000000, 0, fmt, IntPtr.Zero);
                if (hr != 0) throw new Exception("formato non accettato (0x" + hr.ToString("X8") + ")");
                cl.SetEventHandle(ev.SafeWaitHandle.DangerousGetHandle());
                var ciid = typeof(IAudioCaptureClient).GUID; object so;
                if (cl.GetService(ref ciid, out so) != 0) throw new Exception("cattura non disponibile");
                cap = (IAudioCaptureClient)so;
                cl.Start();
                var tmp = new float[Rate * 2];
                while (!stop)
                {
                    ev.WaitOne(50); int pk;
                    while (!stop && cap.GetNextPacketSize(out pk) == 0 && pk > 0)
                    {
                        IntPtr data; int fr, fl; long pos, qpc;
                        if (cap.GetBuffer(out data, out fr, out fl, out pos, out qpc) != 0) break;
                        if (fr * 2 > tmp.Length) tmp = new float[fr * 2];
                        if ((fl & 2) != 0) Array.Clear(tmp, 0, fr * 2); else Marshal.Copy(data, tmp, 0, fr * 2);
                        cap.ReleaseBuffer(fr);
                        Write(tmp, fr, fl, qpc != 0 ? qpc : Wave.Now());
                    }
                }
                cl.Stop();
            }
            catch (Exception ex) { Error = ex.Message; }
            finally
            {
                if (cap != null) Marshal.ReleaseComObject(cap);
                if (cl != null) Marshal.ReleaseComObject(cl);
                if (fmt != IntPtr.Zero) Marshal.FreeHGlobal(fmt);
                if (var != IntPtr.Zero) Marshal.FreeHGlobal(var);
                if (prm != IntPtr.Zero) Marshal.FreeHGlobal(prm);
                ev.Dispose();
            }
        }

        void Write(float[] tmp, int fr, int fl, long qpc)
        {
            long idx;
            if (IndexOf == null)
            {
                // TUTTO: di seguito, ma se Windows perde un pacchetto (l'orario salta senza avvisare) si
                // lascia il suo posto vuoto. Senza, tutto scorrerebbe indietro di 10 ms rispetto alle app,
                // che controllano l'orario: la sottrazione sarebbe sfasata (sbalzo e distorsione).
                long expect = LastQpc + fr * 10000000L / Rate;
                long gap = qpc - expect;
                lock (this) idx = Head < 0 ? 0 : Head;
                // si perdono pacchetti interi: il buco vale un numero intero di pacchetti. All'avvio (primo
                // mezzo secondo) Windows consegna a scatti e gli orari non dicono niente: non si conta.
                long pkt = fr * 10000000L / Rate;
                long lost = pkt > 0 ? (gap + pkt / 2) / pkt : 0;
                if (Head >= Rate / 2 && lost >= 1 && gap < 10000000)
                {
                    long add = lost * fr;
                    idx += add; Gaps++;
                    EngineLog.Add("tutto: persi " + (add * 1000 / Rate) + " ms di cattura, posto lasciato vuoto");
                }
                LastQpc = qpc;
            }
            else
            {
                // si riaggancia solo con un buco vero: segnalato da Windows o orario fuori di oltre 5 ms
                long expect = LastQpc + fr * 10000000L / Rate;
                bool broken = Head < 0 || (fl & 1) != 0 || Math.Abs(qpc - expect) > 50000;
                LastQpc = qpc;
                if (broken)
                {
                    long want = IndexOf(qpc);
                    if (want < 0) return;
                    if (Head >= 0 && want != Head) { Gaps++; EngineLog.Add(Exe + ": buco nella cattura, riaggancio (" + ((want - Head) * 1000 / Rate) + " ms)"); }
                    if (Head < 0 || want != Head) Trusted = false;
                    idx = want;
                }
                else idx = Head;
            }
            lock (this)
            {
                if (Head >= 0 && idx > Head) for (long i = Head; i < idx && i < Head + Size; i++) { int p0 = (int)(i % Size); Buf[p0 * 2] = 0; Buf[p0 * 2 + 1] = 0; }
                for (int f = 0; f < fr; f++) { int p = (int)((idx + f) % Size); Buf[p * 2] = tmp[f * 2]; Buf[p * 2 + 1] = tmp[f * 2 + 1]; }
                if (IndexOf == null) { Times.Enqueue(new[] { qpc, idx }); while (Times.Count > 400) Times.Dequeue(); }
                Head = idx + fr;
            }
        }
    }

    // ---------- formato dell'uscita vera in esclusiva ----------
    class OutFormat
    {
        public int Rate, Channels, Container, Valid; public bool Float; public int Mask;
        public int BlockAlign { get { return Channels * Container / 8; } }
        public override string ToString() { return (Float ? "32 bit float" : Valid + " bit") + " · " + (Rate % 1000 == 0 ? (Rate / 1000).ToString() : (Rate / 1000.0).ToString("0.0", CultureInfo.InvariantCulture)) + " kHz" + (Channels != 2 ? " · " + Channels + " canali" : ""); }

        public IntPtr Alloc()
        {
            IntPtr f = Marshal.AllocHGlobal(40); for (int i = 0; i < 40; i++) Marshal.WriteByte(f, i, 0);
            Marshal.WriteInt16(f, 0, unchecked((short)0xFFFE)); Marshal.WriteInt16(f, 2, (short)Channels); Marshal.WriteInt32(f, 4, Rate);
            Marshal.WriteInt32(f, 8, Rate * BlockAlign); Marshal.WriteInt16(f, 12, (short)BlockAlign); Marshal.WriteInt16(f, 14, (short)Container);
            Marshal.WriteInt16(f, 16, 22); Marshal.WriteInt16(f, 18, (short)Valid); Marshal.WriteInt32(f, 20, Mask);
            Marshal.Copy(new Guid(Float ? "00000003-0000-0010-8000-00aa00389b71" : "00000001-0000-0010-8000-00aa00389b71").ToByteArray(), 0, f + 24, 16);
            return f;
        }

        // il formato migliore che l'uscita accetta in esclusiva; null + motivo se nessuno
        public static OutFormat Pick(IMMDevice dev, out string why)
        {
            why = null;
            var iid = typeof(IAudioClient).GUID; object o;
            if (dev.Activate(ref iid, 0x17, IntPtr.Zero, out o) != 0) { why = "uscita non disponibile"; return null; }
            var cl = (IAudioClient)o;
            try
            {
                IntPtr mix; if (cl.GetMixFormat(out mix) != 0) { why = "formato dell'uscita sconosciuto"; return null; }
                int ch = Marshal.ReadInt16(mix, 2), rate = Marshal.ReadInt32(mix, 4);
                int mask = (ushort)Marshal.ReadInt16(mix, 0) == 0xFFFE ? Marshal.ReadInt32(mix, 20) : (ch == 1 ? 4 : ch == 2 ? 3 : 0);
                Marshal.FreeCoTaskMem(mix);
                if (ch < 1 || ch > 8) ch = 2;
                // prima la frequenza scelta in Windows per quell'uscita, poi le più comuni
                foreach (int r in new[] { rate, 48000, 44100, 96000 }.Distinct())
                    foreach (var t in new[] { new[] { 32, 24, 0 }, new[] { 24, 24, 0 }, new[] { 32, 32, 1 }, new[] { 32, 32, 0 }, new[] { 16, 16, 0 } })
                    {
                        var f = new OutFormat { Rate = r, Channels = ch, Container = t[0], Valid = t[1], Float = t[2] == 1, Mask = mask };
                        IntPtr p = f.Alloc(); IntPtr closest;
                        int hr = cl.IsFormatSupported(1, p, out closest);
                        Marshal.FreeHGlobal(p);
                        if (hr == 0) return f;
                        if (hr == unchecked((int)0x8889000E)) { why = "modalità esclusiva disattivata per questa uscita (Proprietà → Avanzate → «Consenti alle applicazioni il controllo esclusivo»)"; return null; }
                    }
                why = "questa uscita non accetta la modalità esclusiva";
                return null;
            }
            finally { Marshal.ReleaseComObject(cl); }
        }
    }

    // ---------- il motore ----------
    class ExclEngine
    {
        readonly int ownPid = Process.GetCurrentProcess().Id;
        static readonly string StateFile = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "MinimalEQ", "real-output.txt");
        readonly object gate = new object();     // configurazione
        readonly object tickLock = new object(); // Tick / Shutdown
        IMMDeviceEnumerator en;
        readonly Dictionary<string, string> names = new Dictionary<string, string>();

        // configurazione
        bool on;
        List<Channel> channels = new List<Channel>();
        List<double[]> baseRaw = new List<double[]>(); double baseGain;

        // stato
        public volatile string Failed;           // motivo per cui il motore nuovo non può funzionare (si torna a quello di oggi)
        string error, outId, cableId, outName = "";
        string[] savedDefaults;                  // uscite predefinite prima di MinimalEQ (ruoli 0,1,2)
        bool manageComm;                         // anche "comunicazioni" su CABLE (solo se era la stessa uscita)
        OutFormat format;
        LoopCap all;
        readonly Dictionary<int, LoopCap> apps = new Dictionary<int, LoopCap>();
        readonly HashSet<int> dupLogged = new HashSet<int>();
        volatile List<SessionInfo> lastSessions = new List<SessionInfo>();
        Thread renderTh; volatile bool renderStop; volatile string renderError; volatile bool renderFatal;
        volatile Plan plan;
        volatile float latencyMs = -1;
        volatile bool hwVolume;
        int lastLead; // anticipo raggiunto (frame): si riparte da lì quando l'uscita si riapre
        volatile bool volFromDac; // alla prima sincronizzazione vince il volume dell'uscita vera (altrimenti quello di CABLE)
        long underruns;
        readonly List<string> pinned = new List<string>();
        readonly Dictionary<string, int> pinTicks = new Dictionary<string, int>();
        readonly Dictionary<string, string> skipped = new Dictionary<string, string>();
        readonly Dictionary<string, DateTime> micUntil = new Dictionary<string, DateTime>();
        bool shut;
        int restartWait;

        // filtri pronti alla frequenza dell'uscita (si sostituiscono in blocco: il thread di uscita li legge senza lock)
        class Plan
        {
            public int Rate;
            public FilterSet Base;
            public Dictionary<string, FilterSet> Corr = new Dictionary<string, FilterSet>();
        }

        // Il motore nuovo ora è in Rust (dentro MinimalEQ): l'uscita predefinita rimasta su CABLE la
        // rimette lui all'avvio. Qui non si tocca, altrimenti un riavvio dell'helper la toglierebbe
        // mentre il motore Rust suona. (Dopo una chiusura brusca di MinimalEQ la rimette Finish.)
        public ExclEngine() { }

        // {"on":true,"exclusive":true,"base":{"gain":-3,"filters":[[f,g,q]...]},"channels":[...]}
        public void Configure(string json)
        {
            var cfg = new JavaScriptSerializer().Deserialize<Dictionary<string, object>>(json);
            bool newOn = cfg.ContainsKey("on") && cfg["on"] is bool && (bool)cfg["on"];
            var list = new List<Channel>();
            if (cfg.ContainsKey("channels") && cfg["channels"] is System.Collections.ArrayList)
                foreach (var item in (System.Collections.ArrayList)cfg["channels"])
                {
                    var d = item as Dictionary<string, object>;
                    if (d == null) continue;
                    var ch = new Channel
                    {
                        Name = Convert.ToString(d["name"]),
                        Apps = new HashSet<string>(((System.Collections.ArrayList)d["apps"]).Cast<object>().Select(x => Convert.ToString(x).ToLowerInvariant())),
                        Raw = Filters(d["filters"]),
                        GainDb = Convert.ToDouble(d["gain"]),
                    };
                    list.Add(ch);
                }
            var b = cfg.ContainsKey("base") ? cfg["base"] as Dictionary<string, object> : null;
            lock (gate)
            {
                on = newOn;
                channels = list;
                baseRaw = b != null ? Filters(b["filters"]) : new List<double[]>();
                baseGain = b != null ? Convert.ToDouble(b["gain"]) : 0;
                if (format != null) BuildPlan(format.Rate);
                foreach (var c in apps.Values) c.Channel = list.FirstOrDefault(x => x.Apps.Contains(c.Exe));
            }
        }

        static List<double[]> Filters(object v)
        {
            var l = new List<double[]>();
            var arr = v as System.Collections.ArrayList;
            if (arr != null) foreach (System.Collections.ArrayList f in arr) l.Add(new[] { Convert.ToDouble(f[0]), Convert.ToDouble(f[1]), Convert.ToDouble(f[2]) });
            return l;
        }

        void BuildPlan(int rate)
        {
            var p = new Plan { Rate = rate, Base = new FilterSet(baseRaw, baseGain, rate) };
            foreach (var c in channels) p.Corr[c.Name] = new FilterSet(c.Raw, c.GainDb, rate);
            plan = p;
        }

        public bool Active { get { lock (gate) return on; } }

        // ---------- uscita predefinita di Windows ----------

        static string[] Defaults(IMMDeviceEnumerator e)
        {
            var r = new string[3];
            for (int role = 0; role < 3; role++) { IMMDevice d; if (e.GetDefaultAudioEndpoint(0, role, out d) == 0) { d.GetId(out r[role]); Marshal.ReleaseComObject(d); } }
            return r;
        }

        // SOLO USCITE: gli id degli ingressi ({0.0.1.…}) non arrivano mai qui
        static void SetDefault(string id, int role)
        {
            if (id == null || !id.StartsWith("{0.0.0.", StringComparison.Ordinal)) return;
            IPolicyConfig pc = null;
            try { pc = (IPolicyConfig)new PolicyConfigClient(); pc.SetDefaultEndpoint(id, role); }
            catch { }
            finally { if (pc != null) Marshal.ReleaseComObject(pc); }
        }

        void SaveState()
        {
            try
            {
                Directory.CreateDirectory(Path.GetDirectoryName(StateFile));
                File.WriteAllLines(StateFile, new[] { savedDefaults[0] ?? "", savedDefaults[1] ?? "", savedDefaults[2] ?? "", cableId ?? "" });
                LogonRestore.Set(true, true);
            }
            catch { }
        }

        // Rimette le uscite predefinite di prima (anche dopo una chiusura brusca: il file è rimasto).
        // Un ruolo si rimette solo se adesso è ancora su CABLE: se nel frattempo l'hai cambiato tu, resta.
        public static void RestoreDefaults()
        {
            try
            {
                if (!File.Exists(StateFile)) return;
                var l = File.ReadAllLines(StateFile);
                if (l.Length >= 4)
                {
                    var e = (IMMDeviceEnumerator)new MMDeviceEnumeratorCom();
                    try
                    {
                        var now = Defaults(e);
                        for (int role = 0; role < 3; role++)
                        {
                            if (l[role].Length == 0 || now[role] != l[3]) continue;
                            IMMDevice d; int st = 0;
                            if (e.GetDevice(l[role], out d) == 0) { d.GetState(out st); Marshal.ReleaseComObject(d); }
                            if (st == 1) SetDefault(l[role], role);
                        }
                    }
                    finally { Marshal.ReleaseComObject(e); }
                }
                File.Delete(StateFile);
            }
            catch { }
            LogonRestore.Set(true, false);
        }

        // ---------- avvio e arresto ----------

        void StartPipeline(IMMDevice dev, string id)
        {
            string why;
            var f = OutFormat.Pick(dev, out why);
            if (f == null) { Failed = why; return; }
            format = f; outId = id; outName = ChannelEngine.FriendlyName(dev) ?? id;
            lock (gate) BuildPlan(f.Rate);
            all = new LoopCap(ownPid, true, "tutto", f.Rate);
            all.Start();
            renderStop = false; renderError = null; renderFatal = false; latencyMs = -1;
            renderTh = new Thread(Render) { IsBackground = true, Priority = ThreadPriority.Highest, Name = "uscita esclusiva" };
            renderTh.SetApartmentState(ApartmentState.MTA);
            renderTh.Start();
        }

        void StopPipeline()
        {
            renderStop = true;
            if (renderTh != null) { renderTh.Join(1500); renderTh = null; }
            lock (gate) { foreach (var c in apps.Values) c.Stop(); apps.Clear(); }
            if (all != null) { all.Stop(); all = null; }
            format = null; latencyMs = -1;
        }

        void StopAll()
        {
            StopPipeline();
            if (savedDefaults != null)
            {
                RestoreDefaults();
                savedDefaults = null;
            }
            outId = null;
        }

        // si torna al motore di oggi: niente di questo motore resta acceso
        public void Reset() { lock (tickLock) { StopAll(); Failed = null; } }

        public void Shutdown()
        {
            lock (gate) on = false;
            lock (tickLock) { if (shut) return; shut = true; StopAll(); }
        }

        // ---------- ogni secondo ----------

        public string Tick()
        {
            lock (tickLock)
            {
                if (shut) return "{\"on\":false}";
                try { return TickCore(); }
                catch (Exception ex) { en = null; return Status("audio di Windows non disponibile: " + ex.Message); }
                finally { EngineLog.Flush(); }
            }
        }

        string TickCore()
        {
            bool active; List<Channel> chans;
            lock (gate) { active = on; chans = channels; }
            error = null;
            if (!active || Failed != null) { StopAll(); return Status(null); }
            if (en == null) en = (IMMDeviceEnumerator)new MMDeviceEnumeratorCom();

            // uscite attive
            var outs = new List<string>();
            IMMDeviceCollection devs;
            if (en.EnumAudioEndpoints(0, 1, out devs) == 0)
            {
                int n; devs.GetCount(out n);
                for (int i = 0; i < n; i++)
                {
                    IMMDevice d; if (devs.Item(i, out d) != 0) continue;
                    string id; d.GetId(out id); outs.Add(id);
                    if (!names.ContainsKey(id)) names[id] = ChannelEngine.FriendlyName(d) ?? id;
                    Marshal.ReleaseComObject(d);
                }
                Marshal.ReleaseComObject(devs);
            }
            cableId = outs.FirstOrDefault(id => names[id].StartsWith("CABLE Input", StringComparison.OrdinalIgnoreCase));
            if (cableId == null) { StopAll(); return Status("serve VB-CABLE (Impostazioni → Configurazione audio)"); }
            Func<string, bool> real = id => id != null && outs.Contains(id) && !IsCable(names[id]);

            var def = Defaults(en);
            if (savedDefaults == null)
            {
                // si parte: l'uscita vera è quella predefinita adesso (o quella di prima, se era già su CABLE)
                savedDefaults = new string[3];
                string prev = null;
                // stavi ascoltando direttamente l'uscita vera: il volume da tenere è il suo, non quello (vecchio) di CABLE
                volFromDac = def[0] != cableId;
                try { if (File.Exists(StateFile)) { var l = File.ReadAllLines(StateFile); if (l.Length >= 3) savedDefaults = l.Take(3).Select(x => x.Length > 0 ? x : null).ToArray(); } } catch { }
                for (int role = 0; role < 3; role++) if (real(def[role])) savedDefaults[role] = def[role];
                prev = real(savedDefaults[0]) ? savedDefaults[0] : outs.FirstOrDefault(real);
                if (prev == null) { savedDefaults = null; return Status("nessuna uscita audio a cui mandare il suono"); }
                savedDefaults[0] = prev;
                if (savedDefaults[1] == null) savedDefaults[1] = prev;
                manageComm = savedDefaults[2] == null || savedDefaults[2] == savedDefaults[0];
                if (savedDefaults[2] == null) savedDefaults[2] = prev;
                SaveState();
                outId = prev;
            }
            else if (def[0] != cableId && real(def[0]) && def[0] != outId)
            {
                // hai scelto un'altra uscita dal menu del volume di Windows: diventa l'uscita vera
                outId = def[0]; savedDefaults[0] = savedDefaults[1] = def[0];
                if (manageComm) savedDefaults[2] = def[0];
                SaveState();
                StopPipeline();
            }
            else if (outId != savedDefaults[0] && real(savedDefaults[0]))
            {
                // l'uscita scelta è tornata (DAC ricollegato, cuffie Bluetooth riconnesse): si torna lì,
                // come fa Windows. Il ripiego era solo temporaneo: la scelta resta savedDefaults[0].
                StopPipeline();
                outId = savedDefaults[0];
                EngineLog.Add("uscita scelta di nuovo disponibile: " + names[outId]);
            }
            else if (!real(outId))
            {
                // uscita staccata: si passa alla prima disponibile, finché quella scelta non torna
                StopPipeline();
                outId = outs.FirstOrDefault(real);
                if (outId == null) return Status("nessuna uscita audio a cui mandare il suono");
                EngineLog.Add("uscita scelta scollegata: ripiego su " + names[outId]);
            }
            // tutte le app sull'uscita predefinita = CABLE
            if (def[0] != cableId) SetDefault(cableId, 0);
            if (def[1] != cableId) SetDefault(cableId, 1);
            if (manageComm && def[2] != cableId) SetDefault(cableId, 2);

            // uscita esclusiva
            if (renderTh != null && !renderTh.IsAlive)
            {
                if (renderFatal) { Failed = renderError; StopAll(); return Status(null); }
                error = renderError;
                StopPipeline();
                restartWait = 1;
            }
            if (renderTh == null)
            {
                if (restartWait > 0) { restartWait--; return Status(error); }
                IMMDevice dev;
                if (en.GetDevice(outId, out dev) != 0) return Status("uscita non trovata");
                try { StartPipeline(dev, outId); } finally { Marshal.ReleaseComObject(dev); }
                EngineLog.Add(Failed != null ? "motore non avviato: " + Failed : "uscita avviata: " + outName + " (" + format + ")");
                if (Failed != null) { StopAll(); return Status(null); }
            }

            // sessioni: chi suona dove, chi usa il microfono (ingressi solo letti)
            var sessions = Sessions(0);
            lastSessions = sessions;
            var until = DateTime.UtcNow.AddSeconds(15);
            foreach (var m in Sessions(1)) if (m.State == 1) micUntil[m.Exe] = until;

            // app che suonano direttamente sull'uscita vera: in esclusiva restano mute e disturbano TUTTO
            // (solo dopo 3 secondi di fila: appena cambiata l'uscita le app ci mettono un attimo a spostarsi)
            var onOut = new HashSet<string>(sessions.Where(s => s.Device == outId && s.State == 1).Select(s => s.Exe));
            foreach (var exe in pinTicks.Keys.ToList()) if (!onOut.Contains(exe)) pinTicks.Remove(exe);
            foreach (var exe in onOut) { int n; pinTicks.TryGetValue(exe, out n); pinTicks[exe] = n + 1; }
            pinned.Clear();
            pinned.AddRange(pinTicks.Where(kv => kv.Value >= 3).Select(kv => kv.Key).OrderBy(x => x));

            // una cattura per ogni processo di un'app con un profilo, anche se ora non cambia niente
            // (profilo spento o uguale al predefinito): così, quando si riaccende, la cattura è già
            // allineata e non deve riagganciarsi (un aggancio sbagliato = suono doppio o distorto)
            skipped.Clear();
            var p = plan;
            var want = new Dictionary<int, SessionInfo>();
            foreach (var s in sessions)
            {
                if (s.State == 2) continue;
                var ch = chans.FirstOrDefault(c => c.Apps.Contains(s.Exe));
                if (ch == null) continue;
                DateTime t;
                if (ChannelEngine.CallApps.Contains(s.Exe)) { skipped[s.Exe] = "call"; continue; }
                if (micUntil.TryGetValue(s.Exe, out t) && t > DateTime.UtcNow) { skipped[s.Exe] = "mic"; continue; }
                if (p == null || !p.Corr.ContainsKey(ch.Name)) continue;
                want[s.Pid] = s;
            }
            // La cattura di un processo include anche i suoi figli: se padre e figlio hanno entrambi una
            // sessione (es. una vecchia rimasta al processo principale di Edge o Spotify), l'audio del
            // figlio verrebbe tolto e corretto due volte (suono alterato, allineamento in apparenza buono).
            // Si tiene solo il più in alto.
            if (want.Count > 1)
            {
                var parents = ProcTree.Parents();
                foreach (var pid in want.Keys.ToList())
                {
                    int up = pid;
                    for (int depth = 0; depth < 32 && parents.TryGetValue(up, out up) && up > 4; depth++)
                        if (want.ContainsKey(up))
                        {
                            if (!apps.ContainsKey(pid) && dupLogged.Add(pid)) EngineLog.Add(want[pid].Exe + ": processo " + pid + " già incluso nella cattura del processo " + up + ", non si cattura due volte");
                            want.Remove(pid);
                            break;
                        }
                }
            }
            lock (gate)
            {
                foreach (var kv in want)
                {
                    LoopCap c;
                    if (apps.TryGetValue(kv.Key, out c) && (c.Alive || c.Error != null)) continue;
                    var master = all;
                    c = new LoopCap(kv.Key, false, kv.Value.Exe, format.Rate) { IndexOf = master.IndexOfQpc, Channel = chans.FirstOrDefault(x => x.Apps.Contains(kv.Value.Exe)) };
                    apps[kv.Key] = c;
                    c.Start();
                    EngineLog.Add(kv.Value.Exe + ": cattura avviata (processo " + kv.Key + ")");
                }
                foreach (var pid in apps.Keys.ToList())
                    if (!want.ContainsKey(pid)) { EngineLog.Add(apps[pid].Exe + ": cattura fermata (processo " + pid + ")"); apps[pid].Stop(); apps.Remove(pid); }
                foreach (var c in apps.Values) if (c.Error != null) error = c.Exe + ": " + c.Error;
            }
            CheckAlign();
            if (all != null && all.Error != null) error = "cattura dell'audio: " + all.Error;
            return Status(error ?? renderError);
        }

        static bool IsCable(string name) { return name.IndexOf("VB-Audio Virtual Cable", StringComparison.OrdinalIgnoreCase) >= 0 || name.StartsWith("CABLE ", StringComparison.OrdinalIgnoreCase); }

        // flow 0 = uscite; flow 1 = ingressi, letti SOLO per sapere chi usa il microfono (mai modificati)
        List<SessionInfo> Sessions(int flow)
        {
            var list = new List<SessionInfo>();
            IMMDeviceCollection devs;
            if (en.EnumAudioEndpoints(flow, 1, out devs) != 0) return list;
            int n; devs.GetCount(out n);
            for (int i = 0; i < n; i++)
            {
                IMMDevice dev; if (devs.Item(i, out dev) != 0) continue;
                try
                {
                    string id; dev.GetId(out id);
                    var iid = typeof(IAudioSessionManager2).GUID; object o;
                    if (dev.Activate(ref iid, 0x17, IntPtr.Zero, out o) != 0) continue;
                    var mgr = (IAudioSessionManager2)o;
                    IAudioSessionEnumerator se;
                    if (mgr.GetSessionEnumerator(out se) == 0)
                    {
                        int sc; se.GetCount(out sc);
                        for (int k = 0; k < sc; k++)
                        {
                            IAudioSessionControl2 s; if (se.GetSession(k, out s) != 0) continue;
                            int pid, st;
                            if (s.GetProcessId(out pid) == 0 && pid != 0 && pid != ownPid && s.GetState(out st) == 0)
                            {
                                string exe = Program.ExeOf(pid);
                                if (exe != null) list.Add(new SessionInfo { Pid = pid, Exe = exe, Device = id, State = st });
                            }
                            Marshal.ReleaseComObject(s);
                        }
                        Marshal.ReleaseComObject(se);
                    }
                    Marshal.ReleaseComObject(mgr);
                }
                finally { Marshal.ReleaseComObject(dev); }
            }
            Marshal.ReleaseComObject(devs);
            return list;
        }

        // Controllo: l'app sottratta da TUTTO deve sparire. Si prova a spostarla di ±1 pacchetto (10 ms):
        // se così resta molto meno (4 volte) per due controlli di fila, l'allineamento era sbagliato.
        void CheckAlign()
        {
            var master = all; if (master == null) return;
            List<LoopCap> list; lock (gate) list = apps.Values.ToList();
            if (list.Count == 0) return;
            int rate = master.Rate, N = rate / 5, pk = rate / 100;
            long end = master.Head - rate / 10; if (end < N) return;
            var A = new float[N * 2]; master.Read(end - N, A, N);
            var X = new float[N * 2];
            foreach (var c in list)
            {
                if (c.Head < 0) continue;
                long keep = c.Offset, bestOff = keep; double keepRes = 0, bestRes = double.MaxValue, secondRes = double.MaxValue, energy = 0;
                foreach (var off in new[] { keep, keep - pk, keep + pk, keep - 2 * pk, keep + 2 * pk, keep - 3 * pk, keep + 3 * pk })
                {
                    c.Read(end - N, X, N, off);
                    double res = 0, e = 0; for (int i = 0; i < N * 2; i++) { double d = A[i] - X[i]; res += d * d; e += X[i] * X[i]; }
                    if (off == keep) { keepRes = res; energy = e; }
                    if (res < bestRes) { secondRes = bestRes; bestRes = res; bestOff = off; }
                    else if (res < secondRes) secondRes = res;
                }
                if (energy < 1e-3) continue; // app in silenzio: niente da confrontare
                // L'app si trova davvero nel tutto solo se uno spostamento spicca sugli altri (allineata
                // toglie la sua energia, gli altri la aggiungono). Se nessuno spicca l'app non è (più) nel
                // tutto o non coincide: sottrarla aggiungerebbe solo rumore. Si resta senza EQ e si riprova,
                // senza saltare avanti e indietro tra "allineata" e "sfasata" ogni secondo.
                // (con musica molto regolare anche gli spostamenti vicini si somigliano: se però il migliore
                // la toglie quasi tutta, oltre 30 dB, l'app c'è di sicuro)
                bool found = secondRes - bestRes > energy * 0.5 || bestRes < energy * 0.001;
                if (!found)
                {
                    if (c.Trusted) { c.Trusted = false; c.PendingOff = long.MinValue; }
                    c.LastCancel = 10 * Math.Log10(energy / Math.Max(keepRes, 1e-12));
                    if (Environment.TickCount - c.LostTick > 10000)
                    {
                        c.LostTick = Environment.TickCount;
                        // dove suona davvero l'app (stato 1 = attiva): se non è su CABLE non è nel tutto
                        var where = lastSessions.Where(s => s.Exe == c.Exe && s.State != 2)
                            .Select(s => "processo " + s.Pid + (s.State == 1 ? " attivo" : " fermo") + " su " + (s.Device != null && names.ContainsKey(s.Device) ? names[s.Device] : "?"))
                            .Distinct().ToList();
                        EngineLog.Add(c.Exe + ": il suo audio non si ritrova nel tutto (annullamento " + Math.Round(c.LastCancel) + " dB): senza EQ finché non torna · " + string.Join(", ", where));
                    }
                    continue;
                }
                c.LastCancel = 10 * Math.Log10(energy / Math.Max(keepRes, 1e-12));
                // Il resto contiene anche l'altro audio del PC (es. YouTube), che non cambia con lo
                // spostamento: conta solo quanto scende. Disallineata di un pacchetto, l'app aggiunge
                // circa 2× la sua energia al resto; allineata, quasi niente.
                bool better = bestOff != keep && keepRes - bestRes > energy * 0.5;
                if (!c.Trusted)
                {
                    // appena agganciata: si prende subito lo spostamento migliore e da qui si corregge
                    if (better) { lock (c) c.Offset = bestOff; c.LastCancel = 10 * Math.Log10(energy / Math.Max(bestRes, 1e-12)); }
                    EngineLog.Add(c.Exe + ": allineata" + (better ? " (spostata di " + ((bestOff - keep) * 1000 / rate) + " ms)" : "") + ", annullamento " + Math.Round(c.LastCancel) + " dB");
                    c.PendingOff = long.MinValue;
                    c.Trusted = true;
                }
                else if (better)
                {
                    // sembra sfasata: da subito non si corregge più (suona com'è, senza il suo EQ) invece di
                    // sottrarre sfasato; al prossimo controllo si prende lo spostamento giusto
                    c.Trusted = false; c.PendingOff = long.MinValue;
                    EngineLog.Add(c.Exe + ": sfasata di " + ((bestOff - keep) * 1000 / rate) + " ms (annullamento " + Math.Round(c.LastCancel) + " dB): senza EQ finché non si riallinea");
                }
                else
                {
                    c.PendingOff = long.MinValue;
                    // allineata a pacchetti interi ma l'app non sparisce del tutto: resto udibile (fruscio).
                    // Succede quando l'app è spostata di una frazione di pacchetto: si cerca campione per campione.
                    // (se non trova niente si riprova dopo 5 s: con altro audio insieme resta "scarso" di suo)
                    bool fixedFine = false;
                    if (c.LastCancel < 40 && Environment.TickCount - c.FineTick > 5000)
                    {
                        fixedFine = FineAlign(c, A, end, N, pk, keep, keepRes, energy, rate);
                        if (!fixedFine) c.FineTick = Environment.TickCount;
                    }
                    if (c.LastCancel < 40 && !fixedFine
                        && Environment.TickCount - c.LowCancelTick > 10000)
                    {
                        // può essere anche altro audio del PC insieme (non cambia con lo spostamento): solo registro
                        c.LowCancelTick = Environment.TickCount;
                        EngineLog.Add(c.Exe + ": annullamento scarso " + Math.Round(c.LastCancel) + " dB (resta un po' dell'originale)");
                    }
                }
            }
        }

        // Ricerca fine: spostamenti di singoli campioni entro ±1 pacchetto dallo spostamento in uso. Il
        // resto |A - X(d)|² = |A|² - 2·Σ A·X(d) + |X(d)|²: si cerca il d con il resto più basso. Si
        // adotta solo se toglie davvero l'app (stesso criterio dei pacchetti interi: almeno metà della sua
        // energia), così l'altro audio del PC non inganna. ~20 ms di calcolo, e solo quando serve.
        bool FineAlign(LoopCap c, float[] A, long end, int N, int pk, long keep, double keepRes, double energy, int rate)
        {
            int M = N + 2 * pk;
            var Y = new float[M * 2];
            c.Read(end - N - pk, Y, M, keep); // Y[g] = app a spostamento keep, da pk campioni prima
            long bestD = 0; double bestRes = keepRes;
            for (int d = -pk; d <= pk; d++)
            {
                if (d == 0) continue;
                int g0 = (pk - d) * 2; // spostamento keep + d: A[f] contro Y[f + pk - d]
                double res = 0;
                for (int i = 0; i < N * 2; i++) { double v = A[i] - Y[g0 + i]; res += v * v; if (res >= bestRes) break; }
                if (res < bestRes) { bestRes = res; bestD = d; }
            }
            if (bestD == 0 || keepRes - bestRes <= energy * 0.5) return false;
            lock (c) c.Offset = keep + bestD;
            c.LastCancel = 10 * Math.Log10(energy / Math.Max(bestRes, 1e-12));
            EngineLog.Add(c.Exe + ": sfasata di " + bestD + " campioni (" + (bestD * 1000.0 / rate).ToString("0.0", CultureInfo.InvariantCulture) + " ms), corretta: annullamento " + Math.Round(c.LastCancel) + " dB");
            return true;
        }

        // ---------- uscita vera in esclusiva ----------

        // Volume hardware: CABLE (che regoli con i tasti e il menu del volume) e l'uscita vera restano
        // allineati nei due sensi; il suono esce a piena scala e lo abbassa il DAC, senza perdere bit.
        // Alla prima chiamata vince l'uscita vera: il volume resta quello che avevi prima di accendere.
        // Restituisce il guadagno software: 1, oppure 0 se è muto (anche per le uscite senza muto hardware).
        static float SyncVolume(IAudioEndpointVolume cab, IAudioEndpointVolume dac, ref float[] last, bool dacFirst)
        {
            float cv, dv; bool cm, dm;
            if (cab.GetMasterVolumeLevelScalar(out cv) != 0 || dac.GetMasterVolumeLevelScalar(out dv) != 0) return 1;
            if (cab.GetMute(out cm) != 0) cm = false;
            if (dac.GetMute(out dm) != 0) dm = false;
            // chi è cambiato dall'ultima volta vince; la prima volta vince l'uscita vera solo se è quella
            // che stavi già sentendo (dacFirst), altrimenti CABLE: il volume non salta mai all'accensione
            bool lm = last != null && last[1] > 0.5f;
            bool volFromDac = last == null ? dacFirst : Math.Abs(dv - last[0]) > 0.001f && Math.Abs(cv - last[0]) <= 0.001f;
            bool muteFromDac = last == null ? dacFirst : dm != lm && cm == lm;
            if (Math.Abs(cv - dv) > 0.001f)
            {
                if (volFromDac) { EngineLog.Add("volume: CABLE " + Math.Round(cv * 100) + "% -> " + Math.Round(dv * 100) + "% (dall'uscita)"); cab.SetMasterVolumeLevelScalar(dv, IntPtr.Zero); cv = dv; }
                else { EngineLog.Add("volume: uscita " + Math.Round(dv * 100) + "% -> " + Math.Round(cv * 100) + "% (da Windows)"); dac.SetMasterVolumeLevelScalar(cv, IntPtr.Zero); dv = cv; }
            }
            if (cm != dm)
            {
                if (muteFromDac) { cab.SetMute(dm, IntPtr.Zero); cm = dm; }
                else { dac.SetMute(cm, IntPtr.Zero); dm = cm; }
            }
            last = new[] { cv, cm ? 1f : 0f };
            return cm ? 0 : 1;
        }

        void Render()
        {
            Mmcss.Join("Pro Audio");
            IAudioClient cl = null; IAudioRenderClient rc = null; IAudioEndpointVolume vol = null, dvol = null;
            IntPtr fmtPtr = IntPtr.Zero;
            var ev = new AutoResetEvent(false);
            var f = format; var master = all; string id = outId, cable = cableId;
            try
            {
                var e = (IMMDeviceEnumerator)new MMDeviceEnumeratorCom();
                IMMDevice dev; if (e.GetDevice(id, out dev) != 0) throw new Exception("uscita non trovata");
                IMMDevice cdev;
                if (cable != null && e.GetDevice(cable, out cdev) == 0)
                {
                    var viid = typeof(IAudioEndpointVolume).GUID; object vo;
                    if (cdev.Activate(ref viid, 0x17, IntPtr.Zero, out vo) == 0) vol = (IAudioEndpointVolume)vo;
                    Marshal.ReleaseComObject(cdev);
                }
                {
                    // volume dell'uscita vera: se è hardware (lo regola il DAC stesso) vale anche in esclusiva
                    var viid = typeof(IAudioEndpointVolume).GUID; object vo; uint hw;
                    if (dev.Activate(ref viid, 0x17, IntPtr.Zero, out vo) == 0)
                    {
                        var dv = (IAudioEndpointVolume)vo;
                        if (dv.QueryHardwareSupport(out hw) == 0 && (hw & 1) != 0) dvol = dv; else Marshal.ReleaseComObject(dv);
                    }
                }
                hwVolume = dvol != null;
                var iid = typeof(IAudioClient).GUID;
                Func<IAudioClient> activate = () => { object a; if (dev.Activate(ref iid, 0x17, IntPtr.Zero, out a) != 0) throw new Exception("uscita non disponibile"); return (IAudioClient)a; };
                cl = activate();
                long defP, minP; cl.GetDevicePeriod(out defP, out minP);
                // 10 ms: con 5 ms un gioco che carica CPU e GPU fa arrivare il thread in ritardo e il
                // DAC suona un blocco vecchio (crepitio "elettrico"). 10 ms = margine doppio, +5 ms di ritardo.
                long period = Math.Max(minP, 100000);
                fmtPtr = f.Alloc();
                int hr = cl.Initialize(1, 0x00040000, period, period, fmtPtr, IntPtr.Zero);
                if (hr == unchecked((int)0x88890019)) // dimensione non allineata: si ricalcola e si riapre
                {
                    int fr; cl.GetBufferSize(out fr); period = (long)(10000000.0 * fr / f.Rate + 0.5);
                    Marshal.ReleaseComObject(cl); cl = activate();
                    hr = cl.Initialize(1, 0x00040000, period, period, fmtPtr, IntPtr.Zero);
                }
                // appena cambiata l'uscita predefinita le app ci mettono qualche secondo a lasciare l'uscita vera
                var wait = Stopwatch.StartNew();
                while (hr == unchecked((int)0x8889000A) && wait.ElapsedMilliseconds < 15000 && !renderStop)
                {
                    Thread.Sleep(500);
                    Marshal.ReleaseComObject(cl); cl = activate();
                    hr = cl.Initialize(1, 0x00040000, period, period, fmtPtr, IntPtr.Zero);
                }
                if (renderStop) return;
                if (hr == unchecked((int)0x8889000A)) { renderFatal = true; throw new Exception("l'uscita è occupata da un altro programma in modalità esclusiva"); }
                if (hr == unchecked((int)0x8889000E)) { renderFatal = true; throw new Exception("modalità esclusiva disattivata per questa uscita"); }
                if (hr != 0) { renderFatal = true; throw new Exception("modalità esclusiva non disponibile (0x" + hr.ToString("X8") + ")"); }
                cl.SetEventHandle(ev.SafeWaitHandle.DangerousGetHandle());
                int frames; cl.GetBufferSize(out frames);
                long devLat; cl.GetStreamLatency(out devLat);
                var riid = typeof(IAudioRenderClient).GUID; object so;
                if (cl.GetService(ref riid, out so) != 0) throw new Exception("uscita non disponibile");
                rc = (IAudioRenderClient)so;

                int rate = f.Rate, chs = f.Channels, bytesPer = f.Container / 8;
                var bytes = new byte[frames * f.BlockAlign];
                var outF = f.Float ? new float[frames * chs] : null;
                int cap = frames + 16;
                var mix = new float[cap * 2]; var x = new float[cap * 2];  // sorgente appena mescolata
                var chMix = new float[cap * 2]; var specEq = new Eq(); string specCh = null; // spettro di un solo profilo
                var fifo = new float[cap * 4]; int fifoLen = 0;            // sorgente pronta, non ancora suonata
                var outb = new float[frames * 2];                           // blocco che va all'uscita
                // Deriva tra gli orologi (CABLE/TUTTO e uscita vera): invece di saltare o ripetere un campione
                // (a scatti = suono granuloso, "robotico") si ricampiona di continuo con un rapporto vicinissimo
                // a 1 (al massimo ±0,2%), regolato in modo morbido su quanto si è avanti rispetto a TUTTO.
                // Anticipo su TUTTO (= ritardo aggiunto): TUTTO arriva a pacchetti da 10 ms con pochi ms di
                // variazione, ma ogni tanto Windows lo consegna più tardi: si parte da 15 ms. Se arriva tardi
                // (scatto) si allarga di 5 ms, fino a 30; dopo 2 minuti senza scatti si stringe di 1 ms.
                int LeadMin = rate * 15 / 1000, LeadMax = rate * 30 / 1000, Max = rate * 90 / 1000;
                int Lead = Math.Max(LeadMin, Math.Min(LeadMax, lastLead > 0 ? lastLead : LeadMin));
                int calmSince = Environment.TickCount;
                long src = -1; double frac = 0, avg = Lead; int sinceVol = 1000;
                float gain = 1;
                float lastL = 0, lastR = 0; bool fadeIn = false; // scatto: si sfuma invece di tagliare
                float[] volSync = null; // ultimi valori allineati: volume, muto (1/0)
                IntPtr d0; if (rc.GetBuffer(frames, out d0) == 0) rc.ReleaseBuffer(frames, 2); // primo buffer muto
                cl.Start();
                // ritardi del thread di uscita: un risveglio arrivato oltre 1,5 blocchi dopo il precedente
                // vuol dire che il DAC ha suonato un blocco non pronto (crepitio). Si scrive al massimo 1 riga/s.
                var wakeClock = System.Diagnostics.Stopwatch.StartNew();
                double blockMs = frames * 1000.0 / f.Rate, lastWake = -1, worstLate = 0; int lateCount = 0, lateLogged = 0;
                while (!renderStop)
                {
                    if (!ev.WaitOne(200)) throw new Exception("l'uscita non risponde");
                    double nowMs = wakeClock.Elapsed.TotalMilliseconds;
                    if (lastWake >= 0 && nowMs - lastWake > blockMs * 1.5) { lateCount++; worstLate = Math.Max(worstLate, nowMs - lastWake); }
                    lastWake = nowMs;
                    if (lateCount > 0 && Environment.TickCount - lateLogged > 1000)
                    {
                        EngineLog.Add("uscita in ritardo: " + lateCount + " volte, la peggiore " + Math.Round(worstLate) + " ms (blocco da " + Math.Round(blockMs) + " ms)");
                        lateCount = 0; worstLate = 0; lateLogged = Environment.TickCount;
                    }
                    // volume e muto di Windows (ora regolano CABLE): ogni ~50 ms
                    if (vol != null && ++sinceVol >= 10)
                    {
                        sinceVol = 0;
                        if (dvol != null) { gain = SyncVolume(vol, dvol, ref volSync, volFromDac); volFromDac = false; }
                        else
                        {
                            float db; bool m;
                            float g = 1;
                            if (vol.GetMasterVolumeLevel(out db) == 0) g = (float)Math.Pow(10, db / 20);
                            if (vol.GetMute(out m) == 0 && m) g = 0;
                            gain = g;
                        }
                    }
                    var p = plan;
                    long head = master.Head;
                    bool silent = head < 0 || p == null;
                    double ratio = 1;
                    if (!silent)
                    {
                        if (src < 0) { src = head - Lead; fifoLen = 0; frac = 0; avg = Lead; }
                        double ahead = head - src + fifoLen - frac;
                        if (ahead < frames || ahead > Max)
                        {
                            if (ahead < frames) { Interlocked.Increment(ref underruns); Lead = Math.Min(LeadMax, Lead + rate * 5 / 1000); lastLead = Lead; EngineLog.Add("scatto: l'audio catturato è arrivato tardi, anticipo ora " + (Lead * 1000 / rate) + " ms"); }
                            else EngineLog.Add("riallineo l'uscita: troppo avanti (" + Math.Round(ahead * 1000.0 / rate) + " ms)");
                            calmSince = Environment.TickCount;
                            src = head - Lead; fifoLen = 0; frac = 0; avg = Lead; silent = true;
                        }
                        else
                        {
                            avg += (ahead - avg) * 0.005;
                            if (Lead > LeadMin && Environment.TickCount - calmSince > 120000) { Lead -= rate / 1000; lastLead = Lead; calmSince = Environment.TickCount; }
                            // 1 ms di troppo (48 campioni) = +0,01%: si recupera in ~10 s senza che si senta
                            ratio = 1 + Math.Max(-0.002, Math.Min(0.002, (avg - Lead) * 2e-6 * 48000 / rate));
                        }
                    }
                    if (silent)
                    {
                        // dall'ultimo campione suonato a zero, senza salto (un taglio netto = graffio)
                        for (int i = 0; i < frames; i++) { float k = 1 - (i + 1f) / frames; outb[i * 2] = lastL * k; outb[i * 2 + 1] = lastR * k; }
                        fadeIn = true;
                    }
                    else
                    {
                        // quanta sorgente serve per questo blocco (interpolazione lineare: anche il campione dopo)
                        int need = (int)Math.Floor(frac + (frames - 1) * ratio) + 2;
                        int take = Math.Min(need - fifoLen, cap);
                        if (take > 0)
                        {
                            master.Read(src, mix, take);
                            List<LoopCap> list; lock (gate) list = apps.Values.ToList();
                            var wantCh = SpectrumCapture.Channel;
                            if (wantCh != specCh) { specCh = wantCh; specEq.Reset(); }
                            if (specCh != null) Array.Clear(chMix, 0, take * 2);
                            foreach (var c in list)
                            {
                                FilterSet cf; var ch = c.Channel;
                                if (ch == null || c.Head < 0 || !p.Corr.TryGetValue(ch.Name, out cf)) continue;
                                bool spec = specCh != null && ch.Name == specCh;
                                if (cf.Identity || !c.Trusted)
                                {
                                    c.Corr.Reset(); // togliere e rimettere lo stesso audio: niente da fare
                                    if (spec) { c.Read(src, x, take); for (int i = 0; i < take * 2; i++) chMix[i] += x[i]; }
                                    continue;
                                }
                                c.Read(src, x, take);
                                for (int i = 0; i < take * 2; i++) mix[i] -= x[i];   // via l'originale...
                                c.Corr.Run(cf, x, take);
                                for (int i = 0; i < take * 2; i++) mix[i] += x[i];   // ...dentro la versione col suo EQ
                                if (spec) for (int i = 0; i < take * 2; i++) chMix[i] += x[i];
                            }
                            baseEq.Run(p.Base, mix, take);
                            if (specCh != null)
                            {
                                // le app del profilo come le senti: correzione + profilo di base = il loro profilo
                                specEq.Run(p.Base, chMix, take);
                                var spc = SpectrumCapture.Current;
                                if (spc != null) spc.Feed(chMix, take, rate);
                            }
                            Array.Copy(mix, 0, fifo, fifoLen * 2, take * 2);
                            fifoLen += take; src += take;
                        }
                        for (int i = 0; i < frames; i++)
                        {
                            double pos = frac + i * ratio;
                            int k = (int)pos; float t = (float)(pos - k);
                            if (k + 1 >= fifoLen) { k = fifoLen - 2; t = 1; }
                            outb[i * 2] = fifo[k * 2] + (fifo[k * 2 + 2] - fifo[k * 2]) * t;
                            outb[i * 2 + 1] = fifo[k * 2 + 1] + (fifo[k * 2 + 3] - fifo[k * 2 + 1]) * t;
                        }
                        frac += frames * ratio;
                        int used = Math.Min((int)frac, fifoLen);
                        Array.Copy(fifo, used * 2, fifo, 0, (fifoLen - used) * 2);
                        fifoLen -= used; frac -= used;
                        if (fadeIn) { for (int i = 0; i < frames; i++) { float k = (i + 1f) / frames; outb[i * 2] *= k; outb[i * 2 + 1] *= k; } fadeIn = false; }
                    }
                    lastL = outb[frames * 2 - 2]; lastR = outb[frames * 2 - 1];
                    // un valore non valido (NaN/infinito) in un filtro resterebbe lì per sempre e al DAC
                    // arriverebbe rumore a tutto volume: si azzera la catena e si scrive nel registro
                    if (float.IsNaN(lastL) || float.IsInfinity(lastL) || float.IsNaN(lastR) || float.IsInfinity(lastR))
                    {
                        EngineLog.Add("audio non valido in uscita (NaN): filtri azzerati");
                        baseEq.Reset(); specEq.Reset(); fifoLen = 0; frac = 0; src = -1;
                        List<LoopCap> all2; lock (gate) all2 = apps.Values.ToList();
                        foreach (var c in all2) c.Corr.Reset();
                        Array.Clear(outb, 0, outb.Length); lastL = lastR = 0;
                    }
                    var sp = SpectrumCapture.Current;
                    if (sp != null && specCh == null) sp.Feed(outb, frames, rate);
                    // float -> formato dell'uscita; stereo sui primi due canali (mono: media)
                    for (int fr = 0; fr < frames; fr++)
                    {
                        float l = outb[fr * 2] * gain, r = outb[fr * 2 + 1] * gain;
                        for (int c = 0; c < chs; c++)
                        {
                            float v = chs == 1 ? (l + r) * 0.5f : c == 0 ? l : c == 1 ? r : 0;
                            if (v > 1) v = 1; else if (v < -1) v = -1;
                            int ob = (fr * chs + c) * bytesPer;
                            if (outF != null) outF[fr * chs + c] = v;
                            else if (bytesPer == 2) { short s = (short)(v * 32767); bytes[ob] = (byte)s; bytes[ob + 1] = (byte)(s >> 8); }
                            else if (f.Valid == 24) { int s = (int)(v * 8388607); if (bytesPer == 4) { bytes[ob] = 0; ob++; } bytes[ob] = (byte)s; bytes[ob + 1] = (byte)(s >> 8); bytes[ob + 2] = (byte)(s >> 16); }
                            else { int s = (int)(v * 2147483647.0); bytes[ob] = (byte)s; bytes[ob + 1] = (byte)(s >> 8); bytes[ob + 2] = (byte)(s >> 16); bytes[ob + 3] = (byte)(s >> 24); }
                        }
                    }
                    IntPtr data;
                    hr = rc.GetBuffer(frames, out data);
                    if (hr == unchecked((int)0x88890004)) throw new Exception("uscita scollegata");
                    if (hr != 0) continue;
                    if (outF != null) Marshal.Copy(outF, 0, data, outF.Length); else Marshal.Copy(bytes, 0, data, bytes.Length);
                    rc.ReleaseBuffer(frames, 0);
                    if (!silent) latencyMs = (float)(avg * 1000.0 / rate + frames * 1000.0 / rate + devLat / 10000.0 + 10);
                }
                cl.Stop();
            }
            catch (Exception ex) { renderError = ex.Message; EngineLog.Add("uscita fermata: " + ex.Message + (ex is IndexOutOfRangeException || ex is NullReferenceException || ex is ArgumentException ? " | " + (ex.StackTrace ?? "").Replace(Environment.NewLine, " | ") : "")); }
            finally
            {
                if (rc != null) Marshal.ReleaseComObject(rc);
                if (cl != null) Marshal.ReleaseComObject(cl);
                if (vol != null) Marshal.ReleaseComObject(vol);
                if (dvol != null) Marshal.ReleaseComObject(dvol);
                hwVolume = false;
                if (fmtPtr != IntPtr.Zero) Marshal.FreeHGlobal(fmtPtr);
                ev.Dispose();
            }
        }
        readonly Eq baseEq = new Eq();

        // ---------- stato per MinimalEQ ----------

        string Status(string err)
        {
            var sb = new StringBuilder("{\"mode\":\"exclusive\",\"devices\":[");
            bool first = true;
            foreach (var kv in names)
            {
                if (!first) sb.Append(',');
                first = false;
                sb.Append("{\"id\":").Append(Program.Json(kv.Key)).Append(",\"name\":").Append(Program.Json(kv.Value))
                  .Append(",\"default\":").Append(kv.Key == cableId && savedDefaults != null ? "true" : "false").Append('}');
            }
            bool running = renderTh != null && renderTh.IsAlive;
            sb.Append("],\"running\":").Append(running ? "true" : "false");
            float lat = latencyMs;
            sb.Append(",\"latencyMs\":").Append(running && lat >= 0 ? ((int)Math.Round(lat)).ToString() : "null");
            sb.Append(",\"underruns\":").Append(Interlocked.Read(ref underruns));
            sb.Append(",\"output\":").Append(Program.Json(running ? outName : ""));
            sb.Append(",\"format\":").Append(Program.Json(running && format != null ? format.ToString() : ""));
            sb.Append(",\"hwVolume\":").Append(running && hwVolume ? "true" : "false");
            sb.Append(",\"fallback\":").Append(Failed == null ? "null" : Program.Json(Failed));
            sb.Append(",\"error\":").Append(err == null ? "null" : Program.Json(err));
            sb.Append(",\"pinned\":[").Append(string.Join(",", pinned.Select(Program.Json))).Append(']');
            sb.Append(",\"skipped\":[");
            first = true;
            foreach (var kv in skipped)
            {
                if (!first) sb.Append(',');
                first = false;
                sb.Append("{\"app\":").Append(Program.Json(kv.Key)).Append(",\"why\":").Append(Program.Json(kv.Value)).Append('}');
            }
            sb.Append("],\"apps\":[");
            first = true;
            lock (gate)
            {
                var seen = new HashSet<string>();
                foreach (var c in apps.Values)
                {
                    if (c.Channel == null || !seen.Add(c.Exe)) continue;
                    if (!first) sb.Append(',');
                    first = false;
                    sb.Append("{\"app\":").Append(Program.Json(c.Exe)).Append(",\"channel\":").Append(Program.Json(c.Channel.Name))
                      .Append(",\"level\":-120");
                    if (!double.IsNaN(c.LastCancel)) sb.Append(",\"cancelDb\":").Append(((int)Math.Round(c.LastCancel)).ToString());
                    sb.Append('}');
                }
            }
            return sb.Append("]}").ToString();
        }
    }

    // Sceglie tra il motore nuovo (esclusiva) e quello di oggi; se il nuovo non può funzionare su
    // quest'uscita si torna a quello di oggi, dicendo perché.
    class EngineRouter
    {
        public readonly ChannelEngine Shared = new ChannelEngine();
        public readonly ExclEngine Excl = new ExclEngine();
        readonly object gate = new object();
        string lastJson;
        bool wantExcl, sharedNeedsTick;

        public void Configure(string json)
        {
            var cfg = new JavaScriptSerializer().Deserialize<Dictionary<string, object>>(json);
            bool excl = cfg.ContainsKey("exclusive") && cfg["exclusive"] is bool && (bool)cfg["exclusive"];
            lock (gate)
            {
                if (excl != wantExcl) { Excl.Reset(); sharedNeedsTick = true; }
                wantExcl = excl;
                lastJson = json;
                Excl.Configure(json);
                Shared.Configure(json, !UseExcl);
            }
        }

        bool UseExcl { get { return wantExcl && Excl.Failed == null; } }

        public string Tick()
        {
            bool excl; lock (gate) excl = UseExcl;
            if (excl)
            {
                // il motore di oggi, spento, riporta all'uscita normale le app che aveva spostato
                if (sharedNeedsTick || Shared.HasLeftovers) { Shared.Tick(); sharedNeedsTick = false; }
                string st = Excl.Tick();
                // il nuovo si è appena arreso: da adesso suona quello di oggi
                lock (gate) if (!UseExcl && lastJson != null) Shared.Configure(lastJson, true);
                return st;
            }
            string s = Shared.Tick();
            string why = Excl.Failed;
            return why != null && wantExcl && s.EndsWith("}") ? s.Substring(0, s.Length - 1) + ",\"mode\":\"shared\",\"fallback\":" + Program.Json(why) + "}" : s;
        }

        public void Shutdown() { Excl.Shutdown(); Shared.Shutdown(); }
        public bool HasLeftovers { get { return Shared.HasLeftovers; } }
    }
}
