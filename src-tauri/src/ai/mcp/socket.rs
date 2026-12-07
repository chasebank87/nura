//! The relay's Unix socket, and the only code that names one (`privacy.rs`). Nura listens on
//! `<app folder>/mcp/nura.sock`: the folder is mode 0700 and the socket 0600, so only this user's processes
//! reach it. `nura-mcp` connects to it. Nothing here listens on a network or opens a port.
//!
//! The traffic is newline-delimited JSON-RPC: `nura/hello` first, with the signer of the app that launched
//! the helper, then one `tools/call` per call. Lines are capped at 1 MiB.

use std::{
    fs,
    io::{self, BufRead, BufReader, Read, Write},
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, PermissionsExt},
        io::{AsRawFd, RawFd},
        net::{UnixListener, UnixStream},
    },
    path::{Path, PathBuf},
    sync::Arc,
    thread,
};

use chrono::NaiveDate;
use serde_json::{Value, json};

use super::{Ask, Call, Client, Hello, Limits, Reply, Session, signer};
use crate::ai::{sent::Db, tools::Tool};

/// The app's bundle identifier, which names its folder under Application Support.
pub const IDENTIFIER: &str = "com.chasebank87.nura";
const FOLDER: &str = "mcp";
const NAME: &str = "nura.sock";
/// The longest line either side reads.
const MAX_LINE: usize = 1 << 20;

/// The socket's folder inside the app folder.
pub fn folder(app_dir: &Path) -> PathBuf {
    app_dir.join(FOLDER)
}

pub fn path(app_dir: &Path) -> PathBuf {
    folder(app_dir).join(NAME)
}

/// The app folder the helper looks in: `~/Library/Application Support/<identifier>`. A debug build takes
/// `NURA_DATA_DIR` first, as the app does.
pub fn app_dir() -> Option<PathBuf> {
    #[cfg(debug_assertions)]
    if let Some(dir) = std::env::var_os("NURA_DATA_DIR") {
        return Some(dir.into());
    }
    let home = std::env::var_os("HOME")?;
    Some(PathBuf::from(home).join("Library/Application Support").join(IDENTIFIER))
}

/// Makes the folder, owned by this user and mode 0700, and binds the socket with mode 0600. A socket an
/// earlier run left behind is removed first; only one Nura runs at a time (`Vault::new`).
pub fn bind(app_dir: &Path) -> io::Result<UnixListener> {
    let dir = folder(app_dir);
    fs::DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    let meta = fs::symlink_metadata(&dir)?;
    // SAFETY: getuid has no preconditions.
    if !meta.is_dir() || meta.uid() != unsafe { libc::getuid() } {
        return Err(io::Error::other("the socket folder isn't this user's"));
    }
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    let path = dir.join(NAME);
    match fs::remove_file(&path) {
        Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
        _ => {}
    }
    let listener = UnixListener::bind(&path)?;
    fs::set_permissions(&path, fs::Permissions::from_mode(0o600))?;
    Ok(listener)
}

/// Decides whether the process on the other end of a connection is Nura's own helper.
pub trait Peers: Send + Sync {
    fn ours(&self, connection: RawFd) -> bool;
}

/// The real check: the peer's audit token, from the socket, names code signed with Nura's team.
pub struct Signed;

impl Peers for Signed {
    fn ours(&self, connection: RawFd) -> bool {
        let mut token = [0u8; 32];
        let mut len = token.len() as libc::socklen_t;
        // SAFETY: the buffer and its length are valid for the call.
        let got = unsafe {
            libc::getsockopt(
                connection,
                libc::SOL_LOCAL,
                libc::LOCAL_PEERTOKEN,
                token.as_mut_ptr().cast(),
                &mut len,
            )
        };
        got == 0 && len as usize == token.len() && signer::ours(&token)
    }
}

/// What the app needs to answer calls.
pub struct Server<D: Db + Send + Sync + 'static> {
    pub db: Arc<D>,
    pub ask: Arc<dyn Ask>,
    pub peers: Arc<dyn Peers>,
    pub limits: Limits,
    pub registry: &'static [Tool],
    /// Unix seconds and the local day of a call.
    pub clock: fn() -> (i64, NaiveDate),
}

/// The real clock.
pub fn clock() -> (i64, NaiveDate) {
    (chrono::Local::now().timestamp(), crate::records::today())
}

/// Accepts connections on a thread of its own, and answers each on its own thread.
pub fn serve<D: Db + Send + Sync + 'static>(listener: UnixListener, server: Arc<Server<D>>) {
    thread::spawn(move || {
        for stream in listener.incoming() {
            let Ok(stream) = stream else { continue };
            let server = Arc::clone(&server);
            thread::spawn(move || {
                let _ = answer(stream, &server);
            });
        }
    });
}

/// Reads one line of at most `MAX_LINE` bytes. `None` at the end of the stream or past the cap.
fn line(reader: &mut impl BufRead) -> io::Result<Option<Vec<u8>>> {
    let mut buffer = vec![];
    reader.take(MAX_LINE as u64 + 1).read_until(b'\n', &mut buffer)?;
    if buffer.last() != Some(&b'\n') {
        return Ok(None);
    }
    buffer.pop();
    Ok(Some(buffer))
}

fn result(id: &Value, result: Value) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "result": result })
}

fn failure(id: &Value, code: i32, message: &str) -> Value {
    json!({ "jsonrpc": "2.0", "id": id, "error": { "code": code, "message": message } })
}

/// Answers one helper until it hangs up.
fn answer<D: Db + Send + Sync + 'static>(stream: UnixStream, server: &Server<D>) -> io::Result<()> {
    let trusted = server.peers.ours(stream.as_raw_fd());
    let mut writer = stream.try_clone()?;
    let mut reader = BufReader::new(stream);
    let mut session: Option<Session> = None;
    let key = uuid::Uuid::new_v4().to_string();
    while let Some(bytes) = line(&mut reader)? {
        let Ok(message) = serde_json::from_slice::<Value>(&bytes) else {
            writer.write_all(format!("{}\n", failure(&Value::Null, -32700, "parse error")).as_bytes())?;
            continue;
        };
        let id = message.get("id").cloned().unwrap_or(Value::Null);
        let params = message.get("params").cloned().unwrap_or(Value::Null);
        let reply = match (message["method"].as_str(), &mut session) {
            (Some("nura/hello"), _) => match serde_json::from_value::<Hello>(params) {
                Ok(hello) => {
                    session = Some(Session::new(Client::of(&hello, trusted, &key)));
                    result(&id, json!({}))
                }
                Err(_) => failure(&id, -32602, "invalid params"),
            },
            (Some("tools/call"), Some(session)) => {
                let name = params["name"].as_str().unwrap_or_default().to_owned();
                let args = params.get("arguments").cloned().unwrap_or(Value::Null);
                let (now, today) = (server.clock)();
                let at = Call {
                    registry: server.registry,
                    ask: server.ask.as_ref(),
                    limits: &server.limits,
                    now,
                    today,
                };
                let reply = super::call(server.db.as_ref(), &at, session, &name, args);
                result(&id, serde_json::to_value(reply).unwrap_or(Value::Null))
            }
            (Some("tools/call"), None) => failure(&id, -32600, "say nura/hello first"),
            _ => failure(&id, -32601, "method not found"),
        };
        writer.write_all(format!("{reply}\n").as_bytes())?;
    }
    Ok(())
}

// MARK: the helper's end

/// The helper's connection to the app.
pub struct Link {
    reader: tokio::io::BufReader<tokio::net::unix::OwnedReadHalf>,
    writer: tokio::net::unix::OwnedWriteHalf,
    next: u64,
}

impl Link {
    /// Connects and says hello. Fails when the app isn't running.
    pub async fn open(path: &Path, hello: &Hello) -> io::Result<Link> {
        let (read, writer) = tokio::net::UnixStream::connect(path).await?.into_split();
        let mut link = Link { reader: tokio::io::BufReader::new(read), writer, next: 0 };
        let answered = link.request("nura/hello", serde_json::to_value(hello)?).await?;
        if answered.get("result").is_none() {
            return Err(io::Error::other("the app refused the hello"));
        }
        Ok(link)
    }

    async fn request(&mut self, method: &str, params: Value) -> io::Result<Value> {
        use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt};
        self.next += 1;
        let message = json!({ "jsonrpc": "2.0", "id": self.next, "method": method, "params": params });
        self.writer.write_all(format!("{message}\n").as_bytes()).await?;
        let mut buffer = vec![];
        (&mut self.reader).take(MAX_LINE as u64 + 1).read_until(b'\n', &mut buffer).await?;
        if buffer.last() != Some(&b'\n') {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        Ok(serde_json::from_slice(&buffer)?)
    }

    /// Relays one call.
    pub async fn call(&mut self, name: &str, arguments: Value) -> io::Result<Reply> {
        let answered = self.request("tools/call", json!({ "name": name, "arguments": arguments })).await?;
        Ok(serde_json::from_value(answered["result"].clone())?)
    }
}
