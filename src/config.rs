use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

use anyhow::{ensure, Context, Result};
use ratatui::style::Style;
use serde::Deserialize;
use toml::{Table, Value};
use unicode_width::UnicodeWidthStr;

use crate::files::File;
use crate::keys::Keys;
use crate::status::Status;
use crate::theme::Theme;

pub const DEFAULT_CONFIG: &str = include_str!("../config.toml");

#[derive(Deserialize)]
pub struct Config {
    pub mouse: bool,
    pub show_hidden: bool,
    pub shell: Program,
    pub indent_first_level: bool,
    pub indent_guide: String,
    pub indent_spaces: u8,
    pub selection_symbol: String,
    pub info: Vec<Info>,
    pub path_line_spacing: u8,
    pub status_line_spacing: u8,
    pub status: Status,
    pub tui: Tui,
    pub programs: Programs,
    files: Vec<FileRule>,
    #[serde(skip)]
    extensions: HashMap<String, Style>,
}

#[derive(Deserialize, PartialEq)]
#[serde(rename_all = "snake_case")]
pub enum Info {
    Git,
    Size,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Tui {
    pub rounded_borders: bool,
    pub tree_padding: u8,
    pub separator: String,
    pub message_seconds: u32,
    pub alert_seconds: u32,
    pub modal_min_width: u16,
    pub modal_min_height: u16,
    pub command_rows: u16,
    pub theme: Theme,
    pub keys: Keys,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FileRule {
    extensions: Vec<String>,
    style: String,
}

#[derive(Clone, Deserialize)]
#[serde(try_from = "Vec<String>")]
pub struct Program {
    pub name: String,
    pub args: Vec<String>,
}

impl TryFrom<Vec<String>> for Program {
    type Error = anyhow::Error;

    fn try_from(values: Vec<String>) -> Result<Self> {
        let mut values = values.into_iter();
        let name = values
            .next()
            .filter(|s| !s.trim().is_empty())
            .context("Expected a program name")?;
        Ok(Self {
            name,
            args: values.collect(),
        })
    }
}

impl Program {
    pub fn command(&self) -> Command {
        let mut command = Command::new(&self.name);
        command.args(&self.args);
        command
    }
}

#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Programs {
    pub device: Program,
    pub open: Program,
    pub edit: Program,
    pub edit_window: Program,
    pub edit_terminal: Program,
    pub preview: Program,
    pub rename: Program,
    pub new_file: Program,
    pub new_dir: Program,
    pub trash: Program,
    pub paste: Program,
    pub copy_to: Program,
    pub move_to: Program,
    pub path: Program,
    pub file_manager: Program,
    pub shell: Program,
    pub shell_window: Program,
    pub images: Program,
    pub vscode: Program,
    pub drag: Program,
    pub find: Program,
    pub git_log: Program,
    pub git_status: Program,
    pub git_fallback: Program,
    pub git_modules: Program,
    pub code_lines: Program,
    pub commit_count: Program,
}

fn merge(base: &mut Table, overrides: Table) {
    for (key, value) in overrides {
        match (base.get_mut(&key), value) {
            (Some(Value::Table(current)), Value::Table(update)) => merge(current, update),
            (_, value) => {
                base.insert(key, value);
            }
        }
    }
}

fn migrate_status(status: &mut Table) {
    let mut removed_links = false;
    let mut has_format = false;
    let mut type_group = None;
    for (_, value) in status.iter_mut() {
        let Some(fields) = value.as_array_mut() else {
            continue;
        };
        fields.retain(|field| match field.as_str() {
            Some("link" | "target" | "links" | "inode") => {
                removed_links = true;
                false
            }
            Some("file_watcher_count") => false,
            _ => true,
        });
        has_format |= fields.iter().any(|field| field.as_str() == Some("format"));
        if let Some(index) = fields
            .iter()
            .position(|field| field.as_str() == Some("type"))
        {
            type_group = Some((fields, index));
        }
    }
    if removed_links && !has_format {
        if let Some((fields, index)) = type_group {
            fields.insert(index + 1, Value::from("format"));
        }
    }
}

impl Config {
    pub fn load(path: &Path, overrides: &[String]) -> Result<Self> {
        let text =
            fs::read_to_string(path).with_context(|| format!("Reading {}", path.display()))?;
        Self::parse(&text, overrides)
            .with_context(|| format!("Invalid configuration in {}", path.display()))
    }

    pub fn parse(text: &str, overrides: &[String]) -> Result<Self> {
        let mut table = DEFAULT_CONFIG.parse::<Table>()?;
        merge(&mut table, text.parse::<Table>()?);
        for setting in overrides {
            let setting = setting.trim();
            let update = setting
                .parse::<Table>()
                .with_context(|| format!("Invalid override {setting}"))?;
            ensure!(
                update.len() == 1 && setting.contains('=') && !setting.contains(['\n', '\r']),
                "Expected one KEY=VALUE per --override"
            );
            for name in update.keys() {
                ensure!(table.contains_key(name), "Unknown setting {name}");
            }
            merge(&mut table, update);
        }
        if let Some(Value::Table(status)) = table.get_mut("status") {
            migrate_status(status);
        }
        let mut config: Self = table.try_into()?;
        config.status.migrate_layout();
        let tui = &config.tui;
        ensure!(
            tui.message_seconds > 0 && tui.alert_seconds > 0,
            "Message timeouts must be positive"
        );
        ensure!(
            tui.modal_min_height >= 3 && tui.modal_min_width >= 4 && tui.command_rows > 0,
            "Invalid modal dimensions"
        );
        for (name, value) in [
            ("indent_guide", &config.indent_guide),
            ("selection_symbol", &config.selection_symbol),
            ("separator", &tui.separator),
        ] {
            ensure!(
                !value.contains(char::is_control),
                "Invalid control character in {name}"
            );
        }
        ensure!(
            config.indent_spaces == 0
                || config.indent_guide.width() <= config.indent_spaces as usize,
            "indent_guide exceeds indent_spaces"
        );
        for rule in std::mem::take(&mut config.files) {
            let style = tui.theme.file_style(&rule.style)?;
            for extension in rule.extensions {
                let ext = extension.trim_start_matches('.').to_ascii_lowercase();
                ensure!(!ext.is_empty(), "Empty file extension");
                if let Some(previous) = config.extensions.insert(ext.clone(), style) {
                    ensure!(previous == style, "Conflicting file styles for {ext}");
                }
            }
        }
        Ok(config)
    }

    pub fn file_style(&self, file: &File, modules: &HashSet<PathBuf>) -> Style {
        let theme = &self.tui.theme;
        if file.metadata_extra.is_symlink() {
            theme.link
        } else if file.metadata.is_dir() {
            if self.info.contains(&Info::Git) && modules.contains(&file.path) {
                theme.module
            } else {
                theme.directory
            }
        } else if let Some(style) = file
            .path
            .extension()
            .and_then(|ext| ext.to_str())
            .and_then(|ext| self.extensions.get(&ext.to_ascii_lowercase()))
        {
            *style
        } else if file.is_executable() {
            theme.executable
        } else {
            theme.regular
        }
    }

    pub fn separator(&self, spacing: u8) -> String {
        let space = " ".repeat(usize::from(spacing / 2));
        format!(
            "{space}{}{}",
            self.tui.separator,
            " ".repeat(usize::from(spacing.div_ceil(2)))
        )
    }
}
