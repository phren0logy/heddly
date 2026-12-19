//! A local keyboard picker. Terminal styling follows the user's terminal palette.
use crate::store::{label, lookup};
use anyhow::{Result, ensure};
use crossterm::{
    cursor::{Hide, MoveTo, Show},
    event::{
        self, DisableBracketedPaste, EnableBracketedPaste, Event, KeyCode, KeyEvent, KeyEventKind,
        KeyModifiers, KeyboardEnhancementFlags, PopKeyboardEnhancementFlags,
        PushKeyboardEnhancementFlags,
    },
    execute, queue,
    style::{Attribute, Print, SetAttribute},
    terminal::{self, Clear, ClearType, EnterAlternateScreen, LeaveAlternateScreen},
};
use std::{
    collections::HashSet,
    io::{self, IsTerminal, Write},
    sync::mpsc::{Receiver, TryRecvError},
    time::Duration,
};
use unicode_width::{UnicodeWidthChar, UnicodeWidthStr};

pub fn edit(
    title: &str,
    selected: &[String],
    suggestions: &[String],
    native: &[String],
    mut save: impl FnMut(&[String]) -> Result<()>,
) -> Result<bool> {
    let mut ui = Picker::tags(Mode::Edit, selected, suggestions, native);
    Ok(ui.run(title, |items| save(items))?.is_some())
}

pub fn filter(suggestions: &[String]) -> Result<Option<Vec<String>>> {
    let mut ui = Picker::tags(Mode::Filter, &[], suggestions, &[]);
    Ok(ui
        .run("Find items · match all chosen tags", |_| Ok(()))?
        .map(|_| ui.selected))
}

pub fn target() -> Result<Option<String>> {
    let mut ui = Picker::new(Mode::Target, vec![], vec![]);
    let title = if crate::flatpak() {
        "Tag a file in Documents or a web address"
    } else {
        "Tag a file, web address or Dashtext link"
    };
    Ok(ui.run(title, |_| Ok(()))?.map(|_| ui.query))
}

/// Ask for one line of text, such as a folder path.
pub fn text(title: &str) -> Result<Option<String>> {
    let mut ui = Picker::new(Mode::Target, vec![], vec![]);
    Ok(ui.run(title, |_| Ok(()))?.map(|_| ui.query))
}

pub fn choose(title: &str, rows: &[String]) -> Result<Option<usize>> {
    let mut ui = Picker::new(
        Mode::Choose,
        rows.iter().map(|s| Entry::new(s, false)).collect(),
        vec![],
    );
    ui.run(title, |_| Ok(()))
}

/// An update for a live list.
pub enum Live {
    /// Replace the title and rows. Each row is (id, text).
    Rows {
        title: String,
        rows: Vec<(String, String)>,
    },
    /// Close the list with this message.
    End(String),
}

pub enum Picked {
    Id(String),
    Cancelled,
    Ended(String),
}

/// Choose one row from a list that `updates` keeps current. The highlighted
/// row follows its id across updates.
pub fn choose_live(
    title: &str,
    rows: Vec<(String, String)>,
    updates: Receiver<Live>,
) -> Result<Picked> {
    let mut ui = Picker::new(Mode::Choose, vec![], vec![]);
    ui.replace(rows);
    ui.updates = Some(updates);
    Ok(match ui.run(title, |_| Ok(()))? {
        Some(i) => Picked::Id(ui.entries[i].id.clone()),
        None => match ui.ended.take() {
            Some(message) => Picked::Ended(message),
            None => Picked::Cancelled,
        },
    })
}

struct Screen;
impl Screen {
    fn enter() -> Result<Self> {
        ensure!(
            io::stdin().is_terminal() && io::stderr().is_terminal(),
            "the picker requires an interactive terminal"
        );
        terminal::enable_raw_mode()?;
        let guard = Self;
        execute!(
            io::stderr(),
            EnterAlternateScreen,
            Hide,
            EnableBracketedPaste,
            PushKeyboardEnhancementFlags(KeyboardEnhancementFlags::DISAMBIGUATE_ESCAPE_CODES)
        )?;
        Ok(guard)
    }
}
impl Drop for Screen {
    fn drop(&mut self) {
        let _ = execute!(
            io::stderr(),
            SetAttribute(Attribute::Reset),
            PopKeyboardEnhancementFlags,
            DisableBracketedPaste,
            Show,
            LeaveAlternateScreen
        );
        let _ = terminal::disable_raw_mode();
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Mode {
    Edit,
    Filter,
    Target,
    Choose,
}
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Focus {
    Field,
    List,
    Action,
    Cancel,
}
#[derive(Debug, PartialEq, Eq)]
enum Action {
    Continue,
    Cancel,
    Choose(usize),
    Submit,
}

struct Entry {
    text: String,
    key: String,
    /// What the row stands for, such as a note's path. Its text otherwise.
    id: String,
    native: bool,
}
impl Entry {
    fn new(name: &str, native: bool) -> Self {
        Self {
            text: name.to_owned(),
            key: lookup(name),
            id: name.to_owned(),
            native,
        }
    }
}

struct Picker {
    mode: Mode,
    entries: Vec<Entry>,
    visible: Vec<usize>,
    selected: Vec<String>,
    query: String,
    focus: Focus,
    index: usize,
    error: Option<String>,
    /// Live lists only: where updates come from, and why the list closed.
    updates: Option<Receiver<Live>>,
    ended: Option<String>,
    /// The row under Enter changed since the last key press.
    moved: bool,
    title: Option<String>,
}

impl Picker {
    fn new(mode: Mode, entries: Vec<Entry>, selected: Vec<String>) -> Self {
        Self {
            mode,
            visible: (0..entries.len()).collect(),
            entries,
            selected,
            query: String::new(),
            focus: Focus::Field,
            index: 0,
            error: None,
            updates: None,
            ended: None,
            moved: false,
            title: None,
        }
    }

    /// The id Enter would choose right now, if any.
    fn target_id(&self) -> Option<&str> {
        self.visible
            .get(self.index)
            .map(|&i| self.entries[i].id.as_str())
    }

    /// Swap in new rows, keeping the typed filter and the highlighted id.
    fn replace(&mut self, rows: Vec<(String, String)>) {
        let before = self.target_id().map(str::to_owned);
        self.entries = rows
            .into_iter()
            .map(|(id, text)| Entry {
                key: lookup(&text),
                text,
                id,
                native: false,
            })
            .collect();
        let needle = lookup(self.query.trim());
        self.visible = (0..self.entries.len())
            .filter(|&i| self.entries[i].key.contains(&needle))
            .collect();
        match before
            .as_deref()
            .and_then(|id| self.visible.iter().position(|&i| self.entries[i].id == id))
        {
            Some(p) => self.index = p,
            None => {
                self.index = 0;
                if self.visible.is_empty() {
                    self.focus = Focus::Field;
                }
                if before.is_some() {
                    // Never let an update turn a press of Enter into a
                    // different choice than the one on screen.
                    self.moved = true;
                    self.error = Some("The list changed · check the highlighted note".into());
                }
            }
        }
    }

    /// Apply waiting updates. Returns false once the list should close.
    fn poll_updates(&mut self) -> bool {
        let Some(rx) = &self.updates else {
            return true;
        };
        let mut latest = None;
        loop {
            match rx.try_recv() {
                Ok(Live::End(message)) => {
                    self.ended = Some(message);
                    return false;
                }
                Ok(rows) => latest = Some(rows),
                Err(TryRecvError::Empty) => break,
                Err(TryRecvError::Disconnected) => {
                    self.updates = None;
                    break;
                }
            }
        }
        if let Some(Live::Rows { title, rows }) = latest {
            self.title = Some(title);
            self.replace(rows);
        }
        true
    }

    fn tags(mode: Mode, selected: &[String], suggestions: &[String], native: &[String]) -> Self {
        let mut seen = HashSet::new();
        let mut entries = Vec::new();
        for (source, is_native) in [(selected, false), (suggestions, false), (native, true)] {
            for tag in source {
                if let Ok(text) = label(tag) {
                    let entry = Entry::new(&text, is_native);
                    if seen.insert(entry.key.clone()) {
                        entries.push(entry);
                    }
                }
            }
        }
        Self::new(mode, entries, selected.to_vec())
    }

    fn refresh(&mut self) {
        let needle = lookup(self.query.trim());
        self.visible = (0..self.entries.len())
            .filter(|&i| self.entries[i].key.contains(&needle))
            .collect();
        self.index = 0;
        self.focus = Focus::Field;
    }

    fn tab(&mut self, back: bool) {
        let mut cycle = vec![Focus::Field];
        if !self.visible.is_empty() {
            cycle.push(Focus::List);
        }
        if self.mode != Mode::Choose {
            cycle.push(Focus::Action);
        }
        cycle.push(Focus::Cancel);
        let pos = cycle.iter().position(|f| *f == self.focus).unwrap_or(0);
        self.focus = cycle[(pos + if back { cycle.len() - 1 } else { 1 }) % cycle.len()];
    }

    // Accepting a typed label never implicitly selects a partial match.
    fn accept(&mut self, toggle: bool) -> Result<()> {
        let name = if self.focus == Focus::List {
            self.entries[self.visible[self.index]].text.clone()
        } else {
            label(&self.query)?
        };
        let key = lookup(&name);
        if let Some(i) = self.selected.iter().position(|s| lookup(s) == key) {
            if toggle {
                self.selected.remove(i);
            }
        } else if let Some(entry) = self.entries.iter().find(|e| e.key == key) {
            self.selected.push(entry.text.clone());
        } else {
            self.entries.insert(0, Entry::new(&name, false));
            self.selected.push(name);
        }
        if !self.query.is_empty() || !toggle {
            self.query.clear();
            self.refresh();
        }
        Ok(())
    }

    fn submit(&mut self) -> Result<Action> {
        if self.mode == Mode::Target {
            ensure!(!self.query.is_empty(), "Enter or paste a target");
            return Ok(Action::Submit);
        }
        if !self.query.trim().is_empty() {
            self.accept(false)?;
        }
        Ok(Action::Submit)
    }

    fn key(&mut self, key: KeyEvent) -> Result<Action> {
        use KeyCode::*;
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        let moved = std::mem::take(&mut self.moved);
        self.error = None;
        match key.code {
            Char('c') if ctrl => return Ok(Action::Cancel),
            Esc if (self.mode != Mode::Choose && self.focus == Focus::List)
                || !self.query.is_empty() =>
            {
                self.query.clear();
                self.refresh();
            }
            Esc => return Ok(Action::Cancel),
            Enter | Char('s') if ctrl && self.mode != Mode::Choose => return self.submit(),
            Tab | BackTab => {
                self.tab(key.code == BackTab || key.modifiers.contains(KeyModifiers::SHIFT))
            }
            Down | Up if !self.visible.is_empty() => {
                let n = self.visible.len();
                self.index = match (self.focus, key.code) {
                    (Focus::List, Down) => (self.index + 1) % n,
                    (Focus::List, _) => (self.index + n - 1) % n,
                    (Focus::Field, Down) if self.mode == Mode::Choose => 1 % n,
                    (_, Down) => 0,
                    _ => n - 1,
                };
                self.focus = Focus::List;
            }
            Enter | Char(' ') if self.focus == Focus::Cancel => return Ok(Action::Cancel),
            Enter | Char(' ') if self.focus == Focus::Action => return self.submit(),
            Enter if self.mode == Mode::Target => return self.submit(),
            Enter if self.mode == Mode::Choose && moved => {
                self.error = Some("The list changed · press Enter again to open this note".into());
            }
            Enter if self.mode == Mode::Choose => {
                if let Some(&id) = self.visible.get(self.index) {
                    return Ok(Action::Choose(id));
                }
            }
            Enter if self.focus == Focus::Field && self.query.is_empty() => {
                if !self.visible.is_empty() {
                    self.focus = Focus::List;
                }
            }
            Enter => self.accept(false)?,
            Char(' ') if self.focus == Focus::List && self.mode != Mode::Choose => {
                self.accept(true)?
            }
            Backspace => {
                self.query.pop();
                self.refresh();
            }
            Char('u') if ctrl => {
                self.query.clear();
                self.refresh();
            }
            Char(c)
                if !ctrl
                    && !key
                        .modifiers
                        .intersects(KeyModifiers::ALT | KeyModifiers::SUPER)
                    && !c.is_control() =>
            {
                self.query.push(c);
                self.refresh();
            }
            _ => (),
        }
        Ok(Action::Continue)
    }

    fn run(
        &mut self,
        title: &str,
        mut save: impl FnMut(&[String]) -> Result<()>,
    ) -> Result<Option<usize>> {
        let _screen = Screen::enter()?;
        loop {
            if !self.poll_updates() {
                return Ok(None);
            }
            let shown = self.title.clone().unwrap_or_else(|| title.to_owned());
            self.draw(&mut io::stderr().lock(), &shown, terminal::size()?)?;
            if self.updates.is_some() && !event::poll(Duration::from_millis(250))? {
                continue;
            }
            match event::read()? {
                Event::Key(k) if k.kind != KeyEventKind::Release => match self.key(k) {
                    Ok(Action::Cancel) => return Ok(None),
                    Ok(Action::Choose(idx)) => return Ok(Some(idx)),
                    Ok(Action::Submit) => match save(&self.selected) {
                        Ok(()) => return Ok(Some(0)),
                        Err(err) => {
                            self.error = Some(format!("Save failed · {err} · retry or Esc"))
                        }
                    },
                    Err(err) => self.error = Some(err.to_string()),
                    Ok(Action::Continue) => (),
                },
                Event::Paste(s) => {
                    let s = s.trim_end_matches(['\n', '\r']);
                    if s.chars().any(char::is_control) {
                        self.error = Some("Paste one line at a time".into());
                        continue;
                    }
                    self.query.push_str(s);
                    self.error = None;
                    self.refresh();
                }
                _ => (),
            }
        }
    }

    fn draw(&self, out: &mut impl Write, title: &str, size: (u16, u16)) -> io::Result<()> {
        let (w, h) = size;
        let width = w.saturating_sub(2) as usize;
        queue!(out, Clear(ClearType::All))?;
        let mut line = |y: u16, text: &str, style: Attribute| -> io::Result<()> {
            if y < h && width > 0 {
                queue!(
                    out,
                    MoveTo(1, y),
                    SetAttribute(style),
                    Print(clipped(text, width)),
                    SetAttribute(Attribute::Reset)
                )?;
            }
            Ok(())
        };
        let normal = Attribute::Reset;
        let accent = Attribute::Bold;
        let highlighted = Attribute::Reverse;
        let choose = self.mode == Mode::Choose;
        if h < 7 || w < 20 {
            line(0, "Resize · Esc exits", accent)?;
            return out.flush();
        }
        line(0, title, accent)?;
        let summary = match self.mode {
            Mode::Target => "Paste one path or link · no automatic clipboard access".into(),
            Mode::Choose => format!("{} matches", self.visible.len()),
            Mode::Filter if self.selected.is_empty() => "All tagged items".into(),
            Mode::Filter => self.selected.join(" + "),
            Mode::Edit => format!(
                "Only here · {} selected   {}",
                self.selected.len(),
                self.selected.join("  ")
            ),
        };
        line(1, &summary, normal)?;
        let prompt = if choose {
            "Search"
        } else if self.mode == Mode::Target {
            "Item"
        } else {
            "Tag"
        };
        let mut query = self.query.as_str();
        let room = width.saturating_sub(prompt.width() + 4);
        if query.width() > room {
            let mut available = room.saturating_sub(1);
            let mut start = query.len();
            for (idx, ch) in query.char_indices().rev() {
                let size = ch.width().unwrap_or(0);
                if size > available {
                    break;
                }
                available -= size;
                start = idx;
            }
            query = &query[start..];
        }
        let prefix = if query.len() < self.query.len() {
            "…"
        } else {
            ""
        };
        let field = format!(
            "{prompt} › {prefix}{query}{}",
            if self.focus == Focus::Field {
                "▏"
            } else {
                ""
            }
        );
        line(
            2,
            &field,
            if self.focus == Focus::Field {
                accent
            } else {
                normal
            },
        )?;
        let count = usize::from(h - 6);
        let start = self.index.saturating_sub(count - 1);
        if self.visible.is_empty() {
            line(
                3,
                if self.mode == Mode::Target {
                    "New file? Choose tags now and confirm after saving the file."
                } else if choose {
                    "No matches"
                } else {
                    "Enter to add a tag"
                },
                Attribute::Dim,
            )?;
        }
        for (i, &id) in self.visible.iter().enumerate().skip(start).take(count) {
            let entry = &self.entries[id];
            let focused = (self.focus == Focus::List || (choose && self.focus == Focus::Field))
                && i == self.index;
            let check = if choose {
                ""
            } else if self.selected.contains(&entry.text) {
                "[x] "
            } else {
                "[ ] "
            };
            let source = if entry.native { "Dashtext · " } else { "" };
            let row = format!(
                "{} {check}{source}{}",
                if focused { "›" } else { " " },
                entry.text
            );
            line(
                3 + (i - start) as u16,
                &row,
                if focused { highlighted } else { normal },
            )?;
        }
        if let Some(err) = &self.error {
            line(h - 3, err, accent)?;
        }
        let action = if self.mode == Mode::Target {
            "Continue"
        } else if self.mode == Mode::Filter {
            "Find"
        } else {
            "Save"
        };
        let bar = if self.focus == Focus::Cancel {
            "› [ Cancel ]  Esc".into()
        } else if choose {
            "Enter Select   Esc Cancel".to_owned()
        } else if width < 43 {
            format!("[ {action} ]  Ctrl+S   Esc Cancel")
        } else {
            format!("[ {action} ]  Ctrl+Enter / Ctrl+S   Esc Cancel")
        };
        line(
            h - 2,
            &bar,
            if matches!(self.focus, Focus::Cancel | Focus::Action) {
                highlighted
            } else {
                accent
            },
        )?;
        line(
            h - 1,
            if self.mode == Mode::Target {
                "Enter Continue   Ctrl+U Clear"
            } else if choose {
                "↑↓ Move   Tab Focus   Ctrl+U Clear"
            } else {
                "↑↓ Move   Space Toggle   Enter Add   Tab Focus"
            },
            normal,
        )?;
        out.flush()
    }
}

fn clipped(text: &str, width: usize) -> String {
    let clean: String = text
        .chars()
        .map(|c| {
            if c.is_control() || matches!(c,'\u{202a}'..='\u{202e}'|'\u{2066}'..='\u{2069}') {
                ' '
            } else {
                c
            }
        })
        .collect();
    if clean.width() <= width {
        return clean;
    }
    if width == 0 {
        return String::new();
    }
    let mut left = width - 1;
    let mut value = String::new();
    for c in clean.chars() {
        let size = c.width().unwrap_or(0);
        if size > left {
            break;
        }
        left -= size;
        value.push(c);
    }
    value.push('…');
    value
}

#[cfg(test)]
mod tests {
    use super::*;
    use KeyCode::*;

    fn press(ui: &mut Picker, code: KeyCode) -> Action {
        ui.key(KeyEvent::new(code, KeyModifiers::NONE)).unwrap()
    }

    fn type_text(ui: &mut Picker, text: &str) {
        for c in text.chars() {
            assert_eq!(press(ui, Char(c)), Action::Continue);
        }
    }

    #[test]
    fn selection_can_be_cleared_and_submitted() {
        let mut ui = Picker::tags(Mode::Edit, &["work".into()], &["WORK".into()], &[]);
        assert_eq!(ui.entries.len(), 1);
        press(&mut ui, Down);
        press(&mut ui, Char(' '));
        assert!(ui.selected.is_empty());
        press(&mut ui, Tab);
        assert_eq!(ui.focus, Focus::Action);
        assert_eq!(press(&mut ui, Enter), Action::Submit);
    }

    #[test]
    fn native_tags_require_explicit_selection() {
        let mut ui = Picker::tags(Mode::Edit, &[], &[], &["Straße".into()]);
        assert!(ui.selected.is_empty());
        assert!(ui.entries[0].native);
        type_text(&mut ui, "STRASS");
        press(&mut ui, Down);
        press(&mut ui, Enter);
        assert_eq!(ui.selected, ["Straße"]);
        type_text(&mut ui, "new tag");
        assert_eq!(
            ui.key(KeyEvent::new(Char('s'), KeyModifiers::CONTROL))
                .unwrap(),
            Action::Submit
        );
        assert_eq!(ui.selected, ["Straße", "new tag"]);
    }

    #[test]
    fn filter_accepts_a_parent_instead_of_autocompleting_a_child() {
        let mut ui = Picker::tags(Mode::Filter, &[], &["Home/Kitchen".into()], &[]);
        type_text(&mut ui, "home");
        press(&mut ui, Enter);
        assert_eq!(ui.selected, ["home"]);
        assert_eq!(
            ui.key(KeyEvent::new(Enter, KeyModifiers::CONTROL)).unwrap(),
            Action::Submit
        );
    }

    #[test]
    fn validation_error_keeps_existing_selection_and_input() {
        let mut ui = Picker::tags(Mode::Edit, &["work".into()], &[], &[]);
        type_text(&mut ui, "new/");
        assert!(ui.key(KeyEvent::new(Enter, KeyModifiers::NONE)).is_err());
        assert_eq!(ui.selected, ["work"]);
        assert_eq!(ui.query, "new/");
        assert_eq!(press(&mut ui, Esc), Action::Continue);
        assert_eq!(press(&mut ui, Esc), Action::Cancel);
    }

    #[test]
    fn choosing_uses_original_index_for_duplicates_and_after_filtering() {
        let mut ui = Picker::new(
            Mode::Choose,
            ["other", "abc", "abc"]
                .into_iter()
                .map(|s| Entry::new(s, false))
                .collect(),
            vec![],
        );
        type_text(&mut ui, "a");
        assert_eq!(press(&mut ui, Enter), Action::Choose(1));
        press(&mut ui, Down);
        assert_eq!(press(&mut ui, Enter), Action::Choose(2));
        type_text(&mut ui, "x");
        assert_eq!(press(&mut ui, Enter), Action::Continue);
        press(&mut ui, BackTab);
        assert_eq!(press(&mut ui, Enter), Action::Cancel);
    }

    #[test]
    fn live_updates_follow_the_highlighted_note_and_never_switch_a_choice() {
        let rows = |ids: &[&str]| -> Vec<(String, String)> {
            ids.iter()
                .map(|id| (id.to_string(), format!("Title · {id}")))
                .collect()
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let mut ui = Picker::new(Mode::Choose, vec![], vec![]);
        ui.replace(rows(&["a.md", "b.md", "c.md"]));
        ui.updates = Some(rx);
        press(&mut ui, Down);
        assert_eq!(ui.target_id(), Some("b.md"));
        // A new note arrives above it: the highlight stays on b.md.
        tx.send(Live::Rows {
            title: "t2".into(),
            rows: rows(&["0.md", "a.md", "b.md", "c.md"]),
        })
        .unwrap();
        assert!(ui.poll_updates());
        assert_eq!(
            (ui.target_id(), ui.title.as_deref()),
            (Some("b.md"), Some("t2"))
        );
        assert_eq!(press(&mut ui, Enter), Action::Choose(2));
        // The typed filter survives updates.
        type_text(&mut ui, "c.md");
        tx.send(Live::Rows {
            title: "t3".into(),
            rows: rows(&["a.md", "c.md", "d.md"]),
        })
        .unwrap();
        assert!(ui.poll_updates());
        assert_eq!(ui.visible.len(), 1);
        assert_eq!(ui.target_id(), Some("c.md"));
        // The highlighted note disappears: the first Enter only warns.
        tx.send(Live::Rows {
            title: "t4".into(),
            rows: rows(&["a.md", "d.md"]),
        })
        .unwrap();
        assert!(ui.poll_updates());
        assert!(ui.visible.is_empty());
        press(&mut ui, Backspace);
        press(&mut ui, Backspace);
        press(&mut ui, Backspace);
        press(&mut ui, Backspace);
        assert_eq!(ui.target_id(), Some("a.md"));
        press(&mut ui, Down);
        assert_eq!(ui.target_id(), Some("d.md"));
        tx.send(Live::Rows {
            title: "t5".into(),
            rows: rows(&["a.md", "e.md"]),
        })
        .unwrap();
        assert!(ui.poll_updates());
        assert_eq!(press(&mut ui, Enter), Action::Continue);
        assert!(ui.error.as_deref().unwrap().contains("changed"));
        assert_eq!(press(&mut ui, Enter), Action::Choose(0));
        // A folder switch closes the list.
        tx.send(Live::End("folder changed".into())).unwrap();
        assert!(!ui.poll_updates());
        assert_eq!(ui.ended.as_deref(), Some("folder changed"));
    }

    #[test]
    fn avoid_control_sequences_and_clip_double_width_text() {
        assert_eq!(clipped("a\x1b\u{202e}\n", 5), "a   ");
        assert_eq!(clipped("人名x", 4), "人…");
        let ui = Picker::tags(Mode::Edit, &[], &[], &["safe\x1b[2J".into()]);
        let mut out = vec![];
        ui.draw(&mut out, "\x1b]0;unsafe\x07", (60, 10)).unwrap();
        assert!(!out.contains(&7));
        assert!(!String::from_utf8(out).unwrap().contains("\x1b]0;"));
    }
}
