//! The way in from outside: an SSH tunnel to an intergate (github.com/jgermade/intergate),
//! which gives the web manager a subdomain and asks visitors to sign in there.
//!
//! Visitors are not asked for the PIN, so nothing is answered until intergate says that the
//! subdomain is private. That is known when connecting; later, a look from outside every
//! minute tells whether it went public, and connecting again now and then, the rest.

use std::fs;
use std::io::{self, BufRead, BufReader, Read};
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::sync::{Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// The downloader's, as the system has none.
const CERTIFICATES: &str = "/media/fat/Scripts/.config/downloader/cacert.pem";
const LOOK: Duration = Duration::from_secs(60);
const AGAIN: Duration = Duration::from_secs(30 * 60);
const QUIET: Duration = Duration::from_secs(120);
const AT_LAST: Duration = Duration::from_secs(2 * 60 * 60);

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum State {
    Off,
    Connecting,
    On,
    /// The dashboard or its SSH port do not answer.
    Unreachable,
    /// The key of this MiSTer is not on the subdomain.
    KeyRefused,
    NotPrivate,
    Failed,
}

impl State {
    pub fn name(self) -> &'static str {
        match self {
            State::Off => "off",
            State::Connecting => "connecting",
            State::On => "on",
            State::Unreachable => "unreachable",
            State::KeyRefused => "key",
            State::NotPrivate => "not-private",
            State::Failed => "failed",
        }
    }
}

struct Now {
    /// Goes up when the address changes.
    turn: u64,
    stopped: bool,
    state: State,
}

pub struct Remote {
    root: PathBuf,
    now: Mutex<Now>,
    changed: Condvar,
    open: AtomicBool,
    /// What only this program answers, to know its page when it is seen from outside.
    nonce: String,
    started: Instant,
    /// Seconds from the start to the last request that came this way.
    used: AtomicU64,
}

/// `mister.gate.example.com`: the tunnel "mister" of the dashboard at `gate.example.com`.
#[derive(Clone, PartialEq, Debug)]
pub struct Address {
    pub host: String,
    name: String,
    gate: String,
    scheme: &'static str,
}

impl Address {
    /// Also as copied from the browser. Only a gate on this same machine may do without HTTPS.
    pub fn parse(text: &str) -> Option<Address> {
        let text = text.trim().to_ascii_lowercase();
        let host = text.split_once("://").map_or(text.as_str(), |(_, rest)| rest);
        let host = host.split('/').next()?.to_string();
        let local = host.split(':').next()?.ends_with(".localhost");
        let label = |part: &str| {
            let fine = |c: char| c.is_ascii_alphanumeric() || c == '-';
            !part.is_empty() && !part.starts_with('-') && part.chars().all(fine)
        };
        let (plain, port) = host.split_once(':').unwrap_or((&host, "443"));
        let named = plain.split('.').count() >= 3 && plain.split('.').all(label);
        if !named || port.parse::<u16>().is_err() || (host.contains(':') && !local) {
            return None;
        }
        let (name, gate) = host.split_once('.')?;
        let scheme = if local { "http" } else { "https" };
        Some(Address { name: name.into(), gate: gate.into(), scheme, host })
    }

    fn url(&self, host: &str, path: &str) -> String {
        format!("{}://{host}{path}", self.scheme)
    }
}

/// Stops the program it holds when it goes.
struct Running(Child);

impl Drop for Running {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

enum Said {
    Access(String),
    Gone,
}

impl Remote {
    pub fn new(root: &Path, nonce: String) -> Remote {
        Remote {
            root: root.to_path_buf(),
            now: Mutex::new(Now { turn: 0, stopped: false, state: State::Off }),
            changed: Condvar::new(),
            open: AtomicBool::new(false),
            nonce,
            started: Instant::now(),
            used: AtomicU64::new(0),
        }
    }

    fn now(&self) -> MutexGuard<'_, Now> {
        self.now.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn file(&self, name: &str) -> PathBuf {
        self.root.join("mistry").join(name)
    }

    pub fn state(&self) -> State {
        self.now().state
    }

    pub fn address(&self) -> Option<Address> {
        Address::parse(&fs::read_to_string(self.file("web_domain")).ok()?)
    }

    /// Where it is reached from now on, or nowhere.
    pub fn set_address(&self, address: Option<&Address>) -> io::Result<()> {
        match address {
            Some(address) => fs::write(self.file("web_domain"), format!("{}\n", address.host))?,
            None => match fs::remove_file(self.file("web_domain")) {
                Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
                _ => {}
            },
        }
        self.open.store(false, Ordering::SeqCst);
        let mut now = self.now();
        now.turn += 1;
        now.state = if address.is_some() { State::Connecting } else { State::Off };
        self.changed.notify_all();
        Ok(())
    }

    pub fn stop(&self) {
        self.open.store(false, Ordering::SeqCst);
        self.now().stopped = true;
        self.changed.notify_all();
    }

    /// What to answer a request that came through the tunnel: nothing else than this, or go on.
    pub fn stops(&self, path: &str, host: &str) -> Option<(u16, &str)> {
        if path == "/api/hello" {
            return Some((200, &self.nonce));
        }
        let ours = self.address().is_some_and(|a| a.host.eq_ignore_ascii_case(host));
        if !ours || !self.open.load(Ordering::SeqCst) {
            return Some((503, "closed"));
        }
        self.used.store(self.started.elapsed().as_secs(), Ordering::Relaxed);
        None
    }

    /// The public half of the key of this MiSTer, made the first time.
    pub fn key(&self) -> io::Result<String> {
        let (private, public) = (self.file("web_key"), self.file("web_key.pub"));
        if !private.exists() || !public.exists() {
            let folder = Private::new("key")?;
            let made = folder.0.join("key");
            let done = Command::new("ssh-keygen")
                .args(["-q", "-t", "ed25519", "-N", "", "-C", "mistry", "-f"])
                .arg(&made)
                .stdin(Stdio::null())
                .status()?;
            if !done.success() {
                return Err(io::Error::other("ssh-keygen failed"));
            }
            fs::copy(made.with_extension("pub"), &public)?;
            fs::copy(&made, &private)?;
        }
        Ok(fs::read_to_string(public)?.trim().to_string())
    }

    /// Keeps the tunnel to `port` of this machine open for as long as there is an address.
    pub fn run(&self, port: u16) {
        let mut pause = 0;
        loop {
            let (turn, stopped) = {
                let now = self.now();
                (now.turn, now.stopped)
            };
            if stopped {
                return;
            }
            let address = self.address();
            let mut wait = Duration::MAX;
            if let Some(address) = address {
                let began = Instant::now();
                let end = self.connect(&address, port, turn).unwrap_or_else(|e| {
                    eprintln!("remote access: {e}");
                    State::Failed
                });
                self.open.store(false, Ordering::SeqCst);
                pause = if began.elapsed() > LOOK { 2 } else { (pause * 2).clamp(5, 60) };
                wait = Duration::from_secs(pause);
                self.tell(turn, end);
            } else {
                self.tell(turn, State::Off);
            }
            let now = self.now();
            let still = |now: &mut Now| now.turn == turn && !now.stopped;
            let now = if wait == Duration::MAX {
                self.changed.wait_while(now, still).unwrap_or_else(|e| e.into_inner())
            } else {
                self.changed.wait_timeout_while(now, wait, still).unwrap_or_else(|e| e.into_inner()).0
            };
            if now.turn != turn {
                pause = 0;
            }
        }
    }

    fn tell(&self, turn: u64, state: State) {
        let mut now = self.now();
        if now.turn == turn {
            now.state = state;
        }
    }

    /// One connection, until it ends. Says why it did.
    fn connect(&self, address: &Address, port: u16, turn: u64) -> io::Result<State> {
        self.key()?;
        let Some(info) = fetch(&address.url(&address.gate, "/client.json")) else { return Ok(State::Unreachable) };
        let plain = |text: &String| text.chars().all(|c| c.is_ascii_alphanumeric() || " .:+/=[]_-".contains(c));
        let server = field(&info, "server").filter(plain);
        let print = field(&info, "host_key").filter(plain);
        let (Some(server), Some(print)) = (server, print) else { return Ok(State::Unreachable) };
        let Some((host, ssh_port)) = server.rsplit_once(':') else { return Ok(State::Unreachable) };
        let host = host.trim_matches(['[', ']']);
        if host.is_empty() || host.starts_with('-') || ssh_port.parse::<u16>().is_err() {
            return Ok(State::Unreachable);
        }

        let Some(host_key) = host_key(host, ssh_port, &print)? else { return Ok(State::Unreachable) };
        // ssh refuses a key that others may read, and on the card anybody may.
        let folder = Private::new("ssh")?;
        let key = folder.0.join("key");
        fs::copy(self.file("web_key"), &key)?;
        fs::set_permissions(&key, fs::Permissions::from_mode(0o600))?;
        let known = folder.0.join("known");
        fs::write(&known, format!("gate {host_key}\n"))?;
        let mut command = Command::new("ssh");
        for option in [
            "BatchMode=yes",
            "IdentitiesOnly=yes",
            "PreferredAuthentications=publickey",
            "StrictHostKeyChecking=yes",
            "GlobalKnownHostsFile=/dev/null",
            "HostKeyAlias=gate",
            "ExitOnForwardFailure=yes",
            "ConnectTimeout=15",
            "ServerAliveInterval=20",
            "ServerAliveCountMax=3",
            "LogLevel=ERROR",
        ] {
            command.args(["-o", option]);
        }
        command.arg("-o").arg(format!("UserKnownHostsFile={}", known.display()));
        command.args(["-T", "-F", "/dev/null", "-p", ssh_port, "-l", &address.name, "-i"]).arg(&key);
        command.arg("-R").arg(format!("{}:80:127.0.0.1:{port}", address.name)).arg(host);
        command.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped());
        #[cfg(target_os = "linux")]
        // SAFETY: a plain call. The tunnel ends with this program, however that ends.
        unsafe {
            command.pre_exec(|| {
                libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM);
                Ok(())
            });
        }
        #[cfg(not(target_os = "linux"))]
        command.process_group(0);
        let mut ssh = Running(command.spawn()?);
        let (out, errors) = (ssh.0.stdout.take(), ssh.0.stderr.take());
        let (say, said) = mpsc::channel();
        std::thread::spawn(move || {
            // Afterwards come the requests, one per line, which have to be read all the same.
            for line in BufReader::new(out.into_iter().next().unwrap()).split(b'\n').map_while(Result::ok) {
                if let Some(rest) = line.strip_prefix(b"  access: ") {
                    let word = rest.split(|c| !c.is_ascii_alphanumeric()).next().unwrap_or_default();
                    let _ = say.send(Said::Access(String::from_utf8_lossy(word).into_owned()));
                }
            }
            let _ = say.send(Said::Gone);
        });

        let began = Instant::now();
        let mut looked = None::<Instant>;
        loop {
            match said.recv_timeout(Duration::from_millis(500)) {
                Ok(Said::Access(access)) if access == "private" => looked = Some(began),
                Ok(Said::Access(_)) => return Ok(State::NotPrivate),
                Ok(Said::Gone) | Err(RecvTimeoutError::Disconnected) => break,
                Err(RecvTimeoutError::Timeout) => {}
            }
            {
                let now = self.now();
                if now.stopped || now.turn != turn {
                    return Ok(State::Connecting);
                }
            }
            let open = self.open.load(Ordering::SeqCst);
            match looked {
                None if began.elapsed() > Duration::from_secs(30) => return Ok(State::Failed),
                Some(last) if !open || last.elapsed() > LOOK => {
                    if fetch(&address.url(&address.host, "/api/hello")).is_some_and(|text| text.contains(&self.nonce)) {
                        return Ok(State::NotPrivate);
                    }
                    looked = Some(Instant::now());
                    self.open.store(true, Ordering::SeqCst);
                    self.tell(turn, State::On);
                }
                _ => {}
            }
            let quiet = self.started.elapsed().saturating_sub(Duration::from_secs(self.used.load(Ordering::Relaxed)));
            // When nobody is using it, or in the end anyway: somebody who should not be there may be the one using it.
            if open && (began.elapsed() > AGAIN && quiet > QUIET || began.elapsed() > AT_LAST) {
                return Ok(State::Connecting);
            }
        }
        self.open.store(false, Ordering::SeqCst);
        let mut why = String::new();
        let _ = errors.map(|e| e.take(4096).read_to_string(&mut why));
        if looked.is_some() {
            return Ok(State::Connecting);
        }
        eprintln!("remote access: {}", why.trim());
        Ok(if why.contains("Permission denied") {
            State::KeyRefused
        } else if why.contains("onnection") || why.contains("resolve") || why.contains("timed out") {
            State::Unreachable
        } else {
            State::Failed
        })
    }
}

/// A folder in memory that only this program may read, deleted when it goes.
struct Private(PathBuf);

impl Private {
    fn new(name: &str) -> io::Result<Private> {
        static COUNT: AtomicU64 = AtomicU64::new(0);
        let count = COUNT.fetch_add(1, Ordering::Relaxed);
        sweep(&std::env::temp_dir(), name, |pid| {
            Path::new("/proc/self").exists() && !Path::new("/proc").join(pid).exists()
        });
        let path = std::env::temp_dir().join(format!("mistry-{name}-{}-{count}", std::process::id()));
        let _ = fs::remove_dir_all(&path);
        fs::DirBuilder::new().mode(0o700).create(&path)?;
        Ok(Private(path))
    }
}

/// Takes away the folders of programs that ended without time to do it.
fn sweep(folder: &Path, name: &str, gone: impl Fn(&str) -> bool) {
    for entry in fs::read_dir(folder).into_iter().flatten().flatten() {
        let file = entry.file_name();
        let pid = file.to_str().and_then(|f| f.strip_prefix(&format!("mistry-{name}-"))?.split('-').next());
        if pid.is_some_and(|pid| !pid.is_empty() && pid.bytes().all(|b| b.is_ascii_digit()) && gone(pid)) {
            let _ = fs::remove_dir_all(entry.path());
        }
    }
}

impl Drop for Private {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

/// The key of a server, if it has the one of that fingerprint: only the fingerprint is published.
fn host_key(host: &str, port: &str, print: &str) -> io::Result<Option<String>> {
    let scan = Command::new("ssh-keyscan").args(["-T", "10", "-p", port, "--", host]).stdin(Stdio::null()).output()?;
    let folder = Private::new("scan")?;
    let file = folder.0.join("key");
    for line in String::from_utf8_lossy(&scan.stdout).lines().filter(|line| !line.starts_with('#')) {
        let Some((_, key)) = line.split_once(' ') else { continue };
        fs::write(&file, format!("{key}\n"))?;
        let told = Command::new("ssh-keygen").args(["-l", "-E", "sha256", "-f"]).arg(&file).output()?;
        if String::from_utf8_lossy(&told.stdout).split(' ').nth(1) == Some(print) {
            return Ok(Some(key.to_string()));
        }
    }
    eprintln!("remote access: the server at {host}:{port} does not have the key it should");
    Ok(None)
}

/// The text at an address, without following it anywhere else.
fn fetch(url: &str) -> Option<String> {
    let mut command = Command::new("curl");
    command.args(["-q", "-s", "-f", "--max-time", "15", "--max-filesize", "65536", "--proto", "=http,https"]);
    if Path::new(CERTIFICATES).exists() {
        command.args(["--cacert", CERTIFICATES]);
    }
    let done = command.arg("--").arg(url).stdin(Stdio::null()).stderr(Stdio::null()).output().ok()?;
    done.status.success().then(|| String::from_utf8_lossy(&done.stdout).into_owned())
}

/// A text of a flat JSON object, for values without escapes.
fn field(json: &str, name: &str) -> Option<String> {
    let rest = &json[json.find(&format!("\"{name}\""))? + name.len() + 2..];
    let rest = rest.trim_start().strip_prefix(':')?.trim_start().strip_prefix('"')?;
    let value = &rest[..rest.find('"')?];
    (!value.is_empty() && !value.contains('\\')).then(|| value.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_left_behind_are_swept() {
        let root = std::env::temp_dir().join(format!("mistry-sweep-{}", std::process::id()));
        for name in ["mistry-ssh-10-1", "mistry-ssh-11-2", "mistry-ssh-x-1", "mistry-sshd-10-1", "other"] {
            fs::create_dir_all(root.join(name)).unwrap();
        }
        sweep(&root, "ssh", |pid| pid == "10");
        let mut left: Vec<_> = fs::read_dir(&root).unwrap().flatten().map(|e| e.file_name()).collect();
        left.sort();
        assert_eq!(left, ["mistry-ssh-11-2", "mistry-ssh-x-1", "mistry-sshd-10-1", "other"]);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn addresses() {
        let one = Address::parse(" https://Mister.gate.example.com/ \n").unwrap();
        assert_eq!((one.host.as_str(), one.name.as_str()), ("mister.gate.example.com", "mister"));
        assert_eq!(one.url(&one.gate, "/client.json"), "https://gate.example.com/client.json");
        let local = Address::parse("mister.gate.localhost:8480").unwrap();
        assert_eq!(local.url(&local.gate, "/"), "http://gate.localhost:8480/");
        for bad in
            ["", "mister", "example.com", "a..b.c", "-o.b.c", "a b.c.d", "a.b.c:99", "mister.gate.example.com:80"]
        {
            assert_eq!(Address::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn reads_the_client_file() {
        let json = r#"{"server":"gate.example.com:2222", "host_key" : "SHA256:AAAA+/=","domain":"x"}"#;
        assert_eq!(field(json, "server").unwrap(), "gate.example.com:2222");
        assert_eq!(field(json, "host_key").unwrap(), "SHA256:AAAA+/=");
        assert_eq!(field(json, "version"), None);
        assert_eq!(field(r#"{"server":"a\"b"}"#, "server"), None);
    }

    #[test]
    fn nothing_passes_before_it_is_known_to_be_private() {
        let root = std::env::temp_dir().join(format!("mistry-remote-{}", std::process::id()));
        fs::create_dir_all(root.join("mistry")).unwrap();
        let remote = Remote::new(&root, "nonce".into());
        let host = "mister.gate.example.com";
        assert_eq!(remote.stops("/", host), Some((503, "closed")));
        remote.set_address(Address::parse(host).as_ref()).unwrap();
        assert_eq!(remote.stops("/api/hello", host), Some((200, "nonce")));
        assert_eq!(remote.stops("/", host), Some((503, "closed")));
        remote.open.store(true, Ordering::SeqCst);
        assert_eq!(remote.stops("/", host), None);
        assert_eq!(remote.stops("/", "other.example.com"), Some((503, "closed")));
        remote.set_address(None).unwrap();
        assert_eq!(remote.stops("/", host), Some((503, "closed")));
        assert_eq!(remote.state(), State::Off);
        fs::remove_dir_all(&root).unwrap();
    }
}
