use std::fs::OpenOptions;
use std::io::{Cursor, Write};
use std::os::unix::fs::MetadataExt;
use std::sync::mpsc;
use std::thread::sleep;
use std::time::Duration;
use std::{env, fs, io};

use anyhow::{anyhow, Result};
use application::Application;
use clap::{Arg, ArgAction, Command};
use commands::Command as InputCommand;
use config::Config;
use crossterm::event::{EnableMouseCapture, Event, EventStream};
use crossterm::terminal::{enable_raw_mode, Clear, ClearType, EnterAlternateScreen};
use crossterm::{cursor, execute};
use files::File;
use fm::clipboard::get_socket_path;
pub(crate) use fm::proto;
use futures::StreamExt;
use keys::Main;
use log::{error, warn};
use prost::Message;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use status::Repository;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream as TokioUnixStream;
use tokio::sync::mpsc as tokio_mpsc;
use tokio::task::{self, JoinSet};

mod application;
mod commands;
mod config;
pub(crate) mod files;
mod format;
mod help;
mod keys;
mod status;
mod theme;
mod ui;

#[cfg(test)]
mod tests;

#[tokio::main]
async fn main() -> Result<()> {
    // Parse command line flags and arguments.
    let cmd = Command::new("File manager")
        .version("1.0")
        .author("dcompoze")
        .disable_help_flag(false)
        .about("Tree-based terminal file manager")
        .arg(
            Arg::new("last-dir-path")
                .long("last-dir-path")
                .value_name("PATH")
                .help("File containing last dir location")
                .action(ArgAction::Set)
                .required(false),
        )
        .arg(
            Arg::new("file-chooser-dir")
                .long("file-chooser-dir")
                .value_name("PATH")
                .help("File chooser dir mode")
                .action(ArgAction::Set)
                .required(false),
        )
        .arg(
            Arg::new("file-chooser-single")
                .long("file-chooser-single")
                .value_name("PATH")
                .help("File chooser single file mode")
                .action(ArgAction::Set)
                .required(false),
        )
        .arg(
            Arg::new("file-chooser-multiple")
                .long("file-chooser-multiple")
                .value_name("PATH")
                .help("File chooser multiple file mode")
                .action(ArgAction::Set)
                .required(false),
        )
        .arg(
            Arg::new("config")
                .long("config")
                .value_name("PATH")
                .help("Load a TOML configuration file"),
        )
        .arg(
            Arg::new("override")
                .long("override")
                .value_name("KEY=VALUE")
                .help("Override one TOML setting per use (repeatable)")
                .action(ArgAction::Append),
        )
        .arg(
            Arg::new("dir")
                .help("Directory to open")
                .required(false)
                .index(1),
        )
        .get_matches();

    // Get useful system information.
    let user = whoami::username()?;
    let home_dir = dirs::home_dir().unwrap_or(format!("/home/{}", user).into());
    let config_dir = dirs::config_dir().unwrap_or(home_dir.join(".config"));
    let data_dir = dirs::data_dir().unwrap_or(home_dir.join(".local/share"));
    let fm_data_dir = data_dir.join("fm");
    let fm_log_file = fm_data_dir.join("log");
    let config_file = if let Some(path) = cmd.get_one::<String>("config") {
        path.into()
    } else {
        let dir = config_dir.join("fm");
        let path = dir.join("config.toml");
        if !path.try_exists()? {
            fs::create_dir_all(dir)?;
            fs::write(&path, config::DEFAULT_CONFIG)?;
        }
        path
    };
    let overrides = cmd
        .get_many::<String>("override")
        .into_iter()
        .flatten()
        .cloned()
        .collect::<Vec<_>>();
    let configuration = Config::load(&config_file, &overrides)?;
    fs::create_dir_all(fm_data_dir)?;

    // Set up the file logger.
    let log_file = Box::new(
        OpenOptions::new()
            .append(true)
            .create(true)
            .open(fm_log_file)?,
    );
    env_logger::builder()
        .format(|buf, record| writeln!(buf, "{}: {}", record.level(), record.args()))
        .target(env_logger::Target::Pipe(log_file))
        .init();

    // Set current directory to the specified path.
    if let Some(dir) = cmd.get_one::<String>("dir") {
        env::set_current_dir(dir)?;
    }

    let current_dir = env::current_dir()?;
    let root = Application::read_dir(current_dir, configuration.show_hidden)?;

    let mut backend = CrosstermBackend::new(io::stdout());
    enable_raw_mode()?;
    sleep(Duration::from_millis(50)); // Fixes bad size on terminal open.
    execute!(
        backend,
        Clear(ClearType::All),
        cursor::MoveTo(0, 0),
        EnterAlternateScreen,
        cursor::Hide
    )?;
    if configuration.mouse {
        execute!(backend, EnableMouseCapture)?;
    }
    let mut terminal = Terminal::new(backend)?;

    let (sender, receiver) = mpsc::channel();
    let mut app = Application::new(&mut terminal, configuration, root, sender);
    app.set_title()?;
    if let Err(error) = app.synchronize() {
        error!(
            "Clipboard server is unavailable, starting in local mode: {}",
            error
        );
    }
    let (clipboard_notification_sender, mut clipboard_notifications) = tokio_mpsc::channel(1);
    task::spawn(clipboard_notification_listener(
        clipboard_notification_sender,
        app.clipboard_client_id().to_owned(),
    ));
    let mut event_reader = EventStream::new();

    let (updates, mut results) = tokio_mpsc::channel(1);
    let programs = app.configuration.programs.clone();
    task::spawn_blocking(move || {
        while let Ok(root) = receiver.recv() {
            let root = receiver.try_iter().last().unwrap_or(root);
            let repo = Repository::load(&root, &programs);
            if updates.blocking_send((root, repo)).is_err() {
                break;
            }
        }
    });
    app.update_status();
    let show_format = app.configuration.status.shows_format();
    let mut devices = JoinSet::new();
    loop {
        app.reconnect_clipboard_if_due();
        let wait = app
            .notice_wait()
            .into_iter()
            .chain(app.clipboard_reconnect_wait())
            .min();
        let id = app.files.metadata.dev();
        app.devices.entry(id).or_insert_with(|| {
            let mut command = app.configuration.programs.device.command();
            command.arg(&app.files.path);
            devices.spawn_blocking(move || (id, status::device_name(command)));
            String::new()
        });
        app.draw()?;

        let event = tokio::select! {
            event = event_reader.next() => {
                match event {
                    Some(Ok(event)) => event,
                    Some(Err(error)) => return Err(error.into()),
                    None => break,
                }
            }
            Some(Ok((id, name))) = devices.join_next() => {
                app.devices.insert(id, name);
                continue;
            }
            Some(()) = app.formats.update(&app.files, app.list_state.selected()), if show_format => continue,
            notification = clipboard_notifications.recv() => {
                if notification.is_none() {
                    return Err(anyhow!("clipboard notification channel closed"));
                }
                if let Err(error) = app.synchronize() {
                    error!("Could not synchronize clipboard after server notification: {}", error);
                }
                continue;
            }
            Some((root, repo)) = results.recv() => {
                if app.files.path == root { app.status = repo; }
                continue;
            }
            _ = tokio::time::sleep(wait.unwrap_or_default()), if wait.is_some() => {
                continue;
            }
        };

        if app.help.visible {
            app.help.handle_event(event, &app.configuration.tui.keys);
        } else if app.commands.visible {
            app.command_event(event)?;
        } else {
            match event {
                Event::Mouse(mouse) if app.configuration.mouse => app.mouse(mouse),
                Event::Key(key) => {
                    let Some(action) = app.configuration.tui.keys.main(key) else {
                        continue;
                    };
                    match action {
                        Main::Commands => app.commands.open(String::new()),
                        Main::CopyTo => app.cmd_cp(),
                        Main::MoveTo => app.cmd_mv(),
                        Main::Path => app.cmd_path(),
                        Main::RunShell => app.run_command(InputCommand::Shell, "")?,
                        Main::Parent => app.previous_root(),
                        Main::Enter => app.change_root(),
                        Main::Quit => app.quit()?,
                        Main::QuitChange => {
                            app.quit_change(cmd.get_one::<String>("last-dir-path"))?
                        }
                        Main::Confirm => {
                            if let Some(path) = cmd.get_one::<String>("file-chooser-dir") {
                                app.quit_print_dir(path.clone())?;
                            } else if let Some(path) = cmd.get_one::<String>("file-chooser-single")
                            {
                                app.quit_print_file(path.clone())?;
                            } else if let Some(path) =
                                cmd.get_one::<String>("file-chooser-multiple")
                            {
                                app.quit_print_marked(path.clone())?;
                            }
                        }
                        Main::Down => app.down(),
                        Main::Up => app.up(),
                        Main::Top => app.top(),
                        Main::Bottom => app.bottom(),
                        Main::Toggle => app.expand_toggle(),
                        Main::Collapse => app.collapse(),
                        Main::Expand => app.expand(),
                        Main::Mark => app.mark(),
                        Main::FileManager => app.file_manager(),
                        Main::EditWindow => app.editx(),
                        Main::Edit => app.edit(),
                        Main::EditTerminal => app.editnox(),
                        Main::ShellWindow => app.shellx(),
                        Main::Shell => app.shell(),
                        Main::ShellRoot => app.shellx_root(),
                        Main::Preview => app.preview(),
                        Main::Open => app.open(),
                        Main::Rename => app.rename(),
                        Main::Vscode => app.vscode(),
                        Main::VscodeRoot => app.vscode_root(),
                        Main::Trash => app.trash(),
                        Main::Images => app.images(),
                        Main::Search => app.run_command(InputCommand::Search, "")?,
                        Main::Hotkeys => app.help.open(),
                        Main::Find => app.run_command(InputCommand::Find, "")?,
                        Main::Drag => app.drag_and_drop(),
                        Main::GitLog => app.git_log(),
                        Main::NewDir => app.run_command(InputCommand::NewDirectory, "")?,
                        Main::NewFile => app.run_command(InputCommand::NewFile, "")?,
                        Main::Refresh => app.refresh(),
                        Main::Copy => app.copy(),
                        Main::Cut => app.cut(),
                        Main::Hidden => app.toggle_hidden(),
                        Main::Clear => app.clear_files(),
                        Main::Paste => app.paste(false),
                        Main::PasteRoot => app.paste(true),
                    }
                }
                _ => {}
            }
        }
    }
    Ok(())
}

async fn clipboard_notification_listener(sender: tokio_mpsc::Sender<()>, client_id: String) {
    const INITIAL_DELAY: Duration = Duration::from_secs(1);
    const MAX_DELAY: Duration = Duration::from_secs(5 * 60);

    let mut retry_delay = INITIAL_DELAY;
    loop {
        let socket_path = get_socket_path();
        match TokioUnixStream::connect(&socket_path).await {
            Ok(mut stream) => {
                retry_delay = INITIAL_DELAY;
                if let Err(error) =
                    consume_clipboard_notifications(&mut stream, &sender, &client_id).await
                {
                    warn!("Clipboard notification subscription ended: {}", error);
                    if sender.is_closed() {
                        return;
                    }
                    let _ = sender.try_send(());
                }
            }
            Err(error) => {
                warn!(
                    "Could not subscribe to clipboard notifications at '{}': {}",
                    socket_path.display(),
                    error
                );
            }
        }

        tokio::time::sleep(retry_delay).await;
        retry_delay = retry_delay
            .checked_mul(2)
            .unwrap_or(MAX_DELAY)
            .min(MAX_DELAY);
    }
}

async fn consume_clipboard_notifications(
    stream: &mut TokioUnixStream,
    sender: &tokio_mpsc::Sender<()>,
    client_id: &str,
) -> Result<()> {
    let request = proto::Request {
        command: proto::Command::Subscribe.into(),
        files: vec![],
        clipboard_items: vec![],
        clear_timestamp: None,
        client_id: client_id.to_owned(),
    };
    let mut request_buffer = Vec::with_capacity(request.encoded_len());
    request.encode(&mut request_buffer)?;
    stream.write_u32(request_buffer.len() as u32).await?;
    stream.write_all(&request_buffer).await?;

    loop {
        let response_length = stream.read_u32().await? as usize;
        let mut response_buffer = vec![0; response_length];
        stream.read_exact(&mut response_buffer).await?;
        let response = proto::Response::decode(&mut Cursor::new(response_buffer))?;
        if response.status != "success" {
            return Err(anyhow!(
                "clipboard subscription failed: {}",
                response.status
            ));
        }

        match sender.try_send(()) {
            Ok(()) | Err(tokio_mpsc::error::TrySendError::Full(())) => {}
            Err(tokio_mpsc::error::TrySendError::Closed(())) => {
                return Err(anyhow!("clipboard notification receiver closed"));
            }
        }
    }
}
