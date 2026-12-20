//! The full-screen dashboard, opened by `portdash` with no command.

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Modifier, Style},
    widgets::{Block, Paragraph, Row, Table, TableState},
};
use std::io::{self, IsTerminal};

use crate::scan::{self, Listener};

/// Everything the dashboard shows. `draw` only reads it, so tests can fill it with fake data.
struct App {
    /// Scanned once at startup.
    listeners: Vec<Listener>,
    /// The selected row and scroll offset. `None` selected only when the list is empty.
    table: TableState,
    /// Set by `on_key`. The main loop checks it after every key and exits.
    should_quit: bool,
}

impl App {
    /// Changes state in response to a key: quit, or move the selection. Draws nothing, so
    /// tests can call it directly.
    fn on_key(&mut self, key: KeyEvent) {
        if wants_quit(key) {
            self.should_quit = true;
            return;
        }
        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.select_next(),
            KeyCode::Up | KeyCode::Char('k') => self.select_prev(),
            KeyCode::Home | KeyCode::Char('g') => self.select_home(),
            KeyCode::End | KeyCode::Char('G') => self.select_end(),
            _ => {}
        }
    }

    /// Selects the next row, wrapping from the last row to the first.
    fn select_next(&mut self) {
        if self.listeners.is_empty() {
            self.table.select(None);
            return;
        }
        let next = self
            .table
            .selected()
            .map_or(0, |index| (index + 1) % self.listeners.len());
        self.table.select(Some(next));
    }

    /// Selects the previous row, wrapping from the first row to the last. Adds `len - 1`
    /// instead of subtracting 1, so row 0 never underflows.
    fn select_prev(&mut self) {
        if self.listeners.is_empty() {
            self.table.select(None);
            return;
        }
        let prev = self
            .table
            .selected()
            .map_or(self.listeners.len() - 1, |index| {
                (index + self.listeners.len() - 1) % self.listeners.len()
            });
        self.table.select(Some(prev));
    }

    /// Selects the first row. Also called once at startup.
    fn select_home(&mut self) {
        if self.listeners.is_empty() {
            self.table.select(None);
            return;
        }
        self.table.select(Some(0));
    }

    /// Selects the last row.
    fn select_end(&mut self) {
        if self.listeners.is_empty() {
            self.table.select(None);
            return;
        }
        self.table.select(Some(self.listeners.len() - 1));
    }
}

/// Opens the dashboard and runs it until the user quits.
///
/// Scans before taking over the screen, so a scan error prints normally. Fails without
/// drawing anything if stdout is not a terminal. The terminal is restored on every exit,
/// including errors, and `ratatui::init` installs a panic hook that restores it on a panic.
pub fn run() -> io::Result<()> {
    if !io::stdout().is_terminal() {
        return Err(io::Error::other(
            "the dashboard needs a terminal. To print the list, use `portdash list`",
        ));
    }

    let mut app = App {
        listeners: scan::scan()?,
        table: TableState::default(),
        should_quit: false,
    };
    app.select_home();

    let mut terminal = ratatui::init();

    let result = loop {
        let drawn = terminal.draw(|frame| {
            draw(frame, &mut app);
        });
        if let Err(err) = drawn {
            break Err(err);
        }

        match event::read() {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => app.on_key(key),
            Ok(_) => {}
            Err(err) => break Err(err),
        }
        if app.should_quit {
            break Ok(());
        }
    };

    ratatui::restore();
    result
}

/// Draws one frame from `app`: a table of listeners, or a centered message when nothing
/// listens, plus a one-line footer. Makes no system calls, since it runs on every frame.
fn draw(frame: &mut Frame, app: &mut App) {
    let rows = app
        .listeners
        .iter()
        .map(|listener| Row::new(listener.cells()));

    let widths = [
        Constraint::Length(6),
        Constraint::Length(16),
        Constraint::Length(11),
        Constraint::Length(15),
        Constraint::Fill(1),
    ];

    let table = Table::new(rows, widths)
        .header(
            Row::new(["PORT", "ADDRESS", "PID", "PROCESS", "PROJECT"])
                .style(Style::new().add_modifier(Modifier::BOLD)),
        )
        .row_highlight_style(Style::new().add_modifier(Modifier::REVERSED))
        .block(Block::bordered().title("portdash"));

    let [body, footer] =
        Layout::vertical([Constraint::Fill(1), Constraint::Length(1)]).areas(frame.area());

    if app.listeners.is_empty() {
        let [_, middle, _] = Layout::vertical([
            Constraint::Fill(1),
            Constraint::Length(1),
            Constraint::Fill(1),
        ])
        .areas(body);
        frame.render_widget(Paragraph::new("nothing is listening").centered(), middle);
    } else {
        frame.render_stateful_widget(table, body, &mut app.table);
    }

    frame.render_widget(Paragraph::new("↑↓ jk move  g G first/last  q quit"), footer);
}

/// Whether a key quits the dashboard: `q`, `Esc` or `Ctrl+C`. Raw mode turns off the
/// usual `Ctrl+C` interrupt, so the app has to handle it itself.
fn wants_quit(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Char('q') | KeyCode::Esc)
        || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
}

#[cfg(test)]
mod tests {
    use super::*;
    use ratatui::{Terminal, backend::TestBackend};

    /// Draws the app on a fake terminal and returns the screen as text.
    fn render(app: &mut App, width: u16, height: u16) -> String {
        let mut terminal = Terminal::new(TestBackend::new(width, height)).unwrap();
        terminal.draw(|frame| draw(frame, app)).unwrap();
        format!("{:?}", terminal.backend().buffer())
    }

    #[test]
    fn shows_port_and_project() {
        let mut app = App {
            listeners: vec![Listener {
                address: "127.0.0.1".parse().unwrap(),
                port: 8765,
                owners: Vec::new(),
                project: Some("demo-app".to_string()),
            }],
            table: TableState::default(),
            should_quit: false,
        };

        let screen = render(&mut app, 80, 10);

        assert!(screen.contains("8765"));
        assert!(screen.contains("demo-app"));
    }

    #[test]
    fn shows_a_message_when_nothing_listens() {
        let mut app = App {
            listeners: Vec::new(),
            table: TableState::default(),
            should_quit: false,
        };

        let screen = render(&mut app, 80, 10);

        assert!(screen.contains("nothing is listening"));
    }

    #[test]
    fn tiny_terminal_does_not_panic() {
        let mut app = App {
            listeners: vec![Listener {
                address: "::1".parse().unwrap(),
                port: 3000,
                owners: Vec::new(),
                project: None,
            }],
            table: TableState::default(),
            should_quit: false,
        };

        // Passes as long as drawing does not panic on a screen too small for the layout.
        render(&mut app, 10, 3);
    }

    /// An app with `count` fake listeners on ports 3000, 3001, and so on, with the first row selected.
    fn app_with(count: u16) -> App {
        let mut app = App {
            listeners: (0..count)
                .map(|offset| Listener {
                    address: "127.0.0.1".parse().unwrap(),
                    port: 3000 + offset,
                    owners: Vec::new(),
                    project: None,
                })
                .collect(),
            table: TableState::default(),
            should_quit: false,
        };
        app.select_home();
        app
    }

    /// Sends one key press to the app, the way the main loop does.
    fn press(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    #[test]
    fn starts_on_the_first_row() {
        assert_eq!(app_with(3).table.selected(), Some(0));
    }

    #[test]
    fn down_selects_the_next_row() {
        let mut app = app_with(3);

        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.table.selected(), Some(1));

        press(&mut app, KeyCode::Down);
        assert_eq!(app.table.selected(), Some(2));
    }

    #[test]
    fn up_selects_the_previous_row() {
        let mut app = app_with(3);
        press(&mut app, KeyCode::Char('G'));

        press(&mut app, KeyCode::Char('k'));
        assert_eq!(app.table.selected(), Some(1));

        press(&mut app, KeyCode::Up);
        assert_eq!(app.table.selected(), Some(0));
    }

    #[test]
    fn wraps_around_at_both_ends() {
        let mut app = app_with(3);

        press(&mut app, KeyCode::Char('k'));
        assert_eq!(app.table.selected(), Some(2));

        press(&mut app, KeyCode::Char('j'));
        assert_eq!(app.table.selected(), Some(0));
    }

    #[test]
    fn jumps_to_the_last_and_first_row() {
        let mut app = app_with(5);
        press(&mut app, KeyCode::Char('j'));

        press(&mut app, KeyCode::Char('G'));
        assert_eq!(app.table.selected(), Some(4));

        press(&mut app, KeyCode::Char('g'));
        assert_eq!(app.table.selected(), Some(0));

        press(&mut app, KeyCode::End);
        assert_eq!(app.table.selected(), Some(4));

        press(&mut app, KeyCode::Home);
        assert_eq!(app.table.selected(), Some(0));
    }

    #[test]
    fn movement_on_an_empty_list_selects_nothing() {
        let mut app = app_with(0);
        assert_eq!(app.table.selected(), None);

        for code in [
            KeyCode::Char('j'),
            KeyCode::Char('k'),
            KeyCode::Char('g'),
            KeyCode::Char('G'),
            KeyCode::Down,
            KeyCode::Up,
            KeyCode::Home,
            KeyCode::End,
        ] {
            press(&mut app, code);
            assert_eq!(app.table.selected(), None, "after {code:?}");
        }
    }

    #[test]
    fn quit_keys_set_should_quit() {
        for key in [
            KeyEvent::new(KeyCode::Char('q'), KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Esc, KeyModifiers::NONE),
            KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL),
        ] {
            let mut app = app_with(3);
            app.on_key(key);
            assert!(app.should_quit, "{key:?} should quit");
        }
    }

    #[test]
    fn plain_c_does_not_quit() {
        let mut app = app_with(3);
        press(&mut app, KeyCode::Char('c'));
        assert!(!app.should_quit);
    }
}
