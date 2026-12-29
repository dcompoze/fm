use std::fs::File;
use std::io::Read;
use std::path::Path;

use anyhow::Result;
use serde::Deserialize;

pub const DEFAULT_CONFIG: &str = include_str!("../desktop/config.toml");

#[derive(Debug, Deserialize)]
pub struct Config {
    pub mouse: bool,
    pub show_hidden: bool,
    #[serde(default)]
    pub icons: bool,
    pub shell: Vec<String>,
    pub style: Style,
}

#[derive(Debug, Deserialize)]
pub struct Style {
    pub directory: FilesStyle,
    pub file: FilesStyle,
    pub archive: FilesStyle,
    pub video: FilesStyle,
    pub audio: FilesStyle,
    pub image: FilesStyle,
    pub document: FilesStyle,
    pub link: FilesStyle,
}

#[derive(Debug, Deserialize)]
pub struct FilesStyle {
    pub icon: String,
}

pub fn read_config<P: AsRef<Path>>(path: P) -> Result<Config> {
    let mut file = File::open(path)?;
    let mut contents = String::new();
    file.read_to_string(&mut contents)?;

    let config: Config = toml::from_str(&contents)?;
    Ok(config)
}

impl Config {
    pub fn set_key(&mut self, key: &str, value: &str) {
        match key {
            "show_hidden" => self.show_hidden = value == "true",
            "icons" => self.icons = value == "true",
            _ => {}
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_are_opt_in() -> Result<()> {
        assert!(!read_config("./desktop/config.toml")?.icons);
        let legacy = DEFAULT_CONFIG.replace("icons = false", "");
        let mut config: Config = toml::from_str(&legacy)?;
        assert!(!config.icons);
        config.set_key("icons", "true");
        assert!(config.icons);
        Ok(())
    }
}
