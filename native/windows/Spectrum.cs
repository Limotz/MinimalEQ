// Spettro audio dal vivo: cattura (loopback) quello che esce dall'uscita predefinita, già con l'EQ,
// e calcola 96 bande logaritmiche da 20 Hz a 20 kHz circa 30 volte al secondo.
// Gira solo quando MinimalEQ lo chiede (finestra visibile): con la finestra chiusa non usa CPU.
//
// Uscita su stdout: "S\t<base64 di 96 byte>"  (0 = -96 dB, 255 = 0 dB)

using System;
using System.Runtime.InteropServices;
using System.Threading;

namespace MinimalEQHelper
{
    class SpectrumCapture
    {
        public const int Bands = 96;
        const int N = 4096;                // campioni per FFT: ~11,7 Hz di risoluzione a 48 kHz
        const double FloorDb = -96;
        const int FrameMs = 33;

        readonly Action<string> emit;
        volatile bool active;

        // Motore nuovo (esclusiva): l'uscita predefinita è CABLE, che non ha l'EQ. Il motore passa qui il
        // suono finale (quello che senti davvero) e lo spettro usa quello invece della cattura.
        public static volatile SpectrumCapture Current;
        // Profilo (canale del motore nuovo) di cui mostrare solo le app; null = tutto quello che senti
        public static volatile string Channel;
        int feedTick = int.MinValue / 2, feedRate = 48000;
        bool Fed { get { return active && Environment.TickCount - feedTick < 300; } }

        public void Feed(float[] stereo, int frames, int rate)
        {
            if (!active) return;
            lock (ring)
            {
                for (int f = 0; f < frames; f++) { ring[ringPos] = (stereo[f * 2] + stereo[f * 2 + 1]) * 0.5f; ringPos = (ringPos + 1) % N; }
            }
            feedRate = rate; feedTick = Environment.TickCount;
        }

        void RunFed()
        {
            var clock = System.Diagnostics.Stopwatch.StartNew();
            int rate = feedRate; var edges = Edges(rate);
            var outBytes = new byte[Bands]; var power = new double[N / 2];
            long lastFrame = 0;
            while (Fed)
            {
                Thread.Sleep(5);
                long now = clock.ElapsedMilliseconds;
                if (now - lastFrame < FrameMs) continue;
                lastFrame = now - lastFrame > 100 ? now : lastFrame + FrameMs;
                if (feedRate != rate) { rate = feedRate; edges = Edges(rate); }
                lock (ring) Analyze(power);
                for (int b = 0; b < Bands; b++)
                {
                    double v = (BandDb(power, edges[b], edges[b + 1], rate) - FloorDb) / -FloorDb * 255;
                    outBytes[b] = (byte)Math.Max(0, Math.Min(255, Math.Round(v)));
                }
                emit("S\t" + Convert.ToBase64String(outBytes));
            }
        }
        Thread thread;

        readonly float[] ring = new float[N];
        int ringPos;
        readonly double[] window = new double[N];
        readonly double[] re = new double[N], im = new double[N];
        readonly double[] cosT = new double[N / 2], sinT = new double[N / 2];
        readonly int[] rev = new int[N];
        double windowSum;

        public SpectrumCapture(Action<string> emit)
        {
            this.emit = emit;
            for (int i = 0; i < N; i++) { window[i] = 0.5 - 0.5 * Math.Cos(2 * Math.PI * i / (N - 1)); windowSum += window[i]; }
            for (int i = 0; i < N / 2; i++) { cosT[i] = Math.Cos(-2 * Math.PI * i / N); sinT[i] = Math.Sin(-2 * Math.PI * i / N); }
            int bits = (int)Math.Log(N, 2);
            for (int i = 0; i < N; i++) { int r = 0; for (int b = 0; b < bits; b++) if ((i & (1 << b)) != 0) r |= 1 << (bits - 1 - b); rev[i] = r; }
        }

        public void SetActive(bool on)
        {
            active = on;
            if (on && (thread == null || !thread.IsAlive))
            {
                thread = new Thread(Run) { IsBackground = true, Name = "spettro", Priority = ThreadPriority.BelowNormal };
                thread.SetApartmentState(ApartmentState.MTA);
                thread.Start();
            }
        }

        static string DefaultId(IMMDeviceEnumerator en)
        {
            IMMDevice d; string id = null;
            if (en.GetDefaultAudioEndpoint(0, 0, out d) == 0) { d.GetId(out id); Marshal.ReleaseComObject(d); }
            return id;
        }

        void Run()
        {
            var en = (IMMDeviceEnumerator)new MMDeviceEnumeratorCom();
            try
            {
                while (active)
                {
                    if (Fed) { RunFed(); continue; }
                    string id = DefaultId(en);
                    if (id == null) { Thread.Sleep(500); continue; }
                    try { Capture(en, id); }
                    catch { Thread.Sleep(500); } // uscita sparita o cambiata: si riapre
                }
            }
            finally { Marshal.ReleaseComObject(en); }
        }

        // Cattura finché lo spettro serve e l'uscita predefinita resta la stessa
        void Capture(IMMDeviceEnumerator en, string id)
        {
            IMMDevice dev;
            if (en.GetDevice(id, out dev) != 0) throw new Exception("dispositivo");
            IAudioClient client = null;
            IAudioCaptureClient cap = null;
            IntPtr fmt = IntPtr.Zero;
            try
            {
                var iid = typeof(IAudioClient).GUID; object o;
                if (dev.Activate(ref iid, 0x17, IntPtr.Zero, out o) != 0) throw new Exception("attivazione");
                client = (IAudioClient)o;
                if (client.GetMixFormat(out fmt) != 0) throw new Exception("formato");
                int channels = Marshal.ReadInt16(fmt, 2);
                int rate = Marshal.ReadInt32(fmt, 4);
                int bitsPer = Marshal.ReadInt16(fmt, 14);
                if (bitsPer != 32 || channels < 1) throw new Exception("formato non float");
                // 0x20000 = loopback: si "ascolta" l'uscita come la sentono le cuffie
                if (client.Initialize(0, 0x00020000, 400000, 0, fmt, IntPtr.Zero) != 0) throw new Exception("init");
                var ciid = typeof(IAudioCaptureClient).GUID; object svc;
                if (client.GetService(ref ciid, out svc) != 0) throw new Exception("servizio");
                cap = (IAudioCaptureClient)svc;
                client.Start();

                var buf = new float[rate * channels];
                // tempi misurati con l'orologio: Sleep(10) su Windows dura spesso ~15 ms
                var clock = System.Diagnostics.Stopwatch.StartNew();
                long lastData = 0, lastFrame = 0, lastSilence = 0, lastCheck = 0;
                var bandEdges = Edges(rate);
                var outBytes = new byte[Bands];
                var power = new double[N / 2];
                while (active)
                {
                    Thread.Sleep(5);
                    long now = clock.ElapsedMilliseconds;
                    bool got = false;
                    int packet;
                    while (cap.GetNextPacketSize(out packet) == 0 && packet > 0)
                    {
                        IntPtr data; int frames, flags; long p1, p2;
                        if (cap.GetBuffer(out data, out frames, out flags, out p1, out p2) != 0) break;
                        int n = frames * channels;
                        if (n > buf.Length) buf = new float[n];
                        if ((flags & 2) != 0) Array.Clear(buf, 0, n); else Marshal.Copy(data, buf, 0, n);
                        cap.ReleaseBuffer(frames);
                        lock (ring)
                            for (int f = 0; f < frames; f++)
                            {
                                float m = 0;
                                for (int c = 0; c < channels; c++) m += buf[f * channels + c];
                                ring[ringPos] = m / channels;
                                ringPos = (ringPos + 1) % N;
                            }
                        got = true;
                    }
                    // nessun suono: Windows non manda pacchetti, si fa scendere lo spettro con silenzio
                    if (got) { lastData = now; lastSilence = now; }
                    else if (now - lastData > 60 && now > lastSilence)
                    {
                        int zeros = (int)Math.Min(N, (now - lastSilence) * rate / 1000);
                        lock (ring) for (int i = 0; i < zeros; i++) { ring[ringPos] = 0; ringPos = (ringPos + 1) % N; }
                        lastSilence = now;
                    }

                    if (now - lastFrame >= FrameMs)
                    {
                        // passo fisso (non "now"): con i tick da ~15 ms la media resta 30 al secondo
                        lastFrame = now - lastFrame > 100 ? now : lastFrame + FrameMs;
                        lock (ring) Analyze(power);
                        for (int b = 0; b < Bands; b++)
                        {
                            double db = BandDb(power, bandEdges[b], bandEdges[b + 1], rate);
                            double v = (db - FloorDb) / -FloorDb * 255;
                            outBytes[b] = (byte)Math.Max(0, Math.Min(255, Math.Round(v)));
                        }
                        emit("S\t" + Convert.ToBase64String(outBytes));
                    }
                    // ogni mezzo secondo: l'uscita predefinita è cambiata? si riapre su quella nuova
                    if (now - lastCheck >= 500) { lastCheck = now; if (DefaultId(en) != id) break; }
                    if (Fed) break; // il motore nuovo ha cominciato a passare il suono finale
                }
                client.Stop();
            }
            finally
            {
                if (cap != null) Marshal.ReleaseComObject(cap);
                if (client != null) Marshal.ReleaseComObject(client);
                if (fmt != IntPtr.Zero) Marshal.FreeCoTaskMem(fmt);
                Marshal.ReleaseComObject(dev);
            }
        }

        static double[] Edges(int rate)
        {
            double lo = 20, hi = Math.Min(20000, rate / 2.0);
            var e = new double[Bands + 1];
            for (int i = 0; i <= Bands; i++) e[i] = lo * Math.Pow(hi / lo, (double)i / Bands);
            return e;
        }

        // FFT (radix-2) della finestra più recente; power[k] = ampiezza² normalizzata (sinusoide a fondo scala = 1)
        void Analyze(double[] power)
        {
            for (int i = 0; i < N; i++) { int j = rev[i]; re[j] = ring[(ringPos + i) % N] * window[i]; im[j] = 0; }
            for (int size = 2; size <= N; size <<= 1)
            {
                int half = size >> 1, step = N / size;
                for (int s = 0; s < N; s += size)
                    for (int k = 0; k < half; k++)
                    {
                        double wr = cosT[k * step], wi = sinT[k * step];
                        int a = s + k, b = a + half;
                        double tr = re[b] * wr - im[b] * wi, ti = re[b] * wi + im[b] * wr;
                        re[b] = re[a] - tr; im[b] = im[a] - ti;
                        re[a] += tr; im[a] += ti;
                    }
            }
            double norm = 2.0 / windowSum;
            for (int k = 0; k < N / 2; k++) { double mr = re[k] * norm, mi = im[k] * norm; power[k] = mr * mr + mi * mi; }
        }

        // Banda: somma dell'energia dei suoi bin; le bande più strette di un bin (bassi) prendono il valore interpolato
        static double BandDb(double[] power, double f0, double f1, int rate)
        {
            double binHz = (double)rate / N;
            int k0 = (int)Math.Ceiling(f0 / binHz), k1 = (int)Math.Floor(f1 / binHz);
            double p = 0;
            if (k1 >= k0)
            {
                for (int k = Math.Max(1, k0); k <= Math.Min(power.Length - 1, k1); k++) p += power[k];
            }
            else
            {
                double pos = Math.Sqrt(f0 * f1) / binHz;
                int k = (int)pos; double t = pos - k;
                if (k + 1 < power.Length) p = power[k] * (1 - t) + power[k + 1] * t;
            }
            return p > 1e-12 ? 10 * Math.Log10(p) : FloorDb;
        }
    }
}
