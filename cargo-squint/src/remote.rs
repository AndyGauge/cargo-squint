//! Reach a type-aware [`Resolver`] from a process that can't load one itself (this CLI
//! keeps an older `rust-version` than rust-analyzer needs):
//!
//! 1. a running `cargo-squint-lsp` for the workspace, over its socket,
//! 2. the user's `cargo squint daemon`, over its one socket for every workspace (it loads
//!    a workspace the first time it's asked, sharing what workspaces have in common), or
//! 3. a `cargo-squint-ra --stdio` helper, started once and kept for every pass.
//!
//! Both speak the same protocol: one JSON [`Request`] per line, one [`Response`] per
//! line. Answers are for the files on disk.

use crate::resolve::{Query, Resolution, Resolver};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::time::Duration;

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    /// The workspace root the queries are about.
    pub root: PathBuf,
    pub queries: Vec<Query>,
    /// Ask a daemon which workspaces it has loaded instead.
    #[serde(default)]
    pub list: bool,
    /// Editor buffers to use instead of the files on disk while answering (a language
    /// server's open documents). A daemon applies exactly this set: buffers sent before
    /// but not now go back to their disk text, so a request without overlays (a CLI run)
    /// sees the disk.
    #[serde(default)]
    pub overlays: Vec<Overlay>,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct Overlay {
    pub file: PathBuf,
    pub text: String,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Response {
    Answers(Vec<Resolution>),
    /// The resolver can't answer soundly (e.g. the workspace changed since it loaded), or
    /// isn't ready yet (a daemon still loading the workspace).
    Declined(String),
    /// The workspaces a daemon has loaded (the answer to [`Request::list`]).
    Workspaces(Vec<PathBuf>),
}

/// Where a language server for the workspace at `root` listens: a private per-user
/// directory (`$XDG_RUNTIME_DIR`, else the temp dir), named by a hash of the root.
pub fn socket_path(root: &Path) -> Option<PathBuf> {
    let hash = root
        .as_os_str()
        .as_encoded_bytes()
        .iter()
        .fold(0xcbf2_9ce4_8422_2325_u64, |h, b| (h ^ u64::from(*b)).wrapping_mul(0x0100_0000_01b3));
    Some(socket_dir()?.join(format!("ra-{hash:016x}.sock")))
}

/// Where the user's `cargo squint daemon` listens, for every workspace.
pub fn daemon_socket_path() -> Option<PathBuf> {
    Some(socket_dir()?.join("daemon.sock"))
}

#[cfg(unix)]
fn socket_dir() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
    let dir = base.join(format!("cargo-squint-{user}"));
    let _ = std::fs::DirBuilder::new().mode(0o700).create(&dir);
    // Someone else's directory is either unreadable to us or fails this check.
    let meta = std::fs::symlink_metadata(&dir).ok()?;
    (meta.is_dir() && meta.permissions().mode() & 0o077 == 0).then_some(dir)
}

#[cfg(not(unix))]
fn socket_dir() -> Option<PathBuf> {
    None
}

/// Write `request` and read the response line.
fn exchange(mut out: impl Write, input: &mut impl BufRead, request: &Request) -> Result<Response, String> {
    let mut line = serde_json::to_string(request).map_err(|e| e.to_string())?;
    line.push('\n');
    out.write_all(line.as_bytes()).and_then(|()| out.flush()).map_err(|e| e.to_string())?;
    let mut reply = String::new();
    if input.read_line(&mut reply).map_err(|e| e.to_string())? == 0 {
        return Err("the resolver exited".into());
    }
    serde_json::from_str(&reply).map_err(|e| e.to_string())
}

/// The answers in a response to `request`.
fn answers(response: Response, request: &Request) -> Result<Vec<Resolution>, String> {
    match response {
        Response::Answers(answers) if answers.len() == request.queries.len() => Ok(answers),
        Response::Answers(_) => Err("wrong number of answers".into()),
        Response::Declined(why) => Err(why),
        Response::Workspaces(_) => Err("unexpected answer".into()),
    }
}

/// Send `request` to the server at `path`, waiting at most `timeout` for the answer.
#[cfg(unix)]
fn ask(path: &Path, request: &Request, timeout: Duration) -> Result<Response, String> {
    use std::os::unix::net::UnixStream;
    let stream = UnixStream::connect(path).map_err(|e| format!("nothing listening ({e})"))?;
    stream.set_read_timeout(Some(timeout)).map_err(|e| e.to_string())?;
    exchange(&stream, &mut BufReader::new(&stream), request)
}

#[cfg(not(unix))]
fn ask(_: &Path, _: &Request, _: Duration) -> Result<Response, String> {
    Err("sharing needs Unix sockets".into())
}

/// How long a real query may wait: a server whose caches aren't warm for these crates
/// yet, or a daemon loading the workspace for an explicit `--typed`, can take a while.
pub const QUERY_TIMEOUT: Duration = Duration::from_secs(120);

/// Ask whoever serves `root`: its language server, else the daemon. `Err` says why not
/// (nothing running, declined, I/O).
#[allow(dead_code)] // library API (cargo-squint-ra, the LSP tests); the CLI uses the timed form
pub fn query_socket(root: &Path, queries: &[Query]) -> Result<Vec<Resolution>, String> {
    query_socket_within(root, queries, QUERY_TIMEOUT)
}

pub fn query_socket_within(root: &Path, queries: &[Query], timeout: Duration) -> Result<Vec<Resolution>, String> {
    let request = Request { root: root.to_path_buf(), queries: queries.to_vec(), list: false, overlays: vec![] };
    let mut why = String::from("no private socket directory");
    for path in [socket_path(root), daemon_socket_path()].into_iter().flatten() {
        match ask(&path, &request, timeout) {
            Ok(response) => return answers(response, &request),
            Err(e) => why = format!("no language server or daemon running ({e})"),
        }
    }
    Err(why)
}

/// Is a warm resolver ready for `root` right now? Never waits long: a daemon that hasn't
/// loaded the workspace says no (and starts loading it, so the next run is warm).
pub fn probe(root: &Path) -> bool {
    query_socket_within(root, &[], Duration::from_secs(1)).is_ok()
}

/// Ask the user's daemon directly, with editor buffers to use instead of the disk (what a
/// language server does). A workspace the daemon hasn't loaded yet is loaded first.
#[allow(dead_code)] // library API (the language server); unused by the CLI binary
pub fn query_daemon(
    root: &Path,
    queries: &[Query],
    overlays: Vec<Overlay>,
    timeout: Duration,
) -> Result<Vec<Resolution>, String> {
    let path = daemon_socket_path().ok_or("no private socket directory")?;
    let request = Request { root: root.to_path_buf(), queries: queries.to_vec(), list: false, overlays };
    answers(ask(&path, &request, timeout)?, &request)
}

/// The workspaces the user's daemon has loaded, if one is running.
pub fn daemon_workspaces() -> Result<Vec<PathBuf>, String> {
    let path = daemon_socket_path().ok_or("no private socket directory")?;
    let request = Request { root: PathBuf::new(), queries: vec![], list: true, overlays: vec![] };
    match ask(&path, &request, Duration::from_secs(2))? {
        Response::Workspaces(roots) => Ok(roots),
        Response::Declined(why) => Err(why),
        Response::Answers(_) => Err("unexpected answer".into()),
    }
}

/// The `cargo-squint-ra` binary: `$CARGO_SQUINT_RA`, next to this executable, or
/// on `PATH`.
pub fn find_helper() -> Option<PathBuf> {
    let name = format!("cargo-squint-ra{}", std::env::consts::EXE_SUFFIX);
    if let Some(p) = std::env::var_os("CARGO_SQUINT_RA") {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    let sibling = std::env::current_exe().ok()?.with_file_name(&name);
    if sibling.is_file() {
        return Some(sibling);
    }
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(&name)).find(|p| p.is_file())
}

/// A `cargo-squint-ra --stdio` process with rust-analyzer loaded for one workspace.
pub struct Helper {
    child: Child,
    stdin: ChildStdin,
    stdout: BufReader<ChildStdout>,
}

impl Helper {
    pub fn spawn(program: &Path, root: &Path) -> std::io::Result<Self> {
        let mut child = Command::new(program)
            .arg("--stdio")
            .arg(root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()?;
        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = BufReader::new(child.stdout.take().expect("piped stdout"));
        Ok(Self { child, stdin, stdout })
    }

    pub fn query(&mut self, root: &Path, queries: &[Query]) -> Result<Vec<Resolution>, String> {
        let request = Request { root: root.to_path_buf(), queries: queries.to_vec(), list: false, overlays: vec![] };
        let response = exchange(&mut self.stdin, &mut self.stdout, &request)?;
        answers(response, &request)
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

/// Which resolver answered last, for messages.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Via {
    Nothing,
    LanguageServer,
    Helper,
}

/// A [`Resolver`] for the workspace at `root`: the language server if one is running,
/// else a helper process (started on first use and kept). A helper that declines (its
/// workspace changed) is restarted once. If neither answers, everything is `Unknown`.
pub struct Remote {
    root: PathBuf,
    program: Option<PathBuf>,
    timeout: Duration,
    helper: RefCell<Option<Helper>>,
    pub via: std::cell::Cell<Via>,
}

impl Remote {
    pub fn new(root: &Path, program: Option<PathBuf>) -> Self {
        Self {
            root: root.to_path_buf(),
            program,
            timeout: QUERY_TIMEOUT,
            helper: RefCell::new(None),
            via: std::cell::Cell::new(Via::Nothing),
        }
    }

    /// Wait at most this long for a shared resolver's answer (a hook has seconds).
    pub fn with_timeout(mut self, timeout: Duration) -> Self {
        self.timeout = timeout;
        self
    }

    /// Can anything answer? A warm language server or daemon, or a helper to start.
    pub fn available(&self) -> bool {
        self.program.is_some() || probe(&self.root)
    }
}

impl Resolver for Remote {
    fn resolve(&self, queries: &[Query]) -> Vec<Resolution> {
        if let Ok(answers) = query_socket_within(&self.root, queries, self.timeout) {
            self.via.set(Via::LanguageServer);
            return answers;
        }
        let mut helper = self.helper.borrow_mut();
        for _ in 0..2 {
            if helper.is_none() {
                let Some(program) = &self.program else { break };
                match Helper::spawn(program, &self.root) {
                    Ok(h) => *helper = Some(h),
                    Err(e) => {
                        eprintln!("warning: can't start {}: {e}", program.display());
                        break;
                    }
                }
            }
            match helper.as_mut().map(|h| h.query(&self.root, queries)) {
                Some(Ok(answers)) => {
                    self.via.set(Via::Helper);
                    return answers;
                }
                Some(Err(why)) => {
                    eprintln!("warning: type-aware resolver: {why}; restarting it");
                    *helper = None;
                }
                None => break,
            }
        }
        self.via.set(Via::Nothing);
        vec![Resolution::Unknown; queries.len()]
    }
}
