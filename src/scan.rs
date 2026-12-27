#![cfg(target_os = "linux")]

use nix::unistd::{Uid, User};
use serde::Serialize;
use std::{collections::HashMap, io, net::IpAddr, path::PathBuf};

use crate::{
    parse::{filter_listeners, text_to_entries},
    process::{attach_owners, process_name, read_details, system_uptime},
    project::find_project,
    sockets::read_socket_tables,
};

/// The unit of `start_time`. Linux reports it in 1/100 s on every common processor.
const TICKS_PER_SECOND: u64 = 100;

/// One process holding a listening socket.
#[derive(Clone, Serialize)]
pub struct Owner {
    pub pid: u32,
    /// Process name from `/proc/<pid>/stat`, cut at 15 characters by the kernel.
    pub name: String,
    /// Full command line, or the name in brackets when it is empty (kernel threads).
    pub command: String,
    /// Working directory, or `None` when it cannot be read.
    pub cwd: Option<PathBuf>,
    /// Parent process ID, used to find the main process among several owners.
    pub parent_pid: u32,
    /// Name of the parent process. Only the dashboard shows it.
    #[serde(skip)]
    pub parent_name: Option<String>,
    /// Start time in clock ticks since boot. Checked again before killing, so a reused PID
    /// is never signalled. Left out of the JSON because it means nothing outside this machine.
    #[serde(skip)]
    pub start_time: u64,
    /// Memory in use, in KiB. Only the dashboard shows it, so it is left out of the JSON.
    #[serde(skip)]
    pub memory: Option<u64>,
    /// Seconds since the process started, as of this scan. Only the dashboard shows it.
    #[serde(skip)]
    pub uptime: Option<u64>,
}

/// One listening socket with everything portdash knows about it.
#[derive(Clone, Serialize)]
pub struct Listener {
    pub address: IpAddr,
    pub port: u16,
    /// User ID that owns the socket. The dashboard uses it to hide other users' sockets.
    #[serde(skip)]
    pub uid: u32,
    /// Name of that user, or `None` when the system has no name for it. Only the dashboard shows it.
    #[serde(skip)]
    pub user: Option<String>,
    /// Processes holding the socket. Empty when the owner cannot be read (another user's process).
    pub owners: Vec<Owner>,
    /// Project of the first owner that has one.
    pub project: Option<String>,
    /// Folder of that project. Only the dashboard shows it.
    #[serde(skip)]
    pub project_root: Option<PathBuf>,
}

/// Reads every listening TCP socket with its owners and project, sorted by port.
///
/// An owner that exits during the scan is left out. Returns an error only if the
/// socket tables or `/proc` itself cannot be read.
pub fn scan() -> io::Result<Vec<Listener>> {
    let tables = read_socket_tables()?;
    let entries = tables
        .iter()
        .flat_map(|text| text_to_entries(text))
        .collect();

    let mut sockets = attach_owners(&filter_listeners(entries))?;
    sockets.sort_by_key(|socket| socket.port);

    let now = system_uptime();
    let home = std::env::var("HOME").ok().map(PathBuf::from);
    let mut listeners: Vec<Listener> = Vec::new();
    // Most sockets share a few users, and a lookup can be slow on company networks.
    let mut users: HashMap<u32, Option<String>> = HashMap::new();

    for socket in &sockets {
        let mut owners = Vec::new();
        let mut project = None;

        for &pid in &socket.pids {
            let Some(details) = read_details(pid) else {
                continue;
            };

            let command_text = details.cmdline.join(" ");
            let command = if command_text.is_empty() {
                format!("[{}]", details.stat.name)
            } else {
                command_text
            };

            if project.is_none() {
                project = match &details.cwd {
                    Some(path) => find_project(path, home.as_deref()),
                    None => None,
                };
            }

            owners.push(Owner {
                pid,
                name: details.stat.name,
                command,
                cwd: details.cwd,
                parent_pid: details.stat.parent_pid,
                parent_name: process_name(details.stat.parent_pid),
                start_time: details.stat.start_time,
                memory: details.memory,
                uptime: now
                    .map(|now| now.saturating_sub(details.stat.start_time / TICKS_PER_SECOND)),
            });
        }
        let user = users
            .entry(socket.uid)
            .or_insert_with(|| user_name(socket.uid))
            .clone();
        let (project_root, project) = project.unzip();
        listeners.push(Listener {
            address: socket.address,
            port: socket.port,
            uid: socket.uid,
            user,
            owners,
            project,
            project_root,
        });
    }
    Ok(listeners)
}

fn user_name(uid: u32) -> Option<String> {
    let user = User::from_uid(Uid::from_raw(uid)).ok()??;
    Some(user.name)
}

impl Listener {
    /// The row shown in the list and the dashboard: port, address, PID, process and project.
    pub fn cells(&self) -> [String; 5] {
        let pid = match self.owners.first() {
            None => "-".to_string(),
            Some(first) => {
                let others = self.owners.len() - 1;
                if others == 0 {
                    first.pid.to_string()
                } else {
                    format!("{} +{}", first.pid, others)
                }
            }
        };
        let process = match self.owners.first() {
            None => "-".to_string(),
            Some(first) => printable(&first.name),
        };
        let project = printable(self.project.as_deref().unwrap_or("-"));

        [
            self.port.to_string(),
            self.address.to_string(),
            pid,
            process,
            project,
        ]
    }
}

/// Replaces control characters such as line breaks and color codes, so a name stays on one row.
pub fn printable(text: &str) -> String {
    text.chars()
        .map(|c| if c.is_control() { '\u{FFFD}' } else { c })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn printable_replaces_control_characters_only() {
        assert_eq!(printable("two\nlines"), "two\u{FFFD}lines");
        assert_eq!(printable("\u{1b}[31mred"), "\u{FFFD}[31mred");
        assert_eq!(printable("\u{9b}31mred"), "\u{FFFD}31mred");
        assert_eq!(printable("café サーバー"), "café サーバー");
    }
}
