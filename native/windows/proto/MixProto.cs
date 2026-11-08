// Prototipo del motore "EQ per app" senza audio doppio (vedi docs/motore-esclusivo.md).
// Programma a riga di comando, separato da MinimalEQ: da usare con MinimalEQ CHIUSO.
//
//   MixProto.exe --app spotify.exe --eq "60:5:0.8;8000:4:1"  [--base "100:2:0.7"] [--out "DAC-X6"]
//                [--no-default] [--seconds 60]
//
// Cosa fa:
//   1. uscita predefinita di Windows -> CABLE Input (tutte le app suonano lì; alla fine si rimette com'era)
//   2. TUTTO = cattura "tutti i processi tranne me" (come la condivisione schermo di Discord)
//   3. X = cattura per processo dell'app con un profilo, allineata a TUTTO al pacchetto
//   4. mix = Base( TUTTO + Corr(X) - X ),  Corr = profilo app + inverso di Base
//   5. mix x volume di CABLE Input -> uscita vera in modalità ESCLUSIVA (invisibile alle catture per processo)
// Il microfono non viene mai toccato: solo uscite.

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.Globalization;
using System.Linq;
using System.Runtime.InteropServices;
using System.Threading;

namespace MixProto
{
    // ---------- interfacce audio di Windows ----------
    [ComImport, Guid("BCDE0395-E52F-467C-8E3D-C4579291692E")] class MMDeviceEnumeratorCom { }
    [ComImport, Guid("A95664D2-9614-4F35-A746-DE8DB63617E6"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceEnumerator
    {
        [PreserveSig] int EnumAudioEndpoints(int dataFlow, int stateMask, out IMMDeviceCollection devices);
        [PreserveSig] int GetDefaultAudioEndpoint(int dataFlow, int role, out IMMDevice device);
        [PreserveSig] int GetDevice([MarshalAs(UnmanagedType.LPWStr)] string id, out IMMDevice device);
    }
    [ComImport, Guid("0BD7A1BE-7A1A-44DB-8397-CC5392387B5E"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDeviceCollection { [PreserveSig] int GetCount(out int c); [PreserveSig] int Item(int i, out IMMDevice d); }
    [ComImport, Guid("D666063F-1587-4E43-81F1-B948E807363F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IMMDevice
    {
        [PreserveSig] int Activate(ref Guid iid, int clsCtx, IntPtr p, [MarshalAs(UnmanagedType.IUnknown)] out object itf);
        [PreserveSig] int OpenPropertyStore(int access, out IPropertyStore store);
        [PreserveSig] int GetId([MarshalAs(UnmanagedType.LPWStr)] out string id);
    }
    [ComImport, Guid("886D8EEB-8CF2-4446-8D02-CDBA1DBDCF99"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPropertyStore { [PreserveSig] int GetCount(out int c); [PreserveSig] int GetAt(int i, out PropKey k); [PreserveSig] int GetValue(ref PropKey k, IntPtr v); }
    [StructLayout(LayoutKind.Sequential)] struct PropKey { public Guid Fmt; public int Pid; }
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
    interface IAudioRenderClient { [PreserveSig] int GetBuffer(int frames, out IntPtr data); [PreserveSig] int ReleaseBuffer(int frames, int flags); }
    [ComImport, Guid("5CDF2C82-841E-4546-9722-0CF74078229A"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioEndpointVolume
    {
        [PreserveSig] int RegisterControlChangeNotify(IntPtr n); [PreserveSig] int UnregisterControlChangeNotify(IntPtr n);
        [PreserveSig] int GetChannelCount(out int c); [PreserveSig] int SetMasterVolumeLevel(float l, IntPtr g);
        [PreserveSig] int SetMasterVolumeLevelScalar(float l, IntPtr g); [PreserveSig] int GetMasterVolumeLevel(out float l);
        [PreserveSig] int GetMasterVolumeLevelScalar(out float l); [PreserveSig] int SetChannelVolumeLevel(int c, float l, IntPtr g);
        [PreserveSig] int SetChannelVolumeLevelScalar(int c, float l, IntPtr g); [PreserveSig] int GetChannelVolumeLevel(int c, out float l);
        [PreserveSig] int GetChannelVolumeLevelScalar(int c, out float l); [PreserveSig] int SetMute(bool m, IntPtr g);
        [PreserveSig] int GetMute(out bool m);
    }
    [ComImport, Guid("77AA99A0-1BD6-484F-8BC7-2C654C9A9B6F"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioSessionManager2
    {
        [PreserveSig] int GetAudioSessionControl(IntPtr a, int b, out IntPtr c);
        [PreserveSig] int GetSimpleAudioVolume(IntPtr a, int b, out IntPtr c);
        [PreserveSig] int GetSessionEnumerator(out IAudioSessionEnumerator sessions);
    }
    [ComImport, Guid("E2F5BB11-0570-40CA-ACDD-3AA01277DEE8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioSessionEnumerator { [PreserveSig] int GetCount(out int count); [PreserveSig] int GetSession(int index, out IAudioSessionControl2 session); }
    [ComImport, Guid("BFB7FF88-7239-4FC9-8FA2-07C950BE9C6D"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAudioSessionControl2
    {
        [PreserveSig] int GetState(out int state); [PreserveSig] int GetDisplayName(out IntPtr s); [PreserveSig] int SetDisplayName(IntPtr s, IntPtr g);
        [PreserveSig] int GetIconPath(out IntPtr s); [PreserveSig] int SetIconPath(IntPtr s, IntPtr g); [PreserveSig] int GetGroupingParam(out Guid g);
        [PreserveSig] int SetGroupingParam(IntPtr g, IntPtr c); [PreserveSig] int RegisterAudioSessionNotification(IntPtr n); [PreserveSig] int UnregisterAudioSessionNotification(IntPtr n);
        [PreserveSig] int GetSessionIdentifier(out IntPtr s); [PreserveSig] int GetSessionInstanceIdentifier(out IntPtr s); [PreserveSig] int GetProcessId(out int pid);
    }
    [ComImport, Guid("870AF99C-171D-4F9E-AF0D-E63DF40C2BC9")] class PolicyConfigClient { }
    [ComImport, Guid("F8679F50-850A-41CF-9C72-430F290290C8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPolicyConfig
    {
        [PreserveSig] int GetMixFormat(IntPtr a, IntPtr b); [PreserveSig] int GetDeviceFormat(IntPtr a, int b, IntPtr c);
        [PreserveSig] int ResetDeviceFormat(IntPtr a); [PreserveSig] int SetDeviceFormat(IntPtr a, IntPtr b, IntPtr c);
        [PreserveSig] int GetProcessingPeriod(IntPtr a, int b, IntPtr c, IntPtr d); [PreserveSig] int SetProcessingPeriod(IntPtr a, IntPtr b);
        [PreserveSig] int GetShareMode(IntPtr a, IntPtr b); [PreserveSig] int SetShareMode(IntPtr a, IntPtr b);
        [PreserveSig] int GetPropertyValue(IntPtr a, IntPtr b, IntPtr c); [PreserveSig] int SetPropertyValue(IntPtr a, IntPtr b, IntPtr c);
        [PreserveSig] int SetDefaultEndpoint([MarshalAs(UnmanagedType.LPWStr)] string id, int role); [PreserveSig] int SetEndpointVisibility(IntPtr a, int b);
    }
    [ComImport, Guid("41D949AB-9862-444A-80F6-C261334DA5EB"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IActivateAudioInterfaceCompletionHandler { void ActivateCompleted(IActivateAudioInterfaceAsyncOperation op); }
    [ComImport, Guid("72A22D78-CDE4-431D-B8CC-843A71199B6D"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IActivateAudioInterfaceAsyncOperation { void GetActivateResult(out int hr, [MarshalAs(UnmanagedType.IUnknown)] out object itf); }
    [ComImport, Guid("94EA2B94-E9CC-49E0-C0FF-EE64CA8F5B90"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IAgileObject { }
    [ComVisible(true), ClassInterface(ClassInterfaceType.None)]
    class Handler : IActivateAudioInterfaceCompletionHandler, IAgileObject
    {
        public readonly ManualResetEvent Done = new ManualResetEvent(false);
        public int Result; public object Client;
        public void ActivateCompleted(IActivateAudioInterfaceAsyncOperation op)
        {
            try { int hr; object itf; op.GetActivateResult(out hr, out itf); Result = hr; Client = itf; } catch (Exception e) { Result = e.HResult; }
            Done.Set();
        }
    }

    static class Dev
    {
        [DllImport("ole32.dll")] static extern int PropVariantClear(IntPtr pv);
        public static IMMDeviceEnumerator En = (IMMDeviceEnumerator)new MMDeviceEnumeratorCom();

        public static string Name(IMMDevice d)
        {
            IPropertyStore st; if (d.OpenPropertyStore(0, out st) != 0) return "?";
            IntPtr pv = Marshal.AllocHGlobal(24); for (int i = 0; i < 24; i++) Marshal.WriteByte(pv, i, 0);
            var k = new PropKey { Fmt = new Guid("a45c254e-df1c-4efd-8020-67d146a850e0"), Pid = 14 };
            string n = "?"; if (st.GetValue(ref k, pv) == 0 && Marshal.ReadInt16(pv) == 31) n = Marshal.PtrToStringUni(Marshal.ReadIntPtr(pv, 8));
            PropVariantClear(pv); Marshal.FreeHGlobal(pv); return n;
        }
        public static List<IMMDevice> Outputs()
        {
            IMMDeviceCollection col; En.EnumAudioEndpoints(0, 1, out col); int c; col.GetCount(out c);
            var l = new List<IMMDevice>(); for (int i = 0; i < c; i++) { IMMDevice d; col.Item(i, out d); l.Add(d); }
            return l;
        }
        public static IMMDevice Find(string part) { return Outputs().FirstOrDefault(d => Name(d).IndexOf(part, StringComparison.OrdinalIgnoreCase) >= 0); }
        public static string Id(IMMDevice d) { string id; d.GetId(out id); return id; }
        public static string DefaultId(int role) { IMMDevice d; return En.GetDefaultAudioEndpoint(0, role, out d) == 0 ? Id(d) : null; }
        public static void SetDefault(string id, int role) { ((IPolicyConfig)new PolicyConfigClient()).SetDefaultEndpoint(id, role); }
    }

    // ---------- filtri peaking RBJ (gli stessi di Equalizer APO e di MinimalEQ) ----------
    class Eq
    {
        readonly double[] c; readonly int n; readonly double[] z; public readonly float Gain;
        public Eq(List<double[]> bands, double gainDb)
        {
            var b = bands.Where(x => Math.Abs(x[1]) >= 0.05).ToList(); n = b.Count; c = new double[n * 5]; z = new double[n * 4];
            for (int i = 0; i < n; i++)
            {
                double A = Math.Pow(10, b[i][1] / 40), w0 = 2 * Math.PI * b[i][0] / 48000, al = Math.Sin(w0) / (2 * Math.Max(0.1, b[i][2])), cw = Math.Cos(w0), a0 = 1 + al / A;
                c[i * 5] = (1 + al * A) / a0; c[i * 5 + 1] = -2 * cw / a0; c[i * 5 + 2] = (1 - al * A) / a0; c[i * 5 + 3] = -2 * cw / a0; c[i * 5 + 4] = (1 - al / A) / a0;
            }
            Gain = (float)Math.Pow(10, gainDb / 20);
        }
        public void Run(float[] s, int frames)
        {
            for (int f = 0; f < frames; f++)
            {
                double l = s[f * 2], r = s[f * 2 + 1];
                for (int k = 0; k < n; k++)
                {
                    int o = k * 5, q = k * 4; double b0 = c[o], b1 = c[o + 1], b2 = c[o + 2], a1 = c[o + 3], a2 = c[o + 4];
                    double yl = b0 * l + z[q]; z[q] = b1 * l - a1 * yl + z[q + 1]; z[q + 1] = b2 * l - a2 * yl; l = yl;
                    double yr = b0 * r + z[q + 2]; z[q + 2] = b1 * r - a1 * yr + z[q + 3]; z[q + 3] = b2 * r - a2 * yr; r = yr;
                }
                s[f * 2] = (float)(l * Gain); s[f * 2 + 1] = (float)(r * Gain);
            }
        }
        public static List<double[]> Parse(string s)
        {
            var l = new List<double[]>(); if (string.IsNullOrWhiteSpace(s)) return l;
            foreach (var part in s.Split(';'))
            {
                var p = part.Split(':'); if (p.Length < 2) continue;
                l.Add(new[] { double.Parse(p[0], CultureInfo.InvariantCulture), double.Parse(p[1], CultureInfo.InvariantCulture), p.Length > 2 ? double.Parse(p[2], CultureInfo.InvariantCulture) : 1.0 });
            }
            return l;
        }
        // preamp automatico: quanto basta per non saturare con le bande in positivo
        public static double AutoPre(List<double[]> b) { return -Math.Max(0, b.Count == 0 ? 0 : b.Max(x => x[1])); }
    }

    // ---------- una cattura (per processo, "includi" o "escludi") su una linea del tempo a campioni ----------
    // I pacchetti delle catture per processo escono tutti dallo stesso motore audio, a blocchi da 10 ms:
    // a ogni pacchetto si dà l'indice (in campioni) del pacchetto di TUTTO con lo stesso orario.
    class Cap
    {
        [DllImport("Mmdevapi.dll", ExactSpelling = true, PreserveSig = false)]
        static extern void ActivateAudioInterfaceAsync([MarshalAs(UnmanagedType.LPWStr)] string path, [MarshalAs(UnmanagedType.LPStruct)] Guid iid,
            IntPtr prm, IActivateAudioInterfaceCompletionHandler h, out IActivateAudioInterfaceAsyncOperation op);

        public const int Size = 48000 * 4;            // 4 s di storia (frame)
        public readonly float[] Buf = new float[Size * 2];
        public long Head = -1;                         // indice (frame) dopo l'ultimo campione scritto
        public readonly int Pid; public readonly bool Exclude; public readonly string Label;
        public volatile string Error; public long Packets, Gaps;
        public Func<long, long> IndexOf;               // orario del pacchetto (qpc) -> indice su TUTTO (solo per le app)
        public readonly Queue<long[]> Times = new Queue<long[]>(); // (qpc, indice) dei pacchetti recenti (solo TUTTO)
        public double LastCancel = double.NaN;          // ultima verifica: di quanti dB sparisce l'app sottratta da TUTTO
        public long LastQpc, PendingOff = long.MinValue, LastPos = -1, Disc, PosJumps, PosLost, FramesIn, Big; public readonly Stopwatch Clock = new Stopwatch();
        public long Offset;                           // correzione dell'allineamento trovata col confronto (frame)
        volatile bool stop; Thread th;

        public Cap(int pid, bool exclude, string label) { Pid = pid; Exclude = exclude; Label = label; }
        public void Start() { th = new Thread(Run) { IsBackground = true, Priority = ThreadPriority.AboveNormal, Name = Label }; th.SetApartmentState(ApartmentState.MTA); th.Start(); }
        public void Stop() { stop = true; if (th != null) th.Join(1000); }
        public bool Alive { get { return th != null && th.IsAlive; } }

        // legge n frame dall'indice idx (zeri se mancano)
        public void Read(long idx, float[] dst, int frames)
        {
            lock (this)
            {
                for (int f = 0; f < frames; f++)
                {
                    long i = idx + f - Offset;
                    if (Head < 0 || i >= Head || i < Head - Size + 1) { dst[f * 2] = 0; dst[f * 2 + 1] = 0; continue; }
                    int p = (int)(i % Size); dst[f * 2] = Buf[p * 2]; dst[f * 2 + 1] = Buf[p * 2 + 1];
                }
            }
        }

        void Run()
        {
            IAudioClient cl = null;
            try
            {
                IntPtr prm = Marshal.AllocHGlobal(12); Marshal.WriteInt32(prm, 0, 1); Marshal.WriteInt32(prm, 4, Pid); Marshal.WriteInt32(prm, 8, Exclude ? 1 : 0);
                IntPtr v = Marshal.AllocHGlobal(24); for (int i = 0; i < 24; i++) Marshal.WriteByte(v, i, 0);
                Marshal.WriteInt16(v, 0, 65); Marshal.WriteInt32(v, 8, 12); Marshal.WriteIntPtr(v, 16, prm);
                var h = new Handler(); IActivateAudioInterfaceAsyncOperation op;
                ActivateAudioInterfaceAsync("VAD\\Process_Loopback", typeof(IAudioClient).GUID, v, h, out op);
                if (!h.Done.WaitOne(5000) || h.Result != 0) throw new Exception("attivazione 0x" + h.Result.ToString("X8"));
                cl = (IAudioClient)h.Client;
                IntPtr fmt = Out.FloatFormat();
                var ev = new AutoResetEvent(false);
                int hr = cl.Initialize(0, 0x00020000 | 0x00040000 | unchecked((int)0x80000000) | 0x08000000, 1000000, 0, fmt, IntPtr.Zero);
                if (hr != 0) throw new Exception("init 0x" + hr.ToString("X8"));
                cl.SetEventHandle(ev.SafeWaitHandle.DangerousGetHandle());
                var ciid = typeof(IAudioCaptureClient).GUID; object so; cl.GetService(ref ciid, out so); var cap = (IAudioCaptureClient)so;
                cl.Start();
                var tmp = new float[48000 * 2];
                while (!stop)
                {
                    ev.WaitOne(50); int pk;
                    while (!stop && cap.GetNextPacketSize(out pk) == 0 && pk > 0)
                    {
                        IntPtr data; int fr, fl; long pos, qpc; if (cap.GetBuffer(out data, out fr, out fl, out pos, out qpc) != 0) break;
                        int n = fr * 2; if ((fl & 2) != 0) Array.Clear(tmp, 0, n); else Marshal.Copy(data, tmp, 0, n);
                        cap.ReleaseBuffer(fr);
                        lock (this)
                        {
                            // diagnostica: Windows segnala buchi (flag) e la posizione deve crescere esattamente di fr
                            if ((fl & 1) != 0 && Head >= 0) Disc++;
                            if (LastPos >= 0 && pos != LastPos) { PosJumps++; PosLost += pos - LastPos; }
                            LastPos = pos + fr; if (FramesIn == 0) Clock.Start(); FramesIn += fr; if (fr != 480) Big++;
                            long idx;
                            if (IndexOf == null) idx = Head < 0 ? 0 : Head;          // TUTTO: linea del tempo continua
                            else
                            {
                                // app: ci si aggancia a TUTTO col primo pacchetto, poi si prosegue di seguito. Gli orari
                                // dei pacchetti ballano di qualche ms, quindi si riaggancia solo con un buco vero
                                // (segnalato da Windows o orario fuori di oltre 5 ms rispetto al previsto)
                                long expect = LastQpc + fr * 10000000L / 48000;
                                bool broken = Head < 0 || (fl & 1) != 0 || Math.Abs(qpc - expect) > 50000;
                                if (broken)
                                {
                                    long want = IndexOf(qpc);
                                    if (want < 0) continue;
                                    if (Head >= 0 && want != Head) Gaps++;
                                    idx = want;
                                }
                                else idx = Head;
                                LastQpc = qpc;
                            }
                            if (Head >= 0 && idx > Head) for (long i = Head; i < idx && i < Head + Size; i++) { int p0 = (int)(i % Size); Buf[p0 * 2] = 0; Buf[p0 * 2 + 1] = 0; }
                            for (int f = 0; f < fr; f++) { int p = (int)((idx + f) % Size); Buf[p * 2] = tmp[f * 2]; Buf[p * 2 + 1] = tmp[f * 2 + 1]; }
                            if (IndexOf == null) { Times.Enqueue(new[] { qpc, idx }); while (Times.Count > 400) Times.Dequeue(); }
                            Head = idx + fr; Packets++;
                        }
                    }
                }
                cl.Stop();
            }
            catch (Exception ex) { Error = ex.Message; }
        }
    }

    // ---------- uscita vera in modalità esclusiva ----------
    static class Out
    {
        public static IntPtr FloatFormat()
        {
            IntPtr f = Marshal.AllocHGlobal(18); var w = new byte[18];
            BitConverter.GetBytes((ushort)3).CopyTo(w, 0); BitConverter.GetBytes((ushort)2).CopyTo(w, 2); BitConverter.GetBytes(48000).CopyTo(w, 4);
            BitConverter.GetBytes(48000 * 8).CopyTo(w, 8); BitConverter.GetBytes((ushort)8).CopyTo(w, 12); BitConverter.GetBytes((ushort)32).CopyTo(w, 14);
            Marshal.Copy(w, 0, f, 18); return f;
        }
        // PCM intero 48 kHz stereo (WAVE_FORMAT_EXTENSIBLE): 24 bit in contenitore da 32 o 16 bit
        public static IntPtr IntFormat(int container, int valid)
        {
            IntPtr f = Marshal.AllocHGlobal(40); for (int i = 0; i < 40; i++) Marshal.WriteByte(f, i, 0);
            int block = 2 * container / 8;
            Marshal.WriteInt16(f, 0, unchecked((short)0xFFFE)); Marshal.WriteInt16(f, 2, 2); Marshal.WriteInt32(f, 4, 48000); Marshal.WriteInt32(f, 8, 48000 * block);
            Marshal.WriteInt16(f, 12, (short)block); Marshal.WriteInt16(f, 14, (short)container); Marshal.WriteInt16(f, 16, 22); Marshal.WriteInt16(f, 18, (short)valid);
            Marshal.WriteInt32(f, 20, 3); Marshal.Copy(new Guid("00000001-0000-0010-8000-00aa00389b71").ToByteArray(), 0, f + 24, 16);
            return f;
        }
    }

    static class Program
    {
        static volatile bool quit;
        static Cap all; static readonly Dictionary<int, Cap> apps = new Dictionary<int, Cap>();
        static string appExe; static Eq baseEq; static Func<Eq> makeCorr;
        static readonly Dictionary<int, Eq> corr = new Dictionary<int, Eq>();
        static float volume = 1, extraGain = 1; static bool muted;
        static long underruns, written, adjusts, clipped;
        static string log = "";

        static int Main(string[] a)
        {
            Console.OutputEncoding = System.Text.Encoding.UTF8;
            string outName = null, eqS = "", baseS = ""; bool noDefault = false; int seconds = 0;
            for (int i = 0; i < a.Length; i++)
            {
                if (a[i] == "--app") appExe = a[++i].ToLowerInvariant();
                else if (a[i] == "--eq") eqS = a[++i];
                else if (a[i] == "--base") baseS = a[++i];
                else if (a[i] == "--out") outName = a[++i];
                else if (a[i] == "--no-default") noDefault = true;
                else if (a[i] == "--seconds") seconds = int.Parse(a[++i]);
                else if (a[i] == "--gain") extraGain = (float)Math.Pow(10, double.Parse(a[++i], CultureInfo.InvariantCulture) / 20); // solo per le prove in silenzio
            }
            if (appExe != null && !appExe.EndsWith(".exe")) appExe += ".exe";
            if (Array.IndexOf(a, "--sessions") >= 0)
            {
                var miid = typeof(IAudioSessionManager2).GUID;
                foreach (var d in Dev.Outputs())
                {
                    Console.WriteLine("# " + Dev.Name(d));
                    object mo; if (d.Activate(ref miid, 23, IntPtr.Zero, out mo) != 0) continue;
                    IAudioSessionEnumerator se; if (((IAudioSessionManager2)mo).GetSessionEnumerator(out se) != 0) continue;
                    int n; se.GetCount(out n);
                    for (int k = 0; k < n; k++)
                    {
                        IAudioSessionControl2 s; se.GetSession(k, out s); int pid, st; s.GetProcessId(out pid); s.GetState(out st);
                        string nm = "?"; try { using (var p = Process.GetProcessById(pid)) nm = p.ProcessName; } catch { }
                        Console.WriteLine("   pid " + pid + " " + nm + " stato " + (st == 1 ? "ATTIVA" : st == 0 ? "inattiva" : "scaduta"));
                    }
                }
                return 0;
            }
            int ri = Array.IndexOf(a, "--record");
            if (ri >= 0) return Record(a[ri + 1], seconds > 0 ? seconds : 10);
            if (!noDefault && Process.GetProcessesByName("MinimalEQ").Length > 0)
            {
                Console.WriteLine("Chiudi MinimalEQ prima di usare il prototipo (icona vicino all'orologio -> Esci).");
                return 1;
            }

            var cable = Dev.Find("CABLE Input");
            if (cable == null) { Console.WriteLine("VB-CABLE non trovato."); return 1; }
            string cableId = Dev.Id(cable);
            var prev = new string[3]; for (int r = 0; r < 3; r++) prev[r] = Dev.DefaultId(r);
            IMMDevice outDev = outName != null ? Dev.Find(outName) : null;
            if (outDev == null && prev[0] != null && prev[0] != cableId) Dev.En.GetDevice(prev[0], out outDev);
            if (outDev == null) { Console.WriteLine("Uscita vera non trovata: usa --out \"nome\"."); return 1; }
            if (Dev.Id(outDev) == cableId) { Console.WriteLine("L'uscita vera non può essere CABLE Input."); return 1; }
            Console.WriteLine("Uscita vera (esclusiva): " + Dev.Name(outDev));

            var bBands = Eq.Parse(baseS); var aBands = Eq.Parse(eqS);
            baseEq = new Eq(bBands, Eq.AutoPre(bBands));
            // correzione dell'app: suo profilo + inverso della base (stesso trucco del motore di oggi con APO)
            makeCorr = () => new Eq(aBands.Concat(bBands.Select(b => new[] { b[0], -b[1], b[2] })).ToList(), Eq.AutoPre(aBands) - Eq.AutoPre(bBands));
            Console.WriteLine("App con profilo: " + (appExe ?? "(nessuna)") + "   EQ app: " + (eqS == "" ? "piatto" : eqS) + "   base: " + (baseS == "" ? "piatta" : baseS));

            Console.CancelKeyPress += (s, e) => { e.Cancel = true; quit = true; };
            bool switched = false;
            try
            {
                if (!noDefault)
                {
                    for (int r = 0; r < 3; r++) Dev.SetDefault(cableId, r);
                    switched = true;
                    Console.WriteLine("Uscita predefinita di Windows -> CABLE Input (alla fine si rimette com'era)");
                }
                all = new Cap(Process.GetCurrentProcess().Id, true, "TUTTO");
                all.Start();
                var outTh = new Thread(() => Render(outDev)) { IsBackground = true, Priority = ThreadPriority.Highest, Name = "uscita" };
                outTh.SetApartmentState(ApartmentState.MTA); outTh.Start();
                var volTh = new Thread(() => Volume(cable)) { IsBackground = true }; volTh.SetApartmentState(ApartmentState.MTA); volTh.Start();

                Console.WriteLine("In funzione. Ctrl+C per fermare.\n");
                var sw = Stopwatch.StartNew(); long lastLog = 0, lastScan = -10000, lastAlign = 0;
                while (!quit && (seconds == 0 || sw.ElapsedMilliseconds < seconds * 1000L))
                {
                    Thread.Sleep(100);
                    if (all.Error != null) { Console.WriteLine("Cattura TUTTO: " + all.Error); break; }
                    if (!outTh.IsAlive) { Console.WriteLine("Uscita: " + log); break; }
                    if (sw.ElapsedMilliseconds - lastScan >= 1000) { lastScan = sw.ElapsedMilliseconds; ScanApps(); }
                    if (sw.ElapsedMilliseconds - lastAlign >= 2000) { lastAlign = sw.ElapsedMilliseconds; CheckAlign(); }
                    if (sw.ElapsedMilliseconds - lastLog >= 3000)
                    {
                        lastLog = sw.ElapsedMilliseconds;
                        Console.WriteLine(string.Format(CultureInfo.InvariantCulture, "[{0,4}s] {1}  volume {2:0.00}{3}  buchi uscita {4}  aggiustamenti {5}  saturazioni {6}  app: {7}",
                            sw.ElapsedMilliseconds / 1000, log, volume, muted ? " (muto)" : "", underruns, adjusts, clipped,
                            apps.Count == 0 ? "-" : string.Join(", ", apps.Values.Select(c => c.Label + (c.Error != null ? " ERRORE " + c.Error : " spost. " + c.Offset + " buchi " + c.Gaps + (double.IsNaN(c.LastCancel) ? "" : " cancellazione " + c.LastCancel.ToString("0") + " dB"))))));
                        Func<Cap, string> rate = c => c.Label + " " + (c.FramesIn / c.Clock.Elapsed.TotalSeconds).ToString("0") + " frame/s, pacchetti non da 480: " + c.Big + "/" + c.Packets + ", flag " + c.Disc;
                        Console.WriteLine("        velocità: " + rate(all) + string.Concat(apps.Values.Select(c => "  |  " + rate(c))));
                    }
                }
            }
            finally
            {
                quit = true; Thread.Sleep(200);
                if (switched) { for (int r = 0; r < 3; r++) if (prev[r] != null) Dev.SetDefault(prev[r], r); Console.WriteLine("Uscita predefinita rimessa com'era."); }
                foreach (var c in apps.Values) c.Stop(); if (all != null) all.Stop();
            }
            return 0;
        }

        // Registra quello che riceverebbe chi guarda una condivisione dello schermo su Discord:
        // cattura "tutti i processi tranne Discord" e la salva in un file WAV da riascoltare.
        static int Record(string path, int seconds)
        {
            var dc = Process.GetProcessesByName("Discord");
            int pid = dc.Length > 0 ? dc.Min(p => p.Id) : Process.GetCurrentProcess().Id;
            // per la prova basta escludere un processo di Discord: interessa sentire le altre app, non Discord
            Console.WriteLine(dc.Length > 0 ? "Registro come Discord (escluso Discord) per " + seconds + " s..." : "Discord non è aperto: registro tutto tranne questo programma per " + seconds + " s...");
            var c = new Cap(pid, true, "spettatore"); c.Start();
            all = c;
            // con --app si cattura anche l'app da sola, per contare quante copie ne arrivano allo spettatore
            Cap x = null;
            if (appExe != null)
            {
                var sw0 = Stopwatch.StartNew(); while (c.Head < 4800 && sw0.ElapsedMilliseconds < 3000) Thread.Sleep(20);
                int apid = AppPids().FirstOrDefault();
                if (apid == 0) Console.WriteLine(appExe + " non ha audio aperto: niente confronto");
                else { x = new Cap(apid, false, appExe) { IndexOf = AllIndexOf }; x.Start(); }
            }
            Thread.Sleep(seconds * 1000 + 300); c.Stop(); if (x != null) x.Stop();
            if (c.Error != null) { Console.WriteLine("Errore: " + c.Error); return 1; }
            if (x != null) Console.WriteLine("cattura app: pid " + x.Pid + ", pacchetti " + x.Packets + ", fine " + x.Head + ", tutto fine " + c.Head + (x.Error != null ? ", errore " + x.Error : ""));
            if (x != null && x.Error == null && x.Head > 48000 * 3) Copies(c, x);
            long frames = Math.Min(c.Head, Cap.Size - 1);
            var buf = new float[frames * 2]; c.Read(c.Head - frames, buf, (int)frames);
            using (var w = new System.IO.BinaryWriter(System.IO.File.Create(path)))
            {
                int bytes = (int)frames * 4;
                w.Write("RIFF".ToCharArray()); w.Write(36 + bytes); w.Write("WAVEfmt ".ToCharArray()); w.Write(16); w.Write((short)1); w.Write((short)2);
                w.Write(48000); w.Write(48000 * 4); w.Write((short)4); w.Write((short)16); w.Write("data".ToCharArray()); w.Write(bytes);
                foreach (var s in buf) w.Write((short)Math.Max(-32767, Math.Min(32767, s * 32767)));
            }
            Console.WriteLine("Salvato: " + System.IO.Path.GetFullPath(path) + "  (" + (frames / 48000.0).ToString("0.0") + " s)");
            return 0;
        }

        // Quante copie dell'app arrivano allo spettatore: correlazione tra la registrazione e l'app da sola,
        // da 0 a 150 ms di ritardo. Una copia = un picco; audio doppio = un secondo picco più avanti.
        static void Copies(Cap v, Cap x)
        {
            // ritardi da -150 a +150 ms: lo "zero" tra le due catture può essere sfasato di un pacchetto
            const int N = 48000 * 2, M = 48000 * 150 / 1000, Len = N + 2 * M;
            long end = Math.Min(v.Head, x.Head) - 4800, start = end - Len;
            var V = new float[Len * 2]; var X = new float[Len * 2];
            v.Read(start, V, Len); x.Read(start, X, Len);
            var vm = new double[Len]; var xm = new double[Len];
            for (int i = 0; i < Len; i++) { vm[i] = V[i * 2] + V[i * 2 + 1]; xm[i] = X[i * 2] + X[i * 2 + 1]; }
            double ev = 0, ex = 0; for (int i = M; i < M + N; i++) { ev += vm[i] * vm[i]; ex += xm[i] * xm[i]; }
            if (ex < 1e-3) { Console.WriteLine("L'app era in silenzio durante la registrazione: niente confronto."); return; }
            Console.WriteLine(string.Format(CultureInfo.InvariantCulture, "livelli: registrazione {0:0.0} dBFS, app {1:0.0} dBFS", 10 * Math.Log10(ev / N / 4 + 1e-12), 10 * Math.Log10(ex / N / 4 + 1e-12)));
            var r = new double[2 * M + 1];
            for (int lag = -M; lag <= M; lag++)
            {
                double s = 0; for (int i = M; i < M + N; i++) s += vm[i] * xm[i - lag];
                r[lag + M] = Math.Abs(s / Math.Sqrt(ev * ex));
            }
            int p0 = 0; for (int i = 0; i < r.Length; i++) if (r[i] > r[p0]) p0 = i;                   // copia più forte
            int p1 = -1; for (int i = 0; i < r.Length; i++) if (Math.Abs(i - p0) > 240 && (p1 < 0 || r[i] > r[p1])) p1 = i; // la più forte oltre 5 ms da lì
            Console.WriteLine(string.Format(CultureInfo.InvariantCulture,
                "Copie di {0} nella registrazione:  principale a {1:0.0} ms (forza {2:0.00})   seconda più forte a {3:+0.0;-0.0} ms da quella (forza {4:0.00}, {5:0}%)",
                x.Label, (p0 - M) / 48.0, r[p0], (p1 - p0) / 48.0, r[p1], 100 * r[p1] / r[p0]));
            // prova decisiva: si toglie dalla registrazione l'app al ritardo principale (con il guadagno migliore).
            // Se arriva una sola copia resta solo il resto del PC (molto meno); se è doppia resta l'altra copia.
            int lag0 = p0 - M; double vx = 0, xx = 0;
            for (int i = M; i < M + N; i++) { vx += vm[i] * xm[i - lag0]; xx += xm[i - lag0] * xm[i - lag0]; }
            double gk = vx / xx, res = 0;
            for (int i = M; i < M + N; i++) { double d = vm[i] - gk * xm[i - lag0]; res += d * d; }
            double left = 10 * Math.Log10(res / ev + 1e-12);
            Console.WriteLine(string.Format(CultureInfo.InvariantCulture, "tolta la copia principale (guadagno {0:0.00}) resta {1:0.0} dB della registrazione", gk, left));
            Console.WriteLine(left < -20 ? "=> UNA SOLA COPIA (quello che resta è solo altro audio)" : left > -8 && r[p1] > 0.35 * r[p0] ? "=> AUDIO DOPPIO" : "=> incerto: c'è altro audio forte oltre all'app");
        }
        static List<int> AppPids()
        {
            var pids = new List<int>();
            var miid = typeof(IAudioSessionManager2).GUID;
            foreach (var d in Dev.Outputs())
            {
                object mo; if (d.Activate(ref miid, 23, IntPtr.Zero, out mo) != 0) continue;
                IAudioSessionEnumerator se; if (((IAudioSessionManager2)mo).GetSessionEnumerator(out se) != 0) continue;
                int n; se.GetCount(out n);
                for (int i = 0; i < n; i++)
                {
                    IAudioSessionControl2 s; se.GetSession(i, out s); int pid, st; s.GetProcessId(out pid); s.GetState(out st); if (pid == 0) continue;
                    try { using (var p = Process.GetProcessById(pid)) if ((p.ProcessName + ".exe").ToLowerInvariant() == appExe && !pids.Contains(pid)) { if (st == 1) pids.Insert(0, pid); else pids.Add(pid); } } catch { }
                }
            }
            return pids;
        }

        // processi dell'app che hanno una sessione audio (su qualsiasi uscita)
        static void ScanApps()
        {
            if (appExe == null || all.Head < 0) return;
            var pids = new HashSet<int>();
            var miid = typeof(IAudioSessionManager2).GUID;
            foreach (var d in Dev.Outputs())
            {
                object mo; if (d.Activate(ref miid, 23, IntPtr.Zero, out mo) != 0) continue;
                IAudioSessionEnumerator se; if (((IAudioSessionManager2)mo).GetSessionEnumerator(out se) != 0) continue;
                int c; se.GetCount(out c);
                for (int i = 0; i < c; i++)
                {
                    IAudioSessionControl2 s; se.GetSession(i, out s); int pid; s.GetProcessId(out pid); if (pid == 0) continue;
                    try { using (var p = Process.GetProcessById(pid)) if ((p.ProcessName + ".exe").ToLowerInvariant() == appExe) pids.Add(pid); } catch { }
                }
            }
            foreach (var pid in pids)
            {
                Cap c;
                if (apps.TryGetValue(pid, out c) && (c.Alive || c.Error != null)) continue;
                c = new Cap(pid, false, appExe + "#" + pid) { IndexOf = AllIndexOf };
                lock (corr) corr[pid] = makeCorr();
                lock (apps) apps[pid] = c;
                c.Start();
                Console.WriteLine("Cattura avviata: " + c.Label);
            }
            foreach (var pid in apps.Keys.ToList())
                if (!pids.Contains(pid)) { apps[pid].Stop(); lock (apps) apps.Remove(pid); Console.WriteLine("Cattura fermata: " + appExe + "#" + pid); }
        }

        // indice su TUTTO del pacchetto con l'orario più vicino (entro 5 ms), -1 se non c'è
        static int misses;
        static long AllIndexOf(long qpc)
        {
            lock (all)
            {
                long best = -1, bestD = long.MaxValue;
                foreach (var t in all.Times) { long d = Math.Abs(t[0] - qpc); if (d < bestD) { bestD = d; best = t[1]; } }
                // gli orari delle due catture possono differire fino a un pacchetto (10 ms): si prende il più
                // vicino entro 15 ms e l'eventuale pacchetto di sfasamento lo corregge CheckAlign
                if (bestD > 150000 && misses++ < 5) Console.WriteLine("  pacchetto app senza corrispondenza: distanza minima " + (bestD / 10000.0).ToString("0.00") + " ms, pacchetti di tutto " + all.Times.Count);
                return bestD <= 150000 ? best : -1;
            }
        }

        // Controllo: l'app sottratta da TUTTO deve sparire. Si prova a spostarla di ±1 pacchetto:
        // se così la differenza è molto più piccola, l'allineamento era sbagliato e si corregge.
        static void CheckAlign()
        {
            List<Cap> list; lock (apps) list = apps.Values.ToList();
            if (list.Count == 0) return;
            const int N = 9600; long end = all.Head - 4800; if (end < N) return;
            var A = new float[N * 2]; all.Read(end - N, A, N);
            var X = new float[N * 2];
            foreach (var c in list)
            {
                long keep = c.Offset, bestOff = keep; double keepRes = 0, bestRes = double.MaxValue, energy = 0;
                foreach (var off in new[] { keep, keep - 480, keep + 480 })
                {
                    c.Offset = off; c.Read(end - N, X, N);
                    double res = 0, e = 0; for (int i = 0; i < N * 2; i++) { double d = A[i] - X[i]; res += d * d; e += X[i] * X[i]; }
                    if (off == keep) { keepRes = res; energy = e; }
                    if (res < bestRes) { bestRes = res; bestOff = off; }
                }
                c.Offset = keep;
                if (energy < 1e-3) continue; // app in silenzio: niente da confrontare
                c.LastCancel = 10 * Math.Log10(energy / Math.Max(keepRes, 1e-12));
                // si corregge solo se l'altra posizione è nettamente migliore (4 volte meno residuo)
                // e solo se lo dicono due controlli di fila (niente avanti e indietro)
                if (bestOff != keep && bestRes * 4 < keepRes)
                {
                    if (c.PendingOff == bestOff) { c.Offset = bestOff; c.PendingOff = long.MinValue; Console.WriteLine("Allineamento di " + c.Label + " corretto di " + (bestOff - keep) + " frame"); }
                    else c.PendingOff = bestOff;
                }
                else c.PendingOff = long.MinValue;
            }
        }

        static void Volume(IMMDevice cable)
        {
            var iid = typeof(IAudioEndpointVolume).GUID; object o; if (cable.Activate(ref iid, 23, IntPtr.Zero, out o) != 0) return;
            var v = (IAudioEndpointVolume)o;
            while (!quit) { float db; bool m; if (v.GetMasterVolumeLevel(out db) == 0) volume = (float)Math.Pow(10, db / 20); if (v.GetMute(out m) == 0) muted = m; Thread.Sleep(50); }
        }

        static void Render(IMMDevice dev)
        {
            try
            {
                var iid = typeof(IAudioClient).GUID; object o; dev.Activate(ref iid, 23, IntPtr.Zero, out o); var cl = (IAudioClient)o;
                IntPtr fmt = IntPtr.Zero; int container = 0;
                foreach (var t in new[] { new[] { 32, 24 }, new[] { 24, 24 }, new[] { 16, 16 } })
                {
                    var f = Out.IntFormat(t[0], t[1]); IntPtr cc;
                    if (cl.IsFormatSupported(1, f, out cc) == 0) { fmt = f; container = t[0]; break; }
                    Marshal.FreeHGlobal(f);
                }
                if (fmt == IntPtr.Zero) throw new Exception("l'uscita non accetta la modalità esclusiva a 48 kHz");
                long period = 50000; // 5 ms
                var ev = new AutoResetEvent(false);
                int hr = cl.Initialize(1, 0x00040000, period, period, fmt, IntPtr.Zero);
                if (hr == unchecked((int)0x88890019)) // dimensione non allineata: si ricalcola e si riapre
                {
                    int fr; cl.GetBufferSize(out fr); period = (long)(10000000.0 * fr / 48000 + 0.5);
                    dev.Activate(ref iid, 23, IntPtr.Zero, out o); cl = (IAudioClient)o;
                    hr = cl.Initialize(1, 0x00040000, period, period, fmt, IntPtr.Zero);
                }
                // appena cambiata l'uscita predefinita le app ci mettono qualche secondo a lasciare il DAC: si riprova
                var waitSw = Stopwatch.StartNew();
                while (hr == unchecked((int)0x8889000A) && waitSw.ElapsedMilliseconds < 15000 && !quit)
                {
                    log = "aspetto che le app lascino l'uscita: " + string.Join(", ", SessionsOn(dev));
                    Thread.Sleep(500);
                    dev.Activate(ref iid, 23, IntPtr.Zero, out o); cl = (IAudioClient)o;
                    hr = cl.Initialize(1, 0x00040000, period, period, fmt, IntPtr.Zero);
                }
                if (hr == unchecked((int)0x8889000A)) throw new Exception("uscita ancora in uso da: " + string.Join(", ", SessionsOn(dev)));
                if (hr == unchecked((int)0x8889000E)) throw new Exception("modalità esclusiva non permessa (Proprietà dispositivo -> Avanzate)");
                if (hr != 0) throw new Exception("esclusiva: init 0x" + hr.ToString("X8"));
                cl.SetEventHandle(ev.SafeWaitHandle.DangerousGetHandle());
                int frames; cl.GetBufferSize(out frames);
                var riid = typeof(IAudioRenderClient).GUID; object so; cl.GetService(ref riid, out so); var rc = (IAudioRenderClient)so;
                int bytesPer = container / 8, block = bytesPer * 2;
                var mix = new float[frames * 2]; var x = new float[frames * 2]; var bytes = new byte[frames * block];
                // si parte un po' indietro rispetto all'ultimo pacchetto di TUTTO: assorbe il ritmo a blocchi da 10 ms
                // l'anticipo si misura come media (circa 1 s): TUTTO arriva a pacchetti da 10 ms e con ritardi
                // variabili, quindi il valore istantaneo salta e non va inseguito. Si corregge solo la deriva lenta.
                const int Lead = 48000 * 25 / 1000, Band = 48000 * 3 / 1000, Max = 48000 * 90 / 1000;
                long play = -1; double avg = Lead; int sinceAdj = 0;
                IntPtr d0; if (rc.GetBuffer(frames, out d0) == 0) rc.ReleaseBuffer(frames, 2); // primo buffer muto
                cl.Start();
                log = string.Format(CultureInfo.InvariantCulture, "esclusiva {0} bit, blocco {1:0.0} ms", container == 32 ? 24 : container, frames / 48.0);
                string baseLog = log;
                while (!quit)
                {
                    if (!ev.WaitOne(200)) throw new Exception("l'uscita non risponde (staccata?)");
                    long head = all.Head;
                    if (head < 0) { WriteSilence(rc, frames); continue; }
                    if (play < 0) { play = head - Lead; avg = Lead; }
                    long ahead = head - play;
                    if (ahead < frames || ahead > Max) { underruns++; play = head - Lead; avg = Lead; WriteSilence(rc, frames); continue; }
                    avg += (ahead - avg) * 0.005;
                    // orologi diversi (CABLE e DAC): al massimo 1 campione ogni 50 ms, solo se la media esce dai margini
                    int take = frames; sinceAdj++;
                    if (sinceAdj >= 10 && avg > Lead + Band) { play += 1; avg -= 1; adjusts++; sinceAdj = 0; }
                    else if (sinceAdj >= 10 && avg < Lead - Band) { take = frames - 1; avg += 1; adjusts++; sinceAdj = 0; }

                    all.Read(play, mix, take);
                    List<Cap> list; lock (apps) list = apps.Values.ToList();
                    foreach (var c in list)
                    {
                        c.Read(play, x, take);
                        Eq e; lock (corr) corr.TryGetValue(c.Pid, out e); if (e == null) continue;
                        for (int i = 0; i < take * 2; i++) mix[i] -= x[i];      // via l'originale
                        e.Run(x, take);
                        for (int i = 0; i < take * 2; i++) mix[i] += x[i];      // dentro la versione col suo EQ
                    }
                    baseEq.Run(mix, take);
                    if (take < frames) { mix[take * 2] = mix[take * 2 - 2]; mix[take * 2 + 1] = mix[take * 2 - 1]; } // ripete l'ultimo
                    play += take;
                    float g = muted ? 0 : volume * extraGain;
                    for (int i = 0; i < frames * 2; i++)
                    {
                        float s = mix[i] * g; if (s > 1) { s = 1; clipped++; } else if (s < -1) { s = -1; clipped++; }
                        if (container == 16) { short v = (short)(s * 32767); bytes[i * 2] = (byte)v; bytes[i * 2 + 1] = (byte)(v >> 8); }
                        else { int v = (int)(s * 8388607); int o2 = i * bytesPer; if (container == 32) { bytes[o2] = 0; o2++; } bytes[o2] = (byte)v; bytes[o2 + 1] = (byte)(v >> 8); bytes[o2 + 2] = (byte)(v >> 16); }
                    }
                    IntPtr data; if (rc.GetBuffer(frames, out data) != 0) continue;
                    Marshal.Copy(bytes, 0, data, bytes.Length); rc.ReleaseBuffer(frames, 0); written += frames;
                    log = baseLog + string.Format(CultureInfo.InvariantCulture, ", ritardo ~{0:0} ms", (head - play) / 48.0 + frames / 48.0 + 10);
                }
                cl.Stop();
            }
            catch (Exception ex) { log = "ERRORE: " + ex.Message; }
        }

        // app con una sessione attiva su quell'uscita (per dire chi la tiene occupata)
        static List<string> SessionsOn(IMMDevice d)
        {
            var l = new List<string>(); var miid = typeof(IAudioSessionManager2).GUID; object mo;
            if (d.Activate(ref miid, 23, IntPtr.Zero, out mo) != 0) return l;
            IAudioSessionEnumerator se; if (((IAudioSessionManager2)mo).GetSessionEnumerator(out se) != 0) return l;
            int n; se.GetCount(out n);
            for (int i = 0; i < n; i++)
            {
                IAudioSessionControl2 s; se.GetSession(i, out s); int pid, st; s.GetProcessId(out pid); s.GetState(out st);
                if (pid == 0 || st != 1) continue;
                try { using (var p = Process.GetProcessById(pid)) l.Add(p.ProcessName + ".exe"); } catch { }
            }
            return l.Distinct().ToList();
        }

        static void WriteSilence(IAudioRenderClient rc, int frames) { IntPtr d; if (rc.GetBuffer(frames, out d) == 0) rc.ReleaseBuffer(frames, 2); }
    }
}
