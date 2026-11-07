// Configurazione guidata: controlla cosa c'è sul PC e installa Equalizer APO / VB-CABLE.
//
//   Controllo (senza permessi): SetupInfo.Json() -> riga "sys" del comando serve
//     {"apo":{"installed":true,"version":"1.4.2","linked":true,"selector":false},
//      "outputs":[{"id":"{0.0.0.00000000}.{...}","name":"...","default":true,"apo":true,"cable":false}],
//      "cable":true}
//
//   MinimalEQHelper setup-apo <installer.exe>   installa Equalizer APO (/S) e lo collega a MinimalEQ
//   MinimalEQHelper setup-cable <pack.zip>      installa VB-CABLE (-i -h) e rimette le uscite/ingressi predefiniti
//   MinimalEQHelper devsel                      apre la scelta dei dispositivi di Equalizer APO
//
// Le installazioni chiedono una sola volta i permessi di amministratore (UAC). Il file scaricato
// viene copiato in una cartella che solo gli amministratori possono modificare e verificato LÌ
// (impronta pubblicata da Equalizer APO / firma digitale di VB-Audio), poi eseguito.
//
// Codici di uscita: 0 ok, 1 errore, 3 permessi negati, 4 file non verificato, 5 annullato/tempo scaduto

using System;
using System.Collections.Generic;
using System.Diagnostics;
using System.IO;
using System.IO.Compression;
using System.Linq;
using System.Runtime.InteropServices;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using System.Security.Principal;
using System.Text;
using System.Threading;
using Microsoft.Win32;

namespace MinimalEQHelper
{
    [ComImport, Guid("870AF99C-171D-4F9E-AF0D-E63DF40C2BC9")] class PolicyConfigClient { }

    // Interfaccia non documentata (usata da EarTrumpet, SoundSwitch...): cambia l'uscita predefinita
    [ComImport, Guid("F8679F50-850A-41CF-9C72-430F290290C8"), InterfaceType(ComInterfaceType.InterfaceIsIUnknown)]
    interface IPolicyConfig
    {
        [PreserveSig] int GetMixFormat(IntPtr a, IntPtr b);
        [PreserveSig] int GetDeviceFormat(IntPtr a, int b, IntPtr c);
        [PreserveSig] int ResetDeviceFormat(IntPtr a);
        [PreserveSig] int SetDeviceFormat(IntPtr a, IntPtr b, IntPtr c);
        [PreserveSig] int GetProcessingPeriod(IntPtr a, int b, IntPtr c, IntPtr d);
        [PreserveSig] int SetProcessingPeriod(IntPtr a, IntPtr b);
        [PreserveSig] int GetShareMode(IntPtr a, IntPtr b);
        [PreserveSig] int SetShareMode(IntPtr a, IntPtr b);
        [PreserveSig] int GetPropertyValue(IntPtr a, IntPtr b, IntPtr c);
        [PreserveSig] int SetPropertyValue(IntPtr a, IntPtr b, IntPtr c);
        [PreserveSig] int SetDefaultEndpoint([MarshalAs(UnmanagedType.LPWStr)] string id, int role);
        [PreserveSig] int SetEndpointVisibility(IntPtr a, int b);
    }

    static class Setup
    {
        const string ApoClsid = "{EACD2258-FCAC-4FF4-B36D-419E924A6D79}";
        // Equalizer APO 1.4.2 x64: impronta MD5 pubblicata dal progetto su SourceForge (feed ufficiale dei file)
        const string ApoInstallerMd5 = "410aab9749ae4673b950bc29a4eb226f";
        // Certificato con cui VB-Audio (Vincent Burel) firma i suoi programmi: nome e numero di registrazione
        static readonly string[] VbSigner = { "CN=BUREL VINCENT", "SERIALNUMBER=423 734 177" };

        // ---------- controllo (nessun permesso speciale) ----------

        static RegistryKey Hklm() { return RegistryKey.OpenBaseKey(RegistryHive.LocalMachine, RegistryView.Registry64); }

        public static string ApoInstallPath()
        {
            try
            {
                using (var k = Hklm().OpenSubKey(@"SOFTWARE\EqualizerAPO"))
                {
                    var p = k == null ? null : k.GetValue("InstallPath") as string;
                    if (p != null && File.Exists(Path.Combine(p, "EqualizerAPO.dll"))) return p;
                }
            }
            catch { }
            return null;
        }

        public static string ApoConfigPath()
        {
            try
            {
                using (var k = Hklm().OpenSubKey(@"SOFTWARE\EqualizerAPO"))
                {
                    var p = k == null ? null : k.GetValue("ConfigPath") as string;
                    if (p != null && Directory.Exists(p)) return p;
                }
            }
            catch { }
            return null;
        }

        // Equalizer APO è attivo su un'uscita se tra i suoi effetti (FxProperties) c'è la sua classe
        static bool ApoOnDevice(string deviceId)
        {
            int dot = deviceId.LastIndexOf('.');
            string guid = dot >= 0 ? deviceId.Substring(dot + 1) : deviceId;
            try
            {
                using (var k = Hklm().OpenSubKey(@"SOFTWARE\Microsoft\Windows\CurrentVersion\MMDevices\Audio\Render\" + guid + @"\FxProperties"))
                {
                    if (k == null) return false;
                    foreach (var name in k.GetValueNames())
                    {
                        var v = k.GetValue(name);
                        var s = v as string;
                        if (s != null && s.IndexOf(ApoClsid, StringComparison.OrdinalIgnoreCase) >= 0) return true;
                        var arr = v as string[];
                        if (arr != null && arr.Any(x => x != null && x.IndexOf(ApoClsid, StringComparison.OrdinalIgnoreCase) >= 0)) return true;
                    }
                }
            }
            catch { }
            return false;
        }

        static bool IsCable(string name) { return name.IndexOf("VB-Audio Virtual Cable", StringComparison.OrdinalIgnoreCase) >= 0 || name.StartsWith("CABLE Input", StringComparison.OrdinalIgnoreCase); }

        static readonly Dictionary<string, string> names = new Dictionary<string, string>();

        public static string Json()
        {
            var sb = new StringBuilder(512);
            string install = ApoInstallPath();
            string version = "";
            if (install != null)
            {
                try { version = FileVersionInfo.GetVersionInfo(Path.Combine(install, "EqualizerAPO.dll")).ProductVersion ?? ""; } catch { }
            }
            string cfg = ApoConfigPath();
            bool linked = cfg != null && Program.Linked(cfg);
            bool selector = Process.GetProcessesByName("DeviceSelector").Length > 0 || Process.GetProcessesByName("Configurator").Length > 0;
            sb.Append("{\"apo\":{\"installed\":").Append(install != null ? "true" : "false")
              .Append(",\"version\":").Append(Program.Json(version))
              .Append(",\"linked\":").Append(linked ? "true" : "false")
              .Append(",\"selector\":").Append(selector ? "true" : "false").Append("},\"outputs\":[");

            bool cable = false, first = true;
            var en = (IMMDeviceEnumerator)new MMDeviceEnumeratorCom();
            try
            {
                string defId = null;
                IMMDevice def;
                if (en.GetDefaultAudioEndpoint(0, 0, out def) == 0) { def.GetId(out defId); Marshal.ReleaseComObject(def); }
                IMMDeviceCollection devs;
                if (en.EnumAudioEndpoints(0, 1, out devs) == 0)
                {
                    int n; devs.GetCount(out n);
                    for (int i = 0; i < n; i++)
                    {
                        IMMDevice dev;
                        if (devs.Item(i, out dev) != 0) continue;
                        try
                        {
                            string id; dev.GetId(out id);
                            string name;
                            if (!names.TryGetValue(id, out name)) { name = ChannelEngine.FriendlyName(dev) ?? id; names[id] = name; }
                            bool isCable = IsCable(name);
                            cable |= isCable;
                            if (!first) sb.Append(',');
                            first = false;
                            sb.Append("{\"id\":").Append(Program.Json(id))
                              .Append(",\"name\":").Append(Program.Json(name))
                              .Append(",\"default\":").Append(id == defId ? "true" : "false")
                              .Append(",\"apo\":").Append(ApoOnDevice(id) ? "true" : "false")
                              .Append(",\"cable\":").Append(isCable ? "true" : "false").Append('}');
                        }
                        finally { Marshal.ReleaseComObject(dev); }
                    }
                    Marshal.ReleaseComObject(devs);
                }
            }
            finally { Marshal.ReleaseComObject(en); }
            return sb.Append("],\"cable\":").Append(cable ? "true" : "false").Append('}').ToString();
        }

        // ---------- permessi di amministratore ----------

        static bool IsAdmin()
        {
            using (var id = WindowsIdentity.GetCurrent()) return new WindowsPrincipal(id).IsInRole(WindowsBuiltInRole.Administrator);
        }

        // Riavvia l'helper come amministratore (una richiesta UAC) e ne restituisce il codice di uscita
        static int Elevated(string args)
        {
            try
            {
                var psi = new ProcessStartInfo(Process.GetCurrentProcess().MainModule.FileName, args);
                psi.Verb = "runas";
                psi.UseShellExecute = true;
                psi.WindowStyle = ProcessWindowStyle.Hidden;
                using (var pr = Process.Start(psi)) { pr.WaitForExit(); return pr.ExitCode; }
            }
            catch (System.ComponentModel.Win32Exception) { return 3; } // l'utente ha detto no
            catch { return 1; }
        }

        static string Quote(string s) { return "\"" + s.Replace("\"", "") + "\""; }

        // Cartella in %windir%\Temp creata dall'amministratore: un programma senza permessi non può cambiarne il contenuto
        static string SafeDir()
        {
            string root = Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "Temp");
            string dir = Path.Combine(root, "MinimalEQ-setup-" + Guid.NewGuid().ToString("N"));
            Directory.CreateDirectory(dir);
            return dir;
        }

        static void TryDelete(string dir) { try { Directory.Delete(dir, true); } catch { } }

        static bool RunAndWait(string exe, string args, string cwd, int timeoutMs)
        {
            var psi = new ProcessStartInfo(exe, args);
            psi.UseShellExecute = false;
            psi.WorkingDirectory = cwd;
            psi.CreateNoWindow = true;
            using (var pr = Process.Start(psi))
            {
                if (!pr.WaitForExit(timeoutMs)) return false;
                return true;
            }
        }

        // ---------- Equalizer APO ----------

        public static int SetupApo(string installer)
        {
            if (!File.Exists(installer)) return 1;
            string sid = WindowsIdentity.GetCurrent().User.Value;
            if (IsAdmin()) return SetupApoAdmin(sid, installer);
            return Elevated("setup-apo-admin " + sid + " " + Quote(installer));
        }

        public static int SetupApoAdmin(string sid, string installer)
        {
            string dir = null;
            try
            {
                // copia + verifica nella cartella protetta: si esegue esattamente il file controllato
                byte[] data = File.ReadAllBytes(installer);
                string md5;
                using (var h = MD5.Create()) md5 = BitConverter.ToString(h.ComputeHash(data)).Replace("-", "").ToLowerInvariant();
                if (md5 != ApoInstallerMd5) return 4;
                dir = SafeDir();
                string exe = Path.Combine(dir, "EqualizerAPO-x64-1.4.2.exe");
                File.WriteAllBytes(exe, data);

                // /S = senza domande. Alla fine Equalizer APO apre da solo la scelta dei dispositivi
                // e aspetta che l'utente la chiuda (MinimalEQ intanto spiega cosa spuntare).
                if (!RunAndWait(exe, "/S", dir, 30 * 60 * 1000)) return 5;
                string cfg = ApoConfigPath();
                if (cfg == null) return 1;
                Program.DoLink(sid, cfg);
                return 0;
            }
            catch { return 1; }
            finally { if (dir != null) TryDelete(dir); }
        }

        // La scelta dei dispositivi di Equalizer APO chiede da sola i permessi (UAC)
        public static int OpenDeviceSelector()
        {
            string install = ApoInstallPath();
            if (install == null) return 1;
            string exe = Path.Combine(install, "DeviceSelector.exe");
            if (!File.Exists(exe)) exe = Path.Combine(install, "Configurator.exe");
            if (!File.Exists(exe)) return 1;
            try
            {
                var psi = new ProcessStartInfo(exe);
                psi.UseShellExecute = true;
                psi.Verb = "runas";
                psi.WorkingDirectory = install;
                Process.Start(psi).Dispose();
                return 0;
            }
            catch (System.ComponentModel.Win32Exception) { return 3; }
            catch { return 1; }
        }

        // ---------- VB-CABLE ----------

        public static int SetupCable(string zip)
        {
            if (!File.Exists(zip)) return 1;
            // le uscite/ingressi predefiniti si leggono qui (sessione dell'utente) e si passano all'amministratore
            string defaults = string.Join(",", DefaultIds());
            if (IsAdmin()) return SetupCableAdmin(zip, defaults);
            return Elevated("setup-cable-admin " + Quote(zip) + " " + Quote(defaults));
        }

        // 6 valori: uscita (console, multimedia, comunicazioni), poi ingresso (stessi ruoli); "" = nessuno
        static List<string> DefaultIds()
        {
            var list = new List<string>();
            var en = (IMMDeviceEnumerator)new MMDeviceEnumeratorCom();
            try
            {
                for (int flow = 0; flow < 2; flow++)
                    for (int role = 0; role < 3; role++)
                    {
                        IMMDevice d; string id = "";
                        if (en.GetDefaultAudioEndpoint(flow, role, out d) == 0) { d.GetId(out id); Marshal.ReleaseComObject(d); }
                        list.Add(id ?? "");
                    }
            }
            finally { Marshal.ReleaseComObject(en); }
            return list;
        }

        static void RestoreDefaults(string[] wanted)
        {
            if (wanted.Length != 6) return;
            var now = DefaultIds();
            IPolicyConfig pc = null;
            try
            {
                for (int i = 0; i < 6; i++)
                {
                    if (wanted[i].Length == 0 || wanted[i] == now[i]) continue;
                    if (pc == null) pc = (IPolicyConfig)new PolicyConfigClient();
                    pc.SetDefaultEndpoint(wanted[i], i % 3);
                }
            }
            catch { }
            finally { if (pc != null) Marshal.ReleaseComObject(pc); }
        }

        public static int SetupCableAdmin(string zip, string defaults)
        {
            string dir = null;
            var wanted = defaults.Split(',');
            try
            {
                dir = SafeDir();
                string copy = Path.Combine(dir, "pack.zip");
                File.Copy(zip, copy);
                string files = Path.Combine(dir, "pack");
                ZipFile.ExtractToDirectory(copy, files);
                // Windows su ARM64 ha la cartella SysArm32 (anche visto da un programma x64 emulato)
                bool arm = Directory.Exists(Path.Combine(Environment.GetFolderPath(Environment.SpecialFolder.Windows), "SysArm32"));
                string exe = null;
                if (arm) exe = Directory.GetFiles(files, "VBCABLE_Setup_ARM64.exe", SearchOption.AllDirectories).FirstOrDefault();
                if (exe == null) exe = Directory.GetFiles(files, "VBCABLE_Setup_x64.exe", SearchOption.AllDirectories).FirstOrDefault();
                if (exe == null || !SignedBy(exe, VbSigner)) return 4;

                // -i = installa, -h = senza finestre (Windows può comunque chiedere conferma per il driver)
                if (!RunAndWait(exe, "-i -h", Path.GetDirectoryName(exe), 10 * 60 * 1000)) return 5;

                // Windows a volte rende predefinito il nuovo cavo (anche come microfono): si rimette com'era,
                // più volte per qualche secondo perché il cambio può arrivare in ritardo
                for (int i = 0; i < 12; i++) { RestoreDefaults(wanted); Thread.Sleep(1000); }
                return 0;
            }
            catch { return 1; }
            finally { if (dir != null) TryDelete(dir); }
        }

        // ---------- prima configurazione automatica ----------

        // Equalizer APO e VB-CABLE insieme, con UNA sola richiesta di permessi: e' la prima
        // configurazione che MinimalEQ fa da solo al primo avvio. "-" = quel pezzo non serve.
        // Codici: 0 = fatto, 10 = Equalizer APO installato ma VB-CABLE no, altrimenti l'errore di APO.
        public static int SetupAll(string apoInstaller, string cableZip)
        {
            bool wantApo = apoInstaller != "-";
            bool wantCable = cableZip != "-";
            if (!wantApo && !wantCable) return 0;
            if (wantApo && !File.Exists(apoInstaller)) return 1;
            if (wantCable && !File.Exists(cableZip)) return 1;
            string sid = WindowsIdentity.GetCurrent().User.Value;
            // le uscite predefinite si leggono qui, nella sessione dell'utente, e si passano all'amministratore
            string defaults = string.Join(",", DefaultIds());
            if (IsAdmin()) return SetupAllAdmin(sid, apoInstaller, cableZip, defaults);
            return Elevated("setup-all-admin " + sid + " " + Quote(apoInstaller) + " " + Quote(cableZip) + " " + Quote(defaults));
        }

        public static int SetupAllAdmin(string sid, string apoInstaller, string cableZip, string defaults)
        {
            if (apoInstaller != "-")
            {
                int r = SetupApoAdmin(sid, apoInstaller);
                if (r != 0) return r;
            }
            if (cableZip != "-" && SetupCableAdmin(cableZip, defaults) != 0) return 10;
            return 0;
        }

        // ---------- firma digitale ----------

        [StructLayout(LayoutKind.Sequential, CharSet = CharSet.Unicode)]
        struct WinTrustFileInfo
        {
            public int cbStruct;
            public string pcwszFilePath;
            public IntPtr hFile;
            public IntPtr pgKnownSubject;
        }

        [StructLayout(LayoutKind.Sequential)]
        struct WinTrustData
        {
            public int cbStruct;
            public IntPtr pPolicyCallbackData;
            public IntPtr pSIPClientData;
            public int dwUIChoice;
            public int fdwRevocationChecks;
            public int dwUnionChoice;
            public IntPtr pFile;
            public int dwStateAction;
            public IntPtr hWVTStateData;
            public IntPtr pwszURLReference;
            public int dwProvFlags;
            public int dwUIContext;
            public IntPtr pSignatureSettings;
        }

        [DllImport("wintrust.dll", CharSet = CharSet.Unicode)]
        static extern int WinVerifyTrust(IntPtr hwnd, ref Guid action, ref WinTrustData data);

        // Firma valida (Windows la riconosce) e il certificato contiene tutte le parti indicate
        static bool SignedBy(string file, string[] required)
        {
            var info = new WinTrustFileInfo { cbStruct = Marshal.SizeOf(typeof(WinTrustFileInfo)), pcwszFilePath = file };
            IntPtr pInfo = Marshal.AllocHGlobal(Marshal.SizeOf(info));
            try
            {
                Marshal.StructureToPtr(info, pInfo, false);
                var data = new WinTrustData
                {
                    cbStruct = Marshal.SizeOf(typeof(WinTrustData)),
                    dwUIChoice = 2,      // nessuna finestra
                    dwUnionChoice = 1,   // file
                    pFile = pInfo,
                };
                var action = new Guid("00AAC56B-CD44-11d0-8CC2-00C04FC295EE"); // WINTRUST_ACTION_GENERIC_VERIFY_V2
                if (WinVerifyTrust(IntPtr.Zero, ref action, ref data) != 0) return false;
                string subject = new X509Certificate2(X509Certificate.CreateFromSignedFile(file)).Subject;
                return required.All(s => subject.IndexOf(s, StringComparison.OrdinalIgnoreCase) >= 0);
            }
            catch { return false; }
            finally
            {
                Marshal.DestroyStructure(pInfo, typeof(WinTrustFileInfo));
                Marshal.FreeHGlobal(pInfo);
            }
        }

        // Solo per controllo manuale: MinimalEQHelper signer <file> -> soggetto della firma e validità
        public static int PrintSigner(string file)
        {
            try
            {
                string subject = new X509Certificate2(X509Certificate.CreateFromSignedFile(file)).Subject;
                Console.WriteLine(subject + " | valid=" + SignedBy(file, new[] { "" }) + " | vb-audio=" + SignedBy(file, VbSigner));
                return 0;
            }
            catch (Exception e) { Console.WriteLine(e.Message); return 1; }
        }
    }
}
