use std::ops::Range;
use std::path::Path;

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, BorderType, Clear, Padding};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

use crate::config::{Config, Tui};

pub fn clean(text: &str) -> String {
    text.replace(char::is_control, " ")
}

pub fn tail(text: &str, width: usize) -> String {
    if text.width() <= width {
        return text.to_owned();
    }
    if width == 0 {
        return String::new();
    }
    let mut start = text.len();
    let mut used = 1;
    for (index, _) in text.char_indices().rev() {
        used += text[index..start].width();
        if used > width {
            break;
        }
        start = index;
    }
    format!("…{}", &text[start..])
}

pub const COLUMN_GAP: usize = 2;

pub fn column_widths<'a>(rows: impl Iterator<Item = (&'a str, &'a str)>) -> (usize, usize) {
    rows.fold((0, 0), |(left, right), (name, description)| {
        (left.max(name.width()), right.max(description.width()))
    })
}

pub struct Areas {
    pub body: Rect,
    pub tree: Rect,
    pub status: Rect,
    pub modal: Rect,
}

pub fn layout(area: Rect, tui: &Tui) -> Areas {
    let [body, status] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
    let tree = Block::bordered()
        .padding(Padding::horizontal(tui.tree_padding.into()))
        .inner(body);
    let inner = Block::bordered().inner(body);
    let modal = if inner.height < 4 || inner.width < 12 {
        body
    } else {
        inner
    };
    Areas {
        body,
        tree,
        status,
        modal,
    }
}

pub fn window(tui: &Tui) -> Block<'static> {
    let theme = &tui.theme;
    Block::bordered()
        .border_type(if tui.rounded_borders {
            BorderType::Rounded
        } else {
            BorderType::Plain
        })
        .title_style(theme.window_title)
        .style(theme.background)
        .border_style(theme.border)
}

pub struct Popup {
    pub area: Rect,
    pub inner: Rect,
    title: &'static str,
}

impl Popup {
    pub fn new(
        tui: &Tui,
        available: Rect,
        title: &'static str,
        columns: usize,
        rows: usize,
    ) -> Self {
        fn fit(requested: usize, minimum: u16, available: u16) -> u16 {
            if available.saturating_sub(2) < minimum {
                available
            } else {
                requested.clamp(minimum as usize, (available - 2) as usize) as u16
            }
        }

        let width = fit(
            columns.max(title.width()) + 4,
            tui.modal_min_width,
            available.width,
        );
        let height = fit(rows + 2, tui.modal_min_height, available.height);
        let area = Rect::new(
            available.x + (available.width - width) / 2,
            available.y + (available.height - height).div_ceil(2),
            width,
            height,
        );
        let inner = if height < 3 || width < 3 {
            area
        } else if usize::from(width) >= columns + 4 {
            Block::bordered()
                .padding(Padding::horizontal(1))
                .inner(area)
        } else {
            Block::bordered().inner(area)
        };
        Self { area, inner, title }
    }

    pub fn draw(&self, frame: &mut Frame, tui: &Tui) {
        frame.render_widget(Clear, self.area);
        if self.inner != self.area {
            frame.render_widget(
                window(tui)
                    .style(tui.theme.popup)
                    .title(format!(" {} ", self.title)),
                self.area,
            );
        }
    }
}

pub fn placeholder(frame: &mut Frame, area: Rect, text: &str, style: Style) {
    if !area.is_empty() {
        let row = Rect::new(area.x, area.y + area.height / 2, area.width, 1);
        frame.render_widget(Line::styled(text, style).centered(), row);
    }
}

pub struct Header<'a> {
    pub window: Block<'static>,
    pub targets: Vec<(Range<usize>, &'a Path)>,
}

pub fn header<'a>(path: &'a Path, device: &str, body: Rect, config: &Config) -> Header<'a> {
    let theme = &config.tui.theme;
    let separator = config.separator(config.path_line_spacing);
    let width = usize::from(body.width.saturating_sub(2));
    let margin = usize::from(width > 2);
    let mut available = width - margin * 2;
    let active = path
        .file_name()
        .map_or_else(|| "/".into(), |name| clean(&name.to_string_lossy()));
    let active = tail(&active, available);
    let mut used = active.width();
    let device_width = device.width() + separator.width();
    let show_device = !device.is_empty() && used + device_width <= available;
    if show_device {
        used += device_width;
    }
    let mut window = window(&config.tui);
    let title_width = active.width() + 3;
    if title_width + used <= available {
        window = window.title(format!(" {active} "));
        available -= title_width;
    }
    let mut parts = vec![(path, active)];
    for dir in path.ancestors().skip(1) {
        let Some(name) = dir.file_name() else { break };
        let name = clean(&name.to_string_lossy());
        let next = used + separator.width() + name.width();
        if next > available {
            break;
        }
        parts.push((dir, name));
        used = next;
    }
    let mut line = Line::default().right_aligned();
    let mut targets = Vec::new();
    let origin = usize::from(body.x) + 1 + width - used - margin * 2;
    if margin > 0 {
        line.spans.push(Span::raw(" "));
    }
    if show_device {
        line.spans
            .push(Span::styled(device.to_owned(), theme.device));
        line.spans.push(Span::styled(separator.clone(), theme.tabs));
    }
    for (i, (dir, name)) in parts.into_iter().rev().enumerate() {
        if i > 0 {
            line.spans.push(Span::styled(separator.clone(), theme.tabs));
        }
        let start = origin + line.width();
        let style = if dir == path {
            theme.active_tab
        } else {
            theme.tabs
        };
        targets.push((start..start + name.width(), dir));
        line.spans.push(Span::styled(name, style));
    }
    if margin > 0 {
        line.spans.push(Span::raw(" "));
    }
    Header {
        window: window.title(line),
        targets,
    }
}
