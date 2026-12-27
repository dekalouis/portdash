#![cfg(target_os = "linux")]

use std::{fs, path::PathBuf};

/// Splits the NUL-separated bytes of `/proc/<pid>/cmdline` into arguments.
///
/// The bytes may not be valid UTF-8, so invalid parts are replaced, not rejected.
fn parse_cmdline(bytes: &[u8]) -> Vec<String> {
    bytes
        .split(|byte| *byte == 0)
        .filter(|part| !part.is_empty())
        .map(|part| String::from_utf8_lossy(part).into_owned())
        .collect()
}

/// The fields of `/proc/<pid>/stat` that portdash uses.
pub struct Stat {
    /// Process name from inside the parentheses. The kernel cuts it at 15 characters.
    pub name: String,
    /// Parent process ID (field 4).
    pub parent_pid: u32,
    /// Start time in clock ticks since boot (field 22).
    pub start_time: u64,
    /// Process state (field 3), such as R running, S sleeping or Z zombie.
    pub state: char,
}

/// Parses the text of `/proc/<pid>/stat`.
///
/// The name sits in parentheses and can itself contain spaces and parentheses,
/// so it runs from the first `(` to the last `)`. Returns `None` if a
/// parenthesis is missing, or a field is absent or not a number.
fn parse_stat(text: &str) -> Option<Stat> {
    let open = text.find('(')?;
    let close = text.rfind(')')?;
    let name = &text[open + 1..close];
    let rest = text[close + 1..].trim();
    let fields: Vec<&str> = rest.split_whitespace().collect();
    Some(Stat {
        name: name.to_string(),
        parent_pid: fields.get(1)?.parse().ok()?,
        start_time: fields.get(19)?.parse().ok()?,
        state: fields.first()?.chars().next()?,
    })
}

///Finds the memory in use (`VmRSS`), in KiB, in the text of /proc/<pid>/status.
///Returns None when the line is missing, as it is for kernel threads.
fn parse_memory(text: &str) -> Option<u64> {
    let value = text.lines().find_map(|line| line.strip_prefix("VmRSS:"))?;
    value.split_whitespace().next()?.parse().ok()
}

/// Everything portdash knows about one process, gathered from `/proc/<pid>`.
pub struct ProcessDetails {
    pub stat: Stat,
    pub pid: u32,
    pub cmdline: Vec<String>,
    pub cwd: Option<PathBuf>,
    /// Memory use in KiB, None for kernel threads
    pub memory: Option<u64>,
}

/// Seconds since the computer started, from `/proc/uptime`.
pub fn system_uptime() -> Option<u64> {
    let text = fs::read_to_string("/proc/uptime").ok()?;
    text.split('.').next()?.parse().ok()
}

/// The name of a process, from `/proc/<pid>/comm`. `None` if it has exited.
pub fn process_name(pid: u32) -> Option<String> {
    let text = fs::read_to_string(format!("/proc/{pid}/comm")).ok()?;
    Some(text.trim_end().to_string())
}

/// Reads the details of one process from `/proc/<pid>`.
///
/// Returns `None` if `stat` or `cmdline` cannot be read or parsed, which usually
/// means the process has exited. An unreadable working directory is not an error
/// and leaves `cwd` as `None`.
pub fn read_details(pid: u32) -> Option<ProcessDetails> {
    let stat = fs::read_to_string(format!("/proc/{pid}/stat")).ok()?;
    let parsed = parse_stat(&stat)?;
    let bytes = fs::read(format!("/proc/{pid}/cmdline")).ok()?;
    let cmdline = parse_cmdline(&bytes);
    let cwd = fs::read_link(format!("/proc/{pid}/cwd")).ok();
    let memory = fs::read_to_string(format!("/proc/{pid}/status"))
        .ok()
        .and_then(|text| parse_memory(&text));

    Some(ProcessDetails {
        stat: parsed,
        pid,
        cmdline,
        cwd,
        memory,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn splits_on_nul_bytes() {
        assert_eq!(
            parse_cmdline(b"python3\0-m\0http.server\0"),
            ["python3", "-m", "http.server"]
        );
    }

    #[test]
    fn parses_empty_bytes() {
        assert!(parse_cmdline(b"").is_empty());
    }

    #[test]
    fn keeps_spaces_inside_an_argument() {
        assert_eq!(
            parse_cmdline(b"cook\0--fast mode\0"),
            ["cook", "--fast mode"]
        );
    }

    // Test for the parse_stat function
    const REST: &str = "S 762077 774246 2801186 34826 774246 4194304 128 0 0 0 0 0 0 0 20 0 2 0 16519640 73543680 767 18446744073709551615 94890250874048 94890251644800 140723654844240 0 0 0 0 4096 1088 0 0 0 17 7 0 0 0 0 0 94890251704304 94890251706952 94891093962752 140723654851832 140723654851948 140723654851948 140723654860704 0";

    #[test]
    fn parses_a_normal_name() {
        let stat = parse_stat(&format!("1 (bash) {REST}")).unwrap();
        assert_eq!(stat.name, "bash");
        assert_eq!(stat.parent_pid, 762077);
        assert_eq!(stat.start_time, 16519640);
        assert_eq!(stat.state, 'S');
    }

    #[test]
    fn parses_a_weird_name() {
        let stat = parse_stat(&format!("1 (my (weird) app) {REST}")).unwrap();
        assert_eq!(stat.name, "my (weird) app");
        assert_eq!(stat.parent_pid, 762077);
        assert_eq!(stat.start_time, 16519640);
    }

    #[test]
    fn rejects_a_missing_closing_paren() {
        assert!(parse_stat("1 (bash").is_none());
    }

    #[test]
    fn rejects_too_few_fields() {
        assert!(parse_stat("1 (bash) S 2 3").is_none());
    }

    #[test]
    fn rejects_a_non_numeric_parent_pid() {
        let text = format!("1 (bash) {}", REST.replacen("762077", "abc", 1));
        assert!(parse_stat(&text).is_none());
    }

    #[test]
    fn reads_the_memory_line() {
        let text = "Name:\tnode\nVmHWM:\t   50000 kB\nVmRSS:\t   48212 kB\nThreads:\t7\n";
        assert_eq!(parse_memory(text), Some(48212));
    }

    #[test]
    fn memory_is_none_for_a_kernel_thread() {
        assert_eq!(parse_memory("Name:\tkthreadd\nThreads:\t1\n"), None);
    }

    #[test]
    fn memory_is_none_when_it_is_not_a_number() {
        assert_eq!(parse_memory("VmRSS:\t   lots kB\n"), None);
        assert_eq!(parse_memory("VmRSS:\n"), None);
    }

    #[test]
    fn reads_our_own_process() {
        let details = read_details(std::process::id()).unwrap();
        assert_eq!(details.pid, std::process::id());
        assert_eq!(details.cwd, Some(std::env::current_dir().unwrap()));
        assert!(!details.cmdline.is_empty());
    }

    #[test]
    fn names_our_own_process_and_not_a_missing_one() {
        let pid = std::process::id();
        assert_eq!(
            process_name(pid),
            Some(read_details(pid).unwrap().stat.name)
        );
        assert_eq!(process_name(u32::MAX), None);
    }

    // u32::MAX is above the kernel's PID limit, so no such process can exist
    #[test]
    fn returns_none_for_a_missing_process() {
        assert!(read_details(u32::MAX).is_none());
    }
}
