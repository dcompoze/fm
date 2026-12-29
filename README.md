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

- Supports optional Unicode icons for each file type.

- Mouse integration for scrolling, navigating directories and opening files.

## Configuration

The file manager can be configured using a configuration file typically located in `$XDG_CONFIG_HOME/fm/config.toml`.

A sample configuration file can be found in `desktop/config.toml` in this repository.

File and directory icons are hidden by default. Set `icons = true` above the first TOML section to show them.

## Navigation

Click a breadcrumb in the top border to change the tree root. The current directory is blue.

The status bar starts with the selected item's filesystem type and shows Git information and the current position. Symlinks show their target. Hard-linked files show the link count and inode. Errors and warnings replace the status bar for 5 seconds.

## Keybindings

**Note:** Keybindings can be changed in the configuration file.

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
| `o` | Open file using `xdg-open` |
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
