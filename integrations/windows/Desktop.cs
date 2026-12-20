using System;
using System.Diagnostics;
using System.IO;
using System.Runtime.InteropServices;
using System.Text;
using System.Web.Script.Serialization;
using System.Windows;
using System.Windows.Interop;
using Forms = System.Windows.Forms;
using Json = System.Collections.Generic.Dictionary<string, object>;

namespace Heddly {
    sealed partial class Desktop : IDisposable {
        [DllImport("user32.dll")] static extern bool RegisterHotKey(IntPtr hwnd, int id, uint mods, uint key);
        [DllImport("user32.dll")] static extern bool UnregisterHotKey(IntPtr hwnd, int id);
        const int Hotkey = 0x4844;
        Forms.NotifyIcon tray;
        Process sync;
        Picker current;
        bool registered;

        static string[] Request(string[] args) {
            if (args.Length == 0) return new[] {"browse", ""};
            if (args.Length == 1 && args[0] == "--notes") return new[] {"notes", ""};
            if (args.Length == 2 && args[0] == "--file" && Path.IsPathRooted(args[1]))
                return new[] {"file", args[1]};
            if (args.Length == 1 && args[0] == "--summon") {
                using (var reader = new StreamReader(Console.OpenStandardInput(), new UTF8Encoding(false,true))) {
                    var data = new JavaScriptSerializer { MaxJsonLength = 65536 }.Deserialize<Json>(reader.ReadToEnd());
                    if ((string)data["db"] != Environment.GetEnvironmentVariable("HEDDLY_DB"))
                        throw new InvalidDataException("Library mismatch.");
                    var kind = (string)data["kind"];
                    if (kind == "browse" || kind == "notes") return new[] {kind,""};
                    if (kind == "file" || kind == "url" || kind == "app" || kind == "draft")
                        return new[] {kind, (string)data["target"]};
                }
            }
            throw new InvalidDataException("Choose one local file or open Heddly without arguments.");
        }

        [STAThread]
        public static int Main(string[] args) {
            try {
                var request = Request(args);
                var app = new Application { ShutdownMode = ShutdownMode.OnExplicitShutdown };
#if PANEL_TEST
                return Picker.Check(app, request);
#else
                using (var desktop = new Desktop()) {
                    if (args.Length == 0) desktop.Resident();
                    else app.ShutdownMode = ShutdownMode.OnLastWindowClose;
                    desktop.Show(request);
                    return app.Run();
                }
#endif
            } catch (Exception error) {
#if PANEL_TEST
                Console.Error.WriteLine(error);
#else
                MessageBox.Show(error.Message, "Heddly", MessageBoxButton.OK, MessageBoxImage.Error);
#endif
                return 1;
            }
        }

        void Resident() {
            registered = RegisterHotKey(IntPtr.Zero, Hotkey, 0x4003, 0x59); // Ctrl+Alt+Y, no repeat
            ComponentDispatcher.ThreadPreprocessMessage += HotkeyMessage;
            var menu = new Forms.ContextMenuStrip();
            menu.Items.Add(registered ? "Search Heddly    Ctrl+Alt+Y" : "Search Heddly", null, (s,e) => Show(null));
            menu.Items.Add("Quit Heddly", null, (s,e) => {
                if (current != null) current.Window.Close();
                if (current == null) Application.Current.Shutdown();
            });
            tray = new Forms.NotifyIcon {
                Icon = System.Drawing.Icon.ExtractAssociatedIcon(Forms.Application.ExecutablePath), Text = "Heddly",
                ContextMenuStrip = menu, Visible = true
            };
            tray.MouseClick += (s,e) => { if (e.Button == Forms.MouseButtons.Left) Show(null); };
        }

        void HotkeyMessage(ref MSG msg, ref bool handled) {
            if (msg.message == 0x312 && msg.wParam.ToInt32() == Hotkey) {
                handled = true;
                Show(null);
            }
        }

        void Show(string[] request) {
            if (current == null) {
                current = new Picker();
                current.Window.Closed += (s,e) => current = null;
#if !PANEL_TEST
                current.Window.Show();
#endif
                if (tray != null && String.IsNullOrEmpty(Environment.GetEnvironmentVariable("HEDDLY_DB")))
                    current.Ready = StartSync;
                current.Begin(request == null ? "browse" : request[0], request == null ? "" : request[1]);
            }
            if (current.Window.WindowState == WindowState.Minimized) current.Window.WindowState = WindowState.Normal;
#if !PANEL_TEST
            current.Window.Activate();
#endif
        }

        void StartSync() {
            if (sync != null && !sync.HasExited) return;
            if (sync != null) sync.Dispose();
            sync = Worker.Start("sync run");
            sync.BeginOutputReadLine();
        }

        public void Dispose() {
            if (registered) UnregisterHotKey(IntPtr.Zero, Hotkey);
            ComponentDispatcher.ThreadPreprocessMessage -= HotkeyMessage;
            if (tray != null) tray.Dispose();
            if (sync != null) {
                try { if (!sync.HasExited) sync.Kill(); }
                catch (InvalidOperationException) {}
                sync.Dispose();
            }
        }
    }
}
