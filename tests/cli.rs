//! Runs the real `portdash` program, the way a user would.
#![cfg(target_os = "linux")]

use std::{
    env, fs,
    io::{BufRead, BufReader},
    net::TcpListener,
    os::unix::{fs::symlink, process::ExitStatusExt},
    path::{Path, PathBuf},
    process::{Child, Command, Output, Stdio},
    thread,
    time::Duration,
};

use unicode_width::UnicodeWidthStr;

const SIGTERM: i32 = 15;

/// Tells `server_process` that a test started it on purpose.
const SERVER_VARIABLE: &str = "PORTDASH_TEST_SERVER";

fn portdash(args: &[&str]) -> Output {
    Command::new(env!("CARGO_BIN_EXE_portdash"))
        .args(args)
        .output()
        .unwrap()
}

/// The rows of `portdash list` for `port`. Only the first column counts, because a PID can
/// contain the same digits.
fn rows(list: &str, port: u16) -> Vec<&str> {
    let port = port.to_string();
    list.lines()
        .filter(|line| line.split_whitespace().next() == Some(port.as_str()))
        .collect()
}

/// A separate process that listens on a free port. It is stopped at the end of the test, even
/// if the test fails.
struct Server {
    child: Child,
    port: u16,
}

impl Server {
    /// Starts `program`, which must be this test program or a link to it, in `folder`.
    fn start(program: &Path, folder: &Path) -> Server {
        let mut child = Command::new(program)
            .args(["server_process", "--exact", "--ignored", "--nocapture"])
            .env(SERVER_VARIABLE, "1")
            .current_dir(folder)
            .stdout(Stdio::null())
            .stderr(Stdio::piped())
            .spawn()
            .unwrap();
        let mut line = String::new();
        BufReader::new(child.stderr.take().unwrap())
            .read_line(&mut line)
            .unwrap();
        // Built before the port is parsed, so the process is stopped if that fails.
        let mut server = Server { child, port: 0 };
        server.port = line.trim().parse().unwrap();
        server
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Not a test. `Server::start` runs this test program again with only this function, which gives
/// the tests a server without needing Python or another tool.
#[test]
#[ignore = "started by the other tests"]
fn server_process() {
    if env::var_os(SERVER_VARIABLE).is_none() {
        return;
    }
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    eprintln!("{}", listener.local_addr().unwrap().port());
    // Ends by itself in case the test program was killed and could not stop it.
    thread::sleep(Duration::from_secs(60));
}

/// Makes an empty project folder called `name`, inside `target/tmp`.
fn project_folder(name: &str) -> PathBuf {
    let folder = Path::new(env!("CARGO_TARGET_TMPDIR")).join(name);
    let _ = fs::remove_dir_all(&folder);
    fs::create_dir_all(&folder).unwrap();
    fs::write(folder.join("package.json"), "").unwrap();
    folder
}

#[test]
fn list_shows_a_listening_port() {
    // Port 0 asks the system for any free port. It stays open while `listener` exists.
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let output = portdash(&["list"]);

    let text = String::from_utf8_lossy(&output.stdout);
    assert!(output.status.success());
    assert_eq!(
        rows(&text, port).len(),
        1,
        "port {port} is missing from:\n{text}"
    );
}

#[test]
fn json_is_valid_and_has_the_port_and_its_owner() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port();

    let output = portdash(&["list", "--json"]);

    assert!(output.status.success());
    let list: serde_json::Value = serde_json::from_slice(&output.stdout).unwrap();
    let entry = list
        .as_array()
        .unwrap()
        .iter()
        .find(|entry| entry["port"] == port)
        .unwrap();
    assert_eq!(entry["address"], "127.0.0.1");
    assert_eq!(entry["owners"][0]["pid"], std::process::id());
}

#[test]
fn list_shows_the_project_and_lines_up_wide_names() {
    let folder = project_folder("shop-frontend");
    let program = folder.join("サーバー");
    symlink(env::current_exe().unwrap(), &program).unwrap();
    let server = Server::start(&program, &folder);

    let output = portdash(&["list"]);

    let text = String::from_utf8_lossy(&output.stdout);
    let row = rows(&text, server.port)[0];
    let (before_project, _) = row.split_once("shop-frontend").unwrap();
    let (before_title, _) = text.lines().next().unwrap().split_once("PROJECT").unwrap();
    assert!(before_project.contains("サーバー"));
    assert_eq!(before_project.width(), before_title.width(), "{text}");
}

#[test]
fn kill_on_an_unused_port_fails() {
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = listener.local_addr().unwrap().port().to_string();
    drop(listener);

    // No `--yes`: if another program just took the port, `kill` only asks and stops nothing.
    let output = portdash(&["kill", &port]);

    assert!(!output.status.success());
    assert!(String::from_utf8_lossy(&output.stderr).contains("nothing is listening"));
}

#[test]
fn kill_stops_the_server_and_frees_the_port() {
    let mut server = Server::start(&env::current_exe().unwrap(), &env::temp_dir());
    // `kill` stops everything on the port, so make sure only our server is there.
    let list = portdash(&["list"]).stdout;
    assert_eq!(rows(&String::from_utf8_lossy(&list), server.port).len(), 1);

    let output = portdash(&["kill", &server.port.to_string(), "--yes"]);

    assert!(output.status.success());
    let status = server.child.try_wait().unwrap();
    assert_eq!(status.and_then(|status| status.signal()), Some(SIGTERM));
    TcpListener::bind(("127.0.0.1", server.port)).unwrap();
}
