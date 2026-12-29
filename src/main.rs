#![allow(unused)]
use std::fs::OpenOptions;
use std::io::{Cursor, Write};
use std::path::PathBuf;
use std::sync::mpsc;
use std::thread::sleep;
use std::time::Duration;
use std::{env, fs, io};

use anyhow::{anyhow, Result};
use application::Application;
use clap::{Arg, ArgAction, Command};
use commands::Command as InputCommand;
use config::Config;
use crossterm::event::{
    EnableMouseCapture, Event, EventStream, KeyCode, KeyEvent, KeyEventKind, KeyModifiers,
};
use crossterm::terminal::{enable_raw_mode, Clear, ClearType, EnterAlternateScreen};
use crossterm::{cursor, execute};
use files::File;
use fm::clipboard::get_socket_path;
pub(crate) use fm::proto;
use futures::StreamExt;
use log::{error, warn};
use prost::Message;
use ratatui::backend::CrosstermBackend;
use ratatui::Terminal;
use status::Repository;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::UnixStream as TokioUnixStream;
use tokio::sync::mpsc as tokio_mpsc;
use tokio::task;

mod application;
mod commands;
mod config;
pub(crate) mod error;
pub(crate) mod files;
mod help;
mod status;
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
            Arg::new("override-config")
                .long("override-config")
                .value_name("KEY_VALUE")
                .help("Override a configuration value e.g. show_hidden=false")
                .action(ArgAction::Set)
                .required(false),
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
    let fm_config_dir = config_dir.join("fm");
    let fm_data_dir = data_dir.join("fm");
    let fm_config_file = fm_config_dir.join("config.toml");
    let fm_log_file = fm_data_dir.join("log");

    // Create program directories if they don't already exist.
    fs::create_dir_all(fm_config_dir)?;
    fs::create_dir_all(fm_data_dir)?;

    // Create a default configuration file if necessary.
    if !fm_config_file.exists() {
        fs::write(fm_config_file.clone(), config::DEFAULT_CONFIG)?;
    }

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

    // Get current location and load the configuration.
    let current_dir = env::current_dir()?;
    let mut configuration = config::read_config(fm_config_file)?;
    // Override configuration if specified.
    if let Some(key_vals) = cmd.get_many::<String>("override-config") {
        key_vals.for_each(|key_val| {
            if let Some((key, value)) = key_val.split_once('=') {
                configuration.set_key(key, value);
            }
        });
    }
    // Construct directory tree from current location.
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
    task::spawn_blocking(move || {
        while let Ok(root) = receiver.recv() {
            let root = receiver.try_iter().last().unwrap_or(root);
            let repo = Repository::load(&root);
            if updates.blocking_send((root, repo)).is_err() {
                break;
            }
        }
    });
    app.update_status();
    let mut goto = false;
    loop {
        app.reconnect_clipboard_if_due();
        let wait = app
            .notice_wait()
            .into_iter()
            .chain(app.clipboard_reconnect_wait())
            .min();
        app.draw()?;

        let event = tokio::select! {
            event = event_reader.next() => {
                match event {
                    Some(Ok(event)) => event,
                    Some(Err(error)) => return Err(error.into()),
                    None => break,
                }
            }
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

        if goto {
            if let Event::Key(key) = event {
                if key.kind != KeyEventKind::Release {
                    goto = false;
                    match key.code {
                        KeyCode::Char('g') => app.top(),
                        KeyCode::Char('e') => app.bottom(),
                        _ => {}
                    }
                }
                continue;
            }
        }
        if app.help.visible {
            app.help.handle_event(event);
        } else if app.commands.visible {
            app.command_event(event)?;
        } else {
            match event {
                Event::Mouse(mouse) if app.configuration.mouse => app.mouse(mouse),
                Event::Key(key) if key.kind == KeyEventKind::Release => {}
                Event::Key(KeyEvent {
                    code, modifiers, ..
                }) => match (code, modifiers) {
                    (KeyCode::Char(':'), KeyModifiers::NONE) => {
                        app.commands.open(String::new());
                    }
                    (KeyCode::Esc, KeyModifiers::NONE) => {
                        app.clear();
                    }
                    (KeyCode::Char(';'), KeyModifiers::NONE) => {
                        app.change_root();
                    }
                    (KeyCode::Char('j'), KeyModifiers::NONE) => {
                        app.previous_root();
                    }
                    (KeyCode::Char('q'), KeyModifiers::NONE) => {
                        app.run_command(InputCommand::Quit, "")?;
                    }
                    (KeyCode::Char('Q'), KeyModifiers::SHIFT) => {
                        app.quit_change(cmd.get_one::<String>("last-dir-path"))?;
                    }
                    (KeyCode::Char('h'), KeyModifiers::NONE) => {
                        if let Some(output_path) = cmd.get_one::<String>("file-chooser-dir") {
                            app.quit_print_dir(output_path.clone())?;
                        } else if let Some(output_path) =
                            cmd.get_one::<String>("file-chooser-single")
                        {
                            app.quit_print_file(output_path.clone())?;
                        } else if let Some(output_path) =
                            cmd.get_one::<String>("file-chooser-multiple")
                        {
                            app.quit_print_marked(output_path.clone())?;
                        }
                    }
                    (KeyCode::Down, KeyModifiers::NONE) => {
                        app.down();
                    }
                    (KeyCode::Char('k'), KeyModifiers::NONE) => {
                        app.down();
                    }
                    (KeyCode::Up, KeyModifiers::NONE) => {
                        app.up();
                    }
                    (KeyCode::Char('l'), KeyModifiers::NONE) => {
                        app.up();
                    }
                    (KeyCode::Char('x'), KeyModifiers::NONE) => {
                        app.expand_toggle();
                    }
                    (KeyCode::Left, KeyModifiers::NONE) => {
                        app.collapse();
                    }
                    (KeyCode::Right, KeyModifiers::NONE) => {
                        app.expand();
                    }
                    (KeyCode::Char(' '), KeyModifiers::NONE) => {
                        app.mark();
                    }
                    (KeyCode::Char('F'), KeyModifiers::SHIFT) => {
                        app.file_manager();
                    }
                    (KeyCode::Char('E'), KeyModifiers::SHIFT) => {
                        app.editx();
                    }
                    (KeyCode::Char('e'), KeyModifiers::NONE) => {
                        app.edit();
                    }
                    (KeyCode::Char('e'), KeyModifiers::CONTROL) => {
                        app.editnox();
                    }
                    (KeyCode::Char('S'), KeyModifiers::SHIFT) => {
                        app.shellx();
                    }
                    (KeyCode::Char('s'), KeyModifiers::NONE) => {
                        app.shell();
                    }
                    (KeyCode::Char('s'), KeyModifiers::CONTROL) => {
                        app.shellx_root();
                    }
                    (KeyCode::Char('i'), KeyModifiers::NONE) => {
                        app.preview();
                    }
                    (KeyCode::Char('o'), KeyModifiers::NONE) => {
                        app.open();
                    }
                    (KeyCode::Char('r'), KeyModifiers::NONE) => {
                        app.rename();
                    }
                    (KeyCode::Char('V'), KeyModifiers::SHIFT) => {
                        app.vscode();
                    }
                    (KeyCode::Char('v'), KeyModifiers::CONTROL) => {
                        app.vscode_root();
                    }
                    (KeyCode::Char('T'), KeyModifiers::SHIFT) => {
                        app.trash();
                    }
                    (KeyCode::Char('I'), KeyModifiers::SHIFT) => {
                        app.images();
                    }
                    (KeyCode::Char('/'), KeyModifiers::NONE) => {
                        app.run_command(InputCommand::Search, "")?;
                    }
                    (KeyCode::Char('?'), KeyModifiers::NONE | KeyModifiers::SHIFT) => {
                        app.help.open();
                    }
                    (KeyCode::Char('f'), KeyModifiers::NONE) => {
                        if let Err(error) = app.search_all() {
                            app.failure("The search failed.", error);
                        }
                    }
                    (KeyCode::Char('D'), KeyModifiers::SHIFT) => {
                        app.drag_and_drop();
                    }
                    (KeyCode::Char('L'), KeyModifiers::SHIFT) => {
                        app.git_log();
                    }
                    (KeyCode::Char('N'), KeyModifiers::SHIFT) => {
                        app.run_command(InputCommand::NewDirectory, "")?;
                    }
                    (KeyCode::Char('n'), KeyModifiers::NONE) => {
                        app.run_command(InputCommand::NewFile, "")?;
                    }
                    (KeyCode::Char('r'), KeyModifiers::CONTROL) => {
                        app.refresh();
                    }
                    (KeyCode::Char('y'), KeyModifiers::NONE) => {
                        app.copy();
                    }
                    (KeyCode::Char('c'), KeyModifiers::NONE) => {
                        app.cut();
                    }
                    (KeyCode::Char('Z'), KeyModifiers::SHIFT) => {
                        app.toggle_hidden();
                    }
                    (KeyCode::Char('C'), KeyModifiers::SHIFT) => {
                        app.clear_files();
                    }
                    (KeyCode::Char('p'), KeyModifiers::NONE) => {
                        app.paste(false);
                    }
                    (KeyCode::Char('p'), KeyModifiers::CONTROL) => {
                        app.paste(true);
                    }
                    (KeyCode::Char('g'), KeyModifiers::NONE) => goto = true,
                    _ => {
                        dbgf!(format!("Unknown event: {:?} {:?}", code, modifiers));
                    }
                },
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

#[macro_export]
macro_rules! dbgf {
    ($arg:expr) => {{
        use std::io::Write;
        let mut file = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .write(true)
            .open("/tmp/debuglog")
            .unwrap();
        writeln!(&mut file, "{:?}", $arg).unwrap();
    }};
}
