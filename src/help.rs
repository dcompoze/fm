use crate::{
    config::Tui,
    keys::{Keys, Popup},
    ui,
};
use crossterm::event::{Event, MouseEventKind};
use ratatui::layout::Rect;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use ratatui::Frame;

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

    pub fn handle_event(&mut self, event: Event, keys: &Keys) {
        let action = match event {
            Event::Key(key) => keys.popup.resolve(key),
            Event::Mouse(mouse) => match mouse.kind {
                MouseEventKind::ScrollDown => Some(Popup::Down),
                MouseEventKind::ScrollUp => Some(Popup::Up),
                _ => None,
            },
            _ => None,
        };
        match action {
            Some(Popup::Cancel) => self.visible = false,
            Some(Popup::Down) => self.offset = (self.offset + 1).min(keys.labels.len()),
            Some(Popup::Up) => self.offset = self.offset.saturating_sub(1),
            None => {}
        }
    }

    pub fn render(&mut self, frame: &mut Frame<'_>, size: Rect, tui: &Tui) {
        let labels = &tui.keys.labels;
        let (key_width, description_width) =
            ui::column_widths(labels.iter().map(|(key, text)| (key.as_str(), *text)));
        let column_width = key_width + ui::COLUMN_GAP + description_width;
        let double = column_width * 2 + ui::COLUMN_GAP;
        let (columns, width) = if usize::from(size.width) >= double + 4 {
            (2, double)
        } else {
            (1, column_width)
        };
        let rows = labels.len().div_ceil(columns);
        let popup = ui::Popup::new(tui, size, "Hotkeys", width, rows);
        popup.draw(frame, tui);
        let inner = popup.inner;
        let visible_rows = inner.height as usize;
        self.offset = self.offset.min(rows.saturating_sub(visible_rows));
        let gap = ui::COLUMN_GAP as u16;
        let column_width = (inner.width.saturating_add(gap) / columns as u16).saturating_sub(gap);
        let label_width = if (inner.width as usize) < width {
            key_width.min(column_width as usize / 2)
        } else {
            key_width
        };
        for column in 0..columns {
            let lines: Vec<Line> = (self.offset..rows)
                .take(visible_rows)
                .filter_map(|row| labels.get(column * rows + row))
                .map(|(keys, action)| {
                    Line::from(vec![
                        Span::styled(
                            format!("{keys:<label_width$.label_width$}"),
                            tui.theme.focus,
                        ),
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
    use crate::config::Config;
    use anyhow::Result;
    use crossterm::event::{KeyCode, KeyEvent, KeyModifiers};
    use ratatui::backend::TestBackend;
    use ratatui::Terminal;

    use super::*;

    #[test]
    fn popup_handles_keys() -> Result<()> {
        let keys = Config::parse("", &[])?.tui.keys;
        let mut help = Help::default();
        help.open();
        for code in [KeyCode::Char('q'), KeyCode::Char('f'), KeyCode::Char('k')] {
            help.handle_event(Event::Key(KeyEvent::new(code, KeyModifiers::NONE)), &keys);
        }
        assert!(help.visible);
        assert_eq!(help.offset, 1);
        help.handle_event(
            Event::Key(KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE)),
            &keys,
        );
        assert!(!help.visible);
        help.open();
        assert_eq!(help.offset, 0);
        help.handle_event(
            Event::Key(KeyEvent::new(KeyCode::Char('?'), KeyModifiers::SHIFT)),
            &keys,
        );
        assert!(!help.visible);
        Ok(())
    }

    #[test]
    fn popup_fits_resized_terminal() -> Result<()> {
        let tui = Config::parse("", &[])?.tui;
        let mut help = Help::default();
        for (width, height) in [(120, 40), (80, 24), (30, 10), (1, 1), (0, 0)] {
            let mut terminal = Terminal::new(TestBackend::new(width, height))?;
            help.offset = tui.keys.labels.len();
            terminal
                .draw(|frame| help.render(frame, ui::layout(frame.area(), &tui).modal, &tui))?;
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
