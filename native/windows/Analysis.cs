// Analisi intelligente (Windows): ascolta l'audio di una sola app e propone un profilo su misura.
// Stessa logica della versione 1.1 (AnalisiAudio.cs), portata nell'helper.
//
// Cattura: loopback per processo di Windows (10 2004+ / 11), PRIMA di Equalizer APO: la misura non
// contiene l'EQ attivo. Analisi: spettro medio sulle 10 bande dell'EQ, riconoscimento del tipo di audio
// e curva verso un obiettivo.
//
// Comandi (stdin dell'helper):  analyze\tstart\t<exe>   analyze\tfinish   analyze\tstop
// Righe in uscita:              A\t{json}   (10 volte al secondo durante l'ascolto, poi il risultato)

using System;
using System.Collections.Generic;
using System.Globalization;
using System.Runtime.InteropServices;
using System.Text;
using System.Threading;

namespace MinimalEQHelper
{
    // Cattura mono 48 kHz dell'audio di un processo (e dei suoi sotto-processi), su un thread suo
    class ProcessListener
    {
        [StructLayout(LayoutKind.Sequential)] struct ActivationParams { public int Type; public int ProcessId; public int Mode; }
        [StructLayout(LayoutKind.Sequential)] struct BlobVariant { public ushort Vt; public ushort R1, R2, R3; public int Size; public IntPtr Data; }

        [DllImport("Mmdevapi.dll", ExactSpelling = true, PreserveSig = false)]
        static extern void ActivateAudioInterfaceAsync([MarshalAs(UnmanagedType.LPWStr)] string path,
            [MarshalAs(UnmanagedType.LPStruct)] Guid iid, IntPtr activationParams,
            IActivateAudioInterfaceCompletionHandler handler, out IActivateAudioInterfaceAsyncOperation op);

        readonly int pid;
        readonly Action<float[], int> onSamples;
        Thread thread;
        volatile bool stop;
        public volatile string Error;
        public bool Running { get { return thread != null && thread.IsAlive; } }

        public ProcessListener(int pid, Action<float[], int> onSamples) { this.pid = pid; this.onSamples = onSamples; }

        public void Start()
        {
            thread = new Thread(Run) { IsBackground = true, Name = "analisi" };
            thread.SetApartmentState(ApartmentState.MTA);
            thread.Start();
        }

        public void Stop() { stop = true; if (thread != null) thread.Join(1500); }

        void Run()
        {
            IntPtr prm = IntPtr.Zero, var = IntPtr.Zero, fmt = IntPtr.Zero;
            IAudioClient client = null;
            IAudioCaptureClient capture = null;
            var ready = new AutoResetEvent(false);
            try
            {
                prm = Marshal.AllocHGlobal(Marshal.SizeOf(typeof(ActivationParams)));
                Marshal.StructureToPtr(new ActivationParams { Type = 1, ProcessId = pid, Mode = 0 }, prm, false);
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
                int hr = client.Initialize(0, flags, 2000000, 0, fmt, IntPtr.Zero);
                if (hr != 0) throw new Exception("formato non accettato (0x" + hr.ToString("X8") + ")");
                client.SetEventHandle(ready.SafeWaitHandle.DangerousGetHandle());
                var iid = typeof(IAudioCaptureClient).GUID; object svc;
                hr = client.GetService(ref iid, out svc);
                if (hr != 0) throw new Exception("cattura non disponibile (0x" + hr.ToString("X8") + ")");
                capture = (IAudioCaptureClient)svc;
                client.Start();
                var mono = new float[Wave.Rate];
                var raw = new float[Wave.Rate * 2];
                while (!stop)
                {
                    ready.WaitOne(100);
                    int packet;
                    while (!stop && capture.GetNextPacketSize(out packet) == 0 && packet > 0)
                    {
                        IntPtr data; int frames, bflags; long p1, p2;
                        if (capture.GetBuffer(out data, out frames, out bflags, out p1, out p2) != 0) break;
                        if (frames > mono.Length) { mono = new float[frames]; raw = new float[frames * 2]; }
                        if ((bflags & 2) != 0) Array.Clear(mono, 0, frames);
                        else
                        {
                            Marshal.Copy(data, raw, 0, frames * 2);
                            for (int i = 0; i < frames; i++) mono[i] = 0.5f * (raw[2 * i] + raw[2 * i + 1]);
                        }
                        capture.ReleaseBuffer(frames);
                        onSamples(mono, frames);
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

    enum Goal { Smart, Balanced, Competitive, Cinematic }

    class AnalysisResult
    {
        public double[] Gains;     // un guadagno per banda (dB), sulle 10 bande standard
        public Goal Goal;          // obiettivo applicato (mai Smart)
        public string Recognized;  // cosa ha riconosciuto, es. "gioco con molti effetti"
    }

    class BandAnalyzer
    {
        const int N = 8192, Hop = 4096;
        const double SilenceDb = -55;
        static readonly double[] Freqs = { 31, 62, 125, 250, 500, 1000, 2000, 4000, 8000, 16000 };

        readonly object sync = new object();
        readonly float[] ring = new float[N];
        int filled, sinceHop;
        readonly double[] window = new double[N];
        readonly int[] lo = new int[10], hi = new int[10];
        readonly double[] re = new double[N], im = new double[N];

        readonly double[] shapeSum = new double[10];
        readonly double[] live = new double[10];
        int frames, silent, transients;
        double levelSum, levelSq, voiceSum, prevHigh = double.NaN;

        public BandAnalyzer()
        {
            for (int i = 0; i < N; i++) window[i] = 0.5 - 0.5 * Math.Cos(2 * Math.PI * i / (N - 1));
            double hz = (double)Wave.Rate / N;
            for (int b = 0; b < 10; b++)
            {
                double fLo = b == 0 ? 22 : Math.Sqrt(Freqs[b - 1] * Freqs[b]);
                double fHi = b == 9 ? 20000 : Math.Sqrt(Freqs[b] * Freqs[b + 1]);
                lo[b] = Math.Max(1, (int)Math.Round(fLo / hz));
                hi[b] = Math.Min(N / 2 - 1, (int)Math.Round(fHi / hz));
                live[b] = -60;
            }
        }

        public double UsefulSeconds { get { lock (sync) return frames * (double)Hop / Wave.Rate; } }
        public double TotalSeconds { get { lock (sync) return (frames + silent) * (double)Hop / Wave.Rate; } }
        public double[] Live { get { lock (sync) return (double[])live.Clone(); } }

        // Forma media dello spettro misurato (dB relativi, media 0 sulle bande centrali)
        public double[] Shape
        {
            get
            {
                lock (sync)
                {
                    var s = new double[10];
                    if (frames == 0) return s;
                    for (int b = 0; b < 10; b++) s[b] = shapeSum[b] / frames;
                    double mid = (s[3] + s[4] + s[5] + s[6] + s[7]) / 5;
                    for (int b = 0; b < 10; b++) s[b] -= mid;
                    return s;
                }
            }
        }

        public void Add(float[] samples, int count)
        {
            lock (sync)
            {
                for (int i = 0; i < count; i++)
                {
                    ring[filled % N] = samples[i];
                    filled++;
                    if (++sinceHop >= Hop && filled >= N) { sinceHop = 0; Frame(filled % N); }
                }
                if (filled > 1 << 30) filled = filled % N + N;
            }
        }

        void Frame(int end)
        {
            double sumSq = 0;
            for (int i = 0; i < N; i++)
            {
                double v = ring[(end + i) % N];
                sumSq += v * v;
                re[i] = v * window[i];
                im[i] = 0;
            }
            double rmsDb = 10 * Math.Log10(sumSq / N + 1e-20);
            if (rmsDb < SilenceDb) { silent++; return; }
            Fft(re, im);
            var band = new double[10];
            double total = 0, voice = 0, hz = (double)Wave.Rate / N;
            for (int b = 0; b < 10; b++)
            {
                double s = 0;
                for (int k = lo[b]; k <= hi[b]; k++) s += re[k] * re[k] + im[k] * im[k];
                band[b] = s;
                total += s;
            }
            for (int k = (int)(250 / hz); k <= (int)(4000 / hz); k++) voice += re[k] * re[k] + im[k] * im[k];
            if (total <= 0) { silent++; return; }
            frames++;
            for (int b = 0; b < 10; b++)
            {
                double db = 10 * Math.Log10(band[b] / total + 1e-12);
                shapeSum[b] += db;
                live[b] = live[b] * 0.6 + db * 0.4;
            }
            levelSum += rmsDb;
            levelSq += rmsDb * rmsDb;
            voiceSum += voice / total;
            // colpi improvvisi negli acuti (passi, spari, impatti): salto di almeno 6 dB tra un fotogramma e l'altro
            double high = 10 * Math.Log10(band[6] + band[7] + band[8] + 1e-20);
            if (!double.IsNaN(prevHigh) && high - prevHigh > 6) transients++;
            prevHigh = high;
        }

        static void Fft(double[] re, double[] im)
        {
            int n = re.Length;
            for (int i = 1, j = 0; i < n; i++)
            {
                int bit = n >> 1;
                for (; (j & bit) != 0; bit >>= 1) j ^= bit;
                j ^= bit;
                if (i < j) { double t = re[i]; re[i] = re[j]; re[j] = t; t = im[i]; im[i] = im[j]; im[j] = t; }
            }
            for (int len = 2; len <= n; len <<= 1)
            {
                double ang = -2 * Math.PI / len, wr = Math.Cos(ang), wi = Math.Sin(ang);
                for (int i = 0; i < n; i += len)
                {
                    double cr = 1, ci = 0;
                    for (int k = 0; k < len / 2; k++)
                    {
                        int a = i + k, b = a + len / 2;
                        double tr = re[b] * cr - im[b] * ci, ti = re[b] * ci + im[b] * cr;
                        re[b] = re[a] - tr; im[b] = im[a] - ti;
                        re[a] += tr; im[a] += ti;
                        double ncr = cr * wr - ci * wi; ci = cr * wi + ci * wr; cr = ncr;
                    }
                }
            }
        }

        // ---------- dal misurato al profilo ----------

        // Spettro medio (energia per ottava) di un mix commerciale ben bilanciato: il riferimento verso cui correggere
        static readonly double[] Reference = { -3, 1, 1, 0, 0, -1, -2.5, -4, -6, -11 };

        // Carattere aggiunto da ciascun obiettivo, sopra la correzione
        static readonly Dictionary<Goal, double[]> Style = new Dictionary<Goal, double[]>
        {
            { Goal.Balanced,    new double[] { 0, 0, 0, 0, 0, 0, 0, 0, 0, 0 } },
            { Goal.Competitive, new double[] { -4, -3, -1.5, -1, 0, 0, 2, 3.5, 2, 0 } },
            { Goal.Cinematic,   new double[] { 3, 3.5, 2, 0, -0.5, -0.5, 0, 0.5, 1.5, 1 } },
        };

        static readonly HashSet<string> MusicApps = new HashSet<string> {
            "spotify.exe", "music.ui.exe", "applemusic.exe", "itunes.exe", "tidal.exe", "deezer.exe", "amazon music.exe",
            "foobar2000.exe", "musicbee.exe", "aimp.exe", "winamp.exe", "youtube music desktop app.exe", "qobuz.exe" };

        public KeyValuePair<Goal, string> Recognize(string exe)
        {
            lock (sync)
            {
                if (exe != null && MusicApps.Contains(exe.ToLowerInvariant())) return new KeyValuePair<Goal, string>(Goal.Balanced, "musica");
                if (frames == 0) return new KeyValuePair<Goal, string>(Goal.Balanced, "audio");
                double secs = frames * (double)Hop / Wave.Rate;
                double mean = levelSum / frames, dyn = Math.Sqrt(Math.Max(0, levelSq / frames - mean * mean));
                double gaps = (double)silent / (frames + silent), hits = transients / secs, voice = voiceSum / frames;
                if (hits > 0.8 || (dyn > 7 && gaps > 0.1)) return new KeyValuePair<Goal, string>(Goal.Competitive, "gioco con molti effetti");
                if (voice > 0.55 && dyn > 4) return new KeyValuePair<Goal, string>(Goal.Cinematic, "film o gioco con molti dialoghi");
                if (dyn < 4.5) return new KeyValuePair<Goal, string>(Goal.Balanced, "musica");
                return new KeyValuePair<Goal, string>(Goal.Cinematic, "gioco o film");
            }
        }

        public AnalysisResult Compute(Goal goal, string exe)
        {
            if (UsefulSeconds <= 0) return null;
            string what = null;
            if (goal == Goal.Smart) { var r = Recognize(exe); goal = r.Key; what = r.Value; }
            var m = Shape;
            var diff = new double[10];
            for (int b = 0; b < 10; b++) diff[b] = Reference[b] - m[b];
            double anchor = (diff[3] + diff[4] + diff[5] + diff[6] + diff[7]) / 5;
            for (int b = 0; b < 10; b++) diff[b] -= anchor;
            // correzione parziale e morbida: avvicina al riferimento senza stravolgere il mix
            var smooth = new double[10];
            for (int b = 0; b < 10; b++)
            {
                double l = diff[Math.Max(0, b - 1)], c = diff[b], r = diff[Math.Min(9, b + 1)];
                smooth[b] = 0.5 * (0.25 * l + 0.5 * c + 0.25 * r);
            }
            smooth[0] = Math.Min(smooth[0], 3);   // niente rimbombo nei sub-bassi
            smooth[9] = Math.Min(smooth[9], 3);   // molti audio compressi non hanno nulla sopra i 16 kHz
            var gains = new double[10];
            var st = Style[goal];
            for (int b = 0; b < 10; b++) gains[b] = Math.Round(Math.Max(-6, Math.Min(6, smooth[b] + st[b])) * 2) / 2;
            return new AnalysisResult { Gains = gains, Goal = goal, Recognized = what };
        }
    }

    // Una sessione di analisi alla volta, comandata da stdin
    class AnalysisSession
    {
        const double MaxSeconds = 600;
        readonly Func<string, bool> emit;
        readonly object gate = new object();
        ProcessListener listener;
        BandAnalyzer analyzer;
        string exe;
        int seq;

        readonly Func<string, int> pidOf;

        public AnalysisSession(Func<string, bool> emit, Func<string, int> pidOf) { this.emit = emit; this.pidOf = pidOf; }

        public void Command(string args)
        {
            var p = args.Split('\t');
            if (p[0] == "start" && p.Length >= 2)
            {
                string app = p[1].ToLowerInvariant();
                // le app di chiamata non si ascoltano: catturarne l'audio blocca il loro microfono
                if (ChannelEngine.CallApps.Contains(app)) { emit("A\t{\"state\":\"error\",\"msg\":\"le app di chiamata non si possono analizzare\"}"); return; }
                int pid = pidOf(app);
                if (pid == 0) emit("A\t{\"state\":\"error\",\"msg\":\"l'app ha smesso di suonare: falla ripartire e riprova\"}");
                else Start(pid, app);
            }
            else if (p[0] == "finish") Finish();
            else if (p[0] == "stop") Stop();
        }

        void Start(int pid, string app)
        {
            lock (gate)
            {
                StopLocked();
                exe = app;
                var an = analyzer = new BandAnalyzer();
                listener = new ProcessListener(pid, (s, n) => an.Add(s, n));
                listener.Start();
                int my = ++seq;
                var t = new Thread(() => Report(my)) { IsBackground = true, Name = "analisi stato" };
                t.Start();
            }
        }

        void StopLocked()
        {
            seq++;
            if (listener != null) { listener.Stop(); listener = null; }
        }

        void Stop() { lock (gate) { StopLocked(); analyzer = null; } }

        // stato dal vivo 10 volte al secondo, finché la sessione resta la stessa
        void Report(int my)
        {
            while (true)
            {
                Thread.Sleep(100);
                string line;
                lock (gate)
                {
                    if (my != seq || analyzer == null) return;
                    if (listener != null && !listener.Running && listener.Error != null)
                    {
                        line = "{\"state\":\"error\",\"msg\":" + Program.Json(listener.Error) + "}";
                        StopLocked();
                        analyzer = null;
                        emit("A\t" + line);
                        return;
                    }
                    if (analyzer.UsefulSeconds >= MaxSeconds) { FinishLocked(); return; }
                    var sb = new StringBuilder(256);
                    sb.Append("{\"state\":\"listen\",\"useful\":").Append(Num(analyzer.UsefulSeconds));
                    sb.Append(",\"total\":").Append(Num(analyzer.TotalSeconds));
                    sb.Append(",\"live\":").Append(Arr(analyzer.Live));
                    if (analyzer.UsefulSeconds > 3) sb.Append(",\"avg\":").Append(Arr(analyzer.Shape));
                    line = sb.Append('}').ToString();
                }
                if (!emit("A\t" + line)) return;
            }
        }

        void Finish() { lock (gate) FinishLocked(); }

        // ferma l'ascolto e manda i profili per tutti gli obiettivi: cambiarlo dopo non richiede altro
        void FinishLocked()
        {
            if (analyzer == null) return;
            StopLocked();
            var an = analyzer;
            analyzer = null;
            var sb = new StringBuilder(512);
            sb.Append("{\"state\":\"result\",\"useful\":").Append(Num(an.UsefulSeconds)).Append(",\"results\":{");
            bool first = true;
            foreach (Goal g in Enum.GetValues(typeof(Goal)))
            {
                var r = an.Compute(g, exe);
                if (r == null) continue;
                if (!first) sb.Append(',');
                first = false;
                sb.Append('"').Append(GoalId(g)).Append("\":{\"gains\":").Append(Arr(r.Gains));
                sb.Append(",\"goal\":\"").Append(GoalId(r.Goal)).Append('"');
                if (r.Recognized != null) sb.Append(",\"recognized\":").Append(Program.Json(r.Recognized));
                sb.Append('}');
            }
            emit("A\t" + sb.Append("}}").ToString());
        }

        static string GoalId(Goal g)
        {
            return g == Goal.Smart ? "smart" : g == Goal.Balanced ? "balanced" : g == Goal.Competitive ? "competitive" : "cinematic";
        }

        static string Num(double v) { return Math.Round(v, 2).ToString(CultureInfo.InvariantCulture); }

        static string Arr(double[] a)
        {
            var sb = new StringBuilder("[");
            for (int i = 0; i < a.Length; i++) { if (i > 0) sb.Append(','); sb.Append(Num(a[i])); }
            return sb.Append(']').ToString();
        }
    }
}
