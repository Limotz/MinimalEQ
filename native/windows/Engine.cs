// Motore "EQ per app" di MinimalEQ (Windows).
//
// Come funziona:
//   1. le app che hanno un profilo vengono spostate su un'uscita "di parcheggio" (es. VB-CABLE) dove nessuno le ascolta;
//   2. il motore cattura l'audio di ciascuna app separatamente (loopback per processo, Windows 10 2004+ / 11);
//   3. applica l'EQ del profilo di quell'app e mescola tutto sull'uscita vera (cuffie, DAC...).
// Le app senza profilo restano sull'uscita vera, con l'EQ di Equalizer APO (profilo predefinito).
// Il motore applica anche l'inverso del profilo di Equalizer APO, che altrimenti si sommerebbe.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.Linq;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;
using System.Web.Script.Serialization;

namespace MinimalEQHelper
{
    // ---------- interfacce audio di Windows ----------

    [ComImport, Guid("1CB9AD4C-DBFA-4C32-B178-C2F568A703B2"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioClient
    {
        [PreserveSig] int Initialize(int shareMode, int streamFlags, long bufferDuration, long periodicity, IntPtr format, IntPtr sessionGuid);
        [PreserveSig] int GetBufferSize(out int frames);
        [PreserveSig] int GetStreamLatency(out long latency);
        [PreserveSig] int GetCurrentPadding(out int frames);
        [PreserveSig] int IsFormatSupported(int shareMode, IntPtr format, out IntPtr closest);
        [PreserveSig] int GetMixFormat(out IntPtr format);
        [PreserveSig] int GetDevicePeriod(out long def, out long min);
        [PreserveSig] int Start();
        [PreserveSig] int Stop();
        [PreserveSig] int Reset();
        [PreserveSig] int SetEventHandle(IntPtr handle);
        [PreserveSig] int GetService(ref Guid iid, [MarshalAs(UnmanagedType.IUnknown)] out object service);
    }

    [ComImport, Guid("C8ADBD64-E71E-48A0-A4DE-185C395CD317"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioCaptureClient
    {
        [PreserveSig] int GetBuffer(out IntPtr data, out int frames, out int flags, out long devicePosition, out long qpcPosition);
        [PreserveSig] int ReleaseBuffer(int frames);
        [PreserveSig] int GetNextPacketSize(out int frames);
    }

    [ComImport, Guid("F294ACFC-3146-4483-A7BF-ADDCA7C260E2"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioRenderClient
    {
        [PreserveSig] int GetBuffer(int frames, out IntPtr data);
        [PreserveSig] int ReleaseBuffer(int frames, int flags);
    }

    [ComImport, Guid("41D949AB-9862-444A-80F6-C261334DA5EB"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IActivateAudioInterfaceCompletionHandler { void ActivateCompleted(IActivateAudioInterfaceAsyncOperation op); }

    [ComImport, Guid("72A22D78-CDE4-431D-B8CC-843A71199B6D"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IActivateAudioInterfaceAsyncOperation { void GetActivateResult(out int hr, [MarshalAs(UnmanagedType.IUnknown)] out object itf); }

    [ComImport, Guid("94EA2B94-E9CC-49E0-C0FF-EE64CA8F5B90"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAgileObject { }

    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPropertyStore
    {
        [PreserveSig] int GetCount(out int count);
        [PreserveSig] int GetAt(int i, out PropKey key);
        [PreserveSig] int GetValue(ref PropKey key, IntPtr value);
    }

    [StructLayout(LayoutKind.Sequential)]
    struct PropKey { public Guid Fmt; public int Pid; }

    [ComVisible(true), ClassInterface(ClassInterfaceType.None)]
    class ActivationHandler : IActivateAudioInterfaceCompletionHandler, IAgileObject
    {
        public readonly ManualResetEvent Done = new ManualResetEvent(false);
        public int Result;
        public object Client;
        public void ActivateCompleted(IActivateAudioInterfaceAsyncOperation op)
        {
            try { int hr; object itf; op.GetActivateResult(out hr, out itf); Result = hr; Client = itf; }
            catch (Exception ex) { Result = ex.HResult; }
            Done.Set();
        }
    }

    static class Wave
    {
        public const int Rate = 48000;

        // float a 32 bit, stereo, 48 kHz: Windows converte da/verso il formato del dispositivo o dell'app
        public static IntPtr Format() { return Format(Rate); }

        public static IntPtr Format(int Rate)
        {
            IntPtr fmt = Marshal.AllocHGlobal(18);
            var wf = new byte[18];
            BitConverter.GetBytes((ushort)3).CopyTo(wf, 0);   // WAVE_FORMAT_IEEE_FLOAT
            BitConverter.GetBytes((ushort)2).CopyTo(wf, 2);
            BitConverter.GetBytes(Rate).CopyTo(wf, 4);
            BitConverter.GetBytes(Rate * 8).CopyTo(wf, 8);
            BitConverter.GetBytes((ushort)8).CopyTo(wf, 12);
            BitConverter.GetBytes((ushort)32).CopyTo(wf, 14);
            Marshal.Copy(wf, 0, fmt, 18);
            return fmt;
        }

        // tempo attuale nella stessa unità dei timestamp audio (100 ns)
        public static long Now() { return (long)(Stopwatch.GetTimestamp() * (10000000.0 / Stopwatch.Frequency)); }
    }

    // ---------- filtri ----------

    // Catena di filtri peaking RBJ (gli stessi di Equalizer APO) + guadagno finale
    class FilterSet
    {
        public readonly double[] C;   // 5 coefficienti per stadio: b0 b1 b2 a1 a2 (normalizzati)
        public readonly int Stages;
        public readonly float Gain;

        public FilterSet(List<double[]> filters, double gainDb) : this(filters, gainDb, Wave.Rate) { }

        // nessun filtro e guadagno 0 dB: non cambia niente
        public bool Identity { get { return Stages == 0 && Math.Abs(Gain - 1) < 1e-6; } }

        public FilterSet(List<double[]> filters, double gainDb, int rate)
        {
            var list = filters.Where(f => Math.Abs(f[1]) >= 0.05).ToList();
            Stages = list.Count;
            C = new double[Stages * 5];
            for (int i = 0; i < Stages; i++)
            {
                double f0 = list[i][0], gain = list[i][1], q = Math.Max(0.1, list[i][2]);
                if (f0 >= rate * 0.49) f0 = rate * 0.49; // oltre metà della frequenza di campionamento il filtro non esiste
                double A = Math.Pow(10, gain / 40), w0 = 2 * Math.PI * f0 / rate;
                double alpha = Math.Sin(w0) / (2 * q), cw = Math.Cos(w0);
                double a0 = 1 + alpha / A;
                C[i * 5] = (1 + alpha * A) / a0;
                C[i * 5 + 1] = -2 * cw / a0;
                C[i * 5 + 2] = (1 - alpha * A) / a0;
                C[i * 5 + 3] = -2 * cw / a0;
                C[i * 5 + 4] = (1 - alpha / A) / a0;
            }
            Gain = (float)Math.Pow(10, gainDb / 20);
        }
    }

    // ---------- coda tra cattura e riproduzione ----------

    class Ring
    {
        readonly float[] buf = new float[Wave.Rate * 2 * 2]; // 2 s stereo
        int read, count; // in campioni (stereo interleaved)
        long newestQpc;  // momento in cui è stato catturato l'ultimo campione scritto
        bool primed;
        public static int TargetMs = 10;                 // in coda: assorbe le differenze di tempo tra cattura e uscita
        public static int Underruns;                     // quante volte la coda si è svuotata (= piccolo scatto)
        int Target { get { return Wave.Rate * 2 * TargetMs / 1000; } }
        const int Max = Wave.Rate * 2 * 60 / 1000;      // oltre 60 ms si scarta il vecchio (deriva tra i clock)

        public void Write(float[] src, int n, long qpc)
        {
            lock (this)
            {
                for (int i = 0; i < n; i++) buf[(read + count + i) % buf.Length] = src[i];
                count = Math.Min(buf.Length, count + n);
                newestQpc = qpc;
                if (count > Max) { int drop = count - Target; read = (read + drop) % buf.Length; count -= drop; }
            }
        }

        // aggiunge (somma) n campioni nel mix; restituisce l'età in 100 ns del primo campione letto (-1 se nessuno)
        public long ReadAdd(float[] mix, int n, long now)
        {
            lock (this)
            {
                if (!primed) { if (count < Target) return -1; primed = true; }
                long age = now - newestQpc + (long)(count / 2 * 10000000.0 / Wave.Rate);
                int take = Math.Min(n, count);
                for (int i = 0; i < take; i++) mix[i] += buf[(read + i) % buf.Length];
                read = (read + take) % buf.Length;
                count -= take;
                if (take < n) { primed = false; Interlocked.Increment(ref Underruns); } // svuotata: si riparte quando torna piena
                return age;
            }
        }
    }

    // ---------- cattura di un'app ----------

    class AppCapture
    {
        [StructLayout(LayoutKind.Sequential)] struct ActivationParams { public int Type; public int ProcessId; public int Mode; }
        [StructLayout(LayoutKind.Sequential)] struct BlobVariant { public ushort Vt; public ushort R1, R2, R3; public int Size; public IntPtr Data; }

        [DllImport("Mmdevapi.dll", ExactSpelling = true, PreserveSig = false)]
        static extern void ActivateAudioInterfaceAsync([MarshalAs(UnmanagedType.LPWStr)] string path,
            [MarshalAs(UnmanagedType.LPStruct)] Guid iid, IntPtr activationParams,
            IActivateAudioInterfaceCompletionHandler handler, out IActivateAudioInterfaceAsyncOperation op);

        public readonly int Pid;
        public readonly string Exe;
        public volatile Channel Channel;
        public readonly Ring Ring = new Ring();
        public volatile string Error;
        public volatile float LevelDb = -120;
        Thread thread;
        volatile bool stop;
        double[] state = new double[0];
        FilterSet stateFor;

        public AppCapture(int pid, string exe, Channel ch) { Pid = pid; Exe = exe; Channel = ch; }

        public bool Alive { get { return thread != null && thread.IsAlive; } }

        public void Start()
        {
            thread = new Thread(Run) { IsBackground = true, Name = "cattura " + Exe, Priority = ThreadPriority.AboveNormal };
            thread.SetApartmentState(ApartmentState.MTA);
            thread.Start();
        }

        public void Stop() { stop = true; if (thread != null) thread.Join(1000); }

        void Process(float[] s, int n)
        {
            var fs = Channel.Filters;
            if (fs != stateFor) { if (state.Length != fs.Stages * 4) state = new double[fs.Stages * 4]; stateFor = fs; }
            var c = fs.C;
            double peak = 0;
            for (int i = 0; i < n; i += 2)
            {
                double l = s[i], r = s[i + 1];
                for (int k = 0; k < fs.Stages; k++)
                {
                    int o = k * 5, z = k * 4;
                    double b0 = c[o], b1 = c[o + 1], b2 = c[o + 2], a1 = c[o + 3], a2 = c[o + 4];
                    double yl = b0 * l + state[z]; state[z] = b1 * l - a1 * yl + state[z + 1]; state[z + 1] = b2 * l - a2 * yl; l = yl;
                    double yr = b0 * r + state[z + 2]; state[z + 2] = b1 * r - a1 * yr + state[z + 3]; state[z + 3] = b2 * r - a2 * yr; r = yr;
                }
                s[i] = (float)(l * fs.Gain); s[i + 1] = (float)(r * fs.Gain);
                double a = Math.Abs(s[i]); if (a > peak) peak = a;
            }
            float db = peak > 1e-6 ? (float)(20 * Math.Log10(peak)) : -120f;
            LevelDb = Math.Max(db, LevelDb - 1.5f); // scende piano, come un vu-meter
        }

        void Run()
        {
            IntPtr prm = IntPtr.Zero, var = IntPtr.Zero, fmt = IntPtr.Zero;
            IAudioClient client = null;
            IAudioCaptureClient capture = null;
            var ready = new AutoResetEvent(false);
            try
            {
                prm = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(ActivationParams)));
                Marshal.StructureToPtr(new ActivationParams { Type = 1, ProcessId = Pid, Mode = 0 }, prm, false);
                var = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(BlobVariant)));
                Marshal.StructureToPtr(new BlobVariant { Vt = 65, Size = Marshal.SizeOf(typeof(ActivationParams)), Data = prm }, var, false);
                var handler = new ActivationHandler();
                IActivateAudioInterfaceAsyncOperation op;
                ActivateAudioInterfaceAsync("VAD\\Process_Loopback", typeof(IAudioClient).GUID, var, handler, out op);
                if (!handler.Done.WaitOne(5000)) throw new Exception("Windows non ha risposto");
                if (handler.Result != 0 || handler.Client == null) throw new Exception("cattura non disponibile (0x" + handler.Result.ToString("X8") + ")");
                client = (IAudioClient)handler.Client;
                fmt = Wave.Format();
                const int flags = 0x00020000 | 0x00040000 | unchecked((int)0x80000000) | 0x08000000; // loopback, evento, conversione
                int hr = client.Initialize(0, flags, 200000, 0, fmt, IntPtr.Zero);
                if (hr != 0) throw new Exception("formato non accettato (0x" + hr.ToString("X8") + ")");
                client.SetEventHandle(ready.SafeWaitHandle.DangerousGetHandle());
                var iid = typeof(IAudioCaptureClient).GUID; object svc;
                hr = client.GetService(ref iid, out svc);
                if (hr != 0) throw new Exception("cattura non disponibile (0x" + hr.ToString("X8") + ")");
                capture = (IAudioCaptureClient)svc;
                client.Start();
                var s = new float[Wave.Rate * 2];
                while (!stop)
                {
                    ready.WaitOne(50);
                    int packet;
                    while (!stop && capture.GetNextPacketSize(out packet) == 0 && packet > 0)
                    {
                        IntPtr data; int frames, bflags; long p1, qpc;
                        if (capture.GetBuffer(out data, out frames, out bflags, out p1, out qpc) != 0) break;
                        int n = frames * 2;
                        if (n > s.Length) s = new float[n];
                        if ((bflags & 2) != 0) Array.Clear(s, 0, n); else Marshal.Copy(data, s, 0, n);
                        capture.ReleaseBuffer(frames);
                        Process(s, n);
                        Ring.Write(s, n, qpc != 0 ? qpc : Wave.Now());
                    }
                }
                client.Stop();
            }
            catch (Exception ex) { Error = ex.Message; }
            finally
            {
                if (capture != null) Marshal.ReleaseComObject(capture);
                if (client != null) Marshal.ReleaseComObject(client);
                if (fmt != IntPtr.Zero) Marshal.FreeHGlobal(fmt);
                if (var != IntPtr.Zero) Marshal.FreeHGlobal(var);
                if (prm != IntPtr.Zero) Marshal.FreeHGlobal(prm);
                ready.Dispose();
            }
        }
    }

    // ---------- riproduzione del mix sull'uscita vera ----------

    class Renderer
    {
        public readonly string DeviceId;
        readonly Func<List<AppCapture>> sources;
        Thread thread;
        volatile bool stop;
        public volatile string Error;
        public volatile float LatencyMs = -1;
        public volatile string Parts = "";
        public static long BufferHns = 100000; // buffer dell'uscita: 10 ms

        public Renderer(string deviceId, Func<List<AppCapture>> sources) { DeviceId = deviceId; this.sources = sources; }

        public bool Alive { get { return thread != null && thread.IsAlive; } }

        public void Start()
        {
            thread = new Thread(Run) { IsBackground = true, Name = "riproduzione", Priority = ThreadPriority.Highest };
            thread.SetApartmentState(ApartmentState.MTA);
            thread.Start();
        }

        public void Stop() { stop = true; if (thread != null) thread.Join(1000); }

        void Run()
        {
            IAudioClient client = null;
            IAudioRenderClient render = null;
            IntPtr fmt = IntPtr.Zero;
            var ready = new AutoResetEvent(false);
            try
            {
                var en = (IMMDeviceEnumerator)new MMDeviceEnumeratorCom();
                IMMDevice dev;
                if (en.GetDevice(DeviceId, out dev) != 0) throw new Exception("uscita non trovata");
                var iid = typeof(IAudioClient).GUID; object o;
                int hr = dev.Activate(ref iid, 0x17, IntPtr.Zero, out o);
                if (hr != 0) throw new Exception("uscita non disponibile (0x" + hr.ToString("X8") + ")");
                client = (IAudioClient)o;
                fmt = Wave.Format();
                const int flags = 0x00040000 | unchecked((int)0x80000000) | 0x08000000; // evento, conversione
                hr = client.Initialize(0, flags, BufferHns, 0, fmt, IntPtr.Zero);
                if (hr != 0) throw new Exception("formato non accettato (0x" + hr.ToString("X8") + ")");
                client.SetEventHandle(ready.SafeWaitHandle.DangerousGetHandle());
                int total; client.GetBufferSize(out total);
                long devLatency; client.GetStreamLatency(out devLatency);
                var riid = typeof(IAudioRenderClient).GUID; object svc;
                hr = client.GetService(ref riid, out svc);
                if (hr != 0) throw new Exception("riproduzione non disponibile (0x" + hr.ToString("X8") + ")");
                render = (IAudioRenderClient)svc;
                client.Start();
                var mix = new float[total * 2];
                double latAvg = -1;
                while (!stop)
                {
                    ready.WaitOne(50);
                    int pad;
                    if (client.GetCurrentPadding(out pad) != 0) throw new Exception("uscita scollegata");
                    int avail = total - pad;
                    if (avail <= 0) continue;
                    int n = avail * 2;
                    Array.Clear(mix, 0, n);
                    long now = Wave.Now(), worst = -1;
                    foreach (var c in sources()) { long age = c.Ring.ReadAdd(mix, n, now); if (age > worst) worst = age; }
                    IntPtr data;
                    if (render.GetBuffer(avail, out data) != 0) continue;
                    Marshal.Copy(mix, 0, data, n);
                    render.ReleaseBuffer(avail, 0);
                    if (worst >= 0)
                    {
                        // età del campione + quanto aspetta nel buffer dell'uscita + latenza del dispositivo
                        double ms = worst / 10000.0 + pad * 1000.0 / Wave.Rate + devLatency / 10000.0;
                        latAvg = latAvg < 0 ? ms : latAvg * 0.95 + ms * 0.05;
                        LatencyMs = (float)latAvg;
                        Parts = string.Format(System.Globalization.CultureInfo.InvariantCulture, "coda+cattura {0:0.0} / buffer uscita {1:0.0} / dispositivo {2:0.0}", worst / 10000.0, pad * 1000.0 / Wave.Rate, devLatency / 10000.0);
                    }
                }
                client.Stop();
            }
            catch (Exception ex) { Error = ex.Message; }
            finally
            {
                if (render != null) Marshal.ReleaseComObject(render);
                if (client != null) Marshal.ReleaseComObject(client);
                if (fmt != IntPtr.Zero) Marshal.FreeHGlobal(fmt);
                ready.Dispose();
            }
        }
    }

    // ---------- spostamento delle app su un'altra uscita (API non documentata, la stessa di EarTrumpet) ----------

    static class AppRouting
    {
        [DllImport("combase.dll")] static extern int WindowsCreateString([MarshalAs(UnmanagedType.LPWStr)] string s, int len, out IntPtr h);
        [DllImport("combase.dll")] static extern int WindowsDeleteString(IntPtr h);
        [DllImport("combase.dll")] static extern int RoGetActivationFactory(IntPtr classId, ref Guid iid, out IntPtr factory);
        [UnmanagedFunctionPointer(CallingConvention.StdCall)] delegate int SetFn(IntPtr self, int pid, int flow, int role, IntPtr device);

        static IntPtr factory;
        static SetFn set;

        static void Init()
        {
            if (set != null) return;
            IntPtr cls; const string name = "Windows.Media.Internal.AudioPolicyConfig";
            WindowsCreateString(name, name.Length, out cls);
            var iid = new Guid("ab3d4648-e242-459f-b02f-541c70306324"); // Windows 10 21H2+ e Windows 11
            int hr = RoGetActivationFactory(cls, ref iid, out factory);
            WindowsDeleteString(cls);
            if (hr != 0) throw new Exception("questa versione di Windows non permette di spostare le app (0x" + hr.ToString("X8") + ")");
            IntPtr vtbl = Marshal.ReadIntPtr(factory);
            set = (SetFn)Marshal.GetDelegateForFunctionPointer(Marshal.ReadIntPtr(vtbl, 25 * IntPtr.Size), typeof(SetFn));
        }

        // deviceId = id del dispositivo; null = torna all'uscita predefinita. Funziona solo se l'app ha già l'audio aperto.
        // SOLO USCITE: il flusso è sempre eRender (0); microfoni e ingressi delle app non si toccano mai.
        const int ERender = 0;
        // Tutti e tre i ruoli dell'uscita: normale (0), multimedia (1) e comunicazioni (2). Discord, Teams
        // e simili usano "comunicazioni" per la voce: spostandone solo una parte l'app restava divisa tra
        // due uscite e Discord, riaprendo l'audio, perdeva anche il microfono.
        static readonly int[] Roles = { 0, 1, 2 };

        public static bool Set(int pid, string deviceId)
        {
            // un id di ingresso ({0.0.1.…}) qui non deve mai arrivare
            if (deviceId != null && !deviceId.StartsWith("{0.0.0.", StringComparison.Ordinal))
                throw new ArgumentException("solo uscite audio");
            Init();
            IntPtr h = IntPtr.Zero;
            if (deviceId != null)
            {
                string full = @"\\?\SWD#MMDEVAPI#" + deviceId + "#{e6327cad-dcec-4949-ae8a-991e976a79d2}";
                WindowsCreateString(full, full.Length, out h);
            }
            bool ok = true;
            foreach (int role in Roles) ok &= set(factory, pid, ERender, role, h) == 0;
            if (h != IntPtr.Zero) WindowsDeleteString(h);
            return ok;
        }
    }

    // ---------- il motore ----------

    // Voce RunOnce "ripristino audio al prossimo accesso": serve finché ci sono app spostate (motore di
    // oggi) o l'uscita predefinita è su CABLE (motore nuovo). Si toglie quando non serve più a nessuno dei due.
    static class LogonRestore
    {
        const string RunOnceKey = @"Software\Microsoft\Windows\CurrentVersion\RunOnce";
        const string RunOnceName = "MinimalEQ - ripristino audio";
        static bool apps, output;
        static readonly object gate = new object();

        public static void Set(bool forOutput, bool on)
        {
            lock (gate)
            {
                if (forOutput) output = on; else apps = on;
                try
                {
                    using (var k = Microsoft.Win32.Registry.CurrentUser.CreateSubKey(RunOnceKey))
                    {
                        if (apps || output) k.SetValue(RunOnceName, "\"" + Process.GetCurrentProcess().MainModule.FileName + "\" restore");
                        else if (k.GetValue(RunOnceName) != null) k.DeleteValue(RunOnceName, false);
                    }
                }
                catch { }
            }
        }
    }

    class Channel
    {
        public string Name;
        public HashSet<string> Apps;
        public volatile FilterSet Filters;
        public List<double[]> Raw = new List<double[]>(); // [frequenza, guadagno, Q]: per rifare i filtri a un'altra frequenza di campionamento
        public double GainDb;
    }

    class SessionInfo { public int Pid; public string Exe; public string Device; public int State; }

    class ChannelEngine
    {
        readonly int ownPid = Process.GetCurrentProcess().Id;
        readonly string routedFile = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.ApplicationData), "MinimalEQ", "routed-apps.txt");
        readonly Dictionary<int, string> routed = new Dictionary<int, string>();   // pid -> exe spostati sul parcheggio
        // App (exe) che MinimalEQ ha spostato e non ha ancora riportato indietro con successo.
        // Windows ricorda la scelta per l'exe, non per il processo: se l'app si chiude o si riapre
        // resta sul parcheggio anche dopo. Restano qui (anche su disco) finché un processo vivo
        // di quell'app non viene riportato sull'uscita normale.
        readonly HashSet<string> pending = new HashSet<string>();

        // ---- app da non toccare mai con l'EQ per app ----
        // App di chiamata: la loro voce non segue lo spostamento su CABLE (Discord apre l'uscita da solo)
        // e catturarne l'audio blocca il loro microfono. Restano sull'audio normale, con il profilo di base.
        // stesso elenco di CALL_APPS in src/shared/model.ts
        internal static readonly HashSet<string> CallApps = new HashSet<string> {
            "discord.exe", "discordptb.exe", "discordcanary.exe", "teams.exe", "ms-teams.exe", "zoom.exe",
            "skype.exe", "slack.exe", "whatsapp.exe", "telegram.exe", "signal.exe", "webex.exe", "ciscocollabhost.exe",
            "mumble.exe", "teamspeak.exe", "ts3client_win64.exe", "element.exe",
        };
        // qualsiasi altra app mentre usa il microfono (es. una chiamata nel browser) + 15 s di margine
        readonly Dictionary<string, DateTime> micUntil = new Dictionary<string, DateTime>();
        // app che suonano in parte fuori dal parcheggio: spostarle raddoppierebbe l'audio
        readonly Dictionary<string, int> splitTicks = new Dictionary<string, int>();
        readonly HashSet<string> unmovable = new HashSet<string>();
        readonly Dictionary<string, string> skipped = new Dictionary<string, string>(); // exe -> motivo (per l'interfaccia)

        string WhyNot(string exe)
        {
            if (CallApps.Contains(exe)) return "call";
            DateTime t;
            if (micUntil.TryGetValue(exe, out t) && t > DateTime.UtcNow) return "mic";
            if (unmovable.Contains(exe)) return "split";
            return null;
        }

        // profilo dell'app per l'EQ per app; null = l'app non si sposta (nessun profilo o da non toccare)
        Channel ChanOf(List<Channel> chans, string exe)
        {
            return WhyNot(exe) != null ? null : chans.FirstOrDefault(c => c.Apps.Contains(exe));
        }

        // chi usa il microfono adesso (solo lettura)
        void ScanMic()
        {
            List<string> ids; string def;
            List<SessionInfo> mics;
            try { mics = Sessions(out ids, out def, 1); } catch { return; }
            var until = DateTime.UtcNow.AddSeconds(15);
            foreach (var m in mics) if (m.State == 1) micUntil[m.Exe] = until;
        }
        readonly Dictionary<int, AppCapture> captures = new Dictionary<int, AppCapture>();
        readonly object gate = new object();
        readonly Dictionary<string, string> names = new Dictionary<string, string>();
        List<Channel> channels = new List<Channel>();
        bool on;
        string park;
        Renderer renderer;
        string error;
        IMMDeviceEnumerator en;

        public ChannelEngine() { RestoreLeftovers(); }

        // Se l'helper si era chiuso male: le app spostate allora vanno riportate indietro appena suonano
        // (righe = nomi exe; le versioni vecchie scrivevano i PID, che si provano subito)
        void RestoreLeftovers()
        {
            try
            {
                if (!File.Exists(routedFile)) return;
                foreach (var raw in File.ReadAllLines(routedFile))
                {
                    if (raw.StartsWith("park\t")) { savedPark = raw.Substring(5).Trim(); continue; }
                    string line = raw.Trim().ToLowerInvariant();
                    int pid;
                    if (int.TryParse(line, out pid)) { try { AppRouting.Set(pid, null); } catch { } }
                    else if (line.Length > 0) pending.Add(line);
                }
            }
            catch { }
        }

        string savedKey = "";
        string savedPark; // uscita di parcheggio letta dal file (serve al ripristino dopo un crash del PC)
        void SaveRouted()
        {
            try
            {
                var all = new SortedSet<string>(pending);
                foreach (var e in routed.Values) all.Add(e);
                string parkId;
                lock (gate) parkId = park ?? savedPark;
                string key = (parkId ?? "") + "\n" + string.Join("\n", all);
                if (key == savedKey) return;
                savedKey = key;
                if (all.Count == 0)
                {
                    if (File.Exists(routedFile)) File.Delete(routedFile);
                    SetLogonRestore(false);
                    return;
                }
                Directory.CreateDirectory(Path.GetDirectoryName(routedFile));
                var lines = new List<string>();
                if (parkId != null) lines.Add("park\t" + parkId);
                lines.AddRange(all);
                File.WriteAllLines(routedFile, lines);
                SetLogonRestore(true);
            }
            catch { }
        }

        // Se il PC si blocca mentre ci sono app spostate, Windows le lascia su CABLE anche dopo il riavvio.
        // Finché ce ne sono, una voce RunOnce fa partire "MinimalEQHelper restore" al prossimo accesso;
        // a chiusura normale (nessuna app spostata) la voce viene tolta. Windows la cancella da solo
        // quando la esegue.
        static void SetLogonRestore(bool on) { LogonRestore.Set(false, on); }

        // Un passo del ripristino all'accesso (EQ per app spento): riporta indietro le app rimaste
        // sul parcheggio appena suonano. true = non resta più niente da riportare.
        public bool RestoreStep()
        {
            lock (tickLock)
            {
                if (pending.Count == 0) { SaveRouted(); return true; }
                List<string> deviceIds; string defaultId;
                List<SessionInfo> sessions;
                try { sessions = Sessions(out deviceIds, out defaultId); }
                catch { en = null; return false; }
                string parkId;
                lock (gate) parkId = park ?? savedPark;
                ReturnLeftovers(sessions, parkId, new List<Channel>(), false);
                SaveRouted();
                return pending.Count == 0;
            }
        }

        // Riporta sull'uscita normale le app spostate da MinimalEQ che ora non devono stare sul parcheggio
        // (nessun profilo per app, EQ per app spento, app riaperta). Serve un processo vivo che suona.
        void ReturnLeftovers(List<SessionInfo> sessions, string parkId, List<Channel> chans, bool active)
        {
            if (pending.Count == 0 || parkId == null) return;
            var done = new HashSet<string>();   // almeno un processo riportato indietro
            var stuck = new HashSet<string>();  // un processo è rimasto sul parcheggio
            foreach (var s in sessions)
            {
                if (s.Device != parkId || !pending.Contains(s.Exe)) continue;
                if (active && ChanOf(chans, s.Exe) != null) continue; // ha ancora un profilo: resta
                bool ok = false;
                try { ok = AppRouting.Set(s.Pid, null); } catch { }
                if (ok) { done.Add(s.Exe); routed.Remove(s.Pid); } else stuck.Add(s.Exe);
            }
            // un'app con più processi (Spotify, browser) è a posto quando nessuno resta indietro
            foreach (var e in done) if (!stuck.Contains(e)) pending.Remove(e);
        }

        // {"on":true,"park":"{id}","channels":[{"name":"x","apps":["a.exe"],"gain":-3,"filters":[[f,g,q],...]}]}
        // allowOn = false: il motore nuovo è attivo, questo resta spento (riporta solo indietro le app spostate)
        public void Configure(string json, bool allowOn = true)
        {
            var cfg = new JavaScriptSerializer().Deserialize<Dictionary<string, object>>(json);
            bool newOn = allowOn && cfg.ContainsKey("on") && cfg["on"] is bool && (bool)cfg["on"];
            string newPark = cfg.ContainsKey("park") ? cfg["park"] as string : null;
            var list = new List<Channel>();
            if (cfg.ContainsKey("channels") && cfg["channels"] is System.Collections.ArrayList)
                foreach (var item in (System.Collections.ArrayList)cfg["channels"])
                {
                    var d = item as Dictionary<string, object>;
                    if (d == null) continue;
                    var apps = new HashSet<string>(((System.Collections.ArrayList)d["apps"]).Cast<object>().Select(x => Convert.ToString(x).ToLowerInvariant()));
                    var filters = new List<double[]>();
                    foreach (System.Collections.ArrayList f in (System.Collections.ArrayList)d["filters"])
                        filters.Add(new[] { Convert.ToDouble(f[0]), Convert.ToDouble(f[1]), Convert.ToDouble(f[2]) });
                    list.Add(new Channel { Name = Convert.ToString(d["name"]), Apps = apps, Filters = new FilterSet(filters, Convert.ToDouble(d["gain"])), Raw = filters, GainDb = Convert.ToDouble(d["gain"]) });
                }
            lock (gate)
            {
                // i canali con lo stesso nome tengono l'oggetto: le catture già aperte vedono subito i nuovi filtri
                foreach (var ch in list)
                {
                    var old = channels.FirstOrDefault(c => c.Name == ch.Name);
                    if (old != null) { old.Apps = ch.Apps; old.Raw = ch.Raw; old.GainDb = ch.GainDb; old.Filters = ch.Filters; }
                }
                channels = list.Select(ch => channels.FirstOrDefault(c => c.Name == ch.Name) ?? ch).ToList();
                foreach (var c in captures.Values) c.Channel = ChannelOf(c.Exe) ?? c.Channel;
                on = newOn;
                park = newPark;
            }
        }

        Channel ChannelOf(string exe) { return channels.FirstOrDefault(c => c.Apps.Contains(exe)); }

        List<AppCapture> Sources() { lock (gate) return captures.Values.ToList(); }

        // flow 0 = uscite; flow 1 = ingressi, letti SOLO per sapere quali app usano il microfono (mai modificati)
        List<SessionInfo> Sessions(out List<string> deviceIds, out string defaultId, int flow = 0)
        {
            var list = new List<SessionInfo>();
            deviceIds = new List<string>();
            defaultId = null;
            if (en == null) en = (IMMDeviceEnumerator)new MMDeviceEnumeratorCom();
            IMMDevice def;
            if (en.GetDefaultAudioEndpoint(flow, 0, out def) == 0) { def.GetId(out defaultId); Marshal.ReleaseComObject(def); }
            IMMDeviceCollection devs;
            if (en.EnumAudioEndpoints(flow, 1, out devs) != 0) return list;
            int n; devs.GetCount(out n);
            for (int i = 0; i < n; i++)
            {
                IMMDevice dev;
                if (devs.Item(i, out dev) != 0) continue;
                try
                {
                    string id; dev.GetId(out id);
                    deviceIds.Add(id);
                    if (!names.ContainsKey(id)) names[id] = FriendlyName(dev) ?? id;
                    var iid = typeof(IAudioSessionManager2).GUID; object o;
                    if (dev.Activate(ref iid, 0x17, IntPtr.Zero, out o) != 0) continue;
                    var mgr = (IAudioSessionManager2)o;
                    IAudioSessionEnumerator se;
                    if (mgr.GetSessionEnumerator(out se) != 0) { Marshal.ReleaseComObject(mgr); continue; }
                    int sc; se.GetCount(out sc);
                    for (int k = 0; k < sc; k++)
                    {
                        IAudioSessionControl2 s;
                        if (se.GetSession(k, out s) != 0) continue;
                        int pid, st;
                        if (s.GetProcessId(out pid) == 0 && pid != 0 && pid != ownPid && s.GetState(out st) == 0)
                        {
                            string exe = Program.ExeOf(pid);
                            if (exe != null) list.Add(new SessionInfo { Pid = pid, Exe = exe, Device = id, State = st });
                        }
                        Marshal.ReleaseComObject(s);
                    }
                    Marshal.ReleaseComObject(se);
                    Marshal.ReleaseComObject(mgr);
                }
                finally { Marshal.ReleaseComObject(dev); }
            }
            Marshal.ReleaseComObject(devs);
            return list;
        }

        [DllImport("ole32.dll")] static extern int PropVariantClear(IntPtr pv);

        internal static string FriendlyName(IMMDevice dev)
        {
            IPropertyStore store;
            if (dev.OpenPropertyStore(0, out store) != 0) return null;
            IntPtr pv = Marshal.AllocHGlobal(24);
            try
            {
                for (int i = 0; i < 24; i++) Marshal.WriteByte(pv, i, 0);
                var key = new PropKey { Fmt = new Guid("a45c254e-df1c-4efd-8020-67d146a850e0"), Pid = 14 };
                if (store.GetValue(ref key, pv) != 0) return null;
                string name = Marshal.ReadInt16(pv) == 31 ? Marshal.PtrToStringUni(Marshal.ReadIntPtr(pv, 8)) : null;
                PropVariantClear(pv);
                return name;
            }
            finally { Marshal.FreeHGlobal(pv); Marshal.ReleaseComObject(store); }
        }

        // Chiamato una volta al secondo: sposta le app, apre e chiude le catture, controlla l'uscita.
        string TickCore()
        {
            List<string> deviceIds; string defaultId;
            List<SessionInfo> sessions;
            try { sessions = Sessions(out deviceIds, out defaultId); }
            catch (Exception ex) { en = null; return Status(new List<string>(), null, "audio di Windows non disponibile: " + ex.Message); }

            bool active; string parkId; List<Channel> chans;
            lock (gate) { active = on; parkId = park; chans = channels; }
            error = null;

            if (active && (parkId == null || !deviceIds.Contains(parkId))) { error = "scegli un'uscita di parcheggio nelle impostazioni"; active = false; }
            else if (active && parkId == defaultId) { error = "l'uscita di parcheggio è anche l'uscita predefinita di Windows: scegline un'altra"; active = false; }

            if (!active)
            {
                skipped.Clear();
                StopAll();
                ReturnLeftovers(sessions, parkId ?? savedPark, chans, false);
                SaveRouted();
                return Status(deviceIds, defaultId, error);
            }

            // uscita vera = uscita predefinita di Windows; se cambia, si riapre
            if (renderer == null || renderer.DeviceId != defaultId || !renderer.Alive)
            {
                if (renderer != null) { if (!renderer.Alive && renderer.DeviceId == defaultId && renderer.Error != null) error = renderer.Error; renderer.Stop(); }
                renderer = new Renderer(defaultId, Sources);
                renderer.Start();
            }

            ScanMic();
            // app che suonano sia sul parcheggio sia altrove per 3 secondi di fila: non si spostano più
            foreach (var exe in chans.SelectMany(c => c.Apps).Distinct())
            {
                bool onPark = sessions.Any(x => x.Exe == exe && x.Device == parkId);
                bool elsewhere = sessions.Any(x => x.Exe == exe && x.Device != parkId && x.State == 1);
                int n; splitTicks.TryGetValue(exe, out n);
                n = onPark && elsewhere ? n + 1 : 0;
                splitTicks[exe] = n;
                if (n >= 3) unmovable.Add(exe);
            }
            skipped.Clear();
            foreach (var exe in chans.SelectMany(c => c.Apps).Distinct()) { var why = WhyNot(exe); if (why != null) skipped[exe] = why; }

            // 1) le app con un profilo che suonano altrove vanno sul parcheggio
            foreach (var s in sessions)
            {
                var ch = ChanOf(chans, s.Exe);
                if (ch == null) continue;
                // già sul parcheggio (es. app riaperta: Windows ricorda la scelta per l'exe): va comunque
                // segnata, altrimenti quando perde il profilo nessuno la riporta indietro
                if (s.Device == parkId) { routed[s.Pid] = s.Exe; pending.Add(s.Exe); continue; }
                if (s.State != 1) continue;
                try { if (AppRouting.Set(s.Pid, parkId)) { routed[s.Pid] = s.Exe; pending.Add(s.Exe); } }
                catch (Exception ex) { error = ex.Message; }
            }
            // 2) le app che non hanno più un profilo tornano all'uscita normale. Un processo chiuso non
            //    si può più spostare: l'exe resta "da riportare indietro" finché non risuona.
            foreach (var pid in routed.Keys.ToList())
            {
                string exe = routed[pid];
                bool alive = sessions.Any(s => s.Pid == pid);
                if (ChanOf(chans, exe) != null && alive) continue;
                routed.Remove(pid);
            }
            ReturnLeftovers(sessions, parkId, chans, true);
            SaveRouted();
            // 3) una cattura per ogni app che sta sul parcheggio
            var want = new HashSet<int>();
            foreach (var s in sessions)
            {
                if (s.Device != parkId) continue;
                var ch = ChanOf(chans, s.Exe);
                if (ch == null) continue;
                want.Add(s.Pid);
                lock (gate)
                {
                    AppCapture c;
                    if (!captures.TryGetValue(s.Pid, out c) || (!c.Alive && c.Error == null))
                    {
                        c = new AppCapture(s.Pid, s.Exe, ch);
                        captures[s.Pid] = c;
                        c.Start();
                    }
                    else if (!c.Alive && c.Error != null) error = s.Exe + ": " + c.Error;
                }
            }
            lock (gate)
                foreach (var pid in captures.Keys.ToList())
                    if (!want.Contains(pid)) { captures[pid].Stop(); captures.Remove(pid); }

            return Status(deviceIds, defaultId, error);
        }

        void StopAll()
        {
            // ogni app spostata torna indietro; se non riesce (processo chiuso) resta in "pending"
            var done = new HashSet<string>(); var stuck = new HashSet<string>();
            foreach (var kv in routed.ToList())
            {
                bool ok = false;
                try { ok = AppRouting.Set(kv.Key, null); } catch { }
                if (ok) done.Add(kv.Value); else { stuck.Add(kv.Value); pending.Add(kv.Value); }
            }
            foreach (var e in done) if (!stuck.Contains(e)) pending.Remove(e);
            routed.Clear();
            SaveRouted();
            lock (gate) { foreach (var c in captures.Values) c.Stop(); captures.Clear(); }
            if (renderer != null) { renderer.Stop(); renderer = null; }
        }

        // Tick (thread principale) e Shutdown (chiusura) non devono mai lavorare insieme sulle app spostate
        readonly object tickLock = new object();
        bool shut;

        public string Tick()
        {
            lock (tickLock)
            {
                if (shut) return "{\"on\":false}";
                return TickCore();
            }
        }

        public void Shutdown()
        {
            lock (gate) on = false;
            lock (tickLock)
            {
                if (shut) return;
                shut = true;
                int before = routed.Count;
                try { StopAll(); } catch { }
                // anche i processi che questo helper non ha spostato di persona (Edge e Spotify cambiano
                // spesso il processo che suona, l'helper può essere ripartito): tutti quelli dell'elenco
                // che ora stanno sul parcheggio tornano all'uscita normale
                try
                {
                    List<string> ids; string def;
                    var sessions = Sessions(out ids, out def);
                    string parkId;
                    lock (gate) parkId = park ?? savedPark;
                    ReturnLeftovers(sessions, parkId, new List<Channel>(), false);
                    SaveRouted();
                }
                catch { }
                Log("chiusura: " + before + " processi spostati, restano da riportare: " + (pending.Count == 0 ? "nessuno" : string.Join(", ", pending)));
            }
        }

        // ci sono app rimaste sul parcheggio (app chiusa: si riporta indietro quando risuona)
        public bool HasLeftovers { get { lock (tickLock) return pending.Count > 0; } }

        void Log(string msg)
        {
            try { File.WriteAllText(Path.Combine(Path.GetDirectoryName(routedFile), "helper-log.txt"), DateTime.Now.ToString("yyyy-MM-dd HH:mm:ss") + " " + msg + "\r\n"); }
            catch { }
        }

        string Status(List<string> deviceIds, string defaultId, string err)
        {
            var sb = new StringBuilder("{\"devices\":[");
            for (int i = 0; i < deviceIds.Count; i++)
            {
                if (i > 0) sb.Append(',');
                string id = deviceIds[i], name;
                names.TryGetValue(id, out name);
                sb.Append("{\"id\":").Append(Program.Json(id)).Append(",\"name\":").Append(Program.Json(name ?? id))
                  .Append(",\"default\":").Append(id == defaultId ? "true" : "false").Append('}');
            }
            sb.Append("],\"running\":").Append(renderer != null && renderer.Alive ? "true" : "false");
            float lat = renderer != null ? renderer.LatencyMs : -1;
            sb.Append(",\"latencyMs\":").Append(lat >= 0 ? ((int)Math.Round(lat)).ToString() : "null");
            sb.Append(",\"underruns\":").Append(Ring.Underruns);
            sb.Append(",\"parts\":").Append(Program.Json(renderer != null ? renderer.Parts : ""));
            sb.Append(",\"error\":").Append(err == null ? "null" : Program.Json(err));
            sb.Append(",\"skipped\":[");
            bool firstSkip = true;
            foreach (var kv in skipped)
            {
                if (!firstSkip) sb.Append(',');
                firstSkip = false;
                sb.Append("{\"app\":").Append(Program.Json(kv.Key)).Append(",\"why\":").Append(Program.Json(kv.Value)).Append('}');
            }
            sb.Append("],\"apps\":[");
            bool first = true;
            lock (gate)
                foreach (var c in captures.Values)
                {
                    if (!first) sb.Append(',');
                    first = false;
                    sb.Append("{\"app\":").Append(Program.Json(c.Exe)).Append(",\"channel\":").Append(Program.Json(c.Channel.Name))
                      .Append(",\"level\":").Append(((int)Math.Round(c.LevelDb)).ToString()).Append('}');
                }
            return sb.Append("]}").ToString();
        }
    }
}
