use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use ratatui::widgets::Paragraph;
use std::io::{self, IsTerminal};

pub fn run() -> io::Result<()> {
    if !io::stdout().is_terminal() {
        return Err(io::Error::other(
            "the dashboard needs a terminal. To print the list, use `portdash list`",
        ));
    }

    let mut terminal = ratatui::init();

    let result = loop {
        let drawn = terminal.draw(|frame| {
            frame.render_widget(Paragraph::new("Portdash. Press q to exit."), frame.area());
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

fn wants_quit(key: KeyEvent) -> bool {
    matches!(key.code, KeyCode::Char('q') | KeyCode::Esc)
        || (key.code == KeyCode::Char('c') && key.modifiers.contains(KeyModifiers::CONTROL))
}
