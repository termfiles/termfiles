//! Talking to a running termfiles from outside: `termfiles msg`.
//!
//! Each running termfiles listens on a Unix socket of its own,
//! `$XDG_RUNTIME_DIR/termfiles/<pid>.sock`, so any number can run, under the
//! same layout or not, without one taking another's place. `termfiles msg`
//! finds them by listing that directory and asking each which layout it is
//! running, and sends to the one it was pointed at.
//!
//! The exchange is one line each way, both JSON so that any argument —
//! a path with spaces, a name with quotes — goes through as it is:
//!
//! ```text
//! → ["action", "workspace::NewTerminal"]
//! ← {"ok":true,"output":""}
//! ```
//!
//! A message is a list of words, the first naming what is asked for. `info`
//! is answered by the listening thread itself, so it works while the window
//! is busy; everything else is handed to the window and answered from there.

use std::io::{BufRead, BufReader, Write};
use std::os::unix::fs::DirBuilderExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::time::Duration;

use serde::{Deserialize, Serialize};

/// How long either side waits for the other before giving up.
const TIMEOUT: Duration = Duration::from_secs(5);

/// What a message got back: its output, or what went wrong.
pub type Reply = Result<String, String>;

/// Where the sockets are: `$XDG_RUNTIME_DIR/termfiles`. The runtime
/// directory is the user's own and goes away at logout, which is what a
/// socket wants; without one there is nowhere safe to put it.
pub fn socket_dir() -> Option<PathBuf> {
    std::env::var_os("XDG_RUNTIME_DIR")
        .filter(|dir| !dir.is_empty())
        .map(|dir| PathBuf::from(dir).join("termfiles"))
}

/// A running termfiles, as it describes itself.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "kebab-case")]
pub struct Info {
    pub pid: u32,
    /// The layout's name: its file's name without `.toml`, `default` for the
    /// built-in one.
    pub layout: String,
    pub app_id: String,
}

#[derive(Serialize, Deserialize)]
struct WireReply {
    ok: bool,
    output: String,
}

impl From<&Reply> for WireReply {
    fn from(reply: &Reply) -> Self {
        match reply {
            Ok(output) => Self {
                ok: true,
                output: output.clone(),
            },
            Err(error) => Self {
                ok: false,
                output: error.clone(),
            },
        }
    }
}

/// A message for the window, and where its reply goes.
pub struct Request {
    pub args: Vec<String>,
    reply: flume::Sender<Reply>,
}

impl Request {
    pub fn answer(self, reply: Reply) {
        // The asker may have given up waiting; then nobody is listening.
        let _ = self.reply.send(reply);
    }
}

/// The socket this process listens on. Dropping it takes the socket away.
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

/// Start listening in `dir` as `info` says, on a thread of its own. Every
/// message but `info` arrives on the returned channel, to be answered there.
pub fn listen(dir: &Path, info: Info) -> std::io::Result<(Server, flume::Receiver<Request>)> {
    std::fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let path = dir.join(format!("{}.sock", info.pid));
    // Left by an earlier process that had this pid and did not get to clean
    // up: nothing can be listening on it, since that pid is this process.
    let _ = std::fs::remove_file(&path);
    let listener = UnixListener::bind(&path)?;
    let server = Server { path };

    let (requests, received) = flume::unbounded();
    std::thread::Builder::new()
        .name("termfiles-ipc".into())
        .spawn(move || {
            for stream in listener.incoming() {
                match stream {
                    Ok(stream) => serve(stream, &info, &requests),
                    Err(err) => log::warn!("ipc: {err}"),
                }
            }
        })?;
    Ok((server, received))
}

/// Answer one connection: one message, one reply.
fn serve(stream: UnixStream, info: &Info, requests: &flume::Sender<Request>) {
    let _ = stream.set_read_timeout(Some(TIMEOUT));
    let _ = stream.set_write_timeout(Some(TIMEOUT));
    let mut line = String::new();
    let reply = match BufReader::new(&stream).read_line(&mut line) {
        Err(err) => Err(format!("could not read the message: {err}")),
        Ok(_) => match serde_json::from_str::<Vec<String>>(&line) {
            Err(err) => Err(format!("a message is a JSON list of strings: {err}")),
            Ok(args) if args.is_empty() => Err("the message is empty".into()),
            Ok(args) if args == ["info"] => {
                serde_json::to_string(info).map_err(|err| err.to_string())
            }
            Ok(args) => {
                let (reply, answer) = flume::bounded(1);
                if requests.send(Request { args, reply }).is_err() {
                    Err("the window has closed".into())
                } else {
                    answer
                        .recv_timeout(TIMEOUT)
                        .unwrap_or_else(|_| Err("the window did not answer".into()))
                }
            }
        },
    };
    let mut text = serde_json::to_string(&WireReply::from(&reply)).unwrap_or_default();
    text.push('\n');
    let _ = (&stream).write_all(text.as_bytes());
}

/// Send one message to the socket at `path` and wait for its reply.
pub fn send(path: &Path, args: &[String]) -> std::io::Result<Reply> {
    let mut stream = UnixStream::connect(path)?;
    stream.set_read_timeout(Some(TIMEOUT))?;
    stream.set_write_timeout(Some(TIMEOUT))?;
    let mut text = serde_json::to_string(args)?;
    text.push('\n');
    stream.write_all(text.as_bytes())?;
    let mut line = String::new();
    BufReader::new(&stream).read_line(&mut line)?;
    let reply: WireReply = serde_json::from_str(&line)?;
    Ok(if reply.ok {
        Ok(reply.output)
    } else {
        Err(reply.output)
    })
}

/// A running termfiles and the socket to reach it at.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Instance {
    pub info: Info,
    pub socket: PathBuf,
}

/// Every termfiles listening in `dir`, by pid. A socket nobody answers on is
/// left from a process that ended without cleaning up, and is removed.
pub fn instances(dir: &Path) -> Vec<Instance> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut found: Vec<Instance> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.extension().is_some_and(|ext| ext == "sock"))
        .filter_map(|socket| match send(&socket, &["info".to_string()]) {
            Ok(Ok(info)) => Some(Instance {
                info: serde_json::from_str(&info).ok()?,
                socket,
            }),
            Ok(Err(_)) => None,
            Err(err) => {
                if err.kind() == std::io::ErrorKind::ConnectionRefused {
                    let _ = std::fs::remove_file(&socket);
                }
                None
            }
        })
        .collect();
    found.sort_by_key(|instance| instance.info.pid);
    found
}

/// The one instance `to` names — a pid or a layout name — or, with no `to`,
/// the only one running.
pub fn pick<'a>(instances: &'a [Instance], to: Option<&str>) -> Result<&'a Instance, String> {
    let matching: Vec<&Instance> = match to {
        None => instances.iter().collect(),
        Some(to) => instances
            .iter()
            .filter(|instance| instance.info.layout == to || instance.info.pid.to_string() == to)
            .collect(),
    };
    match (matching.as_slice(), to) {
        ([one], _) => Ok(one),
        ([], None) => Err("no termfiles is running".into()),
        ([], Some(to)) => Err(format!("no running termfiles has the layout or pid {to:?}")),
        (several, _) => {
            let names: Vec<String> = several
                .iter()
                .map(|instance| format!("{} ({})", instance.info.pid, instance.info.layout))
                .collect();
            Err(format!(
                "{} termfiles are running: {}; pick one with --to <pid>",
                several.len(),
                names.join(", ")
            ))
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Info, Instance, Request, instances, listen, pick, send};
    use std::path::PathBuf;

    fn scratch_dir(name: &str) -> PathBuf {
        // Short: a socket's path has to fit in about a hundred bytes.
        let dir = std::env::temp_dir().join(format!("tf-ipc-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    fn info(pid: u32, layout: &str) -> Info {
        Info {
            pid,
            layout: layout.into(),
            app_id: "termfiles".into(),
        }
    }

    /// Answer every request on `requests` with `answer`, on a thread.
    fn answer_with(
        requests: flume::Receiver<Request>,
        answer: impl Fn(&[String]) -> Result<String, String> + Send + 'static,
    ) {
        std::thread::spawn(move || {
            for request in requests.iter() {
                let reply = answer(&request.args);
                request.answer(reply);
            }
        });
    }

    #[test]
    fn a_message_reaches_the_window_and_its_reply_comes_back() {
        let dir = scratch_dir("roundtrip");
        let (server, requests) = listen(&dir, info(42, "default")).unwrap();
        answer_with(requests, |args| match args {
            [word, rest @ ..] if word == "echo" => Ok(rest.join(" ")),
            _ => Err("unknown".into()),
        });

        let args = |words: &[&str]| {
            words
                .iter()
                .map(|word| word.to_string())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            send(server.path(), &args(&["echo", "a \"b\"", "c d"])).unwrap(),
            Ok("a \"b\" c d".into()),
            "arguments go through as they are"
        );
        assert_eq!(
            send(server.path(), &args(&["nope"])).unwrap(),
            Err("unknown".into())
        );
    }

    /// Instances are found by asking each socket; one nobody listens on is
    /// cleaned away.
    #[test]
    fn instances_are_listed_and_a_dead_socket_is_removed() {
        let dir = scratch_dir("list");
        let (first, _requests) = listen(&dir, info(7, "dropdown")).unwrap();
        let (second, _more) = listen(&dir, info(3, "default")).unwrap();
        // A socket whose listener has exited, as after a crash.
        let dead = dir.join("99.sock");
        drop(std::os::unix::net::UnixListener::bind(&dead).unwrap());

        let found = instances(&dir);
        assert_eq!(
            found,
            vec![
                Instance {
                    info: info(3, "default"),
                    socket: second.path().to_owned(),
                },
                Instance {
                    info: info(7, "dropdown"),
                    socket: first.path().to_owned(),
                },
            ]
        );
        assert!(!dead.exists(), "the dead socket is removed");

        drop(first);
        assert!(
            !dir.join("7.sock").exists(),
            "a server takes its socket away"
        );
    }

    #[test]
    fn an_instance_is_picked_by_layout_or_pid() {
        let running = |list: &[(u32, &str)]| -> Vec<Instance> {
            list.iter()
                .map(|(pid, layout)| Instance {
                    info: info(*pid, layout),
                    socket: PathBuf::new(),
                })
                .collect()
        };
        let one = running(&[(5, "default")]);
        assert_eq!(pick(&one, None).unwrap().info.pid, 5, "the only one");

        let two = running(&[(5, "default"), (6, "dropdown")]);
        assert!(pick(&two, None).unwrap_err().contains("--to"));
        assert_eq!(pick(&two, Some("dropdown")).unwrap().info.pid, 6);
        assert_eq!(pick(&two, Some("5")).unwrap().info.pid, 5);
        assert!(pick(&two, Some("other")).is_err());
        assert!(pick(&[], None).unwrap_err().contains("no termfiles"));

        let twins = running(&[(5, "default"), (6, "default")]);
        assert!(
            pick(&twins, Some("default"))
                .unwrap_err()
                .contains("--to <pid>"),
            "two with the same layout need a pid"
        );
    }
}
