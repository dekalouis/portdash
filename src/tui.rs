//! The full-screen dashboard, opened by `portdash` with no command.

use crossterm::event::{self, Event, KeyCode, KeyEvent, KeyEventKind, KeyModifiers};
use nix::unistd::getuid;
use ratatui::{
    Frame,
    layout::{Constraint, Flex, Layout, Rect},
    style::{Modifier, Style},
    widgets::{Block, Clear, Paragraph, Row, Table, TableState, Wrap},
};
use std::{
    cmp::Reverse,
    env,
    io::{self, IsTerminal},
    sync::mpsc::{self, RecvTimeoutError},
    thread,
    time::{Duration, Instant},
};

use crate::{
    kill::stop,
    scan::{self, Listener, Owner},
};

/// A message sent to the main loop from a helper thread.
enum AppEvent {
    /// A key was pressed.
    Key(KeyEvent),
    /// The window changed size. It carries no data, since it only wakes the loop to redraw.
    Resize,
    /// A background scan finished. An error keeps the old list on screen.
    Scanned(io::Result<Vec<Listener>>),
    /// A stop finished, on this port. The error says why it failed
    Stopped(u16, Result<(), String>),
}

enum Mode {
    /// The normal view
    Browse,
    /// A popup asks whether to stop this listener.
    ConfirmKill(Listener),
    /// Keys are typed into the filter.
    Filter,
}

/// The order of the rows. Rows without the sorted value come last.
#[derive(Clone, Copy)]
enum SortKey {
    Port,
    Process,
    Project,
    /// The most recently started process first.
    Newest,
}

impl SortKey {
    /// The key after this one, going back to the first at the end.
    fn next(self) -> SortKey {
        match self {
            SortKey::Port => SortKey::Process,
            SortKey::Process => SortKey::Project,
            SortKey::Project => SortKey::Newest,
            SortKey::Newest => SortKey::Port,
        }
    }

    fn label(self) -> &'static str {
        match self {
            SortKey::Port => "port",
            SortKey::Process => "process",
            SortKey::Project => "project",
            SortKey::Newest => "newest",
        }
    }
}

/// Everything the dashboard shows. Tests can fill it with fake data. `draw` only changes the
/// scroll offset and `details_fit`.
struct App {
    /// The last good scan, replaced every 2 seconds.
    listeners: Vec<Listener>,
    /// The selected row and scroll offset. `None` selected only when the list is empty.
    table: TableState,
    /// Set by `on_key`. The main loop checks it after every key and exits.
    should_quit: bool,
    /// Why the last background scan failed, or None if it worked. Shown in footer.
    scan_error: Option<String>,
    ///Set by on_key. The main loop passes it on to the scan thread and clears it.
    refresh_requested: bool,
    mode: Mode,
    ///Set when the user confirms. The main loop takes it and stops the listener on a thread.
    stop_requested: Option<Listener>,
    /// Progress or result of the last stop. Shown in the footer in place of the key help. Hidden
    /// after the given time.
    status: Option<(String, Instant)>,
    /// The port being stopped right now. Only one stop runs at a time, since a second SIGTERM can
    /// make a server skip its clean shutdown.
    stopping: Option<u16>,
    /// Text typed after `/`. Only matching rows are shown. Empty string shows everything.
    filter: String,
    sort: SortKey,
    /// Hides sockets of other users, which are mostly system services.
    mine_only: bool,
    /// The user whose sockets count as "mine".
    my_uid: u32,
    /// Whether the details panel is on. A short window hides it anyway.
    show_details: bool,
    /// Whether the window was tall enough for the details panel at the last draw.
    details_fit: bool,
}

impl App {
    /// The state at startup: the first row selected, only `my_uid`'s sockets, sorted by port.
    fn new(listeners: Vec<Listener>, my_uid: u32) -> App {
        let mut app = App {
            listeners,
            table: TableState::default(),
            should_quit: false,
            scan_error: None,
            refresh_requested: false,
            mode: Mode::Browse,
            stop_requested: None,
            status: None,
            stopping: None,
            filter: String::new(),
            sort: SortKey::Port,
            mine_only: true,
            my_uid,
            show_details: true,
            details_fit: true,
        };
        app.select_home();
        app
    }

    /// Changes state in response to a key: quit, or move the selection. Draws nothing, so
    /// tests can call it directly.
    fn on_key(&mut self, key: KeyEvent) {
        if let Mode::ConfirmKill(listener) = &self.mode {
            match key.code {
                KeyCode::Char('y') => {
                    self.status = Some((
                        format!("stopping port {}...", listener.port),
                        Instant::now() + Duration::from_secs(10),
                    ));
                    self.stopping = Some(listener.port);
                    self.stop_requested = Some(listener.clone());
                    self.mode = Mode::Browse;
                }
                KeyCode::Char('n') | KeyCode::Esc => self.mode = Mode::Browse,
                _ => {}
            }
            return;
        }

        // Before `wants_quit`, so `q` can be typed.
        if let Mode::Filter = self.mode {
            self.on_filter_key(key);
            return;
        }

        if wants_quit(key) {
            self.should_quit = true;
            return;
        }

        match key.code {
            KeyCode::Down | KeyCode::Char('j') => self.select_next(),
            KeyCode::Up | KeyCode::Char('k') => self.select_prev(),
            KeyCode::Home | KeyCode::Char('g') => self.select_home(),
            KeyCode::End | KeyCode::Char('G') => self.select_end(),
            KeyCode::Char('R') | KeyCode::Char('r') => self.refresh_requested = true,
            KeyCode::Char('x') => self.ask_to_kill(),
            KeyCode::Char('/') => self.mode = Mode::Filter,
            KeyCode::Char('i') => self.toggle_details(),
            KeyCode::Char('s') => self.keep_selection(|app| app.sort = app.sort.next()),
            KeyCode::Char('m') => self.keep_selection(|app| app.mine_only = !app.mine_only),
            _ => {}
        }
    }

    /// Shows or hides the details panel. In a window too short for it, says so and changes nothing.
    fn toggle_details(&mut self) {
        if self.details_fit {
            self.show_details = !self.show_details;
        } else {
            self.status = Some((
                format!("window too short for details (needs {DETAILS_MIN_WINDOW} lines)"),
                Instant::now() + Duration::from_secs(4),
            ));
        }
    }

    /// Edits the filter while it is being typed. The rows narrow on every key.
    fn on_filter_key(&mut self, key: KeyEvent) {
        let ctrl = key.modifiers.contains(KeyModifiers::CONTROL);
        match key.code {
            KeyCode::Char('c') if ctrl => self.should_quit = true,
            KeyCode::Char(letter) if !ctrl => self.keep_selection(|app| app.filter.push(letter)),
            KeyCode::Backspace => self.keep_selection(|app| {
                app.filter.pop();
            }),
            KeyCode::Enter => self.mode = Mode::Browse,
            KeyCode::Esc => {
                self.keep_selection(|app| app.filter.clear());
                self.mode = Mode::Browse;
            }
            _ => {}
        }
    }

    /// Selects the next row, wrapping from the last row to the first.
    fn select_next(&mut self) {
        let len = self.visible().len();
        if len == 0 {
            self.table.select(None);
            return;
        }
        let next = self.table.selected().map_or(0, |index| (index + 1) % len);
        self.table.select(Some(next));
    }

    /// Selects the previous row, wrapping from the first row to the last. Adds `len - 1`
    /// instead of subtracting 1, so row 0 never underflows.
    fn select_prev(&mut self) {
        let len = self.visible().len();
        if len == 0 {
            self.table.select(None);
            return;
        }
        let prev = self
            .table
            .selected()
            .map_or(len - 1, |index| (index + len - 1) % len);
        self.table.select(Some(prev));
    }

    /// Selects the first row. Also called once at startup.
    fn select_home(&mut self) {
        let len = self.visible().len();
        if len == 0 {
            self.table.select(None);
            return;
        }
        self.table.select(Some(0));
    }

    /// Selects the last row.
    fn select_end(&mut self) {
        let len = self.visible().len();
        if len == 0 {
            self.table.select(None);
            return;
        }
        self.table.select(Some(len - 1));
    }

    /// The rows on screen: listeners that pass the "mine only" switch and whose port, process or
    /// project contains the filter, in the current sort order.
    fn visible(&self) -> Vec<&Listener> {
        let query = self.filter.to_lowercase();
        let mut rows: Vec<&Listener> = self
            .listeners
            .iter()
            .filter(|listener| !self.mine_only || listener.uid == self.my_uid)
            .filter(|listener| {
                let [port, _, _, process, project] = listener.cells();
                port.contains(&query)
                    || process.to_lowercase().contains(&query)
                    || project.to_lowercase().contains(&query)
            })
            .collect();

        // Equal rows fall back to port and address, so they never swap places between scans.
        // `is_none` comes first in the key because `false` sorts before `true`.
        match self.sort {
            SortKey::Port => rows.sort_by_key(|row| (row.port, row.address)),
            SortKey::Process => rows.sort_by_cached_key(|row| {
                let name = row.owners.first().map(|owner| owner.name.to_lowercase());
                (name.is_none(), name, row.port, row.address)
            }),
            SortKey::Project => rows.sort_by_cached_key(|row| {
                let project = row.project.as_ref().map(|name| name.to_lowercase());
                (project.is_none(), project, row.port, row.address)
            }),
            SortKey::Newest => rows.sort_by_key(|row| {
                let start_time = row.owners.first().map(|owner| owner.start_time);
                (Reverse(start_time), row.port, row.address)
            }),
        }
        rows
    }

    /// The table title: how many rows are shown and why others are not.
    fn title(&self) -> String {
        let mut title = format!(
            "portdash: {} of {} shown, sort: {}",
            self.visible().len(),
            self.listeners.len(),
            self.sort.label()
        );
        if self.mine_only {
            title.push_str(", mine only");
        }
        if !self.filter.is_empty() {
            title.push_str(&format!(", filter: {}", self.filter));
        }
        title
    }

    /// The highlighted listener. Always use this, since the row number counts visible rows and not
    /// `listeners`.
    fn selected_listener(&self) -> Option<&Listener> {
        let index = self.table.selected()?;
        self.visible().get(index).copied()
    }

    /// Opens up the popup for the selected listener or shows a message if its owner is unknown
    /// or another stop is still running.
    fn ask_to_kill(&mut self) {
        if let Some(port) = self.stopping {
            self.status = Some((
                format!("already stopping port {port}, please wait"),
                Instant::now() + Duration::from_secs(10),
            ));
            return;
        }
        if let Some(listener) = self.selected_listener().cloned() {
            if listener.owners.is_empty() {
                self.status = Some((
                    format!("port {}: owner unknown (try sudo)", listener.port),
                    Instant::now() + Duration::from_secs(4),
                ));
            } else {
                self.mode = Mode::ConfirmKill(listener);
            }
        }
    }

    /// Shows the result of a stop, asks for a rescan and allows the next stop.
    fn stop_finished(&mut self, port: u16, result: Result<(), String>) {
        self.stopping = None;
        self.refresh_requested = true;
        let message = match result {
            Ok(()) => format!("port {port} is free"),
            Err(message) => format!("could not stop everything on port {port}: {message}"),
        };
        self.status = Some((message, Instant::now() + Duration::from_secs(4)));
    }

    /// Replaces the list after a scan.
    fn set_listeners(&mut self, listeners: Vec<Listener>) {
        self.keep_selection(|app| app.listeners = listeners);
    }

    /// Runs `change`, which may move or hide rows, and keeps the highlight on the same listener,
    /// found by its address and port. If it is no longer visible, keeps the same row number.
    fn keep_selection(&mut self, change: impl FnOnce(&mut App)) {
        let old_index = self.table.selected();
        let selected = self
            .selected_listener()
            .map(|listener| (listener.address, listener.port));

        change(self);

        let new_index = selected.and_then(|(address, port)| {
            self.visible()
                .iter()
                .position(|listener| (listener.address, listener.port) == (address, port))
        });

        let fallback = self
            .visible()
            .len()
            .checked_sub(1)
            .map(|last| old_index.unwrap_or(0).min(last));

        self.table.select(new_index.or(fallback));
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

    let mut app = App::new(scan::scan()?, my_uid());

    let mut terminal = ratatui::init();

    let (tx, rx) = mpsc::channel();
    spawn_input_thread(tx.clone());
    let (refresh_tx, refresh_rx) = mpsc::channel();
    spawn_scan_thread(tx.clone(), refresh_rx);

    let result = loop {
        let drawn = terminal.draw(|frame| {
            draw(frame, &mut app);
        });
        if let Err(err) = drawn {
            break Err(err);
        }

        match rx.recv() {
            Ok(AppEvent::Scanned(Ok(listeners))) => {
                app.set_listeners(listeners);
                app.scan_error = None;
            }
            Ok(AppEvent::Scanned(Err(err))) => {
                app.scan_error = Some(err.to_string());
            }
            Ok(AppEvent::Key(key)) => app.on_key(key),
            Ok(AppEvent::Resize) => {}
            Ok(AppEvent::Stopped(port, result)) => app.stop_finished(port, result),
            Err(_) => break Ok(()),
        }
        if app.should_quit {
            break Ok(());
        }
        if app.refresh_requested {
            app.refresh_requested = false;
            let _ = refresh_tx.send(());
        }
        if let Some(listener) = app.stop_requested.take() {
            spawn_stop_thread(tx.clone(), listener);
        }
    };

    ratatui::restore();
    result
}

/// The user ID of the person running portdash. Under `sudo` that is the user who typed the
/// command and not root, so their own servers still count as theirs.
fn my_uid() -> u32 {
    env::var("SUDO_UID")
        .ok()
        .and_then(|uid| uid.parse().ok())
        .unwrap_or_else(|| getuid().as_raw())
}

/// Waits for keyboard and resize events on its own thread and forwards them to the main loop.
fn spawn_input_thread(tx: mpsc::Sender<AppEvent>) {
    thread::spawn(move || {
        loop {
            let app_event = match event::read() {
                Ok(Event::Key(key)) if key.kind == KeyEventKind::Press => AppEvent::Key(key),
                Ok(Event::Resize(_, _)) => AppEvent::Resize,
                Ok(_) => continue,
                Err(_) => break,
            };
            // The main loop is gone, so the app is exiting. Stop quietly.
            if tx.send(app_event).is_err() {
                break;
            }
        }
    });
}

/// Rescans on its own thread and sends each result to the main loop. Scans every 2 seconds or right
/// away when a message arrives on refresh_rx.
fn spawn_scan_thread(tx: mpsc::Sender<AppEvent>, refresh_rx: mpsc::Receiver<()>) {
    thread::spawn(move || {
        while let Ok(()) | Err(RecvTimeoutError::Timeout) =
            refresh_rx.recv_timeout(Duration::from_secs(2))
        {
            if tx.send(AppEvent::Scanned(scan::scan())).is_err() {
                break;
            }
        }
    });
}

/// Stops `listener` on its own thread, since it can take 6 seconds, and sends back the result.
fn spawn_stop_thread(tx: mpsc::Sender<AppEvent>, listener: Listener) {
    thread::spawn(move || {
        let owners: Vec<&Owner> = listener.owners.iter().collect();
        let result = stop(&owners, false);
        let _ = tx.send(AppEvent::Stopped(listener.port, result));
    });
}

/// Draws one frame from `app`: a table of listeners, or a centered message when nothing
/// listens, plus a one-line footer. Makes no system calls, since it runs on every frame.
fn draw(frame: &mut Frame, app: &mut App) {
    let rows = app
        .visible()
        .into_iter()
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
        .block(Block::bordered().title(app.title()));

    // In a short window the table needs the room more than the details do.
    app.details_fit = frame.area().height >= DETAILS_MIN_WINDOW;
    let details_height = if app.show_details && app.details_fit {
        DETAILS_HEIGHT
    } else {
        0
    };
    let [body, details, footer] = Layout::vertical([
        Constraint::Fill(1),
        Constraint::Length(details_height),
        Constraint::Length(1),
    ])
    .areas(frame.area());

    let empty_message = if app.listeners.is_empty() {
        Some("nothing is listening".to_string())
    } else if app.visible().is_empty() {
        let hidden = app.listeners.len();
        Some(match (app.filter.is_empty(), app.mine_only) {
            (true, _) => format!("none of the {hidden} rows are yours (m shows all users)"),
            (false, true) => format!("no match, {hidden} rows hidden (m shows all users)"),
            (false, false) => format!("no match, {hidden} rows hidden"),
        })
    } else {
        None
    };

    frame.render_stateful_widget(table, body, &mut app.table);
    if let Some(message) = empty_message {
        frame.render_widget(
            Paragraph::new(message).centered(),
            centered(body, body.width.saturating_sub(2), 1),
        );
    }

    let text = app
        .selected_listener()
        .map_or_else(|| "no server selected".to_string(), details_text);
    frame.render_widget(
        Paragraph::new(text)
            .wrap(Wrap { trim: false })
            .block(Block::bordered().title("details")),
        details,
    );

    let footer_text = if let Mode::Filter = app.mode {
        format!("/{}  Enter keep  Esc clear", app.filter)
    } else {
        match (&app.status, &app.scan_error) {
            (Some((message, until)), _) if Instant::now() < *until => message.clone(),
            (_, Some(error)) => format!("scan failed: {error}  q quit"),
            (_, None) => {
                "↑↓ move  / filter  s sort  m mine only  i details  r refresh  x stop  q quit"
                    .to_string()
            }
        }
    };
    frame.render_widget(Paragraph::new(footer_text), footer);

    if let Mode::ConfirmKill(listener) = &app.mode {
        let [port, address, pid, process, project] = listener.cells();
        let text = format!(
            "port     {port} ({address})\nprocess  {process} (PID {pid})\nproject  {project}\n\ny: stop    n: cancel"
        );
        let area = centered(frame.area(), 50, 7);
        frame.render_widget(Clear, area);
        frame.render_widget(
            Paragraph::new(text).block(Block::bordered().title("Stop this?")),
            area,
        );
    }
}

/// Height of the details panel: 7 facts, 2 spare lines for a long command and 2 borders.
const DETAILS_HEIGHT: u16 = 11;

/// Shortest window that shows the details panel. Leaves one table row and the footer.
const DETAILS_MIN_WINDOW: u16 = 16;

/// The text of the details panel for one listener. The command comes last because it can be long
/// enough to run past the bottom of the panel.
fn details_text(listener: &Listener) -> String {
    let user = match &listener.user {
        Some(name) => format!("{name} (uid {})", listener.uid),
        None => format!("uid {}", listener.uid),
    };
    let Some(owner) = listener.owners.first() else {
        return format!(
            "port     {} on {}\nuser     {user}\n\nThe process is hidden, usually because it belongs to another user. Run portdash with sudo to see the rest.",
            listener.port, listener.address
        );
    };

    let unknown = || "-".to_string();
    let parent = match &owner.parent_name {
        Some(name) => format!("{name} (PID {})", owner.parent_pid),
        None => unknown(),
    };
    let project = match (&listener.project, &listener.project_root) {
        (Some(name), Some(root)) => format!("{name} in {}", root.display()),
        _ => unknown(),
    };
    let folder = owner
        .cwd
        .as_ref()
        .map_or_else(unknown, |path| path.display().to_string());
    let uptime = owner.uptime.map_or_else(unknown, format_uptime);
    let memory = owner.memory.map_or_else(unknown, format_memory);

    let lines = [
        format!(
            "process  {} (PID {})",
            owner.name,
            format_pids(&listener.owners)
        ),
        format!("user     {user}"),
        format!("parent   {parent}"),
        format!("project  {project}"),
        format!("folder   {folder}"),
        format!("uptime   {uptime}, memory {memory}"),
        format!("command  {}", owner.command),
    ];
    // Names, folders and arguments can contain line breaks, which would break the layout.
    lines.map(|line| line.replace(['\n', '\r'], " ")).join("\n")
}

/// Lists the PIDs of all owners, like `10, 11, 12`, cut after 8 so many workers stay on one line.
fn format_pids(owners: &[Owner]) -> String {
    const MAX: usize = 8;
    let mut text = owners
        .iter()
        .take(MAX)
        .map(|owner| owner.pid.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    if owners.len() > MAX {
        text.push_str(&format!(" and {} more", owners.len() - MAX));
    }
    text
}

/// Formats KiB as `512 KB` or `47 MB`.
fn format_memory(kib: u64) -> String {
    match kib {
        0..1024 => format!("{kib} KB"),
        _ => format!("{} MB", kib / 1024),
    }
}

/// Formats seconds with at most two units like 59s, 12m, 2h 14m or 3d 4h.
fn format_uptime(seconds: u64) -> String {
    let minutes = seconds / 60;
    let hours = minutes / 60;
    let days = hours / 24;
    match seconds {
        0..60 => format!("{seconds}s"),
        60..3600 => format!("{minutes}m"),
        3600..86400 => format!("{hours}h {}m", minutes % 60),
        _ => format!("{days}d {}h", hours % 24),
    }
}

/// A `width` by `height` box in the middle of `area`, smaller if `area` is too small.
fn centered(area: Rect, width: u16, height: u16) -> Rect {
    let [row] = Layout::vertical([Constraint::Length(height)])
        .flex(Flex::Center)
        .areas(area);
    let [cell] = Layout::horizontal([Constraint::Length(width)])
        .flex(Flex::Center)
        .areas(row);
    cell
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
        let mut app = App::new(
            vec![Listener {
                address: "127.0.0.1".parse().unwrap(),
                port: 8765,
                uid: 1000,
                user: None,
                owners: Vec::new(),
                project: Some("demo-app".to_string()),
                project_root: None,
            }],
            1000,
        );

        let screen = render(&mut app, 80, 10);

        assert!(screen.contains("8765"));
        assert!(screen.contains("demo-app"));
    }

    #[test]
    fn shows_a_message_when_nothing_listens() {
        let mut app = App::new(Vec::new(), 1000);

        let screen = render(&mut app, 80, 10);

        assert!(screen.contains("nothing is listening"));
    }

    #[test]
    fn tiny_terminal_does_not_panic() {
        let mut app = App::new(
            vec![Listener {
                address: "::1".parse().unwrap(),
                port: 3000,
                uid: 1000,
                user: None,
                owners: Vec::new(),
                project: None,
                project_root: None,
            }],
            1000,
        );

        // Passes as long as drawing does not panic on a screen too small for the layout.
        render(&mut app, 10, 3);
    }

    /// A fake listener with no owners and no project.
    fn listener(address: &str, port: u16) -> Listener {
        Listener {
            address: address.parse().unwrap(),
            port,
            uid: 1000,
            user: None,
            owners: Vec::new(),
            project: None,
            project_root: None,
        }
    }

    /// An app with `count` fake listeners on ports 3000, 3001, and so on, with the first row selected.
    fn app_with(count: u16) -> App {
        let listeners = (0..count)
            .map(|offset| listener("127.0.0.1", 3000 + offset))
            .collect();
        App::new(listeners, 1000)
    }

    /// Sends one key press to the app, the way the main loop does.
    fn press(app: &mut App, code: KeyCode) {
        app.on_key(KeyEvent::new(code, KeyModifiers::NONE));
    }

    /// Like `app_with`, but every listener has an owner, so `x` opens the popup.
    fn app_with_owners(count: u16) -> App {
        let mut app = app_with(count);
        for listener in &mut app.listeners {
            listener.owners.push(Owner {
                pid: 4242,
                name: "node".to_string(),
                command: "node server.js".to_string(),
                cwd: None,
                parent_pid: 1,
                parent_name: Some("nodemon".to_string()),
                start_time: 100,
                memory: Some(48212),
                uptime: Some(8040),
            });
        }
        app
    }

    /// The port the popup asks about, or `None` when no popup is open.
    fn popup_port(app: &App) -> Option<u16> {
        match &app.mode {
            Mode::ConfirmKill(target) => Some(target.port),
            Mode::Browse | Mode::Filter => None,
        }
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

    #[test]
    fn selection_follows_a_listener_whose_row_moved() {
        // Selected: 127.0.0.1:3001 on row 1.
        let mut app = app_with(3);
        press(&mut app, KeyCode::Char('j'));

        // A new server sorts in above it, so 3001 moves to row 2.
        app.set_listeners(vec![
            listener("127.0.0.1", 2000),
            listener("127.0.0.1", 3000),
            listener("127.0.0.1", 3001),
            listener("127.0.0.1", 3002),
        ]);

        assert_eq!(app.table.selected(), Some(2));
    }

    #[test]
    fn selection_tells_apart_two_addresses_on_one_port() {
        let mut app = App::new(
            vec![listener("127.0.0.1", 5432), listener("::1", 5432)],
            1000,
        );
        app.table.select(Some(1));

        // Matching on the address alone would pick row 0, and on the port alone row 1.
        app.set_listeners(vec![
            listener("::1", 80),
            listener("127.0.0.1", 5432),
            listener("::1", 5432),
        ]);

        assert_eq!(app.table.selected(), Some(2));
    }

    #[test]
    fn selection_stays_on_the_row_number_when_its_listener_is_gone() {
        // Selected: 3001 on row 1, which then stops.
        let mut app = app_with(3);
        press(&mut app, KeyCode::Char('j'));

        app.set_listeners(vec![
            listener("127.0.0.1", 3000),
            listener("127.0.0.1", 3002),
        ]);

        assert_eq!(app.table.selected(), Some(1));
    }

    #[test]
    fn selection_moves_up_when_the_list_shrinks_below_it() {
        // Selected: the last row, 3004.
        let mut app = app_with(5);
        press(&mut app, KeyCode::Char('G'));

        app.set_listeners(vec![
            listener("127.0.0.1", 3000),
            listener("127.0.0.1", 3001),
        ]);

        assert_eq!(app.table.selected(), Some(1));
    }

    #[test]
    fn selection_is_none_when_the_list_becomes_empty() {
        let mut app = app_with(3);

        app.set_listeners(Vec::new());

        assert_eq!(app.table.selected(), None);
    }

    #[test]
    fn first_row_is_selected_when_an_empty_list_fills() {
        let mut app = app_with(0);

        app.set_listeners(vec![listener("127.0.0.1", 3000)]);

        assert_eq!(app.table.selected(), Some(0));
    }

    #[test]
    fn x_asks_about_the_selected_listener() {
        let mut app = app_with_owners(3);
        press(&mut app, KeyCode::Down);

        press(&mut app, KeyCode::Char('x'));

        assert_eq!(popup_port(&app), Some(3001));
        assert!(app.stop_requested.is_none());
    }

    #[test]
    fn x_shows_a_message_when_the_owner_is_unknown() {
        let mut app = app_with(1);

        press(&mut app, KeyCode::Char('x'));

        assert_eq!(popup_port(&app), None);
        assert!(render(&mut app, 80, 10).contains("port 3000: owner unknown"));
    }

    #[test]
    fn esc_closes_the_popup_and_stops_nothing() {
        let mut app = app_with_owners(3);
        press(&mut app, KeyCode::Char('x'));

        press(&mut app, KeyCode::Esc);

        assert_eq!(popup_port(&app), None);
        assert!(app.stop_requested.is_none());
        // Outside the popup, Esc quits.
        assert!(!app.should_quit);
    }

    #[test]
    fn y_requests_a_stop_and_closes_the_popup() {
        let mut app = app_with_owners(3);
        press(&mut app, KeyCode::Down);
        press(&mut app, KeyCode::Char('x'));

        press(&mut app, KeyCode::Char('y'));

        assert_eq!(popup_port(&app), None);
        let requested = app.stop_requested.as_ref().map(|listener| listener.port);
        assert_eq!(requested, Some(3001));
    }

    #[test]
    fn x_waits_until_the_running_stop_finishes() {
        let mut app = app_with_owners(3);
        press(&mut app, KeyCode::Char('x'));
        press(&mut app, KeyCode::Char('y'));

        press(&mut app, KeyCode::Char('x'));
        assert_eq!(popup_port(&app), None);
        assert!(render(&mut app, 80, 10).contains("already stopping port 3000"));

        app.stop_finished(3000, Ok(()));
        press(&mut app, KeyCode::Char('x'));
        assert_eq!(popup_port(&app), Some(3000));
    }

    #[test]
    fn failed_stop_shows_the_reason_and_rescans() {
        let mut app = app_with_owners(1);

        app.stop_finished(3000, Err("no permission".to_string()));

        assert!(app.refresh_requested);
        let screen = render(&mut app, 80, 10);
        assert!(screen.contains("could not stop everything on port 3000: no permission"));
    }

    #[test]
    fn x_asks_about_the_visible_row_when_a_filter_is_active() {
        let mut app = app_with_owners(5);
        app.filter = "3003".to_string();
        app.select_home();

        press(&mut app, KeyCode::Char('x'));

        assert_eq!(popup_port(&app), Some(3003));
    }

    #[test]
    fn moving_stays_on_the_visible_rows() {
        // Visible: 3010 and 3011.
        let mut app = app_with(12);
        app.filter = "301".to_string();
        app.select_home();

        press(&mut app, KeyCode::Up);
        assert_eq!(app.table.selected(), Some(1));

        press(&mut app, KeyCode::Down);
        assert_eq!(app.table.selected(), Some(0));

        press(&mut app, KeyCode::Char('G'));
        assert_eq!(app.table.selected(), Some(1));
    }

    #[test]
    fn selection_follows_the_listener_after_a_refresh_with_a_filter() {
        // Visible: 5432 on both addresses. Selected: the second one.
        let mut app = app_with(3);
        app.listeners.push(listener("127.0.0.1", 5432));
        app.listeners.push(listener("::1", 5432));
        app.filter = "5432".to_string();
        app.table.select(Some(1));

        app.set_listeners(vec![listener("127.0.0.1", 3000), listener("::1", 5432)]);

        let selected = app.selected_listener().map(|listener| listener.address);
        assert_eq!(selected, Some("::1".parse().unwrap()));
        assert_eq!(app.table.selected(), Some(0));
    }

    #[test]
    fn arrows_do_not_move_the_selection_while_the_popup_is_open() {
        let mut app = app_with_owners(3);
        press(&mut app, KeyCode::Char('x'));

        press(&mut app, KeyCode::Down);

        assert_eq!(app.table.selected(), Some(0));
        assert_eq!(popup_port(&app), Some(3000));
    }

    #[test]
    fn popup_keeps_its_target_after_a_refresh() {
        let mut app = app_with_owners(3);
        press(&mut app, KeyCode::Char('x'));

        // The target is gone and another listener took its row.
        app.set_listeners(vec![listener("127.0.0.1", 9000)]);

        assert_eq!(popup_port(&app), Some(3000));
    }

    #[test]
    fn popup_does_not_panic_on_a_tiny_screen() {
        let mut app = app_with_owners(1);
        press(&mut app, KeyCode::Char('x'));

        render(&mut app, 10, 3);
    }

    /// Sends each letter of `text` as a key press.
    fn type_text(app: &mut App, text: &str) {
        for letter in text.chars() {
            press(app, KeyCode::Char(letter));
        }
    }

    #[test]
    fn typing_in_the_filter_narrows_the_rows_and_ignores_case() {
        let mut app = app_with(2);
        app.listeners[1].project = Some("Shop-Frontend".to_string());

        type_text(&mut app, "/sHoP");

        let ports: Vec<u16> = app.visible().iter().map(|row| row.port).collect();
        assert_eq!(ports, [3001]);
    }

    #[test]
    fn action_keys_are_plain_text_in_the_filter() {
        let mut app = app_with_owners(3);

        type_text(&mut app, "/qxjr");

        assert_eq!(app.filter, "qxjr");
        assert!(!app.should_quit);
        assert!(!app.refresh_requested);
        assert_eq!(popup_port(&app), None);
    }

    #[test]
    fn ctrl_c_quits_from_the_filter() {
        let mut app = app_with(1);
        type_text(&mut app, "/");

        app.on_key(KeyEvent::new(KeyCode::Char('c'), KeyModifiers::CONTROL));

        assert!(app.should_quit);
        assert_eq!(app.filter, "");
    }

    #[test]
    fn enter_keeps_the_filter_and_turns_keys_back_on() {
        let mut app = app_with_owners(3);
        type_text(&mut app, "/3001z");
        press(&mut app, KeyCode::Backspace);

        press(&mut app, KeyCode::Enter);
        press(&mut app, KeyCode::Char('x'));

        assert_eq!(app.filter, "3001");
        assert_eq!(popup_port(&app), Some(3001));
    }

    #[test]
    fn esc_clears_the_filter_and_keeps_the_selected_listener() {
        let mut app = app_with(3);
        type_text(&mut app, "/3002");
        assert_eq!(app.table.selected(), Some(0));

        press(&mut app, KeyCode::Esc);

        assert_eq!(app.filter, "");
        assert!(!app.should_quit);
        // 3002 is the third row again.
        assert_eq!(app.table.selected(), Some(2));
    }

    /// The ports on screen, from top to bottom.
    fn ports(app: &App) -> Vec<u16> {
        app.visible().iter().map(|row| row.port).collect()
    }

    /// Three owned listeners whose order differs for every sort key, plus 3003 with no owner.
    fn app_to_sort() -> App {
        let mut app = app_with_owners(3);
        for (index, name, project, start_time) in [
            (0, "python3", "blog", 100),
            (1, "Node", "shop", 300),
            (2, "caddy", "Api", 200),
        ] {
            app.listeners[index].owners[0].name = name.to_string();
            app.listeners[index].owners[0].start_time = start_time;
            app.listeners[index].project = Some(project.to_string());
        }
        app.listeners.push(listener("127.0.0.1", 3003));
        app
    }

    #[test]
    fn s_cycles_the_sort_and_puts_unknown_values_last() {
        let mut app = app_to_sort();
        assert_eq!(ports(&app), [3000, 3001, 3002, 3003]);

        press(&mut app, KeyCode::Char('s'));
        assert_eq!(ports(&app), [3002, 3001, 3000, 3003], "process");

        press(&mut app, KeyCode::Char('s'));
        assert_eq!(ports(&app), [3002, 3000, 3001, 3003], "project");

        press(&mut app, KeyCode::Char('s'));
        assert_eq!(ports(&app), [3001, 3002, 3000, 3003], "newest");

        press(&mut app, KeyCode::Char('s'));
        assert_eq!(ports(&app), [3000, 3001, 3002, 3003], "port again");
    }

    #[test]
    fn sorting_keeps_the_selected_listener() {
        let mut app = app_to_sort();

        press(&mut app, KeyCode::Char('s'));

        let selected = app.selected_listener().map(|row| row.port);
        assert_eq!(selected, Some(3000));
        assert_eq!(app.table.selected(), Some(2));
    }

    #[test]
    fn equal_rows_keep_the_same_order_in_every_scan() {
        // Every owner has the same name, project and start time.
        let mut app = app_with_owners(4);
        for _ in 0..4 {
            app.listeners.reverse();
            assert_eq!(ports(&app), [3000, 3001, 3002, 3003]);
            press(&mut app, KeyCode::Char('s'));
            assert_eq!(ports(&app), [3000, 3001, 3002, 3003]);
        }
    }

    #[test]
    fn m_shows_and_hides_other_users() {
        let mut app = app_with(3);
        app.listeners[1].uid = 0;
        assert_eq!(ports(&app), [3000, 3002]);

        press(&mut app, KeyCode::Char('m'));
        assert_eq!(ports(&app), [3000, 3001, 3002]);

        press(&mut app, KeyCode::Char('m'));
        assert_eq!(ports(&app), [3000, 3002]);
    }

    #[test]
    fn title_says_what_is_shown_and_why() {
        let mut app = app_with(3);
        type_text(&mut app, "/3001");

        let screen = render(&mut app, 80, 10);

        assert!(screen.contains("1 of 3 shown, sort: port, mine only, filter: 3001"));
    }

    #[test]
    fn empty_messages_say_what_hides_the_rows() {
        let mut app = app_with(3);
        type_text(&mut app, "/zzz");
        assert!(render(&mut app, 80, 10).contains("no match, 3 rows hidden (m shows all users)"));

        press(&mut app, KeyCode::Esc);
        app.my_uid = 1001;
        assert!(render(&mut app, 80, 10).contains("none of the 3 rows are yours"));
    }

    #[test]
    fn formats_uptime_with_at_most_two_units() {
        for (seconds, expected) in [
            (0, "0s"),
            (59, "59s"),
            (60, "1m"),
            (3599, "59m"),
            (3600, "1h 0m"),
            (8040, "2h 14m"),
            (86399, "23h 59m"),
            (86400, "1d 0h"),
            (90000, "1d 1h"),
        ] {
            assert_eq!(format_uptime(seconds), expected);
        }
    }

    #[test]
    fn formats_memory_in_kb_or_mb() {
        assert_eq!(format_memory(1023), "1023 KB");
        assert_eq!(format_memory(1024), "1 MB");
        assert_eq!(format_memory(48212), "47 MB");
    }

    #[test]
    fn details_follow_the_selected_row() {
        let mut app = app_with_owners(2);
        app.listeners[1].owners[0].command = "caddy run".to_string();

        let screen = render(&mut app, 80, 24);
        assert!(screen.contains("command  node server.js"));
        assert!(screen.contains("uptime   2h 14m, memory 47 MB"));
        assert!(screen.contains("parent   nodemon (PID 1)"));

        press(&mut app, KeyCode::Down);
        assert!(render(&mut app, 80, 24).contains("command  caddy run"));
    }

    #[test]
    fn very_long_command_does_not_panic_or_hide_the_rest() {
        let mut app = app_with_owners(1);
        app.listeners[0].owners[0].command = "word\n".repeat(5000);

        assert!(render(&mut app, 80, 24).contains("memory 47 MB"));
    }

    #[test]
    fn short_window_shows_the_table_and_no_details() {
        let mut app = app_with_owners(3);

        let screen = render(&mut app, 80, 10);

        assert!(screen.contains("3002"));
        assert!(!screen.contains("node server.js"));
    }

    #[test]
    fn details_need_16_lines_and_leave_a_table_row() {
        let mut app = app_with_owners(1);

        assert!(!render(&mut app, 80, 15).contains("node server.js"));

        let screen = render(&mut app, 80, 16);
        assert!(screen.contains("node server.js"));
        assert!(screen.contains("3000"));
    }

    #[test]
    fn i_in_a_short_window_says_why_and_keeps_the_details_on() {
        let mut app = app_with_owners(1);
        render(&mut app, 80, 15);

        press(&mut app, KeyCode::Char('i'));

        assert!(render(&mut app, 80, 15).contains("window too short for details (needs 16 lines)"));
        assert!(render(&mut app, 80, 24).contains("node server.js"));
    }

    #[test]
    fn i_hides_and_shows_the_details() {
        let mut app = app_with_owners(1);

        press(&mut app, KeyCode::Char('i'));
        assert!(!render(&mut app, 80, 24).contains("node server.js"));

        press(&mut app, KeyCode::Char('i'));
        assert!(render(&mut app, 80, 24).contains("node server.js"));
    }

    #[test]
    fn details_of_an_unknown_owner_say_who_and_why() {
        let mut app = app_with(1);
        app.listeners[0].user = Some("postgres".to_string());

        let screen = render(&mut app, 80, 24);

        assert!(screen.contains("port     3000 on 127.0.0.1"));
        assert!(screen.contains("user     postgres (uid 1000)"));
        assert!(screen.contains("sudo"));
    }

    #[test]
    fn details_say_so_when_nothing_is_selected() {
        assert!(render(&mut app_with(0), 80, 24).contains("no server selected"));
    }

    #[test]
    fn details_list_every_pid_up_to_eight() {
        let mut app = app_with_owners(1);
        let owner = app.listeners[0].owners[0].clone();
        app.listeners[0].owners = (10..20)
            .map(|pid| Owner {
                pid,
                ..owner.clone()
            })
            .collect();

        let text = details_text(&app.listeners[0]);

        assert!(text.contains("(PID 10, 11, 12, 13, 14, 15, 16, 17 and 2 more)"));
    }
}
