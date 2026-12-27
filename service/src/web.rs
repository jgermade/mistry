//! The web ROM manager's server: the page, and the files it works with.
//!
//! The page sees one tree. `.meta/` and `.vfs/`, its own notes, live in Mistry's folder;
//! everything else is `games/`, where files can be added but never changed, moved or
//! deleted, not even to put a system in order: that makes new zips, see `arrange`. Every request needs the PIN once; it is in `mistry/web_pin`. The ones that come
//! through the tunnel of `remote` do not: signing in there is what lets them pass.

use std::collections::{HashMap, HashSet};
use std::fs;
use std::hash::{DefaultHasher, Hash, Hasher};
use std::io::{self, BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, UNIX_EPOCH};

use crate::arrange::{self, Progress};
use crate::library::{self, Covers, Encyclopedia, Game, List, System, SYSTEMS};
use crate::patch;
use crate::remote::{Address, Remote};
use crate::shelf::{mains, same_games};
use crate::shortcuts;
use crate::watch::{News, Watch};
use crate::zip::{self, Zip};

pub const PORT: u16 = 8779;
const CONNECTIONS: usize = 64;
/// From here on a connection ends with its answer, to make room for others.
const CROWDED: usize = CONNECTIONS / 2;
/// How long a connection may do nothing. Browsers, and the gate of the tunnel, keep them for later.
const IDLE: Duration = Duration::from_secs(10);
const CHUNK: usize = 64 << 10;
/// Covers shown of each system.
const SAMPLE: usize = 4;
/// The most games that a search answers with.
const FOUND: usize = 60;

struct Site {
    root: PathBuf,
    pin: String,
    /// Handed out in exchange for the PIN.
    token: String,
    /// One guess at a time, and not too fast.
    guess: Mutex<()>,
    delay: Duration,
    connections: AtomicUsize,
    uploads: AtomicU64,
    remote: Remote,
    index: Mutex<Index>,
    /// The system being put in order, or the last one. One at a time: the card is slow.
    arranging: Arc<Mutex<Progress>>,
    /// Told when the favourites change here.
    marked: Marked,
}

pub type Marked = Box<dyn Fn() + Send + Sync>;

/// What is known of the systems, ready to send.
struct Index {
    watch: Option<Watch>,
    known: HashMap<&'static str, Arc<Listed>>,
}

struct Listed {
    games: String,
    /// Of the list of systems, if it has games.
    entry: Option<String>,
    each: Vec<Known>,
}

/// A game with all its versions.
struct Known {
    /// The main one first.
    versions: Vec<Game>,
    /// As the page asks for it.
    cover: Option<String>,
}

impl Known {
    /// As the page gets it among games of other systems.
    fn entry(&self, system: &System) -> String {
        let main = &self.versions[0];
        format!(
            "{{\"system\":\"{}\",\"title\":{},\"path\":{},\"cover\":{}}}",
            system.id,
            quoted(&main.title),
            quoted(&main.path),
            self.cover.as_deref().unwrap_or("null")
        )
    }
}

/// How well a title answers to some words, best first. None if one of them is not in it. Both are
/// plain, and spaces do not count: "fzero" is F-Zero.
fn likeness(title: &str, words: &[&str]) -> Option<u8> {
    let (joined, text) = (title.replace(' ', ""), words.concat());
    if !words.iter().all(|word| joined.contains(word)) {
        return None;
    }
    let starts = |title: &str| title.replace(' ', "").starts_with(&text);
    let inside = title.char_indices().filter(|(_, ch)| *ch == ' ').any(|(at, _)| starts(&title[at..]));
    Some(if starts(title) {
        0
    } else if inside {
        1
    } else {
        2
    })
}

/// Which way a visitor came.
#[derive(Clone, Copy, PartialEq)]
enum Door {
    Home,
    Remote,
}

struct Request {
    method: String,
    path: String,
    query: HashMap<String, String>,
    headers: HashMap<String, String>,
    length: Option<u64>,
}

struct Reply {
    status: u16,
    kind: &'static str,
    headers: Vec<(&'static str, String)>,
    body: Body,
}

enum Body {
    Text(String),
    File(fs::File, u64),
}

impl Reply {
    fn new(status: u16, kind: &'static str, body: impl Into<String>) -> Reply {
        Reply { status, kind, headers: Vec::new(), body: Body::Text(body.into()) }
    }

    fn json(body: impl Into<String>) -> Reply {
        Reply::new(200, "application/json", body)
    }

    fn error(status: u16, why: &str) -> Reply {
        Reply::new(status, "application/json", format!("{{\"error\":{}}}", quoted(why)))
    }

    fn with(mut self, name: &'static str, value: impl Into<String>) -> Reply {
        self.headers.push((name, value.into()));
        self
    }
}

impl From<io::Error> for Reply {
    fn from(e: io::Error) -> Reply {
        match e.kind() {
            io::ErrorKind::NotFound => Reply::error(404, "not found"),
            io::ErrorKind::StorageFull => Reply::error(507, "the SD card is full"),
            _ => Reply::error(500, &e.to_string()),
        }
    }
}

fn quoted(text: &str) -> String {
    let mut out = String::from("\"");
    for ch in text.chars() {
        match ch {
            '"' => out += "\\\"",
            '\\' => out += "\\\\",
            c if (c as u32) < 0x20 => out += &format!("\\u{:04x}", c as u32),
            c => out.push(c),
        }
    }
    out + "\""
}

fn random_hex(bytes: usize) -> io::Result<String> {
    let mut data = vec![0; bytes];
    fs::File::open("/dev/urandom")?.read_exact(&mut data)?;
    Ok(data.iter().map(|b| format!("{b:02x}")).collect())
}

/// The PIN, made the first time.
pub fn pin(root: &Path) -> io::Result<String> {
    let file = root.join("mistry/web_pin");
    if let Ok(text) = fs::read_to_string(&file) {
        if text.trim().len() >= 6 {
            return Ok(text.trim().to_string());
        }
    }
    let number = u64::from_str_radix(&random_hex(7)?, 16).unwrap_or(0) % 1_000_000;
    let pin = format!("{number:06}");
    fs::write(&file, format!("{pin}\n"))?;
    Ok(pin)
}

pub fn serve(root: &Path, port: u16) -> io::Result<()> {
    let site = Arc::new(Site::open(root, Duration::from_secs(1), Box::new(|| ()))?);
    let listener = TcpListener::bind(("0.0.0.0", port))?;
    eprintln!("web ROM manager on port {port}");
    site.open_remote(&Arc::new(AtomicBool::new(false)))?;
    site.run(listener, &AtomicBool::new(false), Door::Home)
}

/// The server as a part of the service. Dropping it closes the door; a transfer under way ends.
pub struct Server {
    stop: Arc<AtomicBool>,
    port: u16,
    remote_port: u16,
    site: Arc<Site>,
}

impl Server {
    pub fn start(root: &Path, port: u16, marked: Marked) -> io::Result<Server> {
        let site = Arc::new(Site::open(root, Duration::from_secs(1), marked)?);
        let listener = TcpListener::bind(("0.0.0.0", port))?;
        let stop = Arc::new(AtomicBool::new(false));
        let remote_port = site.open_remote(&stop)?;
        let server =
            Server { stop: stop.clone(), port: listener.local_addr()?.port(), remote_port, site: site.clone() };
        let early = site.clone();
        std::thread::spawn(move || site.run(listener, &stop, Door::Home));
        // So that the first visit does not wait for it.
        std::thread::spawn(move || early.systems(&HashMap::new()));
        Ok(server)
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Relaxed);
        self.site.remote.stop();
        // Wakes up the listeners, so that they see it.
        let _ = TcpStream::connect(("127.0.0.1", self.port));
        let _ = TcpStream::connect(("127.0.0.1", self.remote_port));
    }
}

/// This machine's address on the network. Nothing is sent: a UDP socket only picks a route.
pub fn address() -> Option<String> {
    let socket = std::net::UdpSocket::bind("0.0.0.0:0").ok()?;
    socket.connect("192.0.2.1:9").ok()?;
    Some(socket.local_addr().ok()?.ip().to_string())
}

impl Site {
    fn open(root: &Path, delay: Duration, marked: Marked) -> io::Result<Site> {
        arrange::clean(root);
        Ok(Site {
            root: root.to_path_buf(),
            pin: pin(root)?,
            token: random_hex(24)?,
            guess: Mutex::new(()),
            delay,
            connections: AtomicUsize::new(0),
            uploads: AtomicU64::new(0),
            remote: Remote::new(root, random_hex(16)?),
            index: Mutex::new(Index { watch: Watch::new(root.join("games")), known: HashMap::new() }),
            arranging: Arc::default(),
            marked,
        })
    }

    /// The door for the tunnel, on this machine only, and the tunnel itself.
    fn open_remote(self: &Arc<Site>, stop: &Arc<AtomicBool>) -> io::Result<u16> {
        let listener = TcpListener::bind(("127.0.0.1", 0))?;
        let port = listener.local_addr()?.port();
        let (site, stop) = (self.clone(), stop.clone());
        std::thread::spawn(move || site.run(listener, &stop, Door::Remote));
        let site = self.clone();
        std::thread::spawn(move || site.remote.run(port));
        Ok(port)
    }

    fn run(self: Arc<Site>, listener: TcpListener, stop: &AtomicBool, door: Door) -> io::Result<()> {
        for stream in listener.incoming() {
            if stop.load(Ordering::Relaxed) {
                break;
            }
            let Ok(stream) = stream else { continue };
            // They wait for their turn. Dropped, a cover would stay broken: browsers do not ask for it again.
            while self.connections.load(Ordering::Relaxed) >= CONNECTIONS && !stop.load(Ordering::Relaxed) {
                std::thread::sleep(Duration::from_millis(20));
            }
            self.connections.fetch_add(1, Ordering::Relaxed);
            let site = self.clone();
            std::thread::spawn(move || {
                // Behind the game and the menus.
                // SAFETY: plain call; 0 is this thread.
                unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
                let _ = site.talk(stream, door);
                site.connections.fetch_sub(1, Ordering::Relaxed);
            });
        }
        Ok(())
    }

    fn talk(&self, stream: TcpStream, door: Door) -> io::Result<()> {
        stream.set_write_timeout(Some(Duration::from_secs(30)))?;
        stream.set_nodelay(true)?;
        let mut writer = stream.try_clone()?;
        let mut reader = BufReader::with_capacity(CHUNK, stream);
        loop {
            writer.set_read_timeout(Some(IDLE))?; // the same socket as the reader's
            let Some(request) = read_request(&mut reader)? else { break };
            writer.set_read_timeout(Some(Duration::from_secs(30)))?;
            let length = request.length.unwrap_or(0);
            let mut body = (&mut reader).take(length);
            let head = request.method == "HEAD";
            let reply = self.answer(&request, &mut body, door).unwrap_or_else(|reply| reply);
            // What is left of a refused upload is not worth reading: the connection ends.
            let left = body.limit();
            let asked = request.headers.get("connection").is_some_and(|c| c.eq_ignore_ascii_case("close"));
            let close = left > 0 || asked || self.connections.load(Ordering::Relaxed) > CROWDED;
            send(&mut writer, reply, head, close)?;
            if close {
                break;
            }
        }
        Ok(())
    }

    fn answer(&self, request: &Request, body: &mut impl Read, door: Door) -> Result<Reply, Reply> {
        if door == Door::Remote {
            let host = request.headers.get("host").map_or("", String::as_str);
            if let Some((status, text)) = self.remote.stops(&request.path, host) {
                return Ok(Reply::new(status, "text/plain", text).with("Cache-Control", "no-store"));
            }
        }
        let changes = !matches!(request.method.as_str(), "GET" | "HEAD");
        // Other sites cannot set this header, so they cannot act through the player's browser.
        if changes && !request.headers.contains_key("x-mistry") {
            return Err(Reply::error(403, "missing X-Mistry header"));
        }
        let cookies = request.headers.get("cookie").map_or("", String::as_str);
        let session = cookies.split(';').filter_map(|c| c.trim().strip_prefix("mistry=")).next();
        let known = door == Door::Remote || session.is_some_and(|s| same(s, &self.token));
        let Some(call) = request.path.strip_prefix("/api/") else {
            if changes {
                return Err(Reply::error(405, "read only"));
            }
            if !known && matches!(request.path.as_str(), "/" | "/index.html") {
                let page = Reply::new(200, "text/html; charset=utf-8", include_str!("../assets/login.html"));
                return Ok(page.with("Cache-Control", "no-store").with("X-Frame-Options", "DENY"));
            }
            return self.page(&request.path);
        };
        if (request.method.as_str(), call) == ("POST", "login") {
            return self.login(body);
        }
        if !known {
            return Err(Reply::error(401, "PIN needed"));
        }
        let path = request.query.get("path").map_or("", String::as_str);
        let answer = match (request.method.as_str(), call) {
            ("GET", "list") => self.list(path),
            ("GET", "stat") => match fs::metadata(self.place(path)?.0) {
                Ok(m) => Ok(Reply::json(stat(&m))),
                Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Reply::json("null")),
                Err(e) => Err(e.into()),
            },
            ("GET" | "HEAD", "file") => self.read(path, &request.headers),
            ("GET", "crc32") => self.crc32(path),
            ("GET", "games") => self.games(path, &request.headers),
            ("GET", "lists") => self.lists(path, &request.headers),
            ("GET", "favourites") => Ok(self.favourites(&request.headers)),
            ("GET", "search") => {
                Ok(self.search(request.query.get("text").map_or("", String::as_str), &request.headers))
            }
            ("POST", "favourite") => self.mark(path, request.query.get("on").is_some_and(|on| on == "true")),
            ("POST", "patch") => {
                let name = request.query.get("name").map_or("", String::as_str);
                let header = request.query.get("header").is_some_and(|header| header == "true");
                self.add_patch(path, name, header, body, request.length)
            }
            ("DELETE", "patch") => self.remove_patch(path, request.query.get("name").map_or("", String::as_str)),
            ("GET", "zip") => self.zip(path),
            ("GET", "remote") => self.remote_state(door),
            ("POST", "remote") => {
                // From outside it could only shut the door behind itself.
                if door == Door::Remote {
                    return Err(Reply::error(403, "only from the local network"));
                }
                let text = request.query.get("domain").map_or("", |d| d.trim());
                let address = Address::parse(text);
                if address.is_none() && !text.is_empty() {
                    return Err(Reply::error(400, "bad address"));
                }
                self.remote.set_address(address.as_ref())?;
                self.remote_state(door)
            }
            ("GET", "systems") => Ok(self.systems(&request.headers)),
            ("PUT", "file") => self.write(path, body, request.length, request.query.contains_key("append")),
            ("POST", "mkdir") => {
                let (place, _) = self.place(path)?;
                self.known_system(path)?;
                fs::create_dir_all(place)?;
                Ok(Reply::json("true"))
            }
            ("GET", "arrange") => Ok(self.arranged()),
            ("POST", "arrange") => self.arrange(path, body),
            ("POST", "rename") => {
                let to = request.query.get("to").map_or("", String::as_str);
                let ((from, own), (to, to_own)) = (self.place(path)?, self.place(to)?);
                if !own || !to_own {
                    return Err(Reply::error(403, "Mistry never moves or renames games"));
                }
                fs::rename(from, to)?;
                Ok(Reply::json("true"))
            }
            ("DELETE", "file") => {
                let (place, own) = self.place(path)?;
                if !own {
                    return Err(Reply::error(403, "Mistry never deletes games"));
                }
                if fs::symlink_metadata(&place)?.is_dir() {
                    fs::remove_dir_all(place)?;
                } else {
                    fs::remove_file(place)?;
                }
                Ok(Reply::json("true"))
            }
            _ => Err(Reply::error(404, "no such call")),
        };
        if changes {
            self.forget(path);
            self.forget(request.query.get("to").map_or("", String::as_str));
        }
        answer
    }

    fn login(&self, body: &mut impl Read) -> Result<Reply, Reply> {
        let mut pin = String::new();
        body.take(64).read_to_string(&mut pin)?;
        let _turn = self.guess.lock().unwrap_or_else(|e| e.into_inner());
        if !same(pin.trim(), &self.pin) {
            std::thread::sleep(self.delay);
            return Err(Reply::error(401, "wrong PIN"));
        }
        let cookie = format!("mistry={}; Path=/; HttpOnly; SameSite=Strict; Max-Age=31536000", self.token);
        Ok(Reply::json("true").with("Set-Cookie", cookie))
    }

    /// Where a path of the page is on the card, and whether it is Mistry's own.
    fn place(&self, path: &str) -> Result<(PathBuf, bool), Reply> {
        let relative = Path::new(path);
        let plain = relative.components().all(|c| matches!(c, Component::Normal(_)));
        if !plain || path.contains(['\\', '\0', '\n', '\t']) {
            return Err(Reply::error(400, "bad path"));
        }
        let first = path.split('/').next().unwrap_or("");
        let own = first.eq_ignore_ascii_case(".meta") || first.eq_ignore_ascii_case(".vfs");
        let base = if own { "mistry/library" } else { "games" };
        Ok((self.root.join(base).join(relative), own))
    }

    /// Games go in the folder of a system that Mistry knows.
    fn known_system(&self, path: &str) -> Result<(), Reply> {
        let first = path.split('/').next().unwrap_or("");
        if self.place(path)?.1 || shown(first) {
            Ok(())
        } else {
            Err(Reply::error(403, "not the folder of a system"))
        }
    }

    /// The games of a system as Home knows them, also the ones inside zips.
    fn games(&self, system: &str, headers: &HashMap<String, String>) -> Result<Reply, Reply> {
        let system = SYSTEMS.iter().find(|s| s.id.eq_ignore_ascii_case(system));
        let system = system.ok_or_else(|| Reply::error(404, "not a system"))?;
        Ok(unless_known(self.listed(system).games.clone(), headers))
    }

    /// The favourites and the lists of the player, with the paths of their games of a system.
    fn lists(&self, system: &str, headers: &HashMap<String, String>) -> Result<Reply, Reply> {
        let paths = |list: &List| {
            let games = list.read(&self.root).into_iter().filter(|game| game.system.id.eq_ignore_ascii_case(system));
            games.map(|game| quoted(&game.path)).collect::<Vec<_>>().join(",")
        };
        let own = List::own(&self.root).into_iter().filter_map(|list| {
            let paths = Some(paths(&list)).filter(|paths| !paths.is_empty())?;
            let List::Own(name) = list else { return None };
            Some(format!("{{\"name\":{},\"paths\":[{paths}]}}", quoted(&name)))
        });
        let own = own.collect::<Vec<_>>().join(",");
        Ok(unless_known(format!("{{\"favourites\":[{}],\"own\":[{own}]}}", paths(&List::Favourites)), headers))
    }

    /// The favourites of all the systems.
    fn favourites(&self, headers: &HashMap<String, String>) -> Reply {
        let games = List::Favourites.read(&self.root).into_iter().filter(|game| shown(game.system.id));
        let games = games.filter_map(|game| {
            let listed = self.listed(game.system);
            let known = listed.each.iter().find(|known| known.versions.contains(&game))?;
            Some(known.entry(game.system))
        });
        unless_known(format!("[{}]", games.collect::<Vec<_>>().join(",")), headers)
    }

    /// The games of all the systems with every word in the title of one of their versions. The ones
    /// called just so go first.
    fn search(&self, text: &str, headers: &HashMap<String, String>) -> Reply {
        let text = library::plain(text);
        let words: Vec<&str> = text.split_whitespace().collect();
        let mut found = Vec::new();
        for system in SYSTEMS.iter().filter(|s| !words.is_empty() && shown(s.id)) {
            for known in &self.listed(system).each {
                let titles = known.versions.iter().map(|game| library::plain(&game.title));
                if let Some(rank) = titles.filter_map(|title| likeness(&title, &words)).min() {
                    found.push((rank, library::plain(&known.versions[0].title), known.entry(system)));
                }
            }
        }
        found.sort_by(|a, b| (a.0, &a.1).cmp(&(b.0, &b.1)));
        let first = found.iter().take(FOUND).map(|(.., entry)| entry.as_str()).collect::<Vec<_>>().join(",");
        unless_known(format!("{{\"total\":{},\"games\":[{first}]}}", found.len()), headers)
    }

    /// Makes a favourite of a game, by the path of any of its versions, or stops it being one. As X does on the TV.
    fn mark(&self, path: &str, on: bool) -> Result<Reply, Reply> {
        let unknown = || Reply::error(404, "not a game");
        let (system, path) = path.split_once('/').ok_or_else(unknown)?;
        let system = SYSTEMS.iter().find(|s| s.id == system).ok_or_else(unknown)?;
        let listed = self.listed(system);
        let known = listed.each.iter().find(|known| known.versions.iter().any(|game| game.path == path));
        List::Favourites.put(&self.root, &known.ok_or_else(unknown)?.versions, on)?;
        if let Err(e) = shortcuts::write(&self.root) {
            eprintln!("cannot write the shortcuts: {e}");
        }
        (self.marked)();
        Ok(Reply::json("true"))
    }

    /// A game by its path, with the CRC32 that its patches are kept by.
    fn patched(&self, path: &str) -> Result<(Game, u32), Reply> {
        let unknown = || Reply::error(404, "not a game");
        let (id, inside) = path.split_once('/').ok_or_else(unknown)?;
        let system = SYSTEMS.iter().find(|s| s.id == id).ok_or_else(unknown)?;
        let find = || {
            let _alone = self.index.lock().unwrap_or_else(|e| e.into_inner());
            library::catalogue(&self.root, system).into_iter().find(|(game, _)| game.path == inside)
        };
        let (game, mut sums) = find().ok_or_else(unknown)?;
        if !system.zips(&game.path) {
            return Err(Reply::error(403, "only for games in a cartridge"));
        }
        if sums.is_none() {
            self.crc32(path)?;
            sums = find().and_then(|(_, sums)| sums);
        }
        Ok((game, sums.ok_or_else(unknown)?.content()))
    }

    /// Keeps a patch for a game, if it can be used with it. The game stays as it is. `header` is for one that was made
    /// for the file of a copier.
    fn add_patch(
        &self,
        path: &str,
        name: &str,
        header: bool,
        body: &mut impl Read,
        length: Option<u64>,
    ) -> Result<Reply, Reply> {
        let length = length.ok_or_else(|| Reply::error(411, "how long is it?"))?;
        if length > zip::MOST {
            return Err(Reply::error(413, patch::NOT_A_PATCH));
        }
        let (game, crc) = self.patched(path)?;
        let mut patch = Vec::new();
        body.read_to_end(&mut patch)?;
        if patch.len() as u64 != length {
            return Err(Reply::error(400, patch::DAMAGED));
        }
        let file = patch::file_name(name, &patch).ok_or_else(|| Reply::error(400, patch::NOT_A_PATCH))?;
        let before = game.read(&self.root)?;
        let patch = patch::without_header(game.system, &before, &patch, header).unwrap_or(patch);
        let after = patch::apply(&before, &patch).map_err(|wrong| Reply::error(400, wrong))?;
        if after == before {
            return Err(Reply::error(400, patch::NOTHING));
        }
        let place = patch::place(&self.root, game.system, crc, &file);
        fs::create_dir_all(place.parent().ok_or_else(|| Reply::error(400, "bad name"))?)?;
        // By its name, whatever its format: it is what its saves are called.
        let taken = patch::all(&self.root, game.system).remove(&crc).unwrap_or_default();
        if taken.iter().any(|other| patch::name(other).eq_ignore_ascii_case(patch::name(&file))) {
            return Err(Reply::error(409, "taken"));
        }
        crate::install::replace(&place, &patch)?;
        self.index.lock().unwrap_or_else(|e| e.into_inner()).known.remove(game.system.id);
        let doubtful = patch::is_doubtful(game.system, &before, &after);
        Ok(Reply::json(format!("{{\"file\":{},\"doubtful\":{doubtful}}}", quoted(&file))))
    }

    fn remove_patch(&self, path: &str, file: &str) -> Result<Reply, Reply> {
        let (game, crc) = self.patched(path)?;
        if !patch::is_file_name(file) {
            return Err(Reply::error(400, "bad name"));
        }
        let place = patch::place(&self.root, game.system, crc, file);
        fs::remove_file(&place)?;
        // Only goes if it was the last one.
        let _ = place.parent().map(fs::remove_dir);
        self.index.lock().unwrap_or_else(|e| e.into_inner()).known.remove(game.system.id);
        Ok(Reply::json("true"))
    }

    fn remote_state(&self, door: Door) -> Result<Reply, Reply> {
        let domain = self.remote.address().map_or(String::new(), |a| a.host);
        Ok(Reply::json(format!(
            "{{\"domain\":{},\"state\":\"{}\",\"key\":{},\"here\":{}}}",
            quoted(&domain),
            self.remote.state().name(),
            quoted(&self.remote.key()?),
            door == Door::Home
        )))
    }

    /// The systems that have games, with how many and some of their covers.
    fn systems(&self, headers: &HashMap<String, String>) -> Reply {
        let systems = SYSTEMS.iter().filter(|s| shown(s.id)).filter_map(|s| self.listed(s).entry.clone());
        unless_known(format!("[{}]", systems.collect::<Vec<_>>().join(",")), headers)
    }

    /// What there is of a system. The card is read only the first time and after a change.
    fn listed(&self, system: &'static System) -> Arc<Listed> {
        let mut index = self.index.lock().unwrap_or_else(|e| e.into_inner());
        match index.watch.as_mut().map(Watch::news) {
            Some(News::Of(ids)) => ids.iter().for_each(|id| drop(index.known.remove(id))),
            _ => index.known.clear(),
        }
        if let Some(known) = index.known.get(system.id) {
            return known.clone();
        }
        // Followed before it is read: what changes meanwhile is then seen the next time.
        let folders = library::folders(&self.root, system);
        let followed = index.watch.as_mut().is_some_and(|w| w.follow(system.id, &folders));
        let listed = Arc::new(self.read_system(system));
        if followed {
            index.known.insert(system.id, listed.clone());
        }
        listed
    }

    /// After a change made here to what goes with the games, which is not followed.
    fn forget(&self, path: &str) {
        // The page also keeps notes of its own there, which are not in the lists.
        if path.ends_with(".json") {
            return;
        }
        if let Some(system) = path.strip_prefix(".meta/").and_then(|rest| rest.split('/').next()) {
            self.index.lock().unwrap_or_else(|e| e.into_inner()).known.remove(system);
        }
    }

    fn read_system(&self, system: &'static System) -> Listed {
        let games = library::catalogue(&self.root, system);
        if games.is_empty() {
            return Listed { games: "[]".into(), entry: None, each: Vec::new() };
        }
        let covers = Covers::open(&self.root, system);
        let mut known = Encyclopedia::default();
        let mut groups = HashSet::new();
        let mut paths = Vec::with_capacity(games.len());
        let names = same_games(&games);
        let mains = mains(&games, &names);
        let patches = patch::all(&self.root, system);
        let list = games.iter().zip(names.iter().zip(&mains)).map(|((game, sums), (group, main))| {
            let sum = |crc: Option<u32>| crc.map_or("null".to_string(), |crc| format!("\"{crc:08X}\""));
            let cover = covers.find(game).map(|name| cover_path(system, name));
            let inner = sums.as_ref().and_then(|s| s.inner.as_ref()).map_or(String::new(), |inner| {
                format!(",\"inner\":[{},{}]", quoted(&inner.code), quoted(&inner.title))
            });
            let own = sums.as_ref().and_then(|sums| patches.get(&sums.content())).filter(|_| system.zips(&game.path));
            let own = own.map_or(String::new(), |files| {
                format!(",\"patches\":[{}]", files.iter().map(|file| quoted(file)).collect::<Vec<_>>().join(","))
            });
            let entry = format!(
                "{{\"title\":{},\"group\":{},\"path\":{},\"crc\":{},\"bare\":{}{}{}{own},\"cover\":{},\"facts\":[{}]}}",
                quoted(&game.title),
                quoted(group),
                quoted(&game.path),
                sum(sums.as_ref().map(|s| s.crc)),
                sum(sums.as_ref().and_then(|s| s.bare)),
                inner,
                if *main { ",\"main\":true" } else { "" },
                cover.as_deref().unwrap_or("null"),
                known.facts(&self.root, game).map(|fact| quoted(&fact)).join(",")
            );
            groups.insert(group.as_str());
            paths.push(cover);
            entry
        });
        let list = format!("[{}]", list.collect::<Vec<_>>().join(","));
        let mut places: HashMap<&str, usize> = HashMap::new();
        let mut each: Vec<Known> = Vec::new();
        for (i, (game, _)) in games.iter().enumerate() {
            let place = *places.entry(&names[i]).or_insert(each.len());
            if place == each.len() {
                each.push(Known { versions: Vec::new(), cover: None });
            }
            let known = &mut each[place];
            let at = if mains[i] { 0 } else { known.versions.len() };
            known.versions.insert(at, game.clone());
            if known.cover.is_none() || mains[i] && paths[i].is_some() {
                known.cover = paths[i].clone();
            }
        }
        // From all over the list, not four of the same series.
        let step = (paths.len() / SAMPLE).max(1);
        let mut some: Vec<&str> = Vec::new();
        for path in (0..step).flat_map(|first| paths.iter().skip(first).step_by(step)).flatten() {
            if some.len() == SAMPLE {
                break;
            }
            if !some.contains(&path.as_str()) {
                some.push(path);
            }
        }
        let entry = format!(
            "{{\"id\":\"{}\",\"name\":{},\"colour\":\"#{:06x}\",\"games\":{},\"covers\":[{}]}}",
            system.id,
            quoted(system.name),
            system.colour & 0xFF_FFFF,
            groups.len(),
            some.join(",")
        );
        Listed { games: list, entry: Some(entry), each }
    }

    fn list(&self, path: &str) -> Result<Reply, Reply> {
        let (place, _) = self.place(path)?;
        let mut out = String::from("[");
        for entry in fs::read_dir(place).into_iter().flatten().flatten() {
            let Ok(name) = entry.file_name().into_string() else { continue };
            let Ok(meta) = fs::metadata(entry.path()) else { continue };
            if path.is_empty() && !(meta.is_dir() && shown(&name)) || name.ends_with(PART) {
                continue;
            }
            let full = if path.is_empty() { name.clone() } else { format!("{path}/{name}") };
            let kind = if meta.is_dir() { "directory" } else { "file" };
            let comma = if out.len() > 1 { "," } else { "" };
            out += &format!(
                "{comma}{{\"name\":{},\"path\":{},\"kind\":\"{kind}\",\"stat\":{}}}",
                quoted(&name),
                quoted(&full),
                stat(&meta)
            );
        }
        Ok(Reply::json(out + "]"))
    }

    fn read(&self, path: &str, headers: &HashMap<String, String>) -> Result<Reply, Reply> {
        let (place, _) = self.place(path)?;
        let mut file = fs::File::open(&place)?;
        let meta = file.metadata()?;
        if meta.is_dir() {
            return Err(Reply::error(404, "a folder"));
        }
        let size = meta.len();
        // Pictures open in the page; anything else is only data to it.
        let kind = if path.ends_with(".png") { "image/png" } else { "application/octet-stream" };
        // The page shows many covers over and over: it only gets them again when they change.
        let time = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |t| t.as_millis());
        let tag = format!("\"{time:x}-{size:x}\"");
        let had = headers.get("if-none-match") == Some(&tag);
        let mut reply = Reply::new(200, kind, "").with("Cache-Control", "private, no-cache").with("ETag", tag);
        if had {
            reply.status = 304;
            return Ok(reply);
        }
        let mut length = size;
        if let Some((start, end)) = headers.get("range").and_then(|r| byte_range(r, size)) {
            file.seek(SeekFrom::Start(start))?;
            length = end - start;
            reply = reply.with("Content-Range", format!("bytes {start}-{}/{size}", end.max(1) - 1));
            reply.status = 206;
        }
        reply.body = Body::File(file, length);
        Ok(reply)
    }

    /// The CRC32 of what a zip has inside.
    fn zip(&self, path: &str) -> Result<Reply, Reply> {
        let zip = Zip::open(&self.place(path)?.0).ok_or_else(|| Reply::error(404, "not a zip"))?;
        let sums = zip.members.iter().filter(|m| !m.name.ends_with('/')).map(|m| format!("\"{:08X}\"", m.crc));
        Ok(Reply::json(format!("[{}]", sums.collect::<Vec<_>>().join(","))))
    }

    /// Reading a game over the network only to identify it would take far longer. It is kept for
    /// the list of games.
    fn crc32(&self, path: &str) -> Result<Reply, Reply> {
        let (place, own) = self.place(path)?;
        let stamp = library::stamp(&fs::metadata(&place)?);
        let sums = zip::sums_of(&place)?;
        let system = path.split_once('/').and_then(|(id, game)| Some((SYSTEMS.iter().find(|s| s.id == id)?, game)));
        if let Some((system, game)) = system.filter(|_| !own) {
            // Whoever reads the system writes the same file.
            let mut index = self.index.lock().unwrap_or_else(|e| e.into_inner());
            library::remember_sums(&self.root, system, game, stamp, sums.clone());
            index.known.remove(system.id);
        }
        Ok(Reply::json(format!("\"{:08X}\"", sums.crc)))
    }

    fn write(&self, path: &str, body: &mut impl Read, length: Option<u64>, append: bool) -> Result<Reply, Reply> {
        let (place, own) = self.place(path)?;
        let length = length.ok_or_else(|| Reply::error(411, "how long is it?"))?;
        self.known_system(path)?;
        if !path.contains('/') {
            return Err(Reply::error(403, "not inside a folder"));
        }
        if !own && place.exists() {
            return Err(Reply::error(409, "there is already a file with that name, and Mistry never replaces games"));
        }
        let folder = place.parent().ok_or_else(|| Reply::error(400, "bad path"))?;
        fs::create_dir_all(folder)?;
        if append && own {
            let mut file = fs::OpenOptions::new().create(true).append(true).open(&place)?;
            copy(body, &mut file, length)?;
            return Ok(Reply::json("true"));
        }
        // Whole or not at all: a cut upload must not look like a game.
        let part = folder.join(format!(".{}{PART}", self.uploads.fetch_add(1, Ordering::Relaxed)));
        let done = fs::File::create(&part).and_then(|mut file| {
            copy(body, &mut file, length)?;
            file.sync_all()
        });
        let done = done.and_then(|()| {
            if !own && place.exists() {
                return Err(io::Error::new(io::ErrorKind::AlreadyExists, "somebody added it meanwhile"));
            }
            fs::rename(&part, &place)
        });
        if done.is_err() {
            let _ = fs::remove_file(&part);
        }
        done?;
        Ok(Reply::json("true"))
    }

    /// Starts putting a system in order as the body says, see `arrange::orders`. It goes on by itself,
    /// as it may take minutes.
    fn arrange(&self, system: &str, body: &mut impl Read) -> Result<Reply, Reply> {
        let system = SYSTEMS.iter().find(|s| s.id == system && shown(s.id));
        let system = system.ok_or_else(|| Reply::error(403, "not the folder of a system"))?;
        let mut list = String::new();
        body.take(8 << 20).read_to_string(&mut list)?;
        let orders = arrange::orders(&list, system).ok_or_else(|| Reply::error(400, "bad list"))?;
        {
            let mut progress = lock(&self.arranging);
            if progress.running {
                return Err(Reply::error(409, "it is already putting a system in order"));
            }
            let total = 2 * orders.iter().map(|order| order.files.len()).sum::<usize>();
            *progress = Progress { system: system.id, running: true, total, ..Progress::default() };
        }
        let (root, shared) = (self.root.clone(), self.arranging.clone());
        std::thread::spawn(move || {
            // Behind the game and the menus.
            // SAFETY: plain call; 0 is this thread.
            unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 10) };
            let _end = Finished(shared.clone());
            arrange::run(&root, system, &orders, &|change| change(&mut lock(&shared)));
            if let Err(e) = shortcuts::refresh(&root) {
                eprintln!("cannot write the shortcuts: {e}");
            }
        });
        Ok(self.arranged())
    }

    fn arranged(&self) -> Reply {
        let Progress { system, running, done, total, made, refused, failed } = lock(&self.arranging).clone();
        let refused: Vec<String> = refused.iter().map(|why| quoted(why)).collect();
        Reply::json(format!(
            "{{\"system\":{},\"running\":{running},\"done\":{done},\"total\":{total},\"made\":{made},\
             \"refused\":[{}],\"failed\":{}}}",
            quoted(system),
            refused.join(","),
            failed.map_or("null".into(), |why| quoted(&why))
        ))
    }

    /// The files of the page itself.
    fn page(&self, path: &str) -> Result<Reply, Reply> {
        let path = path.trim_start_matches('/');
        let path = if path.is_empty() { "index.html" } else { path };
        if !Path::new(path).components().all(|c| matches!(c, Component::Normal(_))) || path.contains('\\') {
            return Err(Reply::error(400, "bad path"));
        }
        let place = self.root.join("mistry/web").join(path);
        let kind = match path.rsplit_once('.').map_or("", |(_, e)| e) {
            "html" => "text/html; charset=utf-8",
            "js" => "text/javascript",
            "css" => "text/css",
            "json" => "application/json",
            "svg" => "image/svg+xml",
            "png" => "image/png",
            "wasm" => "application/wasm",
            "woff2" => "font/woff2",
            _ => "application/octet-stream",
        };
        let file = fs::File::open(&place)?;
        let meta = file.metadata()?;
        if meta.is_dir() {
            return Err(Reply::error(404, "not found"));
        }
        // Built files carry a hash in their name.
        let cache = if path.starts_with("assets/") { "max-age=31536000, immutable" } else { "no-cache" };
        let mut reply = Reply::new(200, kind, "").with("Cache-Control", cache).with("X-Frame-Options", "DENY");
        reply.body = Body::File(file, meta.len());
        Ok(reply)
    }
}

const PART: &str = ".mistry-part";

fn lock<T>(what: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

/// Says that it is over, however it ends.
struct Finished(Arc<Mutex<Progress>>);

impl Drop for Finished {
    fn drop(&mut self) {
        lock(&self.0).running = false;
    }
}

/// Folders of `games/` that the page shows.
fn shown(folder: &str) -> bool {
    SYSTEMS.iter().any(|s| s.id == folder && !folder.starts_with('_'))
}

/// An answer that is not sent again to who has it already.
fn unless_known(text: String, headers: &HashMap<String, String>) -> Reply {
    let mut hasher = DefaultHasher::new();
    text.hash(&mut hasher);
    let tag = format!("\"{:x}\"", hasher.finish());
    let had = headers.get("if-none-match") == Some(&tag);
    let mut reply = Reply::json(if had { String::new() } else { text });
    reply.status = if had { 304 } else { 200 };
    reply.with("Cache-Control", "private, no-cache").with("ETag", tag)
}

/// A cover as the page asks for it.
fn cover_path(system: &System, name: &str) -> String {
    quoted(&format!(".meta/{}/{name}", system.id))
}

fn stat(meta: &fs::Metadata) -> String {
    let time = meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |t| t.as_millis());
    let kind = if meta.is_dir() { "directory" } else { "file" };
    let size = if meta.is_dir() { 0 } else { meta.len() };
    format!("{{\"kind\":\"{kind}\",\"size\":{size},\"mtime\":{time}}}")
}

/// Without telling, by the time it takes, how much of it was right.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len() && a.bytes().zip(b.bytes()).fold(0, |d, (x, y)| d | (x ^ y)) == 0
}

/// `bytes=a-b` as a half open range. None when it is not one that fits.
fn byte_range(header: &str, size: u64) -> Option<(u64, u64)> {
    let (start, end) = header.strip_prefix("bytes=")?.split_once('-')?;
    let start: u64 = start.parse().ok()?;
    let end = if end.is_empty() { size } else { end.parse::<u64>().ok()?.checked_add(1)?.min(size) };
    (start < end).then_some((start, end))
}

fn copy(from: &mut impl Read, to: &mut fs::File, length: u64) -> io::Result<()> {
    if io::copy(&mut from.take(length), to)? != length {
        return Err(io::Error::new(io::ErrorKind::UnexpectedEof, "the upload was cut"));
    }
    Ok(())
}

/// None when the other side is done.
fn read_request(reader: &mut impl BufRead) -> io::Result<Option<Request>> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidData, what.to_string());
    let mut lines = Vec::new();
    let mut total = 0;
    loop {
        let mut line = Vec::new();
        total += reader.by_ref().take(8192).read_until(b'\n', &mut line)?;
        if line.is_empty() && lines.is_empty() {
            return Ok(None);
        }
        if !line.ends_with(b"\n") || total > 32768 {
            return Err(bad("request too long or cut"));
        }
        let line = String::from_utf8(line).map_err(|_| bad("not text"))?.trim_end().to_string();
        if line.is_empty() {
            break;
        }
        lines.push(line);
    }
    let mut first = lines.first().map_or("", String::as_str).split(' ');
    let (method, target) = (first.next().unwrap_or(""), first.next().ok_or_else(|| bad("no path"))?);
    let (path, query) = target.split_once('?').unwrap_or((target, ""));
    let headers: HashMap<String, String> = lines[1.min(lines.len())..]
        .iter()
        .filter_map(|l| l.split_once(':'))
        .map(|(name, value)| (name.trim().to_ascii_lowercase(), value.trim().to_string()))
        .collect();
    if headers.contains_key("transfer-encoding") {
        return Err(bad("chunked bodies are not supported"));
    }
    let length = headers.get("content-length").map(|l| l.parse().map_err(|_| bad("bad length"))).transpose()?;
    let query = query.split('&').filter(|p| !p.is_empty());
    Ok(Some(Request {
        method: method.to_string(),
        path: decoded(path).ok_or_else(|| bad("bad path"))?,
        query: query
            .map(|p| p.split_once('=').unwrap_or((p, "")))
            .map(|(k, v)| Some((decoded(k)?, decoded(v)?)))
            .collect::<Option<_>>()
            .ok_or_else(|| bad("bad query"))?,
        headers,
        length,
    }))
}

fn decoded(text: &str) -> Option<String> {
    let mut out = Vec::new();
    let mut bytes = text.bytes();
    while let Some(b) = bytes.next() {
        out.push(match b {
            b'%' => {
                let digits = [bytes.next()?, bytes.next()?];
                u8::from_str_radix(std::str::from_utf8(&digits).ok()?, 16).ok()?
            }
            _ => b,
        });
    }
    String::from_utf8(out).ok()
}

fn send(to: &mut impl Write, reply: Reply, head: bool, close: bool) -> io::Result<()> {
    let reason = match reply.status {
        200 => "OK",
        206 => "Partial Content",
        304 => "Not Modified",
        _ => "Refused",
    };
    let length = match &reply.body {
        Body::Text(text) => text.len() as u64,
        Body::File(_, length) => *length,
    };
    let mut start =
        format!("HTTP/1.1 {} {reason}\r\nContent-Type: {}\r\nContent-Length: {length}\r\n", reply.status, reply.kind);
    start += "X-Content-Type-Options: nosniff\r\nReferrer-Policy: no-referrer\r\n";
    for (name, value) in &reply.headers {
        start += &format!("{name}: {value}\r\n");
    }
    start += if close { "Connection: close\r\n\r\n" } else { "\r\n" };
    to.write_all(start.as_bytes())?;
    if head {
        return Ok(());
    }
    match reply.body {
        Body::Text(text) => to.write_all(text.as_bytes()),
        Body::File(file, length) => {
            let sent = io::copy(&mut file.take(length), to)?;
            if sent == length {
                Ok(())
            } else {
                Err(io::ErrorKind::UnexpectedEof.into())
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Client {
        port: u16,
        cookie: String,
    }

    impl Client {
        /// Status, headers and body of one request.
        fn ask(&self, method: &str, target: &str, headers: &str, body: &[u8]) -> (u16, String, Vec<u8>) {
            let mut stream = TcpStream::connect(("127.0.0.1", self.port)).unwrap();
            let cookie = &self.cookie;
            let length = if body.is_empty() && method == "GET" {
                String::new()
            } else {
                format!("Content-Length: {}\r\n", body.len())
            };
            let head =
                format!("{method} {target} HTTP/1.1\r\nConnection: close\r\nCookie: {cookie}\r\n{length}{headers}\r\n");
            stream.write_all(head.as_bytes()).unwrap();
            let _ = stream.write_all(body);
            let mut answer = Vec::new();
            let _ = stream.read_to_end(&mut answer);
            let split = answer.windows(4).position(|w| w == b"\r\n\r\n").unwrap();
            let head = String::from_utf8(answer[..split].to_vec()).unwrap();
            (head[9..12].parse().unwrap(), head, answer[split + 4..].to_vec())
        }

        fn get(&self, target: &str) -> (u16, String) {
            let (status, _, body) = self.ask("GET", target, "", b"");
            (status, String::from_utf8_lossy(&body).into_owned())
        }

        fn change(&self, method: &str, target: &str, body: &[u8]) -> u16 {
            self.ask(method, target, "X-Mistry: 1\r\n", body).0
        }
    }

    #[test]
    fn titles_that_start_with_the_words_go_first() {
        let rank = |title| likeness(&library::plain(title), &["super", "mario"]);
        assert_eq!(rank("Super Mario World (USA)"), Some(0));
        assert_eq!(rank("New Super Mario Bros."), Some(1));
        assert_eq!(rank("Mario's Super Picross"), Some(2));
        assert_eq!(rank("Dr. Mario"), None);
    }

    #[test]
    fn many_idle_connections_do_not_leave_others_out() {
        let root = std::env::temp_dir().join(format!("mistry-crowd-{}", std::process::id()));
        fs::create_dir_all(root.join("games")).unwrap();
        fs::create_dir_all(root.join("mistry")).unwrap();
        let site = Arc::new(Site::open(&root, Duration::ZERO, Box::new(|| {})).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || site.run(listener, &AtomicBool::new(false), Door::Home));
        // Twice as many as there is room for, all kept open by this side.
        let mut kept = Vec::new();
        for _ in 0..2 * CONNECTIONS {
            let mut stream = TcpStream::connect(("127.0.0.1", port)).unwrap();
            stream.write_all(b"GET / HTTP/1.1\r\n\r\n").unwrap();
            let mut start = [0; 12];
            stream.read_exact(&mut start).unwrap();
            assert_eq!(&start, b"HTTP/1.1 200");
            kept.push(stream);
        }
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn serves_the_card_without_letting_games_change() {
        let root = std::env::temp_dir().join(format!("mistry-web-{}", std::process::id()));
        for (file, body) in [
            ("games/SNES/F-Zero (USA).sfc", "123456789"),
            ("games/X68000/boot.rom", "x"),
            ("games/GAMEBOY/Palettes/1-A.gbp", "no game"),
            ("mistry/library/.meta/SNES/F-Zero.EU.case.png", "x"),
            ("mistry/library/.meta/SNES/details.tsv", "F-Zero (USA).sfc\t1991\tNintendo\tRacing\t1\n"),
            ("mistry/web/index.html", "<h1>hello</h1>"),
            ("MiSTer.ini", "secret"),
        ] {
            fs::create_dir_all(root.join(file).parent().unwrap()).unwrap();
            fs::write(root.join(file), body).unwrap();
        }
        let marks = Arc::new(AtomicUsize::new(0));
        let counted = marks.clone();
        let marked = Box::new(move || {
            counted.fetch_add(1, Ordering::Relaxed);
        });
        let site = Arc::new(Site::open(&root, Duration::ZERO, marked).unwrap());
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || site.run(listener, &AtomicBool::new(false), Door::Home));
        let mut client = Client { port, cookie: String::new() };

        // The page is open, the card is not.
        assert!(client.get("/").1.contains("PIN"));
        assert_eq!(client.get("/api/list?path=").0, 401);
        assert_eq!(client.change("PUT", "/api/file?path=SNES/a.sfc", b"x"), 401);
        assert_eq!(client.change("POST", "/api/login", b"000"), 401);
        let pin = fs::read_to_string(root.join("mistry/web_pin")).unwrap();
        let (status, head, _) = client.ask("POST", "/api/login", "X-Mistry: 1\r\n", pin.as_bytes());
        assert_eq!(status, 200);
        client.cookie = head.split("Set-Cookie: ").nth(1).unwrap().split(';').next().unwrap().to_string();

        // Reading.
        assert_eq!(client.get("/"), (200, "<h1>hello</h1>".into()));
        let (_, list) = client.get("/api/list?path=");
        assert!(list.contains("\"SNES\"") && !list.contains("X68000"), "{list}");
        assert!(client.get("/api/list?path=SNES").1.contains("\"size\":9"));
        assert_eq!(client.get("/api/crc32?path=SNES/F-Zero%20(USA).sfc").1, "\"CBF43926\"");
        // A zip with games is not one of them: its own sum must not hide what it has inside.
        let pack = root.join("games/SNES/Pack.zip");
        fs::write(&pack, crate::library::tests::zip_of(&["Contra.sfc", "Zelda.sfc"])).unwrap();
        assert_eq!(client.get("/api/crc32?path=SNES/Pack.zip").0, 200);
        assert!(client.get("/api/games?path=SNES").1.contains("Pack.zip/Contra.sfc"));
        fs::remove_file(&pack).unwrap();
        assert_eq!(
            client.get("/api/games?path=SNES").1,
            "[{\"title\":\"F-Zero (USA)\",\"group\":\"f zero\",\"path\":\"F-Zero (USA).sfc\",\"crc\":\"CBF43926\",\"bare\":null,\"main\":true,\
              \"cover\":\".meta/SNES/F-Zero.EU.case.png\",\"facts\":[\"1991\",\"Nintendo\",\"Racing\",\"1\"]}]"
        );
        assert_eq!(client.get("/api/games?path=..").0, 404);
        assert_eq!(client.get("/api/lists?path=SNES").1, "{\"favourites\":[],\"own\":[]}");
        fs::create_dir_all(root.join("mistry/lists")).unwrap();
        fs::write(root.join("mistry/favourites"), "SNES\tF-Zero (USA)\tF-Zero (USA).sfc\nNES\tA\ta.nes\n").unwrap();
        fs::write(root.join("mistry/lists/Two"), "SNES\tF-Zero (USA)\tF-Zero (USA).sfc\n").unwrap();
        fs::write(root.join("mistry/lists/Other"), "NES\tA\ta.nes\n").unwrap();
        assert_eq!(
            client.get("/api/lists?path=SNES").1,
            "{\"favourites\":[\"F-Zero (USA).sfc\"],\"own\":[{\"name\":\"Two\",\"paths\":[\"F-Zero (USA).sfc\"]}]}"
        );
        // A favourite, as with X on the TV: in the list and in the classic menu, and once however many times it is asked.
        fs::remove_file(root.join("mistry/favourites")).unwrap();
        let zero = "/api/favourite?path=SNES/F-Zero%20(USA).sfc&on=";
        assert_eq!(client.ask("POST", &format!("{zero}true"), "", b"").0, 403, "no header");
        for _ in 0..2 {
            assert_eq!(client.change("POST", &format!("{zero}true"), b""), 200);
        }
        assert_eq!(
            client.get("/api/favourites").1,
            "[{\"system\":\"SNES\",\"title\":\"F-Zero (USA)\",\"path\":\"F-Zero (USA).sfc\",\"cover\":\".meta/SNES/F-Zero.EU.case.png\"}]"
        );
        assert!(root.join("_Favourites/_SNES/F-Zero.mgl").exists());
        assert_eq!(client.change("POST", &format!("{zero}false"), b""), 200);
        assert_eq!(client.get("/api/favourites").1, "[]");
        let one = "{\"total\":1,\"games\":[{\"system\":\"SNES\",\"title\":\"F-Zero (USA)\",\"path\":\"F-Zero (USA).sfc\",\"cover\":\".meta/SNES/F-Zero.EU.case.png\"}]}";
        assert_eq!(client.get("/api/search?text=fzero").1, one);
        assert_eq!(client.get("/api/search?text=USA%20f-z%C3%A9ro").1, one);
        for text in ["zelda", "zero%20zelda", "%20", ""] {
            assert_eq!(client.get(&format!("/api/search?text={text}")).1, "{\"total\":0,\"games\":[]}", "{text}");
        }
        assert!(!root.join("_Favourites").exists());
        assert_eq!(marks.load(Ordering::Relaxed), 3);
        for path in ["SNES/none.sfc", "SNES", "../MiSTer.ini", "Windows/a.sfc"] {
            assert_eq!(client.change("POST", &format!("/api/favourite?path={path}&on=true"), b""), 404);
        }
        assert_eq!(
            client.get("/api/systems").1,
            "[{\"id\":\"SNES\",\"name\":\"SNES\",\"colour\":\"#4a3f7f\",\"games\":1,\"covers\":[\".meta/SNES/F-Zero.EU.case.png\"]}]"
        );
        let part = client.ask("GET", "/api/file?path=SNES/F-Zero%20(USA).sfc", "Range: bytes=2-4\r\n", b"");
        assert_eq!((part.0, part.2.as_slice()), (206, b"345".as_slice()));
        assert_eq!(client.get("/api/stat?path=SNES/none").1, "null");
        let (_, head, _) = client.ask("GET", "/api/file?path=SNES/F-Zero%20(USA).sfc", "", b"");
        let tag = head.split("ETag: ").nth(1).unwrap().split("\r\n").next().unwrap();
        let again = format!("If-None-Match: {tag}\r\n");
        let (status, _, body) = client.ask("GET", "/api/file?path=SNES/F-Zero%20(USA).sfc", &again, b"");
        assert_eq!((status, body.len()), (304, 0));

        // Adding, never touching what is there.
        assert_eq!(client.change("PUT", "/api/file?path=SNES/new.sfc", b"rom"), 200);
        assert_eq!(fs::read(root.join("games/SNES/new.sfc")).unwrap(), b"rom");
        assert_eq!(client.change("PUT", "/api/file?path=SNES/new.sfc", b"other"), 409);
        assert_eq!(client.change("DELETE", "/api/file?path=SNES/new.sfc", b""), 403);
        assert_eq!(client.change("POST", "/api/rename?path=SNES/new.sfc&to=SNES/b.sfc", b""), 403);
        assert_eq!(client.change("POST", "/api/rename?path=.meta/a&to=SNES/b.sfc", b""), 403);
        assert_eq!(client.change("PUT", "/api/file?path=Windows/new.sfc", b"rom"), 403);
        assert_eq!(client.ask("PUT", "/api/file?path=SNES/c.sfc", "", b"rom").0, 403, "no header");
        assert_eq!(fs::read(root.join("games/SNES/new.sfc")).unwrap(), b"rom");

        // Putting in order makes a zip and leaves the rest as it was.
        fs::write(root.join("games/SNES/Pack.zip"), b"").unwrap();
        let list = "Originals.zip\tCBF43926\tF-Zero (USA).sfc\tF-Zero (USA).sfc\n";
        let arrange = |system: &str, list: &str| {
            let status = client.change("POST", &format!("/api/arrange?path={system}"), list.as_bytes());
            while client.get("/api/arrange").1.contains("\"running\":true") {
                std::thread::sleep(Duration::from_millis(5));
            }
            (status, client.get("/api/arrange").1)
        };
        let answer =
            "{\"system\":\"SNES\",\"running\":false,\"done\":2,\"total\":2,\"made\":1,\"refused\":[],\"failed\":null}";
        assert_eq!(arrange("SNES", list), (200, answer.into()));
        assert!(root.join("games/SNES/F-Zero (USA).sfc").exists());
        assert!(client.get("/api/games?path=SNES").1.contains("Originals.zip/F-Zero (USA).sfc"));
        assert!(arrange("SNES", &list.replace("CB", "00")).1.contains("\"refused\":[\"F-Zero"));
        assert_eq!(arrange("SNES", "Originals.zip\t1\t../a.sfc\ta.sfc").0, 400);
        assert_eq!(arrange("Windows", list).0, 403);

        // A patch, for a game in a zip and for one by itself.
        fs::write(root.join("games/SNES/Zelda.sfc"), b"abcdef").unwrap();
        let blue = crate::patch::tests::ips_of(&[(0, b"new")]);
        for path in ["Originals.zip/F-Zero%20(USA).sfc", "Zelda.sfc"] {
            let call = format!("/api/patch?path=SNES/{path}");
            let add = |name: &str, body: &[u8]| {
                let (status, _, answer) = client.ask("POST", &format!("{call}&name={name}"), "X-Mistry: 1\r\n", body);
                (status, String::from_utf8(answer).unwrap())
            };
            assert_eq!(add("Blue", &blue), (200, "{\"file\":\"Blue.ips\",\"doubtful\":false}".into()));
            assert_eq!(add("blue", &blue), (409, "{\"error\":\"taken\"}".into()));
            assert_eq!(add("Red", b"rubbish"), (400, "{\"error\":\"not-a-patch\"}".into()));
            assert_eq!(add("Red", b"PATCH"), (400, "{\"error\":\"damaged\"}".into()));
            assert_eq!(add("Red", b"PATCHEOF"), (400, "{\"error\":\"unchanged\"}".into()));
            assert!(client.get("/api/games?path=SNES").1.contains("\"patches\":[\"Blue.ips\"]"));
            assert_eq!(client.ask("DELETE", &format!("{call}&name=Blue.ips"), "", b"").0, 403, "no header");
            assert_eq!(client.change("DELETE", &format!("{call}&name=../Blue.ips"), b""), 400);
            assert_eq!(client.change("DELETE", &format!("{call}&name=Red.ips"), b""), 404);
            assert_eq!(client.change("DELETE", &format!("{call}&name=Blue.ips"), b""), 200);
            assert!(!client.get("/api/games?path=SNES").1.contains("patches"));
        }
        // One that was made for the file of a copier is kept as it has to be.
        let moved = crate::patch::tests::ips_of(&[(512 + 1, b"x")]);
        assert_eq!(client.change("POST", "/api/patch?path=SNES/Zelda.sfc&name=Old&header=true", &moved), 200);
        let place =
            fs::read_dir(root.join("mistry/patches/SNES")).unwrap().next().unwrap().unwrap().path().join("Old.ips");
        assert_eq!(fs::read(place).unwrap(), crate::patch::tests::ips_of(&[(1, b"x")]));
        assert_eq!(client.change("DELETE", "/api/patch?path=SNES/Zelda.sfc&name=Old.ips", b""), 200);
        assert_eq!(client.change("POST", "/api/patch?path=SNES/none.sfc&name=a", &blue), 404);
        assert_eq!(fs::read(root.join("games/SNES/Zelda.sfc")).unwrap(), b"abcdef");
        assert_eq!(fs::read_dir(root.join("mistry/patches/SNES")).unwrap().count(), 0);

        // Its own notes, in Mistry's folder.
        assert_eq!(client.change("PUT", "/api/file?path=.meta/SNES/a.json", b"{"), 200);
        assert_eq!(client.change("PUT", "/api/file?path=.meta/SNES/a.json&append", b"}"), 200);
        assert_eq!(fs::read(root.join("mistry/library/.meta/SNES/a.json")).unwrap(), b"{}");
        assert_eq!(client.change("DELETE", "/api/file?path=.meta/SNES", b""), 200);

        // Nothing outside.
        for path in
            ["../MiSTer.ini", "/etc/passwd", "SNES/../../MiSTer.ini", "%2e%2e/MiSTer.ini", ".meta/../../../MiSTer.ini"]
        {
            assert_eq!(client.get(&format!("/api/file?path={path}")).0, 400, "{path}");
        }
        assert_eq!(client.get("/../../MiSTer.ini").0, 400);
        assert_eq!(client.change("DELETE", "/api/file?path=.", b""), 400);
        assert_eq!(client.change("DELETE", "/api/file?path=", b""), 403);
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn stops_when_told() {
        let root = std::env::temp_dir().join(format!("mistry-stop-{}", std::process::id()));
        fs::create_dir_all(root.join("mistry")).unwrap();
        let server = Server::start(&root, 0, Box::new(|| ())).unwrap();
        let port = server.port;
        assert_eq!(Client { port, cookie: String::new() }.get("/").0, 200);
        drop(server);
        std::thread::sleep(Duration::from_millis(100));
        assert!(TcpStream::connect(("127.0.0.1", port)).is_err());
        fs::remove_dir_all(&root).unwrap();
    }

    #[test]
    fn a_cut_upload_leaves_nothing() {
        let root = std::env::temp_dir().join(format!("mistry-cut-{}", std::process::id()));
        fs::create_dir_all(root.join("games/SNES")).unwrap();
        fs::create_dir_all(root.join("mistry")).unwrap();
        let site = Site::open(&root, Duration::ZERO, Box::new(|| ())).unwrap();
        assert!(site.write("SNES/a.sfc", &mut &b"half"[..], Some(8), false).is_err());
        assert_eq!(fs::read_dir(root.join("games/SNES")).unwrap().count(), 0);
        fs::remove_dir_all(&root).unwrap();
    }
}
