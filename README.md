# File manager

A tree-based terminal file manager written in Rust.

The primary goal of this file manager is to view and manipulate files in code repositories.

It uses a tree view, and presents information useful to developers, such as git status of files or lines of code in a repository.

That said, it can also be used as a regular file manager.

I've used terminal file managers such as `ranger` or `lf` in the past but most of them prioritize the pane-based navigation which isn't great for code repositories.

I use `fm` primarily for code development like so:

<div><img src="docs/screenshot.png" width="100%"></div>

## Features

This is a list of features and design decisions for `fm`:

- Tree-based view instead of a pane-based view like `ranger` or `lf`.

- Dynamic interface based on file system events (no need to reload the view manually).

- Composable with other aspects of a unix system (e.g. shell).

- Respects XDG standards and various unix conventions.

- Client/server architecture allows for file operations across multiple clients.

- Built-in `git` integration which provides useful information about code repositories.

- Non-blocking (async) implementation using Tokio.

- Keybindings, commands and behaviour can be configured through a global TOML configuration file `config.toml`.

- Can be used as a file picker (I use it with `xdg-desktop-portal` to select files).

- Mouse integration for scrolling, navigating directories and opening files.

## Configuration

On first launch, `fm` copies the built-in [defaults](config.toml) to `$XDG_CONFIG_HOME/fm/config.toml` (usually `~/.config/fm/config.toml`). You can keep only the settings you change. Tables inherit missing values. Arrays replace the entire default list.

- Set tree indentation, spacing, the selection marker and visible file information at the top level.
- Use `[status]` to order fields on the left, in the center and on the right.
- Use `[tui.keys.main]`, `[tui.keys.command]` and `[tui.keys.popup]` for shortcuts. An action accepts one key, a list of alternatives or `[]` to disable it. Separate keys in a main view sequence with spaces, as in `top = "g g"`.
- Define colors in `[tui.theme.palette]`. In `[tui.theme]`, use palette names for `fg` and `bg` and an optional `modifiers` list. Each `[[files]]` rule maps extensions to a style such as `image` for `"file.image"`.
- In `[programs]`, put the executable first and each argument in a separate array element.

Move old `[keys]` and `[style]` settings to the new key and theme sections. The old sections are ignored.

Use `fm --config ./config.toml` to load a different file. Repeat `--override` for each setting you want to change for one run, as in `fm --override show_hidden=true --override mouse=false`. The last value for each key wins.

## Navigation

The top left shows the current directory. The breadcrumbs on the right show the device in green, parent directories in gray and the current directory in blue. Click a parent to change the tree root.

The status bar shows the file type and format on the left. Git information appears before the item position on the right. For regular files, `fm` checks the contents first, then uses the filename extension or `unknown`. Errors and warnings replace the status bar for 5 seconds.

## Keybindings

The table lists default shortcuts. The Hotkeys modal shows your active bindings.

| Key | Description |
|:--|:--|
| `:` | Open Commands |
| `x` | Expand or collapse directory |
| `left`| Collapse directory |
| `right` | Expand directory |
| `;` | Change root down |
| `j` | Change root up |
| `q` | Quit |
| `Q` | Quit and `cd` to current directory |
| `h` | Approve selected file in file chooser mode |
| `k` or `down` | Move down |
| `l` or `up` | Move up |
| `space` | Select a file |
| `F` | Open a file manager in current directory |
| `E` | Edit file in external window |
| `e` | Edit file in the same window |
| `S` | Open shell in external window |
| `s` | Open shell in the same window |
| `Ctrl-s`| Open shell in the root directory |
| `i` | Preview file information |
| `o` | Open file using the configured program |
| `r` | Rename file or selected files |
| `T`| Trash files |
| `/` | Search the current file list |
| `f` | Find files recursively |
| `?` | Show hotkey grid, close with `Esc` or `?` |
| `Ctrl-r` | Refresh view |
| `y` | Copy file or selected files |
| `c` | Cut file or selected files |
| `p` | Paste copied or cut files |
| `Z` | Toggle hidden files |
| `C` | Clear selection |
| `gg` | Jump to top |
| `ge` | Jump to bottom |

## Commands

Press `:` and type part of a command name or description. Use Up, Down, or the mouse wheel to select a row. Tab or a click completes the command. Enter runs it or prompts for an argument.

Use Left, Right, Home, and End to move the cursor. Ctrl+U clears the input. Esc closes the modal.

| Command | Description |
|:--|:--|
| `new-file <name>` | Create a file |
| `new-dir <name>` | Create a directory |
| `search <text>` | Search the current file list |
| `sh <command>` | Run a shell command |
| `quit` | Quit |
