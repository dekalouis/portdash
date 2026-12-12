//! The full-screen dashboard, opened by `portdash` with no command.

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::{
    Frame,
    layout::{Constraint, Layout},
    style::{Modifier, Style},
    widgets::{Block, Paragraph, Row, Table},
};
use std::io::{self, IsTerminal};

use crate::scan::{self, Listener};

/// Everything the dashboard shows. `draw` only reads it, so tests can fill it with fake data.
struct App {
    /// Scanned once at startup.
    listeners: Vec<Listener>,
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
    };

    let mut terminal = ratatui::init();

    let result = loop {
        let drawn = terminal.draw(|frame| {
            draw(frame, &mut app);
        });
        if let Err(err) = drawn {
            break Err(err);
        }

        match event::read() {
            Ok(Event::Key(key)) if key.kind == KeyEventKind::Press && wants_quit(key) => {
                break Ok(());
            }
            Ok(_) => {}
            Err(err) => break Err(err),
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
        frame.render_widget(table, body);
    }

    frame.render_widget(Paragraph::new("Press q to exit."), footer);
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
        };

        let screen = render(&mut app, 80, 10);

        assert!(screen.contains("8765"));
        assert!(screen.contains("demo-app"));
    }

    #[test]
    fn shows_a_message_when_nothing_listens() {
        let mut app = App {
            listeners: Vec::new(),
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
        };

        // Passes as long as drawing does not panic on a screen too small for the layout.
        render(&mut app, 10, 3);
    }
}
