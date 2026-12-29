use crate::{application::Application, status::Level, ui};
use crossterm::event::{
    Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton, MouseEvent, MouseEventKind,
};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Command {
    Copy,
    Move,
    NewDirectory,
    NewFile,
    Path,
    Quit,
    Search,
    Shell,
}

impl Command {
    pub fn name(self) -> &'static str {
        match self {
            Self::Copy => "cp",
            Self::Move => "mv",
            Self::NewDirectory => "new-dir",
            Self::NewFile => "new-file",
            Self::Path => "path",
            Self::Quit => "quit",
            Self::Search => "search",
            Self::Shell => "sh",
        }
    }

    pub fn takes_argument(self) -> bool {
        matches!(
            self,
            Self::NewDirectory | Self::NewFile | Self::Search | Self::Shell
        )
    }
}

const COMMANDS: &[Command] = &[
    Command::Copy,
    Command::Move,
    Command::NewDirectory,
    Command::NewFile,
    Command::Path,
    Command::Quit,
    Command::Search,
    Command::Shell,
];

const WIDTH: u16 = 64;

#[derive(Default)]
pub struct Commands {
    pub visible: bool,
    pub input: String,
    pub suggestions: Suggestions,
}

impl Commands {
    pub fn open(&mut self, input: String) {
        self.visible = true;
        self.input = input;
        self.suggestions.reset();
    }

    pub fn close(&mut self) {
        *self = Self::default();
    }

    pub fn render(&mut self, frame: &mut Frame<'_>, area: Rect) {
        self.suggestions.render(frame, &self.input, area);
    }
}

impl Application<'_> {
    pub fn command_event(&mut self, event: Event) -> anyhow::Result<()> {
        let modal = ui::layout(self.terminal.get_frame().area()).modal;
        let bar = &mut self.commands;
        let submit = match event {
            Event::Mouse(mouse) => bar.suggestions.mouse(&bar.input, mouse, modal),
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                if bar.suggestions.navigate(&bar.input, key, modal.width) {
                    return Ok(());
                }
                match key.code {
                    KeyCode::Enter => true,
                    KeyCode::Esc => {
                        bar.close();
                        false
                    }
                    KeyCode::Backspace => {
                        if bar.input.pop().is_none() {
                            bar.close();
                        }
                        false
                    }
                    KeyCode::Char('u') if key.modifiers == KeyModifiers::CONTROL => {
                        bar.input.clear();
                        false
                    }
                    KeyCode::Char(c)
                        if !key
                            .modifiers
                            .intersects(KeyModifiers::CONTROL | KeyModifiers::ALT) =>
                    {
                        bar.input.push(c);
                        false
                    }
                    _ => false,
                }
            }
            _ => false,
        };
        if submit {
            let input = bar.input.clone();
            if let Some((command, argument)) = bar.suggestions.resolve(&input) {
                self.run_command(command, argument)?;
            } else if input.trim().is_empty() {
                bar.close();
            } else {
                self.notify(Level::Warning, "The command or its arguments are invalid.");
            }
        }

        Ok(())
    }
}

struct Grid {
    width: usize,
    columns: usize,
    rows: usize,
}

impl Grid {
    fn new(entries: &[Command], width: u16) -> Self {
        let item = COMMANDS
            .iter()
            .map(|command| command.name().len() + 1)
            .max()
            .unwrap_or(0);
        let columns = ((usize::from(width) + 2) / (item + 2)).clamp(1, 4);
        Self {
            width: (usize::from(width) + 2) / columns - 2,
            columns,
            rows: entries.len().div_ceil(columns),
        }
    }
}

#[derive(Default)]
pub struct Suggestions {
    query: String,
    selected: usize,
    moved: bool,
}

fn matching_commands(input: &str) -> Vec<Command> {
    let typed = input
        .split_whitespace()
        .next()
        .unwrap_or_default()
        .to_ascii_lowercase();
    let (exact, prefixed): (Vec<_>, Vec<_>) = COMMANDS
        .iter()
        .copied()
        .filter(|command| command.name().starts_with(&typed))
        .partition(|command| command.name() == typed);
    exact.into_iter().chain(prefixed).collect()
}

impl Suggestions {
    fn reset(&mut self) {
        *self = Self::default();
    }

    fn update(&mut self, input: &str) {
        if self.query != input {
            self.query = input.to_owned();
            self.selected = 0;
            self.moved = false;
        }
    }

    pub fn navigate(&mut self, input: &str, key: KeyEvent, width: u16) -> bool {
        self.update(input);
        let control = key.modifiers.contains(KeyModifiers::CONTROL);
        let (delta, across) = match key.code {
            KeyCode::Tab if key.modifiers.contains(KeyModifiers::SHIFT) => (-1, false),
            KeyCode::Down | KeyCode::Tab => (1, false),
            KeyCode::Up | KeyCode::BackTab => (-1, false),
            KeyCode::Char('n' | 'k') if control => (1, false),
            KeyCode::Char('p' | 'l') if control => (-1, false),
            KeyCode::Right => (1, true),
            KeyCode::Left => (-1, true),
            KeyCode::Char(';') if control => (1, true),
            KeyCode::Char('j') if control => (-1, true),
            _ => return false,
        };
        let entries = matching_commands(input);
        if entries.is_empty() {
            return true;
        }
        self.moved = true;
        if across {
            let rows = Grid::new(&entries, width.min(WIDTH).saturating_sub(4)).rows as isize;
            let target = self.selected as isize + delta * rows;
            if (0..entries.len() as isize).contains(&target) {
                self.selected = target as usize;
            }
        } else {
            self.selected =
                (self.selected as isize + delta).rem_euclid(entries.len() as isize) as usize;
        }
        true
    }

    pub fn resolve<'a>(&mut self, input: &'a str) -> Option<(Command, &'a str)> {
        self.update(input);
        if input.trim().is_empty() && !self.moved {
            return None;
        }
        let command = *matching_commands(input).get(self.selected)?;
        let argument = input
            .trim()
            .split_once(char::is_whitespace)
            .map_or("", |(_, rest)| rest.trim());
        (command.takes_argument() || argument.is_empty()).then_some((command, argument))
    }

    fn layout(&self, available: Rect, entries: &[Command]) -> (Rect, Grid, usize) {
        let width = available.width.min(WIDTH).saturating_sub(4);
        let grid = Grid::new(entries, width);
        let height = Grid::new(COMMANDS, width).rows.max(3) as u16 + 3;
        let area = ui::centered(available, WIDTH, height);
        let height = usize::from(area.height.saturating_sub(3));
        let scroll = (self.selected % grid.rows.max(1)).saturating_sub(height.saturating_sub(1));
        (area, grid, scroll)
    }

    pub fn mouse(&mut self, input: &str, mouse: MouseEvent, available: Rect) -> bool {
        self.update(input);
        let entries = matching_commands(input);
        let (area, grid, scroll) = self.layout(available, &entries);
        let x = mouse.column;
        let y = mouse.row;
        if x < area.x || x >= area.right() || y < area.y || y >= area.bottom() {
            return false;
        }
        let key = match mouse.kind {
            MouseEventKind::ScrollDown => KeyCode::Down,
            MouseEventKind::ScrollUp => KeyCode::Up,
            MouseEventKind::Down(MouseButton::Left) => {
                if x < area.x + 2
                    || x >= area.right().saturating_sub(2)
                    || y < area.y + 2
                    || y >= area.bottom().saturating_sub(1)
                {
                    return false;
                }
                let column = usize::from(x - area.x - 2) / (grid.width + 2);
                let row = usize::from(y - area.y - 2) + scroll;
                let index = column * grid.rows + row;
                if row < grid.rows
                    && index < entries.len()
                    && usize::from(x - area.x - 2) % (grid.width + 2) < grid.width
                {
                    self.selected = index;
                    self.moved = true;
                    return true;
                }
                return false;
            }
            _ => return false,
        };
        self.navigate(
            input,
            KeyEvent::new(key, KeyModifiers::NONE),
            available.width,
        );
        false
    }

    pub fn render(&mut self, frame: &mut Frame<'_>, input: &str, available: Rect) {
        self.update(input);
        let entries = matching_commands(input);
        let (area, grid, scroll) = self.layout(available, &entries);
        let inner = ui::popup(frame, area, "Commands");
        if inner.is_empty() {
            return;
        }
        let input = Line::from(vec![
            Span::styled(": ", ui::MUTED),
            Span::raw(ui::clean(input)),
        ]);
        let cursor = input.width().min(usize::from(inner.width - 1)) as u16;
        let offset = input
            .width()
            .saturating_sub(usize::from(cursor))
            .min(usize::from(u16::MAX)) as u16;
        frame.render_widget(
            Paragraph::new(input).scroll((0, offset)),
            Rect::new(inner.x, inner.y, inner.width, 1),
        );
        frame.set_cursor_position((inner.x + cursor, inner.y));
        let list = Rect::new(inner.x, inner.y + 1, inner.width, inner.height - 1);
        if entries.is_empty() {
            ui::placeholder(frame, list, "No match");
            return;
        }
        for column in 0..grid.columns {
            for row in scroll..grid.rows.min(scroll + usize::from(list.height)) {
                let index = column * grid.rows + row;
                let Some(command) = entries.get(index) else {
                    break;
                };
                let x = list.x + (column * (grid.width + 2)) as u16;
                let area = Rect::new(
                    x,
                    list.y + (row - scroll) as u16,
                    grid.width.min(list.width as usize) as u16,
                    1,
                );
                let style = if index == self.selected {
                    ui::HIGHLIGHT
                } else {
                    ui::BASE
                };
                frame.render_widget(
                    Paragraph::new(format!(":{}", command.name())).style(style),
                    area,
                );
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::*;

    #[test]
    fn commands_match_names_with_arguments() {
        assert_eq!(
            matching_commands(" NEW name "),
            vec![Command::NewDirectory, Command::NewFile]
        );
        assert_eq!(
            matching_commands("s"),
            vec![Command::Search, Command::Shell]
        );
        assert_eq!(
            matching_commands("sh printf 'hello world'"),
            vec![Command::Shell]
        );
        assert_eq!(matching_commands("Q"), vec![Command::Quit]);
        for input in ["unknown", "界"] {
            assert!(matching_commands(input).is_empty());
        }
        let mut suggestions = Suggestions::default();
        assert_eq!(
            suggestions.resolve(" SE hello world "),
            Some((Command::Search, "hello world"))
        );
        assert_eq!(suggestions.resolve("q"), Some((Command::Quit, "")));
        assert!(suggestions.resolve(" ").is_none());
        assert!(suggestions.resolve("quit unexpected").is_none());
    }

    #[test]
    fn commands_share_one_modal() -> Result<()> {
        for (width, height) in [(100, 20), (30, 12), (20, 6), (0, 0), (1, 1), (2, 2)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height))?;
            terminal.draw(|frame| Suggestions::default().render(frame, "new", frame.area()))?;
            if width >= 30 {
                let buffer = terminal.backend().buffer();
                let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
                assert!(text.contains("┌ Commands "));
                assert!(text.contains(": new"));
                assert!(text.contains(":new-file"));
                assert!(text.contains(":new-dir"));
                assert!(!text.contains(":quit"));
            }
        }
        Ok(())
    }

    #[test]
    fn navigation_follows_grid_columns() {
        let mut suggestions = Suggestions::default();
        let key = |code| KeyEvent::new(code, KeyModifiers::NONE);
        suggestions.navigate("n", key(KeyCode::Tab), 30);
        assert_eq!(suggestions.resolve("n"), Some((Command::NewFile, "")));
        suggestions.navigate("n", key(KeyCode::Tab), 30);
        assert_eq!(suggestions.resolve("n"), Some((Command::NewDirectory, "")));
        suggestions.navigate("n", key(KeyCode::BackTab), 30);
        assert_eq!(suggestions.resolve("n"), Some((Command::NewFile, "")));
        suggestions.navigate("", key(KeyCode::Right), 32);
        assert_eq!(suggestions.selected, 4);
        suggestions.navigate("", key(KeyCode::Right), 32);
        assert_eq!(suggestions.selected, 4);
        suggestions.navigate("", key(KeyCode::Left), 32);
        assert_eq!(suggestions.selected, 0);
        suggestions.navigate("", key(KeyCode::Up), 30);
        assert_eq!(suggestions.selected, 7);
        suggestions.navigate("", key(KeyCode::Down), 30);
        assert_eq!(suggestions.selected, 0);
        suggestions.navigate("unknown", key(KeyCode::BackTab), 30);
        assert_eq!(suggestions.selected, 0);
    }

    #[test]
    fn selection_stays_visible() -> Result<()> {
        let mut suggestions = Suggestions::default();
        suggestions.navigate("", KeyEvent::new(KeyCode::BackTab, KeyModifiers::NONE), 20);
        let mut terminal = Terminal::new(TestBackend::new(20, 4))?;
        terminal.draw(|frame| suggestions.render(frame, "", frame.area()))?;
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(2, 2)].symbol(), ":");
        assert_eq!(buffer[(2, 2)].bg, ui::HIGHLIGHT.bg.unwrap());
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(text.contains(":sh"));
        Ok(())
    }
}
