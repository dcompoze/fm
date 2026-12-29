use std::ops::Range;
use std::path::Path;

use ratatui::layout::{Constraint, Layout, Rect};
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{Block, Clear, Padding};
use ratatui::Frame;
use unicode_width::UnicodeWidthStr;

pub const BASE: Style = Style::new().fg(Color::Reset).bg(Color::Reset);
pub const HIGHLIGHT: Style = Style::new().bg(Color::Rgb(39, 42, 45));
pub const MUTED: Style = Style::new().fg(Color::Rgb(167, 172, 179));
pub const ACCENT: Style = Style::new().fg(Color::Rgb(155, 237, 253));
pub const WARNING: Style = Style::new().fg(Color::Rgb(252, 221, 125));
pub const ERROR: Style = Style::new().fg(Color::Rgb(252, 125, 125));
pub const GUIDE: Style = Style::new().fg(Color::Rgb(53, 57, 62));
const BORDER: Style = Style::new().fg(Color::Rgb(101, 108, 118));
const ACTIVE: Style = Style::new().fg(Color::Blue);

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

pub fn layout(area: Rect) -> Areas {
    let [body, status] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
    let tree = window().padding(Padding::horizontal(1)).inner(body);
    let inner = window().inner(body);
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

pub fn window() -> Block<'static> {
    Block::bordered()
        .title_style(BASE)
        .style(BASE)
        .border_style(BORDER)
}

pub struct Popup {
    pub area: Rect,
    pub inner: Rect,
    title: &'static str,
}

impl Popup {
    pub fn new(available: Rect, title: &'static str, columns: usize, rows: usize) -> Self {
        fn fit(requested: usize, minimum: u16, available: u16) -> u16 {
            if available < minimum + 2 {
                available
            } else {
                requested.clamp(minimum as usize, (available - 2) as usize) as u16
            }
        }

        let width = fit(columns.max(title.width()) + 4, 32, available.width);
        let height = fit(rows + 2, 6, available.height);
        let area = Rect::new(
            available.x + (available.width - width) / 2,
            available.y + (available.height - height).div_ceil(2),
            width,
            height,
        );
        let inner = if height < 3 || width < 3 {
            area
        } else if usize::from(width) >= columns + 4 {
            window().padding(Padding::horizontal(1)).inner(area)
        } else {
            window().inner(area)
        };
        Self { area, inner, title }
    }

    pub fn draw(&self, frame: &mut Frame) {
        frame.render_widget(Clear, self.area);
        if self.inner != self.area {
            frame.render_widget(window().title(format!(" {} ", self.title)), self.area);
        }
    }
}

pub fn placeholder(frame: &mut Frame, area: Rect, text: &str) {
    if !area.is_empty() {
        let row = Rect::new(area.x, area.y + area.height / 2, area.width, 1);
        frame.render_widget(Line::styled(text, MUTED).centered(), row);
    }
}

pub struct Breadcrumbs<'a> {
    pub line: Line<'static>,
    pub targets: Vec<(Range<usize>, &'a Path)>,
}

pub fn breadcrumbs(path: &Path, body: Rect) -> Breadcrumbs<'_> {
    let width = body.width.saturating_sub(2);
    let margin = usize::from(width > 2);
    let available = usize::from(width) - margin * 2;
    let mut parts = Vec::new();
    let mut used = 0;
    for dir in path.ancestors() {
        let Some(name) = dir.file_name() else { break };
        let name = clean(&name.to_string_lossy());
        let name = if dir == path {
            tail(&name, available)
        } else {
            name
        };
        let next = used + name.width() + if parts.is_empty() { 0 } else { 3 };
        if !parts.is_empty() && next > available {
            break;
        }
        parts.push((dir, name));
        used = next;
    }
    if parts.is_empty() {
        parts.push((path, "/".into()));
    }
    let mut line = Line::default();
    let mut targets = Vec::new();
    if margin > 0 {
        line.spans.push(Span::raw(" "));
    }
    for (i, (dir, name)) in parts.into_iter().rev().enumerate() {
        if i > 0 {
            line.spans.push(Span::styled(" · ", MUTED));
        }
        let start = usize::from(body.x) + 1 + line.width();
        let style = if dir == path {
            ACTIVE
        } else {
            Style::default()
        };
        targets.push((start..start + name.width(), dir));
        line.spans.push(Span::styled(name, style));
    }
    if margin > 0 {
        line.spans.push(Span::raw(" "));
    }
    Breadcrumbs { line, targets }
}
