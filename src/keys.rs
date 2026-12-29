use std::collections::BTreeMap;

use anyhow::{bail, ensure, Context, Result};
use crossterm::event::{KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use serde::Deserialize;

#[derive(Clone, Copy, PartialEq, Eq)]
struct Key(KeyCode, KeyModifiers);

impl Key {
    fn new(code: KeyCode, mut mods: KeyModifiers) -> Self {
        let code = match code {
            KeyCode::BackTab => {
                mods.insert(KeyModifiers::SHIFT);
                KeyCode::Tab
            }
            KeyCode::Char(c) if c.is_ascii_uppercase() => {
                mods.insert(KeyModifiers::SHIFT);
                KeyCode::Char(c.to_ascii_lowercase())
            }
            KeyCode::Char(c) if c.is_ascii_punctuation() => {
                mods.remove(KeyModifiers::SHIFT);
                code
            }
            other => other,
        };
        Self(code, mods)
    }

    fn parse(mut text: &str) -> Result<Self> {
        let mut mods = KeyModifiers::NONE;
        while text.len() > 1 {
            let Some((name, tail)) = text.split_once(['-', '+']) else {
                break;
            };
            let modifier = match name.to_ascii_lowercase().as_str() {
                "ctrl" | "c" => KeyModifiers::CONTROL,
                "alt" => KeyModifiers::ALT,
                "shift" => KeyModifiers::SHIFT,
                _ => bail!("Unknown modifier '{name}'"),
            };
            ensure!(!mods.contains(modifier), "Repeated modifier '{name}'");
            mods.insert(modifier);
            text = tail;
        }
        let code = match text.to_ascii_lowercase().as_str() {
            "up" => KeyCode::Up,
            "down" => KeyCode::Down,
            "left" => KeyCode::Left,
            "right" => KeyCode::Right,
            "home" => KeyCode::Home,
            "end" => KeyCode::End,
            "pageup" => KeyCode::PageUp,
            "pagedown" => KeyCode::PageDown,
            "enter" => KeyCode::Enter,
            "esc" => KeyCode::Esc,
            "space" => KeyCode::Char(' '),
            "tab" => KeyCode::Tab,
            "backspace" => KeyCode::Backspace,
            "delete" => KeyCode::Delete,
            "insert" => KeyCode::Insert,
            _ if text.chars().count() == 1 => {
                KeyCode::Char(text.chars().next().context("Empty key")?)
            }
            name if name.starts_with('f') => {
                let n = name[1..].parse()?;
                ensure!((1..=24).contains(&n), "Invalid function key");
                KeyCode::F(n)
            }
            _ => bail!("Unknown key '{text}'"),
        };
        Ok(Self::new(code, mods))
    }
}

#[derive(Deserialize)]
#[serde(untagged)]
enum Shortcut {
    Single(String),
    Multiple(Vec<String>),
}

type Settings = BTreeMap<String, Shortcut>;

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Scopes {
    main: Settings,
    command: Settings,
    popup: Settings,
}

struct Binding<A> {
    sequence: Vec<Key>,
    action: A,
}

pub struct Bindings<A>(Vec<Binding<A>>);

impl<A: Copy> Bindings<A> {
    fn build(
        scope: &str,
        mut settings: Settings,
        definitions: &[(&str, A, &'static str)],
        labels: &mut Vec<(String, &'static str)>,
    ) -> Result<Self> {
        let mut bindings: Vec<Binding<A>> = Vec::new();
        for &(name, action, description) in definitions {
            let path = format!("tui.keys.{scope}.{name}");
            let values = match settings
                .remove(name)
                .with_context(|| format!("Missing {path}"))?
            {
                Shortcut::Single(value) => vec![value],
                Shortcut::Multiple(values) => values,
            };
            for value in &values {
                let sequence = value
                    .split_whitespace()
                    .map(Key::parse)
                    .collect::<Result<Vec<_>>>()
                    .with_context(|| format!("Invalid {path}: {value:?}"))?;
                ensure!(
                    !sequence.is_empty() && (scope == "main" || sequence.len() == 1),
                    "Invalid key sequence for {path}"
                );
                let Key(code, mods) = sequence[0];
                ensure!(
                    scope != "command"
                        || !matches!(code, KeyCode::Char(_))
                        || mods.intersects(KeyModifiers::ALT | KeyModifiers::CONTROL),
                    "Printable shortcuts are reserved for input in {path}"
                );
                ensure!(
                    !bindings
                        .iter()
                        .any(|b| b.sequence.starts_with(&sequence)
                            || sequence.starts_with(&b.sequence)),
                    "Duplicate or ambiguous shortcut {value:?} in {path}"
                );
                bindings.push(Binding { sequence, action });
            }
            if !values.is_empty() {
                labels.push((values.join(", "), description));
            }
        }
        if let Some(name) = settings.keys().next() {
            bail!("Unknown tui.keys.{scope}.{name}");
        }
        Ok(Self(bindings))
    }

    pub fn resolve(&self, key: KeyEvent) -> Option<A> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        let key = Key::new(key.code, key.modifiers);
        self.0
            .iter()
            .find(|b| b.sequence == [key])
            .map(|b| b.action)
    }

    fn advance(&self, key: KeyEvent, prefix: &mut Vec<Key>) -> Option<A> {
        if key.kind == KeyEventKind::Release {
            return None;
        }
        prefix.push(Key::new(key.code, key.modifiers));
        let binding = self.0.iter().find(|b| b.sequence.starts_with(prefix));
        if binding.is_some_and(|b| b.sequence.len() > prefix.len()) {
            return None;
        }
        prefix.clear();
        binding.map(|b| b.action)
    }
}

macro_rules! actions {
    ($scope:ident { $($variant:ident($name:literal, $description:literal)),+ $(,)? }) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum $scope { $($variant),+ }

        impl $scope {
            const DEFINITIONS: &'static [(&'static str, Self, &'static str)] = &[
                $(($name, Self::$variant, $description)),+
            ];
        }
    };
}

actions! { Main {
    Up("up", "Move up"),
    Down("down", "Move down"),
    Parent("parent", "Parent directory"),
    Enter("enter", "Enter directory"),
    Collapse("collapse", "Collapse directory"),
    Expand("expand", "Expand directory"),
    Toggle("toggle", "Toggle expansion"),
    Top("top", "First item"),
    Bottom("bottom", "Last item"),
    Search("search", "Search current list"),
    Find("find", "Find all files"),
    Open("open", "Open"),
    Preview("preview", "Preview"),
    Mark("mark", "Mark item"),
    NewFile("new_file", "New file"),
    NewDir("new_dir", "New directory"),
    Rename("rename", "Rename"),
    Copy("copy", "Copy"),
    Cut("cut", "Cut"),
    Paste("paste", "Paste"),
    PasteRoot("paste_root", "Paste in root directory"),
    Clear("clear", "Clear marks and clipboard"),
    Trash("trash", "Trash"),
    Edit("edit", "Edit"),
    EditWindow("edit_window", "Edit in window"),
    EditTerminal("edit_terminal", "Edit in terminal"),
    Shell("shell", "Shell"),
    ShellWindow("shell_window", "Shell in window"),
    ShellRoot("shell_root", "Shell in root directory"),
    Vscode("vscode", "VS Code"),
    VscodeRoot("vscode_root", "VS Code in root directory"),
    FileManager("file_manager", "File manager"),
    Images("images", "Image viewer"),
    Drag("drag", "Drag and drop"),
    GitLog("git_log", "Git log"),
    Hidden("hidden", "Toggle hidden files"),
    Refresh("refresh", "Refresh"),
    Commands("commands", "Commands"),
    Confirm("confirm", "Confirm file chooser"),
    Quit("quit", "Quit"),
    QuitChange("quit_change", "Quit and change directory"),
    Hotkeys("hotkeys", "Show hotkeys"),
    CopyTo("copy_to", "Copy to directory"),
    MoveTo("move_to", "Move to directory"),
    Path("path", "Copy path"),
    RunShell("run_shell", "Run shell command"),
}}

actions! { Command {
    Accept("accept", "Run command"),
    Cancel("cancel", "Close Commands"),
    Complete("complete", "Complete command"),
    PreviousSuggestion("previous_suggestion", "Previous suggestion"),
    NextSuggestion("next_suggestion", "Next suggestion"),
    Left("left", "Move cursor left"),
    Right("right", "Move cursor right"),
    Start("start", "Start of input"),
    End("end", "End of input"),
    Erase("erase", "Erase previous character"),
    Delete("delete", "Delete character"),
    Clear("clear", "Clear command input"),
}}

actions! { Popup {
    Cancel("cancel", "Close Hotkeys"),
    Up("up", "Scroll Hotkeys up"),
    Down("down", "Scroll Hotkeys down"),
}}

#[derive(Deserialize)]
#[serde(try_from = "Scopes")]
pub struct Keys {
    main: Bindings<Main>,
    pub command: Bindings<Command>,
    pub popup: Bindings<Popup>,
    pub labels: Vec<(String, &'static str)>,
    prefix: Vec<Key>,
}

impl TryFrom<Scopes> for Keys {
    type Error = anyhow::Error;

    fn try_from(settings: Scopes) -> Result<Self> {
        let mut labels = Vec::new();
        let main = Bindings::build("main", settings.main, Main::DEFINITIONS, &mut labels)?;
        let command = Bindings::build(
            "command",
            settings.command,
            Command::DEFINITIONS,
            &mut labels,
        )?;
        let popup = Bindings::build("popup", settings.popup, Popup::DEFINITIONS, &mut labels)?;
        ensure!(
            main.0
                .iter()
                .any(|b| matches!(b.action, Main::Quit | Main::QuitChange)),
            "Bind a quit shortcut in tui.keys.main"
        );
        ensure!(
            command.0.iter().any(|b| b.action == Command::Cancel)
                && popup.0.iter().any(|b| b.action == Popup::Cancel),
            "Bind cancel in command and popup"
        );
        Ok(Self {
            main,
            command,
            popup,
            labels,
            prefix: Vec::new(),
        })
    }
}

impl Keys {
    pub fn main(&mut self, key: KeyEvent) -> Option<Main> {
        self.main.advance(key, &mut self.prefix)
    }
}
