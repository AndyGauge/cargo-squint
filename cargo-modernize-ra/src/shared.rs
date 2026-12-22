//! One warm rust-analyzer per workspace, shared over a Unix socket.
//!
//! The language server keeps rust-analyzer loaded; [`serve`] lets it answer resolver
//! queries for other processes, and [`query`] is how a command-line run asks before
//! paying seconds to load its own. Answers are for the files as they are on disk.
//!
//! The socket lives in a per-user directory (`$XDG_RUNTIME_DIR`, else the temp dir) that
//! must be private (no group/other access), named by a hash of the workspace root.

use cargo_modernize::resolve::{Query, Resolution};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

#[derive(Serialize, Deserialize)]
struct Request {
    root: PathBuf,
    queries: Vec<Query>,
}

#[derive(Serialize, Deserialize)]
enum Response {
    Answers(Vec<Resolution>),
    /// The server can't answer soundly (e.g. the workspace changed since it loaded).
    Declined(String),
}

/// Where the server for the workspace at `root` listens.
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

/// Ask the server for `root`. `Err` says why not (no server, declined, or I/O); the
/// caller then loads rust-analyzer itself.
#[cfg(unix)]
pub fn query(root: &Path, queries: &[Query]) -> Result<Vec<Resolution>, String> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::UnixStream;
    let path = socket_path(root).ok_or("no private socket directory")?;
    let mut stream = UnixStream::connect(&path).map_err(|e| format!("no language server running ({e})"))?;
    // A server whose caches aren't warm for these crates yet can take a while.
    stream.set_read_timeout(Some(std::time::Duration::from_secs(120))).map_err(|e| e.to_string())?;
    let mut line = serde_json::to_string(&Request { root: root.to_path_buf(), queries: queries.to_vec() })
        .map_err(|e| e.to_string())?;
    line.push('\n');
    stream.write_all(line.as_bytes()).map_err(|e| e.to_string())?;
    let mut reply = String::new();
    BufReader::new(stream).read_line(&mut reply).map_err(|e| e.to_string())?;
    match serde_json::from_str(&reply).map_err(|e| e.to_string())? {
        Response::Answers(answers) if answers.len() == queries.len() => Ok(answers),
        Response::Answers(_) => Err("wrong number of answers".into()),
        Response::Declined(why) => Err(why),
    }
}

#[cfg(not(unix))]
pub fn query(_: &Path, _: &[Query]) -> Result<Vec<Resolution>, String> {
    Err("sharing needs Unix sockets".into())
}

/// Removes the socket when the server stops.
pub struct Server {
    path: PathBuf,
}

impl Server {
    pub fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.path);
    }
}

/// Answer queries for the workspace at `root` with `handler`, on background threads.
/// Fails if another live server already has the socket.
#[cfg(unix)]
pub fn serve(
    root: &Path,
    handler: impl Fn(Vec<Query>) -> Result<Vec<Resolution>, String> + Send + Sync + 'static,
) -> std::io::Result<Server> {
    use std::io::{BufRead, BufReader, Write};
    use std::os::unix::net::{UnixListener, UnixStream};
    let path = socket_path(root).ok_or_else(|| std::io::Error::other("no private socket directory"))?;
    if UnixStream::connect(&path).is_ok() {
        return Err(std::io::Error::new(std::io::ErrorKind::AddrInUse, "another language server shares this workspace"));
    }
    let _ = std::fs::remove_file(&path); // left by a server that died
    let listener = UnixListener::bind(&path)?;
    let root = root.to_path_buf();
    let handler = std::sync::Arc::new(handler);
    std::thread::Builder::new().name("ra-share".into()).spawn(move || {
        for stream in listener.incoming().flatten() {
            let (handler, root) = (handler.clone(), root.clone());
            std::thread::spawn(move || {
                let mut line = String::new();
                if BufReader::new(&stream).read_line(&mut line).is_err() {
                    return;
                }
                let response = match serde_json::from_str::<Request>(&line) {
                    Ok(req) if req.root == root => match handler(req.queries) {
                        Ok(answers) => Response::Answers(answers),
                        Err(why) => Response::Declined(why),
                    },
                    Ok(req) => Response::Declined(format!("this server is for {}, not {}", root.display(), req.root.display())),
                    Err(e) => Response::Declined(format!("bad request: {e}")),
                };
                let mut out = serde_json::to_string(&response).unwrap_or_default();
                out.push('\n');
                let _ = (&stream).write_all(out.as_bytes());
            });
        }
    })?;
    Ok(Server { path })
}

#[cfg(not(unix))]
pub fn serve(
    _: &Path,
    _: impl Fn(Vec<Query>) -> Result<Vec<Resolution>, String> + Send + Sync + 'static,
) -> std::io::Result<Server> {
    Err(std::io::Error::other("sharing needs Unix sockets"))
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;

    #[test]
    fn round_trip_and_one_server_per_workspace() {
        let root = std::env::temp_dir().join(format!("modernize-share-test-{}", std::process::id()));
        let q = Query { file: root.join("src/lib.rs"), line: 3, column: 7 };
        assert!(query(&root, std::slice::from_ref(&q)).is_err(), "nothing serves yet");

        let server = serve(&root, |queries| Ok(queries.iter().map(|_| Resolution::NotAFunction).collect())).unwrap();
        assert_eq!(query(&root, std::slice::from_ref(&q)).unwrap(), vec![Resolution::NotAFunction]);
        assert!(serve(&root, |_| Err("second".into())).is_err(), "a live server keeps its socket");

        drop(server);
        assert!(query(&root, &[q]).is_err(), "the socket goes with the server");
    }
}
