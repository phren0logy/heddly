using System;
using System.IO;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Input;
using System.Windows.Interop;

namespace Heddly {
    sealed partial class Desktop {
        // Drive the Win32 notification locally. Never register a system-wide key.
        public Picker Shortcut() {
            var message = new MSG { message = 0x312, wParam = new IntPtr(Hotkey) };
            ComponentDispatcher.ThreadPreprocessMessage += HotkeyMessage;
            try {
                if (!ComponentDispatcher.RaiseThreadMessage(ref message) || current == null)
                    throw new Exception("Hotkey did not open the picker");
                return current;
            } finally {
                ComponentDispatcher.ThreadPreprocessMessage -= HotkeyMessage;
            }
        }
    }

    sealed partial class Picker {
        static void Require(bool ok, string why) {
            if (!ok) throw new Exception(why);
        }
        async Task Until(Func<bool> condition) {
            var end = DateTime.UtcNow.AddSeconds(6);
            while (!condition()) {
                Require(DateTime.UtcNow < end, "Timeout: " + status.Text);
                await Task.Delay(20);
            }
        }
        async Task Exercise(string[] request, Desktop desktop) {
            if (request[0] == "browse") {
                await Until(() => results.Items.Count > 0);
                query.Text = "unrelated";
                query.Text = "ktch";
                await Until(() => results.SelectedItem is Row &&
                    ((Row)results.SelectedItem).Detail.Contains("home/kitchen"));
                Require(desktop.Shortcut() == this && query.Text == "ktch", "Shortcut cleared search");
                Handle(Key.Enter,ModifierKeys.Control,false);
                await Until(() => editing && results.Items.Count > 0);
                Require(tags.Contains("home/kitchen"),"Edit lost tags");
                Handle(Key.Enter,ModifierKeys.None,true);
                Require(tags.Contains("home/kitchen"),"Repeat toggled a tag");
                Handle(Key.Enter,ModifierKeys.None,false);
                Require(!tags.Contains("home/kitchen"),"Did not stage removal");
                query.Text = "partial";
                Require(desktop.Shortcut() == this && editing && query.Text == "partial" &&
                        !tags.Contains("home/kitchen"),"Shortcut reset unsaved edit");
                Handle(Key.Escape,ModifierKeys.None,false);
            } else {
                Begin(request[0],request[1]);
                await Until(() => editing && !busy);
                Require(target.Text == request[1], "Wrong target " + target.Text);
                query.Text = "home/kitchen";
                await Until(() => results.Items.Count == 1);
                Handle(Key.Enter,ModifierKeys.Control,false);
                Require(!busy && !closed,"Saved a partial query");
                Handle(Key.Enter,ModifierKeys.None,false);
                Require(tags.Contains("home/kitchen"),"Tag missing");
                Handle(Key.Enter,ModifierKeys.Control,false);
            }
            await Until(() => closed);
        }
        async Task Probe(string token, string[] request, Desktop desktop) {
            var folder = Environment.GetEnvironmentVariable("PANEL_TEST_DIR");
            var visible = Environment.GetEnvironmentVariable("HEDDLY_WINDOW") == "visible";
            Require(Path.Combine(folder, "test.db") == Environment.GetEnvironmentVariable("HEDDLY_DB"), "Wrong database");
            if (visible) {
                Require(Environment.UserName.Equals("heddly-test", StringComparison.OrdinalIgnoreCase), "Wrong account");
                Window.Show();
                Window.Activate();
            }
            Func<bool> focused = () => !visible || (Window.IsActive && query.IsKeyboardFocused);
            Func<bool> matches = () => results.Items.Count == 1 && ((Row)results.Items[0]).Name == token + ".txt";
            await Until(() => matches() && focused());
            File.WriteAllText(Path.Combine(folder, "ready.tmp"), token);
            File.Move(Path.Combine(folder, "ready.tmp"), Path.Combine(folder, "ready"));
            await Until(() => !focused() || File.Exists(Path.Combine(folder, "go")));
            Require(focused(), "Lost picker focus");
            query.Text = token;
            await Until(() => !focused() || matches());
            Require(focused(), "Lost picker focus");
            var decision = File.ReadAllText(Path.Combine(folder, "go"));
            Require(decision == "cancel" || decision == "save", "Unexpected action");
            Require(request[0] == "file" && Path.GetDirectoryName(request[1]) == folder, "Invalid file");
            Begin(request[0], request[1]);
            await Until(() => editing && !busy && results.Items.Count == 1);
            Require(focused() && target.Text == request[1] && tags.Count == 0, "Wrong file or focus");
            Handle(Key.Enter, ModifierKeys.None, false);
            query.Text = "part";
            Require(desktop.Shortcut() == this && focused() && query.Text == "part" &&
                    tags.Count == 1 && tags.Contains("desktop"), "Lost pending edit");
            query.Text += "ial";
            await Until(() => results.Items.Count == 1);
            Require(focused() && query.Text == "partial", "Lost focus after resume");
            if (decision == "save") {
                query.Clear();
                Handle(Key.Enter, ModifierKeys.Control, false);
            } else Handle(Key.Escape, ModifierKeys.None, false);
            await Until(() => closed);
            File.WriteAllText(Path.Combine(folder, "passed"), "ok");
        }

        public static int Check(Application app, string[] request) {
            var result = 1;
            Require(!String.IsNullOrEmpty(Environment.GetEnvironmentVariable("HEDDLY_DB")), "Private database required");
            app.Dispatcher.BeginInvoke(new Action(async () => {
                try {
                    using (var desktop = new Desktop()) {
                        var token = Environment.GetEnvironmentVariable("HEDDLY_PROBE");
                        if (token != null) await desktop.Shortcut().Probe(token, request, desktop);
                        else {
                            var panel = request[0] == "browse" ? desktop.Shortcut() : new Picker();
                            await panel.Exercise(request, desktop);
                        }
                    }
                    result = 0;
                }
                catch (Exception ex) { Console.Error.WriteLine(ex); }
                app.Shutdown();
            }));
            app.Run();
            return result;
        }
    }
}
