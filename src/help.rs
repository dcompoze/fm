use crate::ui;
use crossterm::event::{Event, KeyCode, KeyEventKind, KeyModifiers, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

const HOTKEYS: &[(&str, &str)] = &[
    ("l, Up", "Move up"),
    ("k, Down", "Move down"),
    ("j", "Parent directory"),
    (";", "Enter directory"),
    ("Left", "Collapse directory"),
    ("Right", "Expand directory"),
    ("x", "Toggle expansion"),
    ("g g", "First item"),
    ("g e", "Last item"),
    ("/", "Search current list"),
    ("f", "Find all files"),
    ("o", "Open"),
    ("i", "Preview"),
    ("Space", "Mark item"),
    ("n", "New file"),
    ("Shift+n", "New directory"),
    ("r", "Rename"),
    ("y", "Copy"),
    ("c", "Cut"),
    ("p", "Paste"),
    ("Ctrl+p", "Paste in root directory"),
    ("Shift+c", "Clear marks and clipboard"),
    ("Shift+t", "Trash"),
    ("e", "Edit"),
    ("Shift+e", "Edit in window"),
    ("Ctrl+e", "Edit in terminal"),
    ("s", "Shell"),
    ("Shift+s", "Shell in window"),
    ("Ctrl+s", "Shell in root directory"),
    ("Shift+v", "VS Code"),
    ("Ctrl+v", "VS Code in root directory"),
    ("Shift+f", "File manager"),
    ("Shift+i", "Image viewer"),
    ("Shift+d", "Drag and drop"),
    ("Shift+l", "Git log"),
    ("Shift+z", "Toggle hidden files"),
    ("Ctrl+r", "Refresh"),
    (":", "Commands"),
    ("h", "Confirm file chooser"),
    ("q", "Quit"),
    ("Shift+q", "Quit and change directory"),
    ("?", "Show hotkeys"),
    ("Tab", "Complete command"),
    ("Down", "Next command suggestion"),
    ("S-Tab, Up", "Previous command suggestion"),
    ("Left, Right", "Move input cursor"),
    ("Enter", "Run selected command"),
    ("Ctrl+u", "Clear command input"),
    ("Esc", "Close popup"),
];

#[derive(Default)]
pub struct Help {
    pub visible: bool,
    offset: usize,
}

impl Help {
    pub fn open(&mut self) {
        self.visible = true;
        self.offset = 0;
    }

    pub fn handle_event(&mut self, event: Event) {
        match event {
            Event::Key(key) if key.kind != KeyEventKind::Release => {
                if matches!(key.modifiers, KeyModifiers::NONE | KeyModifiers::SHIFT) {
                    match key.code {
                        KeyCode::Esc | KeyCode::Char('?') => self.visible = false,
                        KeyCode::Down | KeyCode::Char('k') => self.scroll_down(),
                        KeyCode::Up | KeyCode::Char('l') => {
                            self.offset = self.offset.saturating_sub(1);
                        }
                        _ => {}
                    }
                }
            }
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::ScrollDown => self.scroll_down(),
                MouseEventKind::ScrollUp => self.offset = self.offset.saturating_sub(1),
                _ => {}
            },
            _ => {}
        }
    }

    fn scroll_down(&mut self) {
        self.offset = (self.offset + 1).min(HOTKEYS.len());
    }

    pub fn render(&mut self, frame: &mut Frame<'_>, size: Rect) {
        let (key_width, description_width) = ui::column_widths(HOTKEYS.iter().copied());
        let column_width = key_width + ui::COLUMN_GAP + description_width;
        let double = column_width * 2 + ui::COLUMN_GAP;
        let (columns, width) = if usize::from(size.width) >= double + 4 {
            (2, double)
        } else {
            (1, column_width)
        };
        let rows = HOTKEYS.len().div_ceil(columns);
        let popup = ui::Popup::new(size, "Hotkeys", width, rows);
        popup.draw(frame);
        let inner = popup.inner;
        let visible_rows = inner.height as usize;
        self.offset = self.offset.min(rows.saturating_sub(visible_rows));
        let gap = ui::COLUMN_GAP as u16;
        let column_width = (inner.width.saturating_add(gap) / columns as u16).saturating_sub(gap);
        let label_width = key_width.min(column_width as usize / 2);
        for column in 0..columns {
            let lines: Vec<Line> = (self.offset..rows)
                .take(visible_rows)
                .filter_map(|row| HOTKEYS.get(column * rows + row))
                .map(|(keys, action)| {
                    Line::from(vec![
                        Span::styled(format!("{keys:<label_width$.label_width$}"), ui::ACCENT),
                        Span::raw(" ".repeat(ui::COLUMN_GAP)),
                        Span::raw(*action),
                    ])
                })
                .collect();
            let area = Rect::new(
                inner.x + column as u16 * (column_width + gap),
                inner.y,
                column_width,
                visible_rows as u16,
            );
            frame.render_widget(Paragraph::new(lines), area);
        }
    }
}

#[cfg(test)]
mod tests {
    use anyhow::Result;
    use crossterm::event::KeyEvent;
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::*;

    #[test]
    fn popup_handles_keys() {
        let mut help = Help::default();
        help.open();
        for code in [KeyCode::Char('q'), KeyCode::Char('f'), KeyCode::Char('k')] {
            help.handle_event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)));
        }
        assert!(help.visible);
        assert_eq!(help.offset, 1);
        help.handle_event(Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)));
        assert!(!help.visible);
        help.open();
        assert_eq!(help.offset, 0);
        help.handle_event(Event::Key(KeyEvent::new(
            KeyCode::Char('?'),
            KeyModifiers::SHIFT,
        )));
        assert!(!help.visible);
    }

    #[test]
    fn popup_fits_resized_terminal() -> Result<()> {
        let mut help = Help::default();
        for (width, height) in [(120, 40), (80, 24), (30, 10), (1, 1), (0, 0)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height))?;
            help.offset = HOTKEYS.len();
            terminal.draw(|frame| help.render(frame, ui::layout(frame.area()).modal))?;
            if width == 120 {
                let buffer = terminal.backend().buffer();
                let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
                assert!(text.contains("Hotkeys"));
                assert!(text.contains("Find all files"));
                assert!(text.contains("Show hotkeys"));
            }
        }
        Ok(())
    }
}
