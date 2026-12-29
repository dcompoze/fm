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
    pub shell: Vec<String>,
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
        if key == "show_hidden" {
            self.show_hidden = value == "true";
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hidden_files_override() -> Result<()> {
        let mut config = read_config("./desktop/config.toml")?;
        assert!(!config.show_hidden);
        config.set_key("show_hidden", "true");
        assert!(config.show_hidden);
        Ok(())
    }
}
