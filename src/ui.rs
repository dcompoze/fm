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

pub fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let width = width.min(area.width);
    let height = height.min(area.height);
    Rect::new(
        area.x + (area.width - width) / 2,
        area.y + (area.height - height) / 2,
        width,
        height,
    )
}

pub struct Areas {
    pub body: Rect,
    pub tree: Rect,
    pub status: Rect,
    pub modal: Rect,
}

pub fn layout(area: Rect) -> Areas {
    let [body, status] = Layout::vertical([Constraint::Min(0), Constraint::Length(1)]).areas(area);
    let tree = window().inner(body);
    let modal = if tree.width < 12 || tree.height < 4 {
        body
    } else {
        tree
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
        .padding(Padding::horizontal(1))
}

pub fn popup(frame: &mut Frame, area: Rect, title: &str) -> Rect {
    let block = window().title(format!(" {title} "));
    let inner = block.inner(area);
    frame.render_widget(Clear, area);
    frame.render_widget(block, area);
    inner
}

pub fn placeholder(frame: &mut Frame, area: Rect, text: &str) {
    frame.render_widget(
        Line::styled(text, MUTED).centered(),
        centered(area, area.width, 1),
    );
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
