use crate::kill::kill_port;
#[cfg(target_os = "macos")]
use crate::parse::parse_lsof;
#[cfg(target_os = "macos")]
use crate::process::group_into_listeners;
#[cfg(target_os = "linux")]
use crate::scan::{Listener, scan};
#[cfg(target_os = "macos")]
use crate::sockets::run_lsof;
use clap::{Parser, Subcommand};
use std::io::{self, Write};
#[cfg(target_os = "macos")]
use std::net::SocketAddr;
#[cfg(target_os = "linux")]
use unicode_width::UnicodeWidthStr;

mod kill;
mod parse;
mod process;
mod project;
mod scan;
mod sockets;
mod tui;

#[derive(Parser)]
#[command(version, about = "Show which dev servers are listening on which ports")]
struct Cli {
    #[command(subcommand)]
    command: Option<Command>,
}

#[derive(Subcommand)]
enum Command {
    /// List listening ports
    List {
        /// Print as JSON
        #[arg(long)]
        json: bool,
    },
    /// Stop whatever is listening on a port: SIGTERM first, SIGKILL if it is still alive
    Kill {
        /// The port to free
        port: u16,
        /// Skip SIGTERM and send SIGKILL right away
        #[arg(long)]
        force: bool,
        /// Do not ask for confirmation
        #[arg(long)]
        yes: bool,
    },
}

fn main() {
    let cli = Cli::parse();
    let result = match cli.command {
        Some(Command::List { json }) => print_list(json),
        Some(Command::Kill { port, force, yes }) => kill_port(port, force, yes),
        None => tui::run(),
    };

    if let Err(err) = result {
        if err.kind() == io::ErrorKind::BrokenPipe {
            return;
        }
        eprintln!("portdash: {err}");
        std::process::exit(1);
    }
}

#[cfg(target_os = "macos")]
fn print_list(_json: bool) -> io::Result<()> {
    let lsof_text = match run_lsof() {
        Ok(text) => text,
        Err(err) => {
            eprintln!("could not read sockets: {err}");
            std::process::exit(1);
        }
    };
    let socket_lines = lsof_text
        .lines()
        .filter(|line| line.starts_with('n'))
        .count();

    let entries = match parse_lsof(&lsof_text) {
        Ok(entries) => entries,
        Err(err) => {
            eprintln!("could not parse sockets: {err}");
            std::process::exit(1);
        }
    };

    let mut listeners = group_into_listeners(&entries);
    listeners.sort_by_key(|listener| listener.port);

    for listener in &listeners {
        let socket_address = SocketAddr::new(listener.address, listener.port);
        // TODO: the PID list is development output. Print the same table as on Linux instead.
        println!("{}: {:?}", socket_address, listener.pids);
    }
    println!("count {}, actual {}", socket_lines, entries.len());
    Ok(())
}

#[cfg(target_os = "linux")]
fn print_list(json: bool) -> io::Result<()> {
    let listeners = match scan() {
        Ok(list) => list,
        Err(err) => {
            eprintln!("could not read sockets: {err}");
            std::process::exit(1);
        }
    };

    let mut out = io::stdout().lock();

    if json {
        match serde_json::to_string_pretty(&listeners) {
            Ok(text) => writeln!(out, "{text}")?,
            Err(err) => {
                eprintln!("could not write JSON: {err}");
                std::process::exit(1);
            }
        }
        return Ok(());
    }

    if listeners.is_empty() {
        writeln!(out, "nothing is listening!")?;
        return Ok(());
    }

    let rows: Vec<[String; 5]> = listeners.iter().map(Listener::cells).collect();

    let header = ["PORT", "ADDRESS", "PID", "PROCESS", "PROJECT"].map(String::from);

    let mut widths = header.clone().map(|text| text.len());
    for row in &rows {
        for (column, text) in row.iter().enumerate() {
            widths[column] = widths[column].max(text.width());
        }
    }

    for row in std::iter::once(&header).chain(&rows) {
        let line: Vec<String> = row
            .iter()
            .zip(widths)
            .map(|(text, width)| {
                let padding = width - text.width();
                format!("{text}{}", " ".repeat(padding))
            })
            .collect();
        writeln!(out, "{}", line.join("  ").trim_end())?;
    }

    let unknown = listeners
        .iter()
        .filter(|listener| listener.owners.is_empty())
        .count();
    if unknown == 1 {
        eprintln!("1 port has an unknown owner (try sudo)");
    } else if unknown > 1 {
        eprintln!("{} ports have unknown owners (try sudo)", unknown);
    }
    Ok(())
}
