//! One warm rust-analyzer per workspace, shared over a Unix socket.
//!
//! The language server keeps rust-analyzer loaded; [`serve`] lets it answer resolver
//! queries for other processes (the protocol and the client side are in
//! [`cargo_modernize::remote`], so a CLI without rust-analyzer can ask too). Answers are
//! for the files as they are on disk.

use cargo_modernize::resolve::{Query, Resolution};
use std::path::{Path, PathBuf};

pub use cargo_modernize::remote::{query_socket as query, socket_path};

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

/// Answer one request line with `handler`. Shared by the socket server and `--stdio`.
pub fn answer(
    line: &str,
    root: &Path,
    handler: &dyn Fn(Vec<Query>) -> Result<Vec<Resolution>, String>,
) -> String {
    use cargo_modernize::remote::{Request, Response};
    let response = match serde_json::from_str::<Request>(line) {
        Ok(req) if req.root == root => match handler(req.queries) {
            Ok(answers) => Response::Answers(answers),
            Err(why) => Response::Declined(why),
        },
        Ok(req) => Response::Declined(format!("this resolver is for {}, not {}", root.display(), req.root.display())),
        Err(e) => Response::Declined(format!("bad request: {e}")),
    };
    let mut out = serde_json::to_string(&response).unwrap_or_default();
    out.push('\n');
    out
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
                if BufReader::new(&stream).read_line(&mut line).is_ok() {
                    let _ = (&stream).write_all(answer(&line, &root, &*handler).as_bytes());
                }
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

        let item = Resolution::Item { path: None };
        let server = serve(&root, move |queries| Ok(queries.iter().map(|_| Resolution::Item { path: None }).collect())).unwrap();
        assert_eq!(query(&root, std::slice::from_ref(&q)).unwrap(), vec![item]);
        assert!(serve(&root, |_| Err("second".into())).is_err(), "a live server keeps its socket");

        drop(server);
        assert!(query(&root, &[q]).is_err(), "the socket goes with the server");
    }
}
