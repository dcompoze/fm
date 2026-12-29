use crate::{
    application::Application,
    config::Tui,
    keys::{Bindings, Command as Edit},
    ui,
};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Search,
    Copy,
    Find,
    Hidden,
    Hotkeys,
    Move,
    NewDirectory,
    NewFile,
    Open,
    Path,
    Preview,
    Quit,
    Refresh,
    Rename,
    Shell,
}

impl Command {
    fn label(self) -> (&'static str, &'static str) {
        match self {
            Self::Search => ("search", "Search the current file list"),
            Self::Copy => ("cp", "Copy to the target directory"),
            Self::Find => ("find", "Find files recursively"),
            Self::Hidden => ("hidden", "Toggle hidden files"),
            Self::Hotkeys => ("hotkeys", "Show keyboard shortcuts"),
            Self::Move => ("mv", "Move to the target directory"),
            Self::NewDirectory => ("new-dir", "Create a directory"),
            Self::NewFile => ("new-file", "Create a file"),
            Self::Open => ("open", "Open the selected item"),
            Self::Path => ("path", "Copy the selected path"),
            Self::Preview => ("preview", "Preview the selected item"),
            Self::Quit => ("quit", "Quit the file manager"),
            Self::Refresh => ("refresh", "Reload the file tree"),
            Self::Rename => ("rename", "Rename selected items"),
            Self::Shell => ("sh", "Run a shell command"),
        }
    }

    pub fn name(self) -> &'static str {
        self.label().0
    }

    pub fn takes_argument(self) -> bool {
        matches!(
            self,
            Self::NewDirectory | Self::NewFile | Self::Search | Self::Shell
        )
    }
}

const COMMANDS: &[Command] = &[
    Command::Search,
    Command::Copy,
    Command::Find,
    Command::Hidden,
    Command::Hotkeys,
    Command::Move,
    Command::NewDirectory,
    Command::NewFile,
    Command::Open,
    Command::Path,
    Command::Preview,
    Command::Quit,
    Command::Refresh,
    Command::Rename,
    Command::Shell,
];

#[derive(Default)]
pub struct Commands {
    pub visible: bool,
    input: String,
    cursor: usize,
    items: Vec<Command>,
    selected: usize,
}

struct CommandLayout {
    popup: ui::Popup,
    list: Rect,
    offset: usize,
    name_width: usize,
}

impl Commands {
    pub fn open(&mut self, input: String) {
        self.visible = true;
        self.cursor = input.len();
        self.input = input;
        self.filter();
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }

    fn invocation(&self) -> Option<(Command, &str)> {
        let (name, args) = self.input.trim_start().split_once(char::is_whitespace)?;
        let name = name.to_ascii_lowercase();
        let mut matches = COMMANDS
            .iter()
            .copied()
            .filter(|cmd| cmd.name().starts_with(&name));
        let first = matches.next()?;
        if !first.takes_argument() && !args.trim().is_empty() {
            return None;
        }
        (first.name() == name || matches.next().is_none()).then_some((first, args.trim()))
    }

    fn filter(&mut self) {
        self.selected = 0;
        self.items.clear();
        if let Some((command, _)) = self.invocation() {
            self.items.push(command);
            return;
        }
        let query = self.input.trim().to_ascii_lowercase();
        self.items.extend(COMMANDS.iter().copied().filter(|cmd| {
            let (name, description) = cmd.label();
            name.contains(&query) || description.to_ascii_lowercase().contains(&query)
        }));
        self.items.sort_by_key(|cmd| {
            let name = cmd.name();
            (
                name != query,
                !name.starts_with(&query),
                !name.contains(&query),
            )
        });
    }

    fn select(&mut self, delta: isize) {
        if !self.items.is_empty() {
            self.selected =
                (self.selected as isize + delta).rem_euclid(self.items.len() as isize) as usize;
        }
    }

    fn complete(&mut self, index: usize) {
        if self.invocation().is_some() {
            return;
        }
        if let Some(command) = self.items.get(index) {
            self.open(format!("{} ", command.name()));
        }
    }

    fn insert(&mut self, text: &str) {
        let text = if self.input.is_empty() {
            text.strip_prefix(':').unwrap_or(text)
        } else {
            text
        };
        let text = ui::clean(text);
        self.input.insert_str(self.cursor, &text);
        self.cursor += text.len();
        self.filter();
    }

    fn edit(&mut self, key: KeyEvent, bindings: &Bindings<Edit>) -> bool {
        let before = self.input[..self.cursor]
            .char_indices()
            .next_back()
            .map_or(0, |(i, _)| i);
        let after = self.input[self.cursor..]
            .chars()
            .next()
            .map_or(self.cursor, |c| self.cursor + c.len_utf8());
        match bindings.resolve(key) {
            Some(Edit::Accept) => return true,
            Some(Edit::Cancel) => self.close(),
            Some(Edit::Complete) => self.complete(self.selected),
            Some(Edit::PreviousSuggestion) => self.select(-1),
            Some(Edit::NextSuggestion) => self.select(1),
            Some(Edit::Left) => self.cursor = before,
            Some(Edit::Right) => self.cursor = after,
            Some(Edit::Start) => self.cursor = 0,
            Some(Edit::End) => self.cursor = self.input.len(),
            Some(Edit::Erase) => {
                self.input.drain(before..self.cursor);
                self.cursor = before;
                self.filter();
            }
            Some(Edit::Delete) => {
                self.input.drain(self.cursor..after);
                self.filter();
            }
            Some(Edit::Clear) => self.open(String::new()),
            None => {
                if let KeyCode::Char(c) = key.code {
                    if !key
                        .modifiers
                        .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT)
                    {
                        self.insert(c.encode_utf8(&mut [0; 4]));
                    }
                }
            }
        }
        false
    }

    fn layout(&self, available: Rect, tui: &Tui) -> CommandLayout {
        let (name, description) = ui::column_widths(COMMANDS.iter().copied().map(Command::label));
        let name_width = name + ui::COLUMN_GAP;
        let popup = ui::Popup::new(
            tui,
            available,
            "Commands",
            name_width + description,
            COMMANDS.len().min(usize::from(tui.command_rows)) + 1,
        );
        let inner = popup.inner;
        let list = Rect::new(
            inner.x,
            inner.y + 1,
            inner.width,
            inner.height.saturating_sub(1),
        );
        let height = usize::from(list.height);
        let offset = self
            .selected
            .saturating_sub(height / 2)
            .min(self.items.len().saturating_sub(height));
        CommandLayout {
            popup,
            list,
            offset,
            name_width,
        }
    }

    fn mouse(&mut self, mouse: MouseEvent, available: Rect, tui: &Tui) {
        let layout = self.layout(available, tui);
        let point = (mouse.column, mouse.row).into();
        match mouse.kind {
            MouseEventKind::ScrollUp => self.select(-1),
            MouseEventKind::ScrollDown => self.select(1),
            MouseEventKind::Down(MouseButton::Left) if layout.list.contains(point) => {
                self.complete(layout.offset + usize::from(mouse.row - layout.list.y));
            }
            MouseEventKind::Down(MouseButton::Left) if !layout.popup.area.contains(point) => {
                self.close()
            }
            _ => {}
        }
    }

    pub fn render(&self, frame: &mut Frame<'_>, available: Rect, tui: &Tui) {
        let CommandLayout {
            popup,
            list,
            offset,
            name_width,
        } = self.layout(available, tui);
        popup.draw(frame, tui);
        let inner = popup.inner;
        if inner.is_empty() {
            return;
        }
        let cursor = self.input[..self.cursor].width();
        let scroll = cursor.saturating_sub(usize::from(inner.width - 1));
        frame.render_widget(
            Paragraph::new(self.input.as_str())
                .style(tui.theme.command)
                .scroll((0, scroll.min(u16::MAX as usize) as u16)),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
        frame.set_cursor_position((inner.x + (cursor - scroll) as u16, inner.y));
        if list.is_empty() {
            return;
        }
        if self.items.is_empty() {
            ui::placeholder(frame, list, "No match", tui.theme.hint);
            return;
        }
        for (row, command) in self
            .items
            .iter()
            .skip(offset)
            .take(usize::from(list.height))
            .enumerate()
        {
            let (name, description) = command.label();
            let line = Line::from(vec![
                Span::raw(format!("{name:<name_width$}")),
                Span::styled(description, tui.theme.hint),
            ]);
            let style = if row + offset == self.selected {
                tui.theme.highlight
            } else {
                tui.theme.popup
            };
            frame.render_widget(
                Paragraph::new(line).style(style),
                Rect::new(list.x, list.y + row as u16, list.width, 1),
            );
        }
    }
}

impl Application<'_> {
    pub fn command_event(&mut self, event: Event) -> anyhow::Result<()> {
        let commands = &mut self.commands;
        let tui = &self.configuration.tui;
        match event {
            Event::Mouse(mouse) => commands.mouse(
                mouse,
                ui::layout(self.terminal.get_frame().area(), tui).modal,
                tui,
            ),
            Event::Paste(text) => commands.insert(&text),
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                if !commands.edit(key, &tui.keys.command) {
                    return Ok(());
                }
                let Some(&command) = commands.items.get(commands.selected) else {
                    return Ok(());
                };
                let argument = commands
                    .invocation()
                    .map_or("", |(_, args)| args)
                    .to_owned();
                self.run_command(command, &argument)?;
            }
            _ => {}
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use crate::config::Config;
    use anyhow::Result;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::*;

    fn key(code: KeyCode) -> KeyEvent {
        KeyEvent::new(code, KeyModifiers::NONE)
    }

    #[test]
    fn filter_ranks_names_before_descriptions() {
        let tui = Config::parse("", &[]).unwrap().tui;
        let mut commands = Commands::default();
        commands.open("SH".into());
        assert_eq!(commands.items[0], Command::Shell);
        commands.open("quit unexpected".into());
        assert!(commands.items.is_empty());
        commands.open("CREATE".into());
        assert_eq!(commands.items, [Command::NewDirectory, Command::NewFile]);
        commands.edit(key(KeyCode::Down), &tui.keys.command);
        commands.edit(key(KeyCode::Tab), &tui.keys.command);
        assert_eq!(commands.input, "new-file ");
        assert_eq!(commands.items, [Command::NewFile]);
        commands.insert("a file.txt");
        assert_eq!(
            commands.invocation(),
            Some((Command::NewFile, "a file.txt"))
        );
    }

    #[test]
    fn cursor_edits_preserve_unicode_arguments() {
        let tui = Config::parse("", &[]).unwrap().tui;
        let mut commands = Commands::default();
        commands.open(String::new());
        commands.insert(":sh echo 界x");
        commands.edit(key(KeyCode::Left), &tui.keys.command);
        commands.edit(key(KeyCode::Backspace), &tui.keys.command);
        commands.edit(key(KeyCode::Char('ä')), &tui.keys.command);
        commands.edit(key(KeyCode::Delete), &tui.keys.command);
        assert_eq!(commands.invocation(), Some((Command::Shell, "echo ä")));
    }

    #[test]
    fn filtering_preserves_modal_bounds() -> Result<()> {
        let tui = Config::parse("", &[]).unwrap().tui;
        let mut commands = Commands::default();
        let mut terminal = Terminal::new(TestBackend::new(100, 36))?;
        let area = terminal.get_frame().area();
        let layout = commands.layout(area, &tui);
        let bounds = layout.popup.area;
        let list = layout.list;
        assert_eq!(list.height as usize, COMMANDS.len());
        for input in ["", "new", "unknown", &"search 界".repeat(12)] {
            commands.open(input.to_owned());
            terminal.draw(|frame| commands.render(frame, area, &tui))?;
            let buffer = terminal.backend().buffer();
            assert_eq!(buffer[(bounds.x, bounds.y)].symbol(), "┌");
            assert_eq!(
                buffer[(bounds.right() - 1, bounds.bottom() - 1)].symbol(),
                "┘"
            );
            if input == "new" {
                let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
                assert!(text.contains("new-dir   Create a directory"));
                assert!(text.contains("new-file  Create a file"));
                assert_eq!(
                    buffer[(list.x + layout.name_width as u16, list.y)].fg,
                    tui.theme.hint.fg.unwrap()
                );
                assert_eq!(
                    buffer[(list.right() - 1, list.y)].bg,
                    tui.theme.highlight.bg.unwrap()
                );
            }
            if input == "unknown" {
                let middle = (list.x + list.width / 2 - 4, list.y + list.height / 2);
                assert_eq!(buffer[middle].symbol(), "N");
            }
        }
        Ok(())
    }

    #[test]
    fn selection_survives_small_terminals() -> Result<()> {
        let tui = Config::parse("", &[]).unwrap().tui;
        let mut commands = Commands::default();
        commands.open("new".into());
        commands.edit(key(KeyCode::Up), &tui.keys.command);
        for (width, height) in [(18, 4), (1, 1), (0, 0)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height))?;
            terminal.draw(|frame| commands.render(frame, frame.area(), &tui))?;
            if width == 18 {
                let buffer = terminal.backend().buffer();
                let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
                assert!(text.contains("new-file"));
                assert_eq!(buffer[(1, 2)].bg, tui.theme.highlight.bg.unwrap());
            }
        }
        Ok(())
    }
}
