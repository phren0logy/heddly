using System;
using System.Collections.Generic;
using System.IO;
using System.Linq;
using System.Reflection;
using System.Threading.Tasks;
using System.Windows;
using System.Windows.Automation;
using System.Windows.Controls;
using System.Windows.Input;
using System.Windows.Markup;
using Json = System.Collections.Generic.Dictionary<string,object>;

namespace Heddly {
    public sealed class Row {
        public string Name { get; set; }
        public string Detail { get; set; }
        public string Id { get; set; }
        public string Description { get { return Name + "  " + Detail; } }
    }

    sealed partial class Picker {
        public readonly Window Window;
        public Action Ready { get; set; }
        readonly Worker worker;
        readonly TextBox query;
        readonly ListBox results;
        readonly WrapPanel chips;
        readonly TextBlock heading, target, hint, help, status;
        readonly Button file, edit, primary, notesButton;
        readonly List<string> tags = new List<string>();
        bool editing, busy, closed, resetting, looking;
        int revision;
        string suggestion;

        T Get<T>(string name) { return (T)Window.FindName(name); }

        public Picker() {
            using (var xaml = Assembly.GetExecutingAssembly().GetManifestResourceStream("Picker.xaml"))
                Window = (Window)XamlReader.Load(xaml);
            query = Get<TextBox>("Query");
            results = Get<ListBox>("Results");
            chips = Get<WrapPanel>("Chips");
            heading = Get<TextBlock>("Heading");
            target = Get<TextBlock>("Target");
            hint = Get<TextBlock>("Hint");
            help = Get<TextBlock>("Help");
            status = Get<TextBlock>("Status");
            file = Get<Button>("FileButton");
            edit = Get<Button>("Edit");
            primary = Get<Button>("Primary");
            notesButton = Get<Button>("NotesButton");
            worker = new Worker();
            Window.Closing += (s,e) => { e.Cancel = busy; };
            Window.Closed += (s,e) => { closed = true; revision++; worker.Dispose(); };
            Window.ContentRendered += (s,e) => query.Focus();
            Window.PreviewKeyDown += OnKey;
            query.TextChanged += (s,e) => { if (!resetting) { notesMessage = ""; Refresh(); } };
            results.MouseDoubleClick += (s,e) => {
                if (ItemsControl.ContainerFromElement(results, e.OriginalSource as DependencyObject) != null)
                    Activate(false);
            };
            primary.Click += (s,e) => Activate(editing);
            edit.Click += (s,e) => Activate(true);
            file.Click += (s,e) => {
                var dialog = new Microsoft.Win32.OpenFileDialog { Title = "Tag a file", CheckFileExists = true };
                if (dialog.ShowDialog(Window) == true) Begin("file", dialog.FileName);
            };
            notesButton.Click += (s,e) => { if (busy) return; if (notes == null) EnterNotes(); else ChooseNotesFolder(); };
            AutomationProperties.SetName(query, hint.Text);
            help.Text = "↑ ↓ Select    Enter Open    Ctrl+Enter Edit    Ctrl+J Related tag    Esc Close";
        }

        public void Begin(string kind, string value) {
            if (kind == "browse") Refresh();
            else if (kind == "notes") EnterNotes();
            else Submit(new { op = "begin", kind = kind, target = value });
        }

        void ResetQuery() {
            resetting = true;
            query.Clear();
            resetting = false;
            query.Focus();
            Refresh();
        }

        void ShowChips() {
            chips.Children.Clear();
            foreach (string name in tags) {
                var button = new Button {
                    Content = new TextBlock { Text = name + "   ×", TextTrimming = TextTrimming.CharacterEllipsis },
                    MaxWidth = 290, ToolTip = "Remove " + name, Margin = new Thickness(0, 0, 6, 5)
                };
                AutomationProperties.SetName(button, "Remove " + name);
                button.Click += (s,e) => { if (!busy) { tags.Remove(name); query.Focus(); Refresh(); } };
                chips.Children.Add(button);
            }
        }

        static IEnumerable<string> Strings(Json data, string key) {
            return data.ContainsKey(key) ? ((object[])data[key]).Cast<string>() : Enumerable.Empty<string>();
        }

        async void Refresh() {
            if (closed || busy) return;
            if (notes != null) { RefreshNotes(); return; }
            int current = ++revision;
            suggestion = null;
            results.Items.Clear();
            status.Text = "";
            hint.Visibility = query.Text.Length == 0 ? Visibility.Visible : Visibility.Collapsed;
            ShowChips();
            try {
                await Task.Delay(35);
                if (current != revision) return;
                var reply = editing
                    ? await worker.Ask(new { op = "query", text = query.Text })
                    : await worker.Ask(new { op = "search", text = query.Text, tags = tags.ToArray() });
                if (current != revision) return;
                if (Ready != null) { Ready(); Ready = null; }
                if (editing) {
                    foreach (var name in Strings(reply, "rows"))
                        results.Items.Add(new Row { Name = name, Detail = tags.Contains(name) ? "✓ Selected · Remove tag" : "Add tag" });
                    object create;
                    if (reply.TryGetValue("create", out create) && create != null && !tags.Contains((string)create))
                        results.Items.Add(new Row { Name = (string)create, Detail = "Create tag" });
                    status.Text = results.Items.Count == 0 ? "Type a name to create a tag." : "Changes are staged until you save.";
                } else {
                    foreach (Json item in (object[])reply["rows"]) {
                        var labels = String.Join("   ", Strings(item,"tags").Select(t => "#" + t));
                        results.Items.Add(new Row { Name = (string)item["name"], Id = (string)item["id"],
                            Detail = ((bool)item["unbound"] ? "Not linked here   " : "") + item["detail"] + "   " + labels });
                    }
                    suggestion = Strings(reply, "suggestions").FirstOrDefault();
                    status.Text = results.Items.Count == 0 ? "No matches. Choose a file or paste a web address." :
                        results.Items.Count + " of " + reply["total"] + " items";
                    if (suggestion != null) status.Text += "    Tab to filter by " + suggestion;
                    if (tags.Count > 0) status.Text += "    Backspace to remove a filter";
                }
                if (results.Items.Count > 0) Select(0);
            } catch (Exception ex) { if (current == revision) status.Text = ex.Message; }
        }

        void Select(int i) {
            if (results.Items.Count == 0) return;
            results.SelectedIndex = Math.Max(0, Math.Min(i, results.Items.Count - 1));
            results.ScrollIntoView(results.SelectedItem);
        }

        void OnKey(object sender, KeyEventArgs e) {
            if (e.Key == Key.ImeProcessed || e.Key == Key.DeadCharProcessed) return;
            if (Keyboard.FocusedElement is Button && e.Key != Key.Escape) return;
            e.Handled = Handle(e.Key, Keyboard.Modifiers, e.IsRepeat);
        }

        bool Handle(Key key, ModifierKeys mods, bool repeat) {
            if (notes != null) return HandleNotes(key, mods, repeat);
            bool related = key == Key.J && mods == ModifierKeys.Control;
            if (mods != ModifierKeys.None && !(key == Key.Enter && mods == ModifierKeys.Control) && !related) return false;
            if (busy) return true;
            if (related) { if (!editing) Lookup(); return true; }
            if (key == Key.Escape) { Window.Close(); return true; }
            if (key == Key.Up || key == Key.Down) { Select(results.SelectedIndex + (key == Key.Up ? -1 : 1)); return true; }
            if (key == Key.Enter) { if (!repeat) Activate(mods == ModifierKeys.Control); return true; }
            if (!editing && key == Key.Tab && suggestion != null && query.IsKeyboardFocused) {
                if (!tags.Contains(suggestion)) tags.Add(suggestion);
                ResetQuery();
                return true;
            }
            if (!editing && key == Key.Back && query.Text.Length == 0 && tags.Count > 0) {
                tags.RemoveAt(tags.Count - 1);
                Refresh();
                return true;
            }
            return false;
        }

        // Ask the local model for a tag related by meaning. A separate process,
        // so a slow lookup never delays fuzzy results.
        async void Lookup() {
            var text = query.Text.Trim();
            if (looking || text.Length == 0) return;
            if (System.Text.Encoding.UTF8.GetByteCount(text) > 512) { status.Text = "Shorten the search to find a related tag."; return; }
            looking = true;
            int current = revision;
            status.Text = "Finding a related tag…";
            try {
                var reply = await Task.Run(() => Worker.Recommend(text));
                if (closed || current != revision) return;
                object available;
                if (!reply.TryGetValue("available", out available) || !(available is bool) || !(bool)available) {
                    status.Text = "Related tags are unavailable. Turn on the local model with heddly semantic lightweight.";
                    return;
                }
                var related = Strings(reply, "suggestions").FirstOrDefault();
                if (related == null) { status.Text = "No related tag found."; return; }
                suggestion = related;
                status.Text = "Related: " + related + "    Tab to filter by " + related;
            } catch (Exception ex) { if (current == revision) status.Text = ex.Message; }
            finally { looking = false; }
        }

        void Activate(bool alternate) {
            if (busy) return;
            if (notes != null) { ActivateNotes(); return; }
            if (editing && alternate) {
                if (query.Text.Length != 0) { status.Text = "Select a tag with Enter or clear the search before saving."; return; }
                Submit(new { op = "save", tags = tags.ToArray() });
                return;
            }
            var text = query.Text;
            if (!editing && !alternate && (System.Text.RegularExpressions.Regex.IsMatch(text, @"^[A-Za-z]:[\\/]") ||
                new[]{"http://","https://","file:"}.Any(p => text.StartsWith(p, StringComparison.OrdinalIgnoreCase)))) {
                Submit(new { op = "target", text = text });
                return;
            }
            var row = results.SelectedItem as Row;
            if (row == null) return;
            if (!editing) Submit(new { op = "choose", id = row.Id, edit = alternate });
            else {
                if (!tags.Remove(row.Name)) tags.Add(row.Name);
                ResetQuery();
            }
        }

        async void Submit(object request) {
            if (busy || closed) return;
            ++revision;
            busy = true;
            ((Grid)Window.Content).IsEnabled = false;
            try {
                var reply = await worker.Ask(request);
                if (reply.ContainsKey("done") || reply.ContainsKey("back")) {
                    busy = false;
                    Window.Close();
                    return;
                }
                if (!reply.ContainsKey("title")) {
                    status.Text = reply.ContainsKey("link") ? "Use heddly link to choose a local copy." :
                        reply.ContainsKey("deferred") ? "Save this file first." : "Check the file with heddly repair before editing.";
                    return;
                }
                editing = true;
                tags.Clear();
                tags.AddRange(Strings(reply, "tags"));
                heading.Text = "Edit tags";
                target.Text = (string)reply["title"];
                target.ToolTip = target.Text;
                file.Visibility = edit.Visibility = Visibility.Collapsed;
                primary.Content = "Save tags";
                help.Text = "↑ ↓ Select    Enter Toggle tag    Ctrl+Enter Save    Esc Discard";
                hint.Text = "Find or create a tag";
                AutomationProperties.SetName(query, hint.Text);
                busy = false;
                ResetQuery();
            } catch (Exception ex) { status.Text = ex.Message; }
            finally {
                busy = false;
                if (!closed) { ((Grid)Window.Content).IsEnabled = true; query.Focus(); }
            }
        }
    }
}
