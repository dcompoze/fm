use std::fs;
use std::io;
use std::path::PathBuf;
use std::sync::mpsc;

use anyhow::Result;
use crossterm::event::{Event, KeyCode, KeyEvent, KeyModifiers};
use ratatui::backend::{CrosstermBackend, TestBackend};
use ratatui::layout::Rect;
use ratatui::style::{Color, Modifier};
use ratatui::widgets::List;
use ratatui::{Terminal, TerminalOptions, Viewport};

use crate::application::Application;
use crate::commands::Command;
use crate::config::Config;
use crate::files::File;
use crate::keys::{Command as Edit, Main, Popup};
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
    let config = Config::parse("", &[])?;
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
                    assert!(original.ends_with(" items: 1/40"));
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
fn notices_replace_status_with_one_sentence() -> Result<()> {
    with_application(|app| {
        let mut terminal = Terminal::new(TestBackend::new(80, 1))?;
        let mut check = |app: &Application<'_>, text: &str, color: Color| -> Result<()> {
            terminal.draw(|frame| frame.render_widget(app.statusbar(80), frame.area()))?;
            let cells = &terminal.backend().buffer().content;
            let row: String = cells.iter().map(|cell| cell.symbol()).collect();
            assert_eq!(row.trim(), text);
            assert!(cells[1..=text.len()].iter().all(|cell| cell.fg == color));
            Ok(())
        };
        app.clipboard_restored();
        check(
            app,
            "The shared clipboard is back online.",
            Color::Rgb(0xa7, 0xac, 0xb3),
        )?;
        app.clipboard_disconnected();
        check(app, "The shared clipboard is offline.", Color::Yellow)?;
        app.failure("File creation failed.", "Helper exited with code 1.");
        check(app, "File creation failed.", Color::Red)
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
    let config = Config::parse("", &[])?;
    let path = PathBuf::from("/home/admin/Documents");
    for (width, title) in [
        (80, " home · admin · Documents "),
        (32, " admin · Documents "),
        (23, " Documents "),
        (14, " Documents "),
        (10, " …ments "),
    ] {
        let mut terminal = Terminal::new(TestBackend::new(width, 6))?;
        let areas = ui::layout(terminal.get_frame().area(), &config.tui);
        let header = ui::header(&path, "Storage", areas.body, &config);
        assert_eq!(areas.tree, Rect::new(2, 1, width - 4, 3));
        assert_eq!(areas.status, Rect::new(0, 5, width, 1));
        terminal.draw(|frame| frame.render_widget(header.window, areas.body))?;
        let buffer = terminal.backend().buffer();
        let row: String = buffer.content[..usize::from(width)]
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(row.starts_with(&format!("┌{title}")), "{row}");
        assert_eq!(row.ends_with(" Storage ┐"), width >= 23);
        assert!(row.matches("Documents").count() <= 1);
        assert_eq!(buffer[(0, 0)].symbol(), "┌");
        assert_eq!(buffer[(width - 1, 4)].symbol(), "┘");
        let (columns, dir) = header.targets.last().unwrap();
        assert_eq!(*dir, path);
        let active = &buffer[(columns.start as u16, 0)];
        assert_eq!(active.fg, Color::Blue);
        assert_eq!(active.bg, Color::Reset);
        if width == 80 {
            assert_eq!(buffer[(71, 0)].fg, Color::Green);
            assert_eq!(header.targets[1], (9..14, path.parent().unwrap()));
            assert_eq!(buffer[(9, 0)].symbol(), "a");
            assert_eq!(Some(buffer[(2, 0)].fg), config.tui.theme.tabs.fg);
            assert_eq!(Some(buffer[(9, 0)].fg), config.tui.theme.tabs.fg);
        }
    }
    Ok(())
}

#[test]
fn config_drives_tree_and_status() -> Result<()> {
    with_application(|app| {
        app.configuration = Config::parse(
            r##"
indent_first_level = true
indent_guide = "|"
indent_spaces = 2
selection_symbol = "*"
info = []
[status]
left = ["item"]
center = ["type"]
right = ["marked"]
[tui.theme]
"file.source" = { fg = "custom", modifiers = ["bold"] }
[tui.theme.palette]
custom = "#123456"
[[files]]
extensions = ["RS"]
style = "source"
"##,
            &[],
        )?;
        app.marked.insert(app.files.descendants[0].path.clone());
        let mut terminal = Terminal::new(TestBackend::new(60, 2))?;
        let items = app.item_list(60)?;
        terminal.draw(|frame| {
            frame.render_widget(List::new(items), Rect::new(0, 0, 60, 1));
            frame.render_widget(app.statusbar(60), Rect::new(0, 1, 60, 1));
        })?;
        let buffer = terminal.backend().buffer();
        let row: String = buffer.content[..60]
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(row.starts_with("| file-00"));
        assert!(row.trim_end().ends_with(" *"));
        assert_eq!(buffer[(2, 0)].fg, Color::Rgb(0x12, 0x34, 0x56));
        assert!(buffer[(2, 0)].modifier.contains(Modifier::BOLD));
        let status: String = buffer.content[60..]
            .iter()
            .map(|cell| cell.symbol())
            .collect();
        assert!(status.starts_with(" items: 1/40"));
        assert_eq!(status.find("type: file"), Some(25));
        assert!(status.ends_with("marked: 1 "));
        Ok(())
    })
}

#[test]
fn shortcuts_follow_merged_config() -> Result<()> {
    let mut config = Config::parse(
        r#"
[tui.keys.main]
top = ["t t", "Home"]
down = ["m", "Down"]
[tui.keys.command]
accept = "Ctrl-g"
[tui.keys.popup]
cancel = "p"
"#,
        &["tui.keys.main.hotkeys='Alt-/'".into()],
    )?;
    let keys = &mut config.tui.keys;
    let key = |c| KeyEvent::new(KeyCode::Char(c), KeyModifiers::NONE);
    assert_eq!(keys.main(key('k')), None);
    assert_eq!(keys.main(key('m')), Some(Main::Down));
    assert_eq!(keys.main(key('t')), None);
    assert_eq!(keys.main(key('t')), Some(Main::Top));
    assert_eq!(
        keys.main(KeyEvent::new(KeyCode::Char('/'), KeyModifiers::ALT)),
        Some(Main::Hotkeys)
    );
    assert!(keys
        .labels
        .iter()
        .any(|(key, name)| key == "m, Down" && *name == "Move down"));
    assert_eq!(keys.popup.resolve(key('p')), Some(Popup::Cancel));
    assert_eq!(
        keys.command
            .resolve(KeyEvent::new(KeyCode::Char('g'), KeyModifiers::CONTROL)),
        Some(Edit::Accept)
    );
    Ok(())
}

#[test]
fn overrides_apply_in_order() -> Result<()> {
    let config = Config::parse(
        "",
        &[
            "show_hidden=true".into(),
            "tui.tree_padding=2".into(),
            "tui.tree_padding=3".into(),
        ],
    )?;
    assert!(config.show_hidden);
    assert_eq!(config.tui.tree_padding, 3);
    assert!(Config::parse("", &["show_hidden=true\nmouse=false".into()]).is_err());
    Ok(())
}

#[test]
fn invalid_settings_fail_before_startup() {
    for invalid in [
        "tui.keys.main.down = 'q'",
        "tui.keys.main.up = 'g'",
        "tui.keys.command.accept = 'a'",
        "tui.theme.'ui.background'.fg = 'missing'",
        "tui.theme.palette.accent = 'not-a-color'",
        "files = [{ extensions = ['rs'], style = 'missing' }]",
        "status.left = ['invalid']",
        "programs.open = []",
        "tui.message_seconds = 0",
    ] {
        assert!(Config::parse(invalid, &[]).is_err(), "{invalid}");
    }
}
