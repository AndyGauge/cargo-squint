//! Reach a type-aware [`Resolver`] from a process that can't load one itself (this CLI
//! keeps an older `rust-version` than rust-analyzer needs):
//!
//! 1. a running `cargo-modernize-lsp` for the workspace, over its socket, or
//! 2. a `cargo-modernize-ra --stdio` helper, started once and kept for every pass.
//!
//! Both speak the same protocol: one JSON [`Request`] per line, one [`Response`] per
//! line. Answers are for the files on disk.

use crate::resolve::{Query, Resolution, Resolver};
use serde::{Deserialize, Serialize};
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};

#[derive(Debug, Serialize, Deserialize)]
pub struct Request {
    /// The workspace root the queries are about.
    pub root: PathBuf,
    pub queries: Vec<Query>,
}

#[derive(Debug, Serialize, Deserialize)]
pub enum Response {
    Answers(Vec<Resolution>),
    /// The resolver can't answer soundly (e.g. the workspace changed since it loaded).
    Declined(String),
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

#[cfg(unix)]
fn socket_dir() -> Option<PathBuf> {
    use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
    let base = std::env::var_os("XDG_RUNTIME_DIR").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let user = std::env::var("USER").unwrap_or_else(|_| "user".into());
    let dir = base.join(format!("cargo-modernize-{user}"));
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
fn exchange(mut out: impl Write, input: &mut impl BufRead, request: &Request) -> Result<Vec<Resolution>, String> {
    let mut line = serde_json::to_string(request).map_err(|e| e.to_string())?;
    line.push('\n');
    out.write_all(line.as_bytes()).and_then(|()| out.flush()).map_err(|e| e.to_string())?;
    let mut reply = String::new();
    if input.read_line(&mut reply).map_err(|e| e.to_string())? == 0 {
        return Err("the resolver exited".into());
    }
    match serde_json::from_str(&reply).map_err(|e| e.to_string())? {
        Response::Answers(answers) if answers.len() == request.queries.len() => Ok(answers),
        Response::Answers(_) => Err("wrong number of answers".into()),
        Response::Declined(why) => Err(why),
    }
}

/// Ask the language server for `root`. `Err` says why not (none running, declined, I/O).
#[cfg(unix)]
pub fn query_socket(root: &Path, queries: &[Query]) -> Result<Vec<Resolution>, String> {
    use std::os::unix::net::UnixStream;
    let path = socket_path(root).ok_or("no private socket directory")?;
    let stream = UnixStream::connect(&path).map_err(|e| format!("no language server running ({e})"))?;
    // A server whose caches aren't warm for these crates yet can take a while.
    stream.set_read_timeout(Some(std::time::Duration::from_secs(120))).map_err(|e| e.to_string())?;
    let request = Request { root: root.to_path_buf(), queries: queries.to_vec() };
    exchange(&stream, &mut BufReader::new(&stream), &request)
}

#[cfg(not(unix))]
pub fn query_socket(_: &Path, _: &[Query]) -> Result<Vec<Resolution>, String> {
    Err("sharing needs Unix sockets".into())
}

/// The `cargo-modernize-ra` binary: `$CARGO_MODERNIZE_RA`, next to this executable, or
/// on `PATH`.
pub fn find_helper() -> Option<PathBuf> {
    let name = format!("cargo-modernize-ra{}", std::env::consts::EXE_SUFFIX);
    if let Some(p) = std::env::var_os("CARGO_MODERNIZE_RA") {
        return Some(PathBuf::from(p)).filter(|p| p.is_file());
    }
    let sibling = std::env::current_exe().ok()?.with_file_name(&name);
    if sibling.is_file() {
        return Some(sibling);
    }
    std::env::split_paths(&std::env::var_os("PATH")?).map(|d| d.join(&name)).find(|p| p.is_file())
}

/// A `cargo-modernize-ra --stdio` process with rust-analyzer loaded for one workspace.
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
        let request = Request { root: root.to_path_buf(), queries: queries.to_vec() };
        exchange(&mut self.stdin, &mut self.stdout, &request)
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
    helper: RefCell<Option<Helper>>,
    pub via: std::cell::Cell<Via>,
}

impl Remote {
    pub fn new(root: &Path, program: Option<PathBuf>) -> Self {
        Self { root: root.to_path_buf(), program, helper: RefCell::new(None), via: std::cell::Cell::new(Via::Nothing) }
    }

    /// Can anything answer? A running language server, or a helper to start.
    pub fn available(&self) -> bool {
        self.program.is_some() || query_socket(&self.root, &[]).is_ok()
    }
}

impl Resolver for Remote {
    fn resolve(&self, queries: &[Query]) -> Vec<Resolution> {
        if let Ok(answers) = query_socket(&self.root, queries) {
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
