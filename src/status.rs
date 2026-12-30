use std::collections::HashSet;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;
use serde::Deserialize;
use unicode_width::UnicodeWidthStr;

use crate::{application::Application, config::Programs, ui};

const DISCONNECTED: &str = "The shared clipboard is offline.";

#[derive(Default)]
pub struct Repository {
    branch: String,
    changes: String,
    lines: String,
    commits: String,
    pub modules: HashSet<PathBuf>,
}

fn output(root: &Path, mut program: Command) -> Option<String> {
    let output = program.current_dir(root).output().ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

pub fn device_name(mut command: Command) -> String {
    let Ok(result) = command.output() else {
        return "unknown".into();
    };
    if !result.status.success() {
        return "unknown".into();
    }
    let text = String::from_utf8_lossy(&result.stdout);
    device_identifier(text.trim())
}

fn device_identifier(text: &str) -> String {
    let (source, label) = text.split_once(' ').unwrap_or((text, ""));
    let name = source.rsplit('/').next().unwrap_or_default();
    let valid = |word: &str| {
        !matches!(word, "" | "-")
            && !word.contains(['\\', '/'])
            && !word.chars().any(|c| c.is_control() || c.is_whitespace())
    };
    if valid(label) && label.width() <= 16 {
        label.into()
    } else if valid(name) {
        ui::tail(name, 16)
    } else {
        "unknown".into()
    }
}

impl Repository {
    pub fn load(root: &Path, programs: &Programs) -> Self {
        let (branch, changes) = if let Some(text) = output(root, programs.git_status.command()) {
            let mut fields = text.lines();
            (
                fields.next().unwrap_or_default().to_owned(),
                fields.collect::<Vec<_>>().join(" "),
            )
        } else if let Some(text) = output(root, programs.git_fallback.command()) {
            let mut lines = text.lines();
            let head = lines.next().unwrap_or_default().trim_start_matches("## ");
            let name = head
                .split("...")
                .next()
                .unwrap_or_default()
                .trim_start_matches("No commits yet on ");
            let count = lines.count();
            (
                name.to_owned(),
                if count > 0 {
                    count.to_string()
                } else {
                    String::new()
                },
            )
        } else {
            return Self::default();
        };
        if branch.is_empty() {
            return Self::default();
        }
        let modules = output(root, programs.git_modules.command())
            .unwrap_or_default()
            .lines()
            .map(|path| root.join(path))
            .collect();
        Self {
            branch,
            changes,
            modules,
            lines: output(root, programs.code_lines.command()).unwrap_or_default(),
            commits: output(root, programs.commit_count.command()).unwrap_or_default(),
        }
    }
}

#[derive(Clone, Copy, Eq, Ord, PartialEq, PartialOrd)]
pub enum Level {
    Info,
    Warning,
    Error,
}

pub struct Notice {
    level: Level,
    text: &'static str,
    expires: Instant,
}

impl Application<'_> {
    pub fn clipboard_disconnected(&mut self) {
        self.notify(Level::Warning, DISCONNECTED);
    }

    pub fn clipboard_restored(&mut self) {
        self.notice.take_if(|notice| notice.text == DISCONNECTED);
        self.notify(Level::Info, "The shared clipboard is back online.");
    }

    pub fn notify(&mut self, level: Level, text: &'static str) {
        let now = Instant::now();
        if self.notice.as_ref().is_some_and(|active| {
            active.expires > now
                && (active.level > level || active.level == level && active.text == text)
        }) {
            return;
        }
        let tui = &self.configuration.tui;
        let seconds = if level == Level::Info {
            tui.message_seconds
        } else {
            tui.alert_seconds
        };
        self.notice = Some(Notice {
            level,
            text,
            expires: now + Duration::from_secs(seconds.into()),
        });
    }

    pub fn notice_wait(&mut self) -> Option<Duration> {
        let now = Instant::now();
        self.notice.take_if(|notice| notice.expires <= now);
        self.notice.as_ref().map(|notice| notice.expires - now)
    }

    pub fn statusbar(&self, width: usize) -> Paragraph<'static> {
        let config = &self.configuration;
        let theme = &config.tui.theme;
        if let Some(notice) = &self.notice {
            let style = match notice.level {
                Level::Info => theme.success,
                Level::Warning => theme.warning,
                Level::Error => theme.error,
            };
            return Paragraph::new(Line::styled(format!(" {}", notice.text), style))
                .style(theme.statusline);
        }
        let selected = self
            .list_state
            .selected()
            .and_then(|i| self.files.iter().nth(i + 1));
        let repo = &self.status;
        let count = |n: usize| (n > 0).then(|| n.to_string());
        let value = |field: Field| -> Option<String> {
            match field {
                Field::Type => Some(selected?.kind().into()),
                Field::Format => self.formats.get(selected?),
                Field::Marked => count(self.marked.len()),
                Field::Copied => count(self.copied.len()),
                Field::Cut => count(self.cut.len()),
                Field::Hidden => config.show_hidden.then(|| "on".into()),
                Field::Branch => Some(repo.branch.clone()),
                Field::Changes => Some(repo.changes.clone()),
                Field::Modules => count(repo.modules.len()),
                Field::Lines => Some(repo.lines.clone()),
                Field::Commits => Some(repo.commits.clone()),
                Field::Item => {
                    let total = self.files.count().saturating_sub(1) as usize;
                    let position = self.list_state.selected().map_or(0, |i| i + 1).min(total);
                    Some(format!("{position}/{total}"))
                }
            }
        };
        let fields = |keys: &[Field]| {
            keys.iter()
                .copied()
                .filter_map(|key| {
                    value(key)
                        .filter(|v| !v.is_empty())
                        .map(|v| (key, ui::clean(&v)))
                })
                .collect::<Vec<_>>()
        };
        let gap = config.separator(config.status_line_spacing);
        let group = |items: &[(Field, String)], available: usize| {
            let mut line = Line::default();
            for (key, value) in items {
                let separator = if line.spans.is_empty() { "" } else { &gap };
                let room = available.saturating_sub(line.width() + separator.width());
                let label = format!("{}: ", key.name());
                let limit = room.saturating_sub(label.width());
                let (label, text) = if limit >= value.width() {
                    (label, value.clone())
                } else if matches!(key, Field::Branch) && limit >= 4 {
                    (label, ui::tail(value, limit))
                } else if matches!(key, Field::Item) && room >= value.width() {
                    (String::new(), value.clone())
                } else {
                    continue;
                };
                line.spans
                    .push(Span::styled(format!("{separator}{label}"), theme.hint));
                let value = match key {
                    Field::Branch => Span::styled(text, theme.branch),
                    Field::Changes => Span::styled(text, theme.changes),
                    Field::Modules => Span::styled(text, theme.modules),
                    _ => Span::raw(text),
                };
                line.spans.push(value);
            }
            line
        };
        let layout = &config.status;
        let left = fields(&layout.left);
        let available = width.saturating_sub(2);
        let reserved = match left.first() {
            Some((Field::Type, text)) => {
                let width = "type: ".width() + text.width();
                if width <= available {
                    width + 2
                } else {
                    0
                }
            }
            _ => 0,
        };
        let right_fields = fields(&layout.right);
        let (details, anchor) = match right_fields.last() {
            Some((Field::Item, _)) => right_fields.split_at(right_fields.len() - 1),
            _ => (&[][..], right_fields.as_slice()),
        };
        let mut right = group(anchor, available.saturating_sub(reserved));
        if !details.is_empty() && right.width() > 0 {
            let room = available.saturating_sub(right.width() + 2);
            let left_width = group(&left, room).width();
            let mut prefix = group(details, room.saturating_sub(left_width + gap.width()));
            if !prefix.spans.is_empty() {
                prefix.spans.push(Span::styled(gap.clone(), theme.hint));
                prefix.spans.append(&mut right.spans);
                right = prefix;
            }
        }
        let edge = right.width().max(reserved.saturating_sub(2));
        let center = group(
            &fields(&layout.center),
            available.saturating_sub(2 * (edge + 2)),
        );
        let end = available.saturating_sub(right.width());
        let middle = (available - center.width()) / 2;
        let limit = if center.width() > 0 {
            middle.saturating_sub(2)
        } else if right.width() > 0 {
            end.saturating_sub(2)
        } else {
            available
        };
        let mut line = Line::raw(" ");
        line.spans.extend(group(&left, limit).spans);
        for (start, section) in [(middle, center), (end, right)] {
            if !section.spans.is_empty() {
                line.spans.push(Span::raw(
                    " ".repeat((start + 1).saturating_sub(line.width())),
                ));
                line.spans.extend(section.spans);
            }
        }
        Paragraph::new(line).style(theme.statusline)
    }
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Status {
    left: Vec<Field>,
    center: Vec<Field>,
    right: Vec<Field>,
}

impl Status {
    pub fn migrate_layout(&mut self) {
        use Field::*;
        if self.left
            == [
                Type, Format, Marked, Copied, Cut, Hidden, Branch, Changes, Modules, Lines, Commits,
            ]
            && self.center.is_empty()
            && self.right == [Item]
        {
            let mut git = self.left.split_off(6);
            git.append(&mut self.right);
            self.right = git;
        }
    }

    pub fn shows_format(&self) -> bool {
        [&self.left, &self.center, &self.right]
            .iter()
            .any(|fields| fields.contains(&Field::Format))
    }
}

#[derive(Clone, Copy, Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
enum Field {
    Type,
    Format,
    Marked,
    Copied,
    Cut,
    Hidden,
    #[serde(alias = "git_branch")]
    Branch,
    Changes,
    #[serde(alias = "git_submodules")]
    Modules,
    #[serde(alias = "lines_of_code")]
    Lines,
    #[serde(alias = "commit_count")]
    Commits,
    #[serde(rename = "items", alias = "item", alias = "item_count")]
    Item,
}

impl Field {
    fn name(self) -> &'static str {
        match self {
            Self::Type => "type",
            Self::Format => "format",
            Self::Marked => "marked",
            Self::Copied => "copied",
            Self::Cut => "cut",
            Self::Hidden => "hidden",
            Self::Branch => "branch",
            Self::Changes => "changes",
            Self::Modules => "modules",
            Self::Lines => "lines",
            Self::Commits => "commits",
            Self::Item => "items",
        }
    }
}

#[cfg(test)]
mod tests {
    use super::device_identifier;

    #[test]
    fn short_labels_identify_devices() {
        for (input, expected) in [
            ("/dev/nvme0n1p2 Storage", "Storage"),
            (r"/dev/sdb1 My\x20Drive", "sdb1"),
            ("/dev/mapper/data", "data"),
            ("tmpfs", "tmpfs"),
            ("", "unknown"),
        ] {
            assert_eq!(device_identifier(input), expected);
        }
    }
}
