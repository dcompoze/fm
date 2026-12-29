use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc;

use anyhow::Result;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::{CrosstermBackend, TestBackend};
use ratatui::layout::Rect;
use ratatui::style::Color;
use ratatui::widgets::List;
use ratatui::{Terminal, TerminalOptions, Viewport};

use crate::application::Application;
use crate::commands::Command;
use crate::config::{Config, DEFAULT_CONFIG};
use crate::files::File;
use crate::ui;

fn with_application(test: impl FnOnce(&mut Application<'_>) -> Result<()>) -> Result<()> {
    let mut terminal = Terminal::with_options(
        CrosstermBackend::new(io::stdout()),
        TerminalOptions {
            viewport: Viewport::Fixed(Rect::new(0, 0, 80, 24)),
        },
    )?;
    let metadata = fs::metadata("Cargo.toml")?;
    let root = File {
        path: PathBuf::from("."),
        metadata: fs::metadata(".")?,
        metadata_extra: fs::symlink_metadata(".")?,
        count: Default::default(),
        descendants: (0..40)
            .map(|index| File {
                path: PathBuf::from(format!("file-{index:02}-界-e\u{301}.rs")),
                metadata: metadata.clone(),
                metadata_extra: metadata.clone(),
                count: Default::default(),
                descendants: Vec::new(),
            })
            .collect(),
    };
    let config: Config = toml::from_str(DEFAULT_CONFIG)?;
    let (sender, _receiver) = mpsc::channel();
    test(&mut Application::new(&mut terminal, config, root, sender))
}

#[test]
fn unicode_rows_preserve_scroll_offset() -> Result<()> {
    with_application(|app| {
        let mut terminal = Terminal::new(TestBackend::new(60, 5))?;
        app.bottom();
        let items = app.item_list(60)?;
        terminal.draw(|frame| {
            frame.render_stateful_widget(List::new(items), frame.area(), &mut app.list_state);
        })?;
        assert_eq!(app.list_state.selected(), Some(39));
        assert_eq!(app.list_state.offset(), 35);
        let buffer = terminal.backend().buffer();
        let text: String = buffer.content.iter().map(|cell| cell.symbol()).collect();
        assert!(text.starts_with("file-35-界"));
        assert!(text.contains("file-39-界"));
        assert_ne!(buffer[(59, 0)].symbol(), " ");
        assert_ne!(buffer[(59, 4)].symbol(), " ");
        app.list_state.select(Some(app.list_state.offset() + 2));
        assert_eq!(
            app.selected().map(|file| file.path),
            Some(PathBuf::from("file-37-界-e\u{301}.rs"))
        );
        Ok(())
    })
}

#[test]
fn status_fits_narrow_terminals() -> Result<()> {
    with_application(|app| {
        for width in [0, 1, 10, 12, 18, 80] {
            let mut terminal = Terminal::new(TestBackend::new(width, 1))?;
            let mut render = |app: &Application<'_>| -> Result<String> {
                let status = app.statusbar(width as usize);
                terminal.draw(|frame| frame.render_widget(status, frame.area()))?;
                let buffer = terminal.backend().buffer();
                assert!(buffer.content.iter().all(|cell| cell.bg == Color::Reset));
                Ok(buffer
                    .content
                    .iter()
                    .map(|cell| cell.symbol())
                    .collect::<String>()
                    .trim()
                    .to_owned())
            };
            let original = render(app)?;
            app.clipboard_disconnected();
            app.failure("File creation failed.", "Broken helper. Exit code 1.");
            app.clipboard_restored();
            let message = render(app)?;
            match width {
                12 => assert_eq!(original, "type: file"),
                18 => assert_eq!(original, "type: file  1/40"),
                80 => {
                    assert!(original.starts_with("type: file "));
                    assert!(original.ends_with(" item: 1/40"));
                    assert_eq!(message, "File creation failed.");
                }
                _ => {}
            }
            app.notice = None;
        }
        Ok(())
    })
}

#[test]
fn command_actions_share_prompts() -> Result<()> {
    with_application(|app| {
        let enter = || Event::Key(KeyEvent::new(KeyCode::Enter, KeyModifiers::NONE));
        for command in [
            Command::NewFile,
            Command::NewDirectory,
            Command::Search,
            Command::Shell,
        ] {
            app.run_command(command, "")?;
            app.command_event(enter())?;
            assert!(app.commands.visible);
        }
        app.commands.open("current file list".into());
        app.command_event(enter())?;
        assert!(app.commands.visible);
        app.command_event(Event::Paste("file-12".into()))?;
        app.command_event(enter())?;
        assert_eq!(app.list_state.selected(), Some(12));
        assert!(!app.commands.visible);
        Ok(())
    })
}

#[test]
fn breadcrumbs_preserve_the_active_directory() -> Result<()> {
    let path = PathBuf::from("/home/admin/Documents");
    for (width, title) in [
        (80, " home · admin · Documents "),
        (14, " Documents "),
        (10, " …ments "),
    ] {
        let mut terminal = Terminal::new(TestBackend::new(width, 6))?;
        let areas = ui::layout(terminal.get_frame().area());
        let header = ui::breadcrumbs(&path, areas.body);
        assert_eq!(header.line.to_string(), title);
        assert_eq!(areas.tree, Rect::new(2, 1, width - 4, 3));
        assert_eq!(areas.status, Rect::new(0, 5, width, 1));
        terminal.draw(|frame| frame.render_widget(ui::window().title(header.line), areas.body))?;
        let buffer = terminal.backend().buffer();
        assert_eq!(buffer[(0, 0)].symbol(), "┌");
        assert_eq!(buffer[(width - 1, 4)].symbol(), "┘");
        let (columns, dir) = header.targets.last().unwrap();
        assert_eq!(*dir, path);
        let active = &buffer[(columns.start as u16, 0)];
        assert_eq!(active.fg, Color::Blue);
        assert_eq!(active.bg, Color::Reset);
        if width == 80 {
            assert_eq!(header.targets[1], (9..14, path.parent().unwrap()));
            assert_eq!(buffer[(9, 0)].symbol(), "a");
            assert_eq!(Some(buffer[(2, 0)].fg), ui::MUTED.fg);
            assert_eq!(Some(buffer[(9, 0)].fg), ui::MUTED.fg);
        }
    }
    Ok(())
}
