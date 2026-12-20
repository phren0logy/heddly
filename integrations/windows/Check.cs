using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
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
        Task Until(Func<bool> condition) { return Until(condition, 6); }
        async Task Until(Func<bool> condition, int seconds) {
            var end = DateTime.UtcNow.AddSeconds(seconds);
            while (!condition()) {
                Require(DateTime.UtcNow < end, "Timeout: " + status.Text);
                await Task.Delay(20);
            }
        }
        Row Selected { get { return results.SelectedItem as Row; } }
        IEnumerable<Row> Rows { get { return results.Items.Cast<Row>(); } }

        // The notes folder on a synthetic fixture: choose it, filter by tag,
        // follow inbound changes, guard a vanished note, review, propose.
        async Task ExerciseNotes() {
            var folder = Environment.GetEnvironmentVariable("PANEL_NOTES");
            Require(!String.IsNullOrEmpty(folder), "PANEL_NOTES required");
            var kit = File.ReadAllBytes(Path.Combine(folder, "kit.md"));
            Begin("notes", "");
            await Until(() => notes == "list" && !busy && status.Text.Contains("Choose a notes folder"));
            query.Text = folder;
            Handle(Key.Enter, ModifierKeys.None, false);
            await Until(() => notesFolder == folder && results.Items.Count == 4 && status.Text.Contains("4 of 4 notes"));
            // Status: this device's reading and other devices on their own
            // lines. No Syncthing here, so nothing claims delivery.
            Require(status.Text.Contains("This device: folder read") && status.Text.Contains("Other devices: none seen"), "Status: " + status.Text);
            Require(!status.Text.Contains("umbrella") && !Rows.Any(r => r.Detail.Contains("umbrella")), "Note text reached the picker");
            var old = Rows.First(r => r.Id == "old.md");
            Require(old.Detail.Contains("deprecated") && old.Detail.Contains("replaced by orchard.md"), "Missing replacement: " + old.Detail);
            query.Text = "syn";
            await Until(() => status.Text.Contains("Tab to filter by sync"));
            Handle(Key.Tab, ModifierKeys.None, false);
            await Until(() => tags.SequenceEqual(new[] {"sync"}) && Rows.Select(r => r.Id).SequenceEqual(new[] {"orchard.md", "old.md"}));
            Handle(Key.Down, ModifierKeys.None, false);
            Require(Selected.Id == "old.md", "Down did not move");
            // Inbound changes appear by themselves; the highlight stays on its note.
            File.WriteAllText(Path.Combine(folder, "arrived.md"), "---\ntype: Note\ntitle: Arrived\ntags: [sync]\n---\nNew from the phone.\n");
            File.WriteAllText(Path.Combine(folder, "orchard.sync-conflict-20261219-101010-ABCDEFG.md"), "---\ntype: Project\ntitle: Orchard\ntags: [sync]\n---\nOther text.\n");
            await Until(() => Rows.Any(r => r.Id == "arrived.md") && Selected.Id == "old.md" &&
                Rows.First(r => r.Id == "orchard.md").Detail.Contains("has conflicting copies"), 15);
            // A copy whose original is gone and names differing only in case
            // are counted on the review line; nothing is changed. Windows
            // folders usually ignore case, so the clash may not form here.
            File.WriteAllText(Path.Combine(folder, "gone.sync-conflict-20261219-101010-ABCDEFG.md"), "---\ntype: Note\ntitle: Gone\n---\nKept.\n");
            await Until(() => status.Text.Contains("2 conflicting copies (1 with the original missing)") &&
                status.Text.Contains("open Review") && help.Text.Contains("Ctrl+R Review ("), 15);
            File.Delete(Path.Combine(folder, "gone.sync-conflict-20261219-101010-ABCDEFG.md"));
            await Until(() => status.Text.Contains("1 conflicting copy") && !status.Text.Contains("original missing"), 15);
            // The highlighted note disappears: Enter only warns, it never opens another.
            File.Delete(Path.Combine(folder, "old.md"));
            await Until(() => !Rows.Any(r => r.Id == "old.md") && notesMoved, 15);
            Handle(Key.Enter, ModifierKeys.None, false);
            Require(!closed && !busy && status.Text.Contains("list changed"), "Opened another note: " + status.Text);
            // Review lists conflicts, drafts and overdue notes.
            Handle(Key.R, ModifierKeys.Control, false);
            await Until(() => notes == "review" && Rows.Any(r => r.Name.StartsWith("Conflicting copy: orchard.sync-conflict")) &&
                Rows.Any(r => r.Name == "Overdue: trial.md"));
            Handle(Key.Escape, ModifierKeys.None, false);
            // A draft proposal about the highlighted note, saved under Proposals.
            query.Text = "orchard.md";
            await Until(() => notes == "list" && results.Items.Count == 1 && Selected.Id == "orchard.md");
            Handle(Key.N, ModifierKeys.Control, false);
            await Until(() => notes == "new" && results.Items.Count == 2);
            Handle(Key.Down, ModifierKeys.None, false);
            query.Text = "Send reminder";
            Require(Selected.Id == "propose", "Typing reset the choice");
            Handle(Key.Enter, ModifierKeys.None, false);
            await Until(() => notes == "list" && !busy && status.Text.Contains("Saved Proposals/send-reminder-") &&
                status.Text.Contains("no sync peers"));
            var proposal = File.ReadAllLines(Directory.GetFiles(Path.Combine(folder, "Proposals"), "send-reminder-*.md").Single());
            Require(proposal.Contains("status: draft") && proposal.Contains("  - resource: \"../orchard.md\"") &&
                proposal.Contains("tags: [\"sync\"]"), "Wrong proposal: " + String.Join("|", proposal));
            Require(File.ReadAllBytes(Path.Combine(folder, "kit.md")).SequenceEqual(kit), "kit.md changed");
            Handle(Key.Escape, ModifierKeys.None, false);
            Require(notes == null, "Escape did not leave notes");
            Handle(Key.Escape, ModifierKeys.None, false);
        }

        async Task Exercise(string[] request, Desktop desktop) {
            if (request[0] == "notes") await ExerciseNotes();
            else if (request[0] == "browse") {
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
