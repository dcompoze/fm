use std::collections::BTreeMap;

use anyhow::{anyhow, bail, ensure, Context, Result};
use ratatui::style::{Color, Modifier, Style};
use serde::Deserialize;

#[derive(Deserialize)]
struct Definition {
    palette: BTreeMap<String, String>,
    #[serde(flatten)]
    styles: BTreeMap<String, Entry>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    fg: Option<String>,
    bg: Option<String>,
    #[serde(default)]
    modifiers: Vec<String>,
}

impl Entry {
    fn resolve(self, palette: &BTreeMap<String, Color>) -> Result<Style> {
        let color = |key: &str| {
            palette
                .get(key)
                .copied()
                .with_context(|| format!("Unknown palette color '{key}'"))
        };
        let mut style = Style::default();
        if let Some(fg) = self.fg {
            style = style.fg(color(&fg)?);
        }
        if let Some(bg) = self.bg {
            style = style.bg(color(&bg)?);
        }
        ensure!(
            style.fg.is_none() || style.fg == Some(Color::Reset) || style.fg != style.bg,
            "Foreground and background are identical"
        );
        for modifier in self.modifiers {
            style = style.add_modifier(match modifier.as_str() {
                "bold" => Modifier::BOLD,
                "dim" => Modifier::DIM,
                "italic" => Modifier::ITALIC,
                "underlined" | "underline" => Modifier::UNDERLINED,
                "reversed" => Modifier::REVERSED,
                "crossed_out" => Modifier::CROSSED_OUT,
                _ => bail!("Unknown modifier '{modifier}'"),
            });
        }
        Ok(style)
    }
}

#[derive(Deserialize)]
#[serde(try_from = "Definition")]
pub struct Theme {
    pub background: Style,
    pub border: Style,
    pub tabs: Style,
    pub active_tab: Style,
    pub window_title: Style,
    pub statusline: Style,
    pub device: Style,
    pub branch: Style,
    pub changes: Style,
    pub modules: Style,
    pub command: Style,
    pub popup: Style,
    pub highlight: Style,
    pub selection: Style,
    pub focus: Style,
    pub hint: Style,
    pub guide: Style,
    pub copied: Style,
    pub cut: Style,
    pub info: Style,
    pub warning: Style,
    pub error: Style,
    pub regular: Style,
    pub directory: Style,
    pub module: Style,
    pub link: Style,
    pub executable: Style,
    files: BTreeMap<String, Style>,
}

impl TryFrom<Definition> for Theme {
    type Error = anyhow::Error;

    fn try_from(mut definition: Definition) -> Result<Self> {
        let mut palette = BTreeMap::new();
        for (name, value) in definition.palette {
            let color = value
                .parse::<Color>()
                .with_context(|| format!("Invalid tui.theme.palette.{name}"))?;
            palette.insert(name, color);
        }
        let mut styles = BTreeMap::new();
        definition.styles.remove("success");
        for (name, entry) in definition.styles {
            let style = entry
                .resolve(&palette)
                .map_err(|e| anyhow!("tui.theme.{name}: {e}"))?;
            styles.insert(name, style);
        }
        let files = styles
            .iter()
            .filter_map(|(name, style)| {
                name.strip_prefix("file.")
                    .map(|key| (key.to_owned(), *style))
            })
            .collect();
        let mut get = |key: &str| {
            styles
                .remove(key)
                .with_context(|| format!("Missing tui.theme.{key}"))
        };
        let theme = Self {
            background: get("ui.background")?,
            border: get("ui.border")?,
            tabs: get("ui.tabs")?,
            active_tab: get("ui.tabs.active")?,
            window_title: get("ui.window.title")?,
            statusline: get("ui.statusline")?,
            device: get("ui.device")?,
            branch: get("git.branch")?,
            changes: get("git.changes")?,
            modules: get("git.modules")?,
            command: get("ui.command")?,
            popup: get("ui.popup")?,
            highlight: get("ui.highlight")?,
            selection: get("ui.selection")?,
            focus: get("ui.focus")?,
            hint: get("ui.hint")?,
            guide: get("ui.guide")?,
            copied: get("ui.copied")?,
            cut: get("ui.cut")?,
            info: get("info")?,
            warning: get("warning")?,
            error: get("error")?,
            regular: get("file.regular")?,
            directory: get("file.directory")?,
            module: get("file.module")?,
            link: get("file.link")?,
            executable: get("file.executable")?,
            files,
        };
        if let Some(key) = styles.keys().find(|key| !key.starts_with("file.")) {
            bail!("Unknown tui.theme.{key}");
        }
        Ok(theme)
    }
}

impl Theme {
    pub fn file_style(&self, name: &str) -> Result<Style> {
        self.files
            .get(name)
            .copied()
            .with_context(|| format!("Missing tui.theme.\"file.{name}\""))
    }
}
