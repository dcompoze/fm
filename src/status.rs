use std::collections::HashSet;
use std::fs;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, Instant};

use ratatui::style::Style;
use ratatui::text::{Line, Span};
use ratatui::widgets::Paragraph;

use crate::{application::Application, ui};

const DISCONNECTED: &str = "The shared clipboard is offline.";

#[derive(Default)]
pub struct Repository {
    branch: String,
    changes: String,
    lines: String,
    commits: String,
    pub modules: HashSet<PathBuf>,
}

fn output(root: &Path, program: &str, args: &[&str]) -> Option<String> {
    let output = Command::new(program)
        .args(args)
        .current_dir(root)
        .output()
        .ok()?;
    output
        .status
        .success()
        .then(|| String::from_utf8_lossy(&output.stdout).trim().to_owned())
}

impl Repository {
    pub fn load(root: &Path) -> Self {
        let (branch, changes) = if let Some(text) = output(root, "fm-git-status", &[]) {
            let mut fields = text.lines();
            (
                fields.next().unwrap_or_default().to_owned(),
                fields.collect::<Vec<_>>().join(" "),
            )
        } else if let Some(text) = output(
            root,
            "git",
            &["--no-optional-locks", "status", "--porcelain", "--branch"],
        ) {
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
        let modules = output(root, "fm-git-modules", &[])
            .unwrap_or_default()
            .lines()
            .map(|path| root.join(path))
            .collect();
        Self {
            branch,
            changes,
            modules,
            lines: output(root, "fm-code-lines", &[]).unwrap_or_default(),
            commits: output(root, "fm-commit-count", &[]).unwrap_or_default(),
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
        let seconds = if level == Level::Info { 3 } else { 5 };
        self.notice = Some(Notice {
            level,
            text,
            expires: now + Duration::from_secs(seconds),
        });
    }

    pub fn notice_wait(&mut self) -> Option<Duration> {
        let now = Instant::now();
        self.notice.take_if(|notice| notice.expires <= now);
        self.notice.as_ref().map(|notice| notice.expires - now)
    }

    pub fn statusbar(&self, width: usize) -> Paragraph<'static> {
        if let Some(notice) = &self.notice {
            let style = match notice.level {
                Level::Info => Style::default(),
                Level::Warning => ui::WARNING,
                Level::Error => ui::ERROR,
            };
            return Paragraph::new(Line::styled(format!(" {}", notice.text), style))
                .style(ui::BASE);
        }
        let total = self.files.count().saturating_sub(1) as usize;
        let position = self.list_state.selected().map_or(0, |i| i + 1).min(total);
        let selected = self
            .list_state
            .selected()
            .and_then(|i| self.files.iter().nth(i + 1));
        let mut left = Line::default();
        if let Some(file) = selected {
            let mut kind = field("type", file.kind());
            if kind.width() + 2 <= width {
                left.spans.push(Span::raw(" "));
                left.spans.append(&mut kind.spans);
            }
        }
        let count = format!("{position}/{total}");
        let remaining = width.saturating_sub(left.width() + 2);
        let mut right = if count.len() + 7 <= remaining {
            field("item", &count)
        } else if left.spans.is_empty() || count.len() < remaining {
            Line::raw(count)
        } else {
            Line::default()
        };
        if right.width() < width {
            right.spans.push(Span::raw(" "));
        }
        let mut add = |key: &'static str, text: &str| {
            if text.is_empty() {
                return;
            }
            let gap = if left.spans.is_empty() { " " } else { " · " };
            let available =
                width.saturating_sub(left.width() + gap.chars().count() + right.width() + 2);
            let limit = available.saturating_sub(key.len() + 2);
            let mut pair = if matches!(key, "target" | "branch") && limit >= 4 {
                field(key, &ui::tail(text, limit))
            } else {
                field(key, text)
            };
            if pair.width() <= available {
                left.spans.push(Span::styled(gap, ui::MUTED));
                left.spans.append(&mut pair.spans);
            }
        };
        if let Some(file) = selected {
            if file.metadata_extra.is_symlink() {
                if let Ok(target) = fs::read_link(&file.path) {
                    add("target", &target.to_string_lossy());
                }
            } else if file.is_hardlink() {
                add("links", &file.metadata.nlink().to_string());
                add("inode", &file.metadata.ino().to_string());
            }
        }
        for (key, count) in [
            ("marked", self.marked.len()),
            ("copied", self.copied.len()),
            ("cut", self.cut.len()),
        ] {
            if count > 0 {
                add(key, &count.to_string());
            }
        }
        if self.configuration.show_hidden {
            add("hidden", "on");
        }
        let repo = &self.status;
        add("branch", &repo.branch);
        add("changes", &repo.changes);
        if !repo.modules.is_empty() {
            add("modules", &repo.modules.len().to_string());
        }
        add("lines", &repo.lines);
        add("commits", &repo.commits);
        let gap = width.saturating_sub(left.width() + right.width());
        left.spans.push(Span::raw(" ".repeat(gap)));
        left.spans.extend(right.spans);
        Paragraph::new(left).style(ui::BASE)
    }
}

fn field(key: &'static str, value: &str) -> Line<'static> {
    Line::from(vec![
        Span::styled(format!("{key}: "), ui::MUTED),
        Span::raw(ui::clean(value)),
    ])
}
