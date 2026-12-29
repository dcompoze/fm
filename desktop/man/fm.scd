fm(1) ["" ["Program Manual"]]

# NAME

fm - Tree-based file manager.

# SYNOPSIS

fm [options...] [directory]

# OPTIONS

\--help
	Show help information.

\--version
	Show version information.

\--config <path>
	Specify config file location.

\--override <key=value>
	Override one TOML setting for this run. Repeat for each setting.

# CONFIGURATION

The file manager can be configured using a configuration file typically located in _$XDG_CONFIG_HOME/fm/config.toml_.

The repository root contains the default _config.toml_. Omitted settings use the built-in defaults.

# COMMANDS

Commands information.

# KEYBINDINGS

Keybinding information.

# AUTHORS

dcompoze <contact@dcsoftware.xyz>
