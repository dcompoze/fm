use std::collections::HashSet;
use std::ffi::OsStr;
use std::fmt::Display;
use std::fs::OpenOptions;
use std::io::{Cursor, ErrorKind, Read, Write};
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::UnixStream;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};
use std::{env, fs, io, process};

use anyhow::{anyhow, Error, Result};
use byteorder::{BigEndian, ReadBytesExt, WriteBytesExt};
use crossterm::event::MouseButton::{Left, Middle, Right};
use crossterm::event::{DisableMouseCapture, EnableMouseCapture, MouseEvent, MouseEventKind};
use crossterm::style::ResetColor;
use crossterm::terminal::{
    disable_raw_mode, enable_raw_mode, EnterAlternateScreen, LeaveAlternateScreen,
};
use crossterm::{cursor, execute};
use fm::clipboard::{
    get_socket_path, ClipboardItem as TimedClipboardItem, ClipboardOperation, ClipboardState,
    HybridClock, HybridTimestamp,
};
use fs4::FileExt;
use log::{error, info};
use prost::Message;
use ratatui::backend::CrosstermBackend;
use ratatui::style::{Color, Style};
use ratatui::text::{Line, Span};
use ratatui::widgets::{List, ListItem, ListState};
use ratatui::Terminal;
use unicode_width::UnicodeWidthStr;

use crate::commands::{Command, Commands};
use crate::help::Help;
use crate::status::{Level, Notice, Repository};
use crate::{proto, ui, Config, File};

/// Get the fm data directory.
fn get_fm_data_dir() -> PathBuf {
    dirs::data_dir()
        .unwrap_or_else(|| {
            dirs::home_dir()
                .unwrap_or_else(|| PathBuf::from("/tmp"))
                .join(".local/share")
        })
        .join("fm")
}

/// File type for styling purposes.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileType {
    Symlink,
    Video,
    Audio,
    Image,
    Archive,
    Document,
    Directory,
    GitModule,
    Executable,
    Regular,
}

impl FileType {
    /// Determine the file type from a File struct.
    pub fn from_file(file: &File, git_modules: &HashSet<PathBuf>) -> Self {
        if file.metadata_extra.is_symlink() {
            FileType::Symlink
        } else if file.is_video() {
            FileType::Video
        } else if file.is_audio() {
            FileType::Audio
        } else if file.is_image() {
            FileType::Image
        } else if file.is_archive() {
            FileType::Archive
        } else if file.is_document() {
            FileType::Document
        } else if file.metadata.is_dir() {
            if git_modules.contains(&file.path) {
                FileType::GitModule
            } else {
                FileType::Directory
            }
        } else if file.is_executable() {
            FileType::Executable
        } else {
            FileType::Regular
        }
    }

    /// Get the color for this file type.
    pub fn color(&self) -> Color {
        match self {
            FileType::Symlink => Color::Cyan,
            FileType::Video => Color::Magenta,
            FileType::Audio => Color::Cyan,
            FileType::Image => Color::Magenta,
            FileType::Archive => Color::Red,
            FileType::Document => Color::White,
            FileType::Directory => Color::Blue,
            FileType::GitModule => Color::Cyan,
            FileType::Executable => Color::Green,
            FileType::Regular => Color::Reset,
        }
    }

    /// Get the icon for this file type from config.
    pub fn icon<'a>(&self, config: &'a Config) -> &'a str {
        match self {
            FileType::Symlink => &config.style.link.icon,
            FileType::Video => &config.style.video.icon,
            FileType::Audio => &config.style.audio.icon,
            FileType::Image => &config.style.image.icon,
            FileType::Archive => &config.style.archive.icon,
            FileType::Document => &config.style.document.icon,
            FileType::Directory => &config.style.directory.icon,
            FileType::GitModule => &config.style.directory.icon,
            FileType::Executable => &config.style.file.icon,
            FileType::Regular => &config.style.file.icon,
        }
    }
}

/// Run an external command and wait for it to complete.
/// Returns Ok(()) on success, or an error with details on failure.
fn run_command(command: &str, args: &[&OsStr]) -> Result<()> {
    let status = process::Command::new(command)
        .args(args)
        .status()
        .map_err(|error| anyhow!("{command}: {error}"))?;
    if !status.success() {
        return Err(anyhow!("{command}: {status}"));
    }
    Ok(())
}

/// Run an external command with string arguments.
fn run_command_with_strings(command: &str, args: &[&str]) -> Result<()> {
    let os_args: Vec<&OsStr> = args.iter().map(|s| OsStr::new(*s)).collect();
    run_command(command, &os_args)
}

/// Run an external command with PathBuf arguments.
fn run_command_with_paths(command: &str, args: &[PathBuf]) -> Result<()> {
    let os_args: Vec<&OsStr> = args.iter().map(|p| p.as_os_str()).collect();
    run_command(command, &os_args)
}

type CrossTerminal = Terminal<CrosstermBackend<io::Stdout>>;

const INITIAL_RECONNECT_DELAY: Duration = Duration::from_secs(1);
const MAX_RECONNECT_DELAY: Duration = Duration::from_secs(5 * 60);

struct ClipboardConnection {
    connected: bool,
    next_attempt: Option<Instant>,
    retry_delay: Duration,
}

impl ClipboardConnection {
    fn new() -> Self {
        Self {
            connected: false,
            next_attempt: Some(Instant::now()),
            retry_delay: INITIAL_RECONNECT_DELAY,
        }
    }

    fn succeeded(&mut self) {
        self.connected = true;
        self.next_attempt = None;
        self.retry_delay = INITIAL_RECONNECT_DELAY;
    }

    fn failed(&mut self) {
        self.connected = false;
        self.next_attempt = Some(Instant::now() + self.retry_delay);
        self.retry_delay = self
            .retry_delay
            .checked_mul(2)
            .unwrap_or(MAX_RECONNECT_DELAY)
            .min(MAX_RECONNECT_DELAY);
    }

    fn retry_due(&self) -> bool {
        self.next_attempt
            .is_some_and(|next_attempt| Instant::now() >= next_attempt)
    }

    fn retry_wait(&self) -> Option<Duration> {
        self.next_attempt
            .map(|next_attempt| next_attempt.saturating_duration_since(Instant::now()))
    }
}

pub struct Application<'a> {
    pub terminal: &'a mut CrossTerminal,
    pub files: File,
    pub copied: HashSet<PathBuf>,
    pub cut: HashSet<PathBuf>,
    pub marked: HashSet<PathBuf>,
    pub expanded: HashSet<PathBuf>,
    pub list_state: ListState,
    pub configuration: Config,
    pub commands: Commands,
    pub help: Help,
    pub status: Repository,
    pub notice: Option<Notice>,
    pub updater: Sender<PathBuf>,
    clipboard: ClipboardState,
    pending_clipboard: ClipboardState,
    clipboard_clock: HybridClock,
    clipboard_connection: ClipboardConnection,
}

impl<'a> Application<'a> {
    pub fn new(
        terminal: &'a mut CrossTerminal,
        config: Config,
        root: File,
        sender: Sender<PathBuf>,
    ) -> Self {
        let mut state = ListState::default();
        state.select((!root.descendants.is_empty()).then_some(0));
        Application {
            terminal,
            files: root,
            copied: HashSet::new(),
            cut: HashSet::new(),
            marked: HashSet::new(),
            expanded: HashSet::new(),
            list_state: state,
            configuration: config,
            commands: Commands::default(),
            help: Help::default(),
            status: Repository::default(),
            notice: None,
            updater: sender,
            clipboard: ClipboardState::default(),
            pending_clipboard: ClipboardState::default(),
            clipboard_clock: HybridClock::new("client"),
            clipboard_connection: ClipboardConnection::new(),
        }
    }

    pub fn run_command(&mut self, command: Command, argument: &str) -> Result<()> {
        if command.takes_argument() && argument.is_empty() {
            self.commands.open(format!("{} ", command.name()));
            return Ok(());
        }
        self.commands.close();
        match command {
            Command::Copy => self.cmd_cp(),
            Command::Move => self.cmd_mv(),
            Command::NewDirectory => self.new_dir(argument.to_owned()),
            Command::NewFile => self.new_file(argument.to_owned()),
            Command::Path => self.cmd_path(),
            Command::Quit => self.quit()?,
            Command::Search => self.search(argument.to_owned()),
            Command::Shell => self.cmd_shell(argument.to_owned()),
        }
        Ok(())
    }

    pub fn set_title(&mut self) -> Result<(), Error> {
        let title = self
            .files
            .path
            .file_name()
            .unwrap_or(OsStr::new("/"))
            .to_string_lossy();
        write!(
            self.terminal.backend_mut(),
            "\x1B]0;{}\x07",
            ui::clean(&title)
        )?;
        Ok(())
    }

    pub fn draw(&mut self) -> Result<(), Error> {
        self.terminal.autoresize()?;
        let areas = ui::layout(self.terminal.get_frame().area());
        let files = self.item_list(
            0,
            usize::from(areas.tree.width),
            &self.status.modules,
            &self.configuration,
        )?;
        let title = ui::breadcrumbs(&self.files.path, areas.body).line;
        let status = self.statusbar(usize::from(areas.status.width));
        self.terminal.draw(|frame| {
            frame.render_widget(ui::window().title(title), areas.body);
            frame.render_widget(status, areas.status);
            if files.is_empty() {
                ui::placeholder(frame, areas.tree, "Empty directory");
            } else {
                let list = List::new(files)
                    .style(ui::BASE)
                    .highlight_style(ui::HIGHLIGHT);
                frame.render_stateful_widget(list, areas.tree, &mut self.list_state);
            }
            if self.commands.visible {
                self.commands.render(frame, areas.modal);
            }
            if self.help.visible {
                self.help.render(frame, areas.modal);
            }
        })?;
        Ok(())
    }

    pub fn item_list(
        &self,
        indent: usize,
        frame_width: usize,
        git_modules: &HashSet<PathBuf>,
        config: &Config,
    ) -> Result<Vec<ListItem<'a>>, Error> {
        let root = &self.files;
        self.item_file(indent, frame_width, git_modules, config, root)
    }

    fn item_file(
        &self,
        indent: usize,
        frame_width: usize,
        git_modules: &HashSet<PathBuf>,
        config: &Config,
        file: &File,
    ) -> Result<Vec<ListItem<'a>>> {
        let mut items: Vec<ListItem> = Vec::new();
        if !file.descendants.is_empty() {
            for descendant in &file.descendants {
                let mut mark_span = Span::styled(" ", Style::default());
                if self.cut.contains(&descendant.path) {
                    mark_span = Span::styled("●", Style::default().fg(Color::Red));
                } else if self.copied.contains(&descendant.path) {
                    mark_span = Span::styled("●", Style::default().fg(Color::Yellow));
                } else if self.marked.contains(&descendant.path) {
                    mark_span = Span::styled("●", Style::default().fg(Color::Magenta));
                }
                let guide_span = Span::styled("│", ui::GUIDE);
                let separator_span = Span::raw(" ");
                let mut indent_span = Line::from(vec![]);
                //let mut indent_span = Line::from(vec![guide_span.clone(), mark_span.clone(),
                // separator_span.clone()]);
                for _ in (0..indent) {
                    let final_span = indent_span.clone();
                    indent_span = Line::from(vec![
                        guide_span.clone(),
                        separator_span.clone(),
                        separator_span.clone(),
                    ]);
                    indent_span.spans.extend(final_span.spans);
                }
                //let git_modified_span = git_modified(descendant.clone())?;
                let mut count_span = descendant.info_count()?;
                let item_name = descendant
                    .path
                    .file_name()
                    .ok_or(anyhow!("invalid path"))?
                    .to_string_lossy();

                // Use FileType enum to determine styling
                let file_type = FileType::from_file(descendant, git_modules);
                let color = file_type.color();
                let icon = file_type.icon(config);

                let item_text = format!("{}  {}", icon, ui::clean(&item_name));
                let item_pad_width = frame_width.saturating_sub(
                    item_text.width()
                        + indent_span.width()
                        + separator_span.width()
                        + mark_span.width()
                        + separator_span.width()
                        + count_span.width(),
                );
                let item_pad_span = Span::raw(format!("{:<item_pad_width$}", " "));

                count_span.style = Style::default().fg(color);
                let item_span = if color == Color::Reset {
                    Span::raw(item_text)
                } else {
                    Span::styled(item_text, Style::default().fg(color))
                };
                let list_item = Line::from(vec![
                    item_span,
                    separator_span.clone(),
                    mark_span,
                    item_pad_span,
                    separator_span.clone(),
                    count_span,
                ]);
                indent_span.spans.extend(list_item.spans);
                items.push(ListItem::new(indent_span));
                if !descendant.descendants.is_empty() {
                    let mut descendant_items =
                        self.item_file(indent + 1, frame_width, git_modules, config, descendant)?;
                    items.append(&mut descendant_items);
                }
            }
        }
        Ok(items)
    }

    pub fn selected(&self) -> Option<File> {
        let selected = self.list_state.selected()?;
        // Use iter() to avoid cloning the entire tree, only clone the selected file
        self.files.iter().nth(selected + 1).cloned()
    }

    pub fn marked(&self) -> Vec<PathBuf> {
        let mut marked = Vec::new();
        for file in self.files.iter() {
            if self.marked.contains(&file.path) {
                marked.push(file.path.clone());
            }
        }
        marked
    }

    pub fn mouse(&mut self, mouse: MouseEvent) {
        let areas = ui::layout(self.terminal.get_frame().area());
        let body = areas.body;
        if mouse.row == body.y
            && body.height > 0
            && mouse.column > body.x
            && mouse.column < body.right().saturating_sub(1)
        {
            match mouse.kind {
                MouseEventKind::Down(Left) => {
                    let header = ui::breadcrumbs(&self.files.path, body);
                    if let Some((_, path)) = header
                        .targets
                        .into_iter()
                        .find(|(range, _)| range.contains(&usize::from(mouse.column)))
                    {
                        self.jump_root(path.to_owned());
                    }
                }
                MouseEventKind::Down(Middle) => self.previous_root(),
                _ => {}
            }
            return;
        }
        let tree = areas.tree;
        if !tree.contains((mouse.column, mouse.row).into()) {
            return;
        }
        match mouse.kind {
            MouseEventKind::ScrollDown => self.down(),
            MouseEventKind::ScrollUp => self.up(),
            MouseEventKind::Down(button) => {
                let index = self.list_state.offset() + usize::from(mouse.row - tree.y);
                let Some(file) = self.files.iter().nth(index + 1) else {
                    return;
                };
                self.list_state.select(Some(index));
                match button {
                    Left => {}
                    Middle => self.change_root(),
                    Right if file.metadata.is_dir() => self.expand_toggle(),
                    Right => self.open(),
                }
            }
            _ => {}
        }
    }

    pub fn down(&mut self) {
        self.list_state
            .select(self.list_state.selected().map(|index| {
                if (index + 1) >= (self.files.count() - 1) as usize {
                    return index;
                }
                index + 1
            }));
    }

    pub fn up(&mut self) {
        self.list_state.select(
            self.list_state
                .selected()
                .map(|index| index.saturating_sub(1)),
        );
    }

    pub fn bottom(&mut self) {
        self.list_state
            .select((self.files.count() as usize).checked_sub(2));
    }

    pub fn top(&mut self) {
        self.list_state
            .select((!self.files.descendants.is_empty()).then_some(0));
    }

    pub fn collapse(&mut self) {
        let mut collapsed: Option<PathBuf> = None;
        if let Some(selected) = self.selected_mut() {
            if selected.metadata.is_dir() {
                selected.descendants = vec![];
                collapsed = Some(selected.path.clone());
            }
        }
        if let Some(path) = collapsed {
            self.expanded.remove(&path);
        }
    }

    pub fn expand(&mut self) {
        let mut expanded: Option<PathBuf> = None;
        let show_hidden = self.configuration.show_hidden;
        if let Some(selected) = self.selected_mut() {
            if selected.metadata.is_dir() {
                match Application::read_dir(selected.path.clone(), show_hidden) {
                    Ok(root) => {
                        *selected = root;
                        expanded = Some(selected.path.clone());
                    }
                    Err(e) => {
                        self.failure("The directory could not be read.", e);
                    }
                }
            }
        }
        if let Some(path) = expanded {
            self.expanded.insert(path);
        }
    }

    pub fn expand_toggle(&mut self) {
        if let Some(selected) = self.selected() {
            if self.expanded.contains(&selected.path) {
                self.collapse();
            } else {
                self.expand();
            }
        }
    }

    pub fn refresh(&mut self) {
        if let Err(e) = self.synchronize() {
            error!("Synchronization failed: {}", e);
        }
        self.update_status();
        match self.read_tree(self.files.path.clone()) {
            Ok(files) => {
                let current = self.list_state.selected().unwrap_or_default();
                let path = self.files.iter().nth(current + 1).map(|file| &file.path);
                let selected = files
                    .iter()
                    .skip(1)
                    .position(|file| Some(&file.path) == path)
                    .or_else(|| {
                        (files.count() as usize)
                            .checked_sub(2)
                            .map(|last| current.min(last))
                    });
                self.list_state.select(selected);
                self.files = files;
            }
            Err(error) => self.failure("The directory could not be refreshed.", error),
        }
    }

    pub fn update_status(&self) {
        if let Err(error) = self.updater.send(self.files.path.clone()) {
            error!("Status update failed: {error}");
        }
    }

    pub fn failure(&mut self, message: &'static str, error: impl Display) {
        error!("{message} {error}");
        self.notify(Level::Error, message);
    }

    pub fn selected_mut(&mut self) -> Option<&mut File> {
        let selected = self.list_state.selected()?;
        find_target_file(&mut self.files, &mut 0, selected + 1)
    }

    pub fn jump_root(&mut self, path: PathBuf) {
        if self.files.path == path {
            return;
        }
        let root = Self::read_dir(path.clone(), self.configuration.show_hidden).and_then(|root| {
            env::set_current_dir(&path)?;
            Ok(root)
        });
        match root {
            Ok(root) => {
                let previous = &self.files.path;
                let selected = root
                    .descendants
                    .iter()
                    .position(|file| file.path == *previous)
                    .or_else(|| (!root.descendants.is_empty()).then_some(0));
                self.list_state = ListState::default().with_selected(selected);
                self.files = root;
                self.expanded.clear();
                self.status = Repository::default();
                self.update_status();
                if let Err(error) = self.set_title() {
                    self.failure("The terminal title could not be updated.", error);
                }
            }
            Err(error) => self.failure("The directory could not be opened.", error),
        }
    }

    pub fn change_root(&mut self) {
        if let Some(selected) = self.selected().filter(|file| file.metadata.is_dir()) {
            self.jump_root(selected.path);
        }
    }

    pub fn previous_root(&mut self) {
        if let Some(parent) = self.files.path.parent() {
            self.jump_root(parent.to_owned());
        }
    }

    pub fn mark(&mut self) {
        if let Some(selected) = self.selected() {
            if !self.copied.contains(&selected.path) && !self.cut.contains(&selected.path) {
                if self.marked.contains(&selected.path) {
                    self.marked.remove(&selected.path);
                } else {
                    self.marked.insert(selected.path.clone());
                }
                self.down();
            }
        }
    }

    /// Get the target directory for file operations.
    /// Returns the selected directory, or the parent of the selected file,
    /// or the root directory if nothing is selected.
    fn get_target_directory(&self) -> PathBuf {
        if let Some(selected) = self.selected() {
            if selected.metadata.is_dir() {
                selected.path.clone()
            } else {
                selected
                    .path
                    .parent()
                    .map(|p| p.to_path_buf())
                    .unwrap_or_else(|| self.files.path.clone())
            }
        } else {
            self.files.path.clone()
        }
    }

    /// Create a new item (file or directory) with the given command.
    fn create_item(&mut self, command: &str, name: String) {
        let target_dir = self.get_target_directory();
        if let Err(e) = run_command_with_paths(command, &[target_dir, name.into()]) {
            let message = if command == "fm-new-dir" {
                "Directory creation failed."
            } else {
                "File creation failed."
            };
            self.failure(message, e);
        }
        self.refresh();
    }

    pub fn new_dir(&mut self, name: String) {
        self.create_item("fm-new-dir", name);
    }

    pub fn new_file(&mut self, name: String) {
        self.create_item("fm-new-file", name);
    }

    pub fn copy(&mut self) {
        self.apply_clipboard_operation(ClipboardOperation::Copy);
    }

    pub fn cut(&mut self) {
        self.apply_clipboard_operation(ClipboardOperation::Cut);
    }

    fn apply_clipboard_operation(&mut self, operation: ClipboardOperation) {
        let server_available = match self.synchronize() {
            Ok(()) => true,
            Err(error) => {
                error!(
                    "Clipboard synchronization failed, using local mode: {}",
                    error
                );
                false
            }
        };
        let marked = self.marked();
        let paths = if marked.is_empty() {
            self.selected()
                .map(|selected| vec![selected.path])
                .unwrap_or_default()
        } else {
            self.marked.clear();
            marked
        };

        if paths.is_empty() {
            return;
        }

        let timestamp = self.clipboard_clock.tick();
        let items = self
            .clipboard
            .add_paths(paths, operation, timestamp.clone());
        for item in items {
            self.pending_clipboard.apply_item(item);
        }
        self.update_clipboard_sets();

        if server_available {
            if let Err(error) = self.synchronize() {
                error!(
                    "Clipboard synchronization failed, using local mode: {}",
                    error
                );
            }
        }
    }

    pub fn synchronize(&mut self) -> Result<(), Error> {
        let was_connected = self.clipboard_connection.connected;
        let retrying = self.clipboard_connection.retry_delay > INITIAL_RECONNECT_DELAY;
        let result = self.synchronize_inner();
        match result {
            Ok(()) => {
                self.clipboard_connection.succeeded();
                if !was_connected {
                    info!("Clipboard server connected");
                    if retrying {
                        self.clipboard_restored();
                    }
                }
                Ok(())
            }
            Err(error) => {
                self.clipboard_connection.failed();
                if was_connected {
                    self.clipboard_disconnected();
                }
                Err(error)
            }
        }
    }

    pub fn clipboard_client_id(&self) -> &str {
        self.clipboard_clock.client_id()
    }

    fn synchronize_inner(&mut self) -> Result<(), Error> {
        let has_pending = self.pending_clipboard.has_changes();
        let request = proto::Request {
            command: if has_pending {
                proto::Command::Reconcile.into()
            } else {
                proto::Command::Snapshot.into()
            },
            files: vec![],
            clipboard_items: self
                .pending_clipboard
                .items()
                .map(|item| item.to_proto())
                .collect(),
            clear_timestamp: self.pending_clipboard.clear_timestamp().map(Into::into),
            client_id: self.clipboard_client_id().to_owned(),
        };
        let response = send_clipboard_request(&request)?;
        let (items, clear_timestamp) = decode_clipboard_response(response)?;

        let mut clipboard = ClipboardState::default();
        clipboard.replace_with(items, clear_timestamp);
        clipboard.observe_with(&mut self.clipboard_clock);
        self.clipboard = clipboard;
        self.pending_clipboard = ClipboardState::default();
        self.update_clipboard_sets();
        Ok(())
    }

    pub fn reconnect_clipboard_if_due(&mut self) {
        if self.clipboard_connection.retry_due() {
            if let Err(error) = self.synchronize() {
                error!("Clipboard reconnection failed, using local mode: {}", error);
            }
        }
    }

    pub fn clipboard_reconnect_wait(&self) -> Option<Duration> {
        self.clipboard_connection.retry_wait()
    }

    fn update_clipboard_sets(&mut self) {
        self.copied = self.clipboard.copied_paths();
        self.cut = self.clipboard.cut_paths();
    }

    fn apply_local_clear(&mut self) {
        let timestamp = self.clipboard_clock.tick();
        self.clipboard.apply_clear(timestamp.clone());
        self.pending_clipboard.apply_clear(timestamp);
        self.update_clipboard_sets();
    }

    fn restore_failed_items(&mut self, copied: HashSet<PathBuf>, cut: HashSet<PathBuf>) {
        if !copied.is_empty() {
            let timestamp = self.clipboard_clock.tick();
            let items = self
                .clipboard
                .add_paths(copied, ClipboardOperation::Copy, timestamp);
            for item in items {
                self.pending_clipboard.apply_item(item);
            }
        }

        if !cut.is_empty() {
            let timestamp = self.clipboard_clock.tick();
            let items = self
                .clipboard
                .add_paths(cut, ClipboardOperation::Cut, timestamp);
            for item in items {
                self.pending_clipboard.apply_item(item);
            }
        }

        self.update_clipboard_sets();
    }

    fn take_server_clipboard(&mut self) -> Result<(HashSet<PathBuf>, HashSet<PathBuf>), Error> {
        let request = proto::Request {
            command: proto::Command::Take.into(),
            files: vec![],
            clipboard_items: vec![],
            clear_timestamp: None,
            client_id: self.clipboard_client_id().to_owned(),
        };
        let response = send_clipboard_request(&request)?;
        let (items, clear_timestamp) = decode_clipboard_response(response)?;
        let clear_timestamp =
            clear_timestamp.ok_or_else(|| anyhow!("server did not return a take timestamp"))?;

        for item in &items {
            self.clipboard_clock.observe(&item.timestamp);
        }
        self.clipboard_clock.observe(&clear_timestamp);

        let mut snapshot = ClipboardState::default();
        for item in items {
            snapshot.apply_item(item);
        }
        self.clipboard = ClipboardState::default();
        self.clipboard.apply_clear(clear_timestamp);
        self.pending_clipboard = ClipboardState::default();
        self.update_clipboard_sets();
        self.clipboard_connection.succeeded();

        Ok((snapshot.copied_paths(), snapshot.cut_paths()))
    }

    pub fn cmd_shell(&mut self, command: String) {
        let mut shell = self.configuration.shell.iter();
        let mut cmd = if let Some(program) = shell.next() {
            let mut cmd = process::Command::new(program);
            cmd.args(shell);
            cmd
        } else {
            let mut cmd = process::Command::new("sh");
            cmd.arg("-c");
            cmd
        };
        match cmd.arg(command).status() {
            Ok(status) if status.success() => {}
            Ok(status) => self.failure("The shell command failed.", status),
            Err(error) => self.failure("The shell command failed.", error),
        }
        self.refresh();
    }

    pub fn cmd_path(&mut self) {
        if let Some(selected) = self.selected() {
            if let Err(e) = run_command_with_paths("fm-cmd-path", &[selected.path]) {
                self.failure("The path could not be copied.", e);
            }
        }
    }

    /// Run a command with the target directory as argument.
    fn run_with_target_dir(&mut self, command: &str) {
        let target = self.get_target_directory();
        if let Err(e) = run_command_with_paths(command, &[target]) {
            self.failure("The file operation failed.", e);
        }
        self.refresh();
    }

    pub fn cmd_mv(&mut self) {
        self.run_with_target_dir("fm-cmd-mv");
    }

    pub fn cmd_cp(&mut self) {
        self.run_with_target_dir("fm-cmd-cp");
    }

    /// Get the paste destination directory.
    fn get_paste_destination(&self, root: bool) -> PathBuf {
        if root {
            return self.files.path.clone();
        }
        self.get_target_directory()
    }

    /// Execute paste operations for a set of files.
    fn execute_paste(
        &self,
        operation: &str,
        files: &HashSet<PathBuf>,
        destination: &Path,
    ) -> HashSet<PathBuf> {
        let mut failed = HashSet::new();
        for path in files.iter() {
            if let Err(e) = run_command_with_strings(
                "fm-paste",
                &[
                    operation,
                    &path.to_string_lossy(),
                    &destination.to_string_lossy(),
                ],
            ) {
                error!("Paste operation failed: {}", e);
                failed.insert(path.clone());
            }
        }
        failed
    }

    pub fn paste(&mut self, root: bool) {
        let destination = self.get_paste_destination(root);
        let server_available = match self.synchronize() {
            Ok(()) => true,
            Err(error) => {
                error!(
                    "Clipboard synchronization failed, pasting from local state: {}",
                    error
                );
                false
            }
        };

        let (copied, cut, taken_from_server) = if server_available {
            match self.take_server_clipboard() {
                Ok((copied, cut)) => (copied, cut, true),
                Err(error) => {
                    self.clipboard_connection.failed();
                    self.clipboard_disconnected();
                    error!(
                        "Could not take server clipboard, pasting from local state: {}",
                        error
                    );
                    let copied = self.copied.clone();
                    let cut = self.cut.clone();
                    self.apply_local_clear();
                    (copied, cut, false)
                }
            }
        } else {
            let copied = self.copied.clone();
            let cut = self.cut.clone();
            self.apply_local_clear();
            (copied, cut, false)
        };

        let failed_copies = self.execute_paste("copy", &copied, &destination);
        let failed_cuts = self.execute_paste("cut", &cut, &destination);
        if !failed_copies.is_empty() || !failed_cuts.is_empty() {
            self.notify(Level::Error, "Some items could not be pasted.");
        }
        self.restore_failed_items(failed_copies, failed_cuts);

        if taken_from_server && self.pending_clipboard.has_changes() {
            if let Err(error) = self.synchronize() {
                error!(
                    "Could not restore failed paste items to the server: {}",
                    error
                );
            }
        }
        self.refresh();
    }

    pub fn clear(&self) {
        // Clear the output buffer.
    }

    pub fn clear_files(&mut self) {
        let server_available = match self.synchronize() {
            Ok(()) => true,
            Err(error) => {
                error!(
                    "Clipboard synchronization failed, clearing local state: {}",
                    error
                );
                false
            }
        };
        self.marked.clear();
        self.apply_local_clear();
        if server_available {
            if let Err(error) = self.synchronize() {
                error!("Could not clear the server clipboard: {}", error);
            }
        }
    }

    fn foreground(&mut self, program: &str, args: &[&OsStr]) -> Result<()> {
        disable_raw_mode()?;
        let terminal = self.terminal.backend_mut();
        let result = execute!(
            terminal,
            cursor::Show,
            DisableMouseCapture,
            LeaveAlternateScreen
        )
        .map_err(Error::from)
        .and_then(|_| run_command(program, args));
        enable_raw_mode()?;
        execute!(terminal, EnterAlternateScreen, cursor::Hide)?;
        if self.configuration.mouse {
            execute!(terminal, EnableMouseCapture)?;
        }
        self.terminal.clear()?;
        self.set_title()?;
        result
    }

    fn interactive(&mut self, program: &str, args: &[&OsStr]) {
        if let Err(error) = self.foreground(program, args) {
            self.failure("The action failed.", error);
        }
    }

    fn launch(&mut self, program: &str, arg: Option<&OsStr>) {
        let path = env::var_os("PATH").unwrap_or_default();
        let executable = env::split_paths(&path)
            .map(|dir| dir.join(program))
            .find(|file| {
                file.metadata()
                    .is_ok_and(|meta| meta.is_file() && meta.permissions().mode() & 0o111 != 0)
            });
        let Some(executable) = executable else {
            self.failure("The application was not found.", program);
            return;
        };
        match process::Command::new("setsid")
            .arg("--fork")
            .arg(executable)
            .args(arg)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
        {
            Ok(status) if status.success() => {}
            Ok(status) => self.failure(
                "The application could not start.",
                format_args!("{program}: {status}"),
            ),
            Err(error) => self.failure(
                "The application could not start.",
                format_args!("{program}: {error}"),
            ),
        }
    }

    fn selection_argument(&self) -> Option<String> {
        let mut paths = self.marked();
        if paths.is_empty() {
            paths.push(self.selected()?.path);
        }
        Some(
            paths
                .iter()
                .map(|path| format!("\"{}\"", path.display()))
                .collect::<Vec<_>>()
                .join(" "),
        )
    }

    pub fn trash(&mut self) {
        if let Some(paths) = self.selection_argument() {
            if let Err(error) = run_command_with_strings("fm-trash", &[&paths]) {
                self.failure("The items could not be moved to the trash.", error);
            }
            self.refresh();
        }
    }

    pub fn preview(&mut self) {
        if let Some(file) = self.selected() {
            self.interactive("fm-preview", &[file.path.as_os_str()]);
        }
    }

    pub fn open(&mut self) {
        if let Some(file) = self.selected() {
            self.launch("fm-open", Some(file.path.as_os_str()));
        }
    }

    pub fn rename(&mut self) {
        if let Some(paths) = self.selection_argument() {
            self.interactive("fm-rename", &[OsStr::new(&paths)]);
            self.refresh();
        }
    }

    pub fn edit(&mut self) {
        if let Some(file) = self.selected() {
            self.interactive("vim", &[file.path.as_os_str()]);
            self.refresh();
        }
    }

    pub fn editnox(&mut self) {
        if let Some(file) = self.selected() {
            self.launch("window-edit-no", Some(file.path.as_os_str()));
        }
    }

    pub fn editx(&mut self) {
        if let Some(file) = self.selected() {
            self.launch("window-edit", Some(file.path.as_os_str()));
        }
    }

    pub fn file_manager(&mut self) {
        self.launch(
            "directory.default",
            Some(self.get_target_directory().as_os_str()),
        );
    }

    pub fn shell(&mut self) {
        self.interactive("fm-shell", &[]);
        self.refresh();
    }

    pub fn shellx(&mut self) {
        self.launch("fm-shellx", Some(self.get_target_directory().as_os_str()));
    }

    pub fn shellx_root(&mut self) {
        self.launch("fm-shellx", Some(self.files.path.clone().as_os_str()));
    }

    pub fn images(&mut self) {
        self.launch("fm-images", None);
    }

    pub fn search(&mut self, input: String) {
        let query = input.to_lowercase();
        let found = self.files.iter().skip(1).position(|file| {
            file.path
                .file_name()
                .is_some_and(|name| name.to_string_lossy().to_lowercase().contains(&query))
        });
        if let Some(index) = found {
            self.list_state.select(Some(index));
        } else {
            self.notify(Level::Warning, "No files match the search.");
        }
    }

    pub fn toggle_hidden(&mut self) {
        self.configuration.show_hidden = !self.configuration.show_hidden;
        self.refresh();
    }

    pub fn search_all(&mut self) -> Result<(), Error> {
        let root = self.files.path.clone();
        self.foreground("fm-search-all", &[root.as_os_str()])?;
        let contents = fs::read_to_string("/tmp/fm-search-all")?;
        if !contents.is_empty() {
            let path = PathBuf::from(contents);
            if path.is_dir() {
                self.jump_root(path);
            } else {
                self.launch("window-edit", Some(path.as_os_str()));
            }
        }
        Ok(())
    }

    pub fn vscode(&mut self) {
        if let Some(file) = self.selected() {
            self.launch("vscode.default", Some(file.path.as_os_str()));
        }
    }

    pub fn vscode_root(&mut self) {
        self.launch("vscode.default", Some(self.files.path.clone().as_os_str()));
    }

    pub fn drag_and_drop(&mut self) {
        if self.marked.is_empty() {
            if let Some(file) = self.selected() {
                self.launch("fm-drag-and-drop", Some(file.path.as_os_str()));
            }
        } else if let Some(paths) = self.selection_argument() {
            self.launch("fm-drag-and-drop", Some(OsStr::new(&paths)));
        }
    }

    pub fn git_log(&mut self) {
        self.interactive("fm-git-log", &[]);
    }

    pub fn read_dir(dir: PathBuf, show_hidden: bool) -> Result<File> {
        let mut root = File::load(dir)?;
        for entry in fs::read_dir(&root.path)? {
            let entry = entry?;
            if !show_hidden && entry.file_name().to_string_lossy().starts_with('.') {
                continue;
            }
            match File::load(entry.path()) {
                Ok(file) => root.descendants.push(file),
                Err(error) if error.kind() == ErrorKind::NotFound => continue,
                Err(error) => return Err(error.into()),
            }
        }
        root.descendants.sort();
        Ok(root)
    }

    pub fn read_tree(&self, dir: PathBuf) -> Result<File> {
        let mut root = Self::read_dir(dir, self.configuration.show_hidden)?;
        for file in &mut root.descendants {
            if file.metadata.is_dir() && self.expanded.contains(&file.path) {
                *file = self.read_tree(file.path.clone())?;
            }
        }
        Ok(root)
    }

    pub fn quit(&mut self) -> Result<(), Error> {
        disable_raw_mode()?;
        execute!(
            self.terminal.backend_mut(),
            DisableMouseCapture,
            ResetColor,
            LeaveAlternateScreen,
            cursor::Show,
        )?;
        process::exit(0);
    }

    pub fn quit_and_print(&mut self, output_path: String, paths: Vec<String>) -> Result<(), Error> {
        disable_raw_mode()?;
        execute!(
            self.terminal.backend_mut(),
            DisableMouseCapture,
            ResetColor,
            LeaveAlternateScreen,
            cursor::Show,
        )?;
        let mut output_file = fs::File::create(output_path)?;
        for path in paths {
            writeln!(output_file, "{}", path);
        }
        process::exit(0);
    }

    pub fn quit_change(&mut self, last_dir_path: Option<&String>) -> Result<(), Error> {
        if let Some(path) = last_dir_path {
            let mut tmp = fs::File::create(path)?;
            tmp.write_all(self.files.path.to_string_lossy().as_bytes())?;
        }
        self.quit()
    }

    pub fn quit_print_dir(&mut self, output_path: String) -> Result<(), Error> {
        if let Some(selected) = self.selected() {
            if selected.metadata.is_dir() {
                self.quit_and_print(output_path, vec![selected.path.to_string_lossy().into()])?;
            }
        }
        Ok(())
    }

    pub fn quit_print_marked(&mut self, output_path: String) -> Result<(), Error> {
        if !self.marked.is_empty() {
            let mut paths = vec![];
            for path in &self.marked {
                if path.is_file() {
                    paths.push(path.to_string_lossy().into());
                }
            }
            self.quit_and_print(output_path, paths)?;
        }
        Ok(())
    }

    pub fn quit_print_file(&mut self, output_path: String) -> Result<(), Error> {
        if let Some(selected) = self.selected() {
            if selected.metadata.is_file() {
                self.quit_and_print(output_path, vec![selected.path.to_string_lossy().into()]);
            }
        }
        Ok(())
    }

    pub fn save_cut_path(cut_path: String) -> Result<(), Error> {
        let file_path = get_fm_data_dir().join("cut");

        let mut file_handle = OpenOptions::new()
            .read(true)
            .write(true)
            .create(true)
            .truncate(true)
            .open(file_path)?;

        FileExt::lock(&file_handle)?;

        file_handle.write_all(cut_path.as_bytes())?;
        file_handle.sync_all()?;
        FileExt::unlock(&file_handle)?;
        Ok(())
    }
}

fn find_target_file<'a>(
    file: &'a mut File,
    current: &mut usize,
    target: usize,
) -> Option<&'a mut File> {
    if *current == target {
        return Some(file);
    }
    *current += 1;
    if !file.descendants.is_empty() {
        for descendant in &mut file.descendants {
            if let Some(descendant) = find_target_file(descendant, current, target) {
                return Some(descendant);
            }
        }
    }
    None
}

fn send_clipboard_request(request: &proto::Request) -> Result<proto::Response, Error> {
    let socket_path = get_socket_path();
    let mut client = UnixStream::connect(&socket_path).map_err(|error| {
        anyhow!(
            "could not connect to '{}': {}",
            socket_path.display(),
            error
        )
    })?;
    send_server_request(&mut client, request)
}

fn decode_clipboard_response(
    response: proto::Response,
) -> Result<(Vec<TimedClipboardItem>, Option<HybridTimestamp>), Error> {
    if response.status != "success" {
        return Err(anyhow!("server command failed: {}", response.status));
    }

    let items = response
        .clipboard_items
        .into_iter()
        .map(TimedClipboardItem::from_proto)
        .collect::<Option<Vec<_>>>()
        .ok_or_else(|| anyhow!("server returned an invalid clipboard item"))?;
    let clear_timestamp = response.clear_timestamp.map(HybridTimestamp::from);
    Ok((items, clear_timestamp))
}

fn send_server_request(
    client: &mut UnixStream,
    request: &proto::Request,
) -> Result<proto::Response, Error> {
    let mut request_buffer = Vec::with_capacity(request.encoded_len());
    request
        .encode(&mut request_buffer)
        .expect("could not encode request");

    client.write_u32::<BigEndian>(request_buffer.len() as u32)?;
    client.write_all(&request_buffer)?;

    // Read the server response.
    let response_length = client.read_u32::<BigEndian>()? as usize;
    let mut response_buffer = vec![0; response_length];

    client.read_exact(&mut response_buffer)?;

    let mut response_cursor = Cursor::new(response_buffer);
    Ok(proto::Response::decode(&mut response_cursor)?)
}

#[cfg(test)]
mod clipboard_connection_tests {
    use super::*;

    #[test]
    fn reconnect_delay_uses_exponential_backoff_with_a_five_minute_cap() {
        let mut connection = ClipboardConnection::new();

        connection.failed();
        assert_eq!(connection.retry_delay, Duration::from_secs(2));

        for _ in 0..20 {
            connection.failed();
        }
        assert_eq!(connection.retry_delay, MAX_RECONNECT_DELAY);

        connection.succeeded();
        assert_eq!(connection.retry_delay, INITIAL_RECONNECT_DELAY);
        assert!(connection.next_attempt.is_none());
    }
}
