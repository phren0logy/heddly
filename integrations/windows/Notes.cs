using System;
using System.Collections.Generic;
using System.Linq;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Documents;
using System.Windows.Input;
using System.Windows.Threading;
using Forms = System.Windows.Forms;
using Json = System.Collections.Generic.Dictionary<string,object>;

namespace Heddly {
    // The notes folder (OKF): browse, filter by tag, review, add a note or a
    // draft proposal, and open a note. The worker does the file work; this
    // window only shows rows and never reads note text.
    sealed partial class Picker {
        // null: not showing notes. Otherwise "list", "review" or "new".
        string notes;
        string notesFolder = "", notesSource = "", notesWatch = "", notesSummary = "", notesDelivery = "", notesMessage = "";
        string[] notesVocabulary = new string[0];
        // Heddly's status lines: this device, other devices and what waits
        // for review, each with a level (ok, attention, problem).
        readonly List<KeyValuePair<string, string>> notesStatus = new List<KeyValuePair<string, string>>();
        int notesReview;
        bool notesMoved, notesPolling;
        DispatcherTimer notesTimer;

        void EnterNotes() {
            if (notes == null) {
                tags.Clear();
                notesWatch = notesDelivery = "";
            }
            if (notesTimer == null) {
                notesTimer = new DispatcherTimer { Interval = TimeSpan.FromSeconds(3) };
                notesTimer.Tick += (s,e) => { if (notes == "list" || notes == "review") PollNotes(); };
                Window.Closed += (s,e) => notesTimer.Stop();
            }
            NotesView("list");
        }

        void NotesView(string view) {
            notes = view;
            notesMoved = false;
            results.Items.Clear();
            file.Visibility = edit.Visibility = Visibility.Collapsed;
            notesButton.Content = "Choose folder…";
            heading.Text = view == "review" ? "Review notes" : view == "new" ? "New note" : "Notes folder";
            primary.Content = view == "new" ? "Save" : "Open";
            hint.Text = view == "new" ? "Type the new note's title" : view == "review" ? "Notes that need a look" :
                notesFolder == "" ? "Paste or type the notes folder's path, then press Enter" : "Filter notes by title or path";
            help.Text = view == "new" ? "↑ ↓ Note or proposal    Enter Save    Esc Back" :
                view == "review" ? "↑ ↓ Select    Enter Open    Esc Back" :
                "↑ ↓ Select    Enter Open    Tab Filter by tag    Ctrl+N New    Ctrl+R Review    Ctrl+O Folder    Esc Back";
            AutomationProperties.SetName(query, hint.Text);
            target.Text = notesFolder;
            target.ToolTip = notesFolder;
            if (view == "list" || view == "review") notesTimer.Start(); else notesTimer.Stop();
            ResetQuery();
        }

        void LeaveNotes() {
            notes = null;
            notesTimer.Stop();
            tags.Clear();
            notesSource = notesWatch = notesDelivery = "";
            file.Visibility = edit.Visibility = Visibility.Visible;
            notesButton.Content = "Notes…";
            heading.Text = "Find in Heddly";
            target.Text = "";
            primary.Content = "Open";
            hint.Text = "Search tags and items, or paste a path or URL";
            help.Text = "↑ ↓ Select    Enter Open    Ctrl+Enter Edit    Ctrl+J Related tag    Esc Close";
            AutomationProperties.SetName(query, hint.Text);
            ResetQuery();
        }

        string NotesSuggestion() {
            var text = query.Text.Trim().ToLowerInvariant();
            return notesVocabulary.FirstOrDefault(t => !tags.Contains(t) && (text == "" || t.ToLowerInvariant().Contains(text)));
        }

        // A fresh list or review for what is typed now.
        async void RefreshNotes() {
            int current = ++revision;
            hint.Visibility = query.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
            ShowChips();
            if (notes == "new") {
                if (results.Items.Count == 0) {
                    results.Items.Add(new Row { Id = "save", Name = "Save as a note",
                        Detail = tags.Count > 0 ? "Tags: " + String.Join(", ", tags) : "In Inbox if the folder has one" });
                    if (notesSource != "")
                        results.Items.Add(new Row { Id = "propose", Name = "Save as a draft proposal",
                            Detail = "About " + notesSource + ", as status: draft with a link to it" });
                    Select(0);
                }
                status.Text = "Saved here first; Syncthing delivers it when peers connect.";
                return;
            }
            results.Items.Clear();
            status.Text = "";
            try {
                await Task.Delay(35);
                if (current != revision) return;
                var reply = await AskNotes();
                if (current != revision || notes == null) return;
                if (Ready != null) { Ready(); Ready = null; }
                ShowNotes(reply, false);
            } catch (Exception ex) { if (current == revision) status.Text = ex.Message; }
        }

        // The same view again, for changes that arrive by themselves. Keeps
        // the highlighted note by identity and never moves to another one.
        async void PollNotes() {
            if (busy || closed || notesPolling || notes == null || notesFolder == "") return;
            int current = revision;
            notesPolling = true;
            try {
                var reply = await AskNotes();
                if (current != revision || notes == null || closed) return;
                ShowNotes(reply, true);
            } catch (Exception ex) { if (current == revision) status.Text = ex.Message; }
            finally { notesPolling = false; }
        }

        Task<Json> AskNotes() {
            if (notes == "review") return worker.Ask(new { op = "notes_review", folder = notesFolder });
            return worker.Ask(new { op = "notes", folder = notesFolder == "" ? null : notesFolder,
                text = query.Text, tags = tags.ToArray(), watch = notesWatch == "" ? null : notesWatch });
        }

        void ShowNotes(Json reply, bool keep) {
            var folder = reply["folder"] as string ?? "";
            bool switched = (reply.ContainsKey("changed") && reply["changed"] is bool && (bool)reply["changed"]) ||
                (notesFolder != "" && folder != notesFolder);
            if (switched) {
                // Another folder was chosen elsewhere: nothing from the old one stays.
                notesFolder = folder;
                tags.Clear();
                notesSource = notesWatch = notesDelivery = "";
                if (notes == "review") notes = "list";
                notesMessage = folder == "" ? "The notes folder was cleared." : "The notes folder changed to " + folder;
                NotesView("list");
                return;
            }
            bool chosen = notesFolder == "" && folder != "";
            notesFolder = folder;
            if (chosen) { NotesView("list"); return; }
            var rows = new List<Row>();
            object[] items = (object[])(notes == "review" ? reply["review"] : reply["rows"]);
            foreach (Json item in items) {
                bool attention = item.ContainsKey("attention") && item["attention"] is bool && (bool)item["attention"];
                rows.Add(new Row { Id = (string)item["id"], Name = (attention ? "⚠ " : "") + item["name"],
                    Detail = (string)item["detail"] });
            }
            var kept = keep && results.SelectedItem is Row ? ((Row)results.SelectedItem).Id : null;
            results.Items.Clear();
            foreach (var row in rows) results.Items.Add(row);
            if (kept != null) {
                int i = rows.FindIndex(r => r.Id == kept);
                if (i < 0) notesMoved = true;
                Select(Math.Max(i, 0));
            } else if (rows.Count > 0) Select(0);
            object state;
            bool hasStatus = reply.TryGetValue("status", out state) && state is Json;
            if (hasStatus) ReadNotesStatus((Json)state);
            if (notes == "list") {
                notesVocabulary = Strings(reply, "tags").ToArray();
                // Newer Heddly sends the counts and the status lines apart.
                notesSummary = (string)reply[hasStatus ? "counts" : "summary"];
                if (!hasStatus) { notesStatus.Clear(); notesReview = 0; }
                object delivery;
                if (reply.TryGetValue("delivery", out delivery) && delivery is Json)
                    notesDelivery = (string)((Json)delivery)["text"];
            } else notesSummary = rows.Count == 0 ? "Nothing to review." : rows.Count + " to review";
            target.Text = notesFolder;
            target.ToolTip = notesFolder;
            if (notes == "list")
                help.Text = "↑ ↓ Select    Enter Open    Tab Filter by tag    Ctrl+N New    Ctrl+R Review" +
                    (notesReview > 0 ? " (" + notesReview + ")" : "") + "    Ctrl+O Folder    Esc Back";
            var suggestion = notes == "list" ? NotesSuggestion() : null;
            ShowNotesStatus((notesMessage != "" ? notesMessage + "\n" : "") + notesSummary,
                (notesDelivery != "" ? "\nLast note: " + notesDelivery : "") +
                (suggestion != null ? "    Tab to filter by " + suggestion : "") +
                (notesMoved ? "\nThe list changed: the highlighted note is gone. Check the highlight before opening." : ""));
        }

        void ReadNotesStatus(Json state) {
            notesStatus.Clear();
            object lines;
            if (state.TryGetValue("lines", out lines) && lines is object[])
                foreach (var item in (object[])lines) {
                    var line = item as Json;
                    if (line != null) notesStatus.Add(new KeyValuePair<string, string>((string)line["text"], (string)line["level"]));
                }
            object review;
            notesReview = state.TryGetValue("review", out review) ? Convert.ToInt32(review) : 0;
        }

        // The counts, then one line each for this device, other devices and
        // what waits for review. Problems are bold; fine lines are grey.
        // System colours only, so high-contrast themes still read.
        void ShowNotesStatus(string before, string after) {
            status.Inlines.Clear();
            status.Inlines.Add(new Run(before));
            foreach (var line in notesStatus) {
                var run = new Run("\n" + line.Key);
                if (line.Value == "problem") run.FontWeight = FontWeights.Bold;
                else if (line.Value == "ok") run.SetResourceReference(TextElement.ForegroundProperty, SystemColors.GrayTextBrushKey);
                status.Inlines.Add(run);
            }
            status.Inlines.Add(new Run(after));
        }

        bool HandleNotes(Key key, ModifierKeys mods, bool repeat) {
            bool ctrl = mods == ModifierKeys.Control;
            if (busy) return true;
            if (ctrl && notes != "new" && !repeat) {
                if (key == Key.O) { ChooseNotesFolder(); return true; }
                if (notesFolder == "") return false;
                if (key == Key.N) {
                    var row = results.SelectedItem as Row;
                    notesSource = notes == "list" && row != null ? row.Id : "";
                    NotesView("new");
                    return true;
                }
                if (key == Key.R && notes == "list") { NotesView("review"); return true; }
                return false;
            }
            if (mods != ModifierKeys.None) return false;
            notesMessage = "";
            if (key == Key.Escape) {
                if (notes == "list") LeaveNotes(); else NotesView("list");
                return true;
            }
            if (key == Key.Up || key == Key.Down) {
                notesMoved = false;
                Select(results.SelectedIndex + (key == Key.Up ? -1 : 1));
                return true;
            }
            if (key == Key.Enter) { if (!repeat) ActivateNotes(); return true; }
            if (notes == "list" && key == Key.Tab) {
                var suggestion = NotesSuggestion();
                if (suggestion != null) { tags.Add(suggestion); ResetQuery(); }
                return true;
            }
            if (notes == "list" && key == Key.Back && query.Text.Length == 0 && tags.Count > 0) {
                tags.RemoveAt(tags.Count - 1);
                Refresh();
                return true;
            }
            return false;
        }

        void ChooseNotesFolder() {
            using (var dialog = new Forms.FolderBrowserDialog {
                Description = "Choose the notes folder", ShowNewFolderButton = false, SelectedPath = notesFolder }) {
                if (dialog.ShowDialog() == Forms.DialogResult.OK) UseNotesFolder(dialog.SelectedPath);
            }
            query.Focus();
        }

        async void UseNotesFolder(string path) {
            var reply = await NotesRequest(new { op = "notes_folder", path = path });
            if (reply == null) return;
            notesFolder = reply["folder"] as string ?? "";
            tags.Clear();
            notesSource = notesWatch = notesDelivery = "";
            NotesView("list");
        }

        void ActivateNotes() {
            var row = results.SelectedItem as Row;
            if (notes == "list" && notesFolder == "") {
                if (query.Text.Trim() == "") status.Text = "Paste or type the notes folder's path, or press Ctrl+O to choose it.";
                else UseNotesFolder(query.Text.Trim());
                return;
            }
            if (notes == "new") { SaveNote(row != null && row.Id == "propose"); return; }
            if (row == null) return;
            if (notesMoved) {
                notesMoved = false;
                status.Text = "The list changed: the highlighted note is gone. Check the highlight, then press Enter again.";
                return;
            }
            OpenNote(row.Id);
        }

        async void OpenNote(string id) {
            var reply = await NotesRequest(new { op = "notes_open", folder = notesFolder, id = id });
            if (reply != null && reply.ContainsKey("done")) Window.Close();
        }

        async void SaveNote(bool propose) {
            var title = query.Text.Trim();
            if (title == "") { status.Text = "Type the new note's title first."; return; }
            var reply = await NotesRequest(new { op = "notes_add", folder = notesFolder, title = title,
                tags = tags.ToArray(), source = propose ? notesSource : null, draft = propose });
            if (reply == null) return;
            string message;
            if ((string)reply["saved"] == "local") {
                notesWatch = (string)reply["path"];
                notesDelivery = reply["delivery"] as string ?? "";
                message = "Saved " + reply["path"] + " · " + notesDelivery;
            } else message = "Not confirmed yet: " + reply["reason"] + ". Saving again will not make a second copy.";
            notesSource = "";
            notesMessage = message;
            NotesView("list");
        }

        // One request that changes something. The window waits for it.
        async Task<Json> NotesRequest(object request) {
            if (busy || closed) return null;
            ++revision;
            busy = true;
            ((System.Windows.Controls.Grid)Window.Content).IsEnabled = false;
            try { return await worker.Ask(request); }
            catch (Exception ex) { status.Text = ex.Message; return null; }
            finally {
                busy = false;
                if (!closed) { ((System.Windows.Controls.Grid)Window.Content).IsEnabled = true; query.Focus(); }
            }
        }
    }
}
