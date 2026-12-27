//! Mistry service. Runs on the MiSTer next to the patched main program, which
//! sends it the player's input and shows what it draws.

mod app;
mod arrange;
mod canvas;
mod device;
mod font;
mod install;
mod library;
mod link;
mod logos;
mod lzma;
mod nes;
mod patch;
mod remote;
mod scene;
mod shelf;
mod shortcuts;
mod slide;
mod states;
mod views;
mod watch;
mod web;
mod xdelta;
mod zip;

use std::collections::VecDeque;
use std::ops::Range;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;
use std::{env, fs, io, process, thread};

use app::{App, CoverId, Effect, Input, Key, Source, Web};
use canvas::{Image, Rect};
use device::Device;
use library::System;
use shelf::{Choice, Title};
use slide::Slide;
use views::library::Grid;

const SOCKET: &str = "/tmp/mistry.sock";
const ROOT: &str = "/media/fat";

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["serve"] => serve(),
        ["on"] => install::set(Path::new(ROOT), true),
        ["off"] => install::set(Path::new(ROOT), false),
        ["status"] => install::status(Path::new(ROOT)).map(|on| println!("{}", if on { "on" } else { "off" })),
        ["pin"] => pin(Path::new(ROOT)).map(|text| println!("{text}")),
        ["shortcuts"] => shortcuts::refresh(Path::new(ROOT)),
        ["web"] => web::serve(Path::new(ROOT), web::PORT),
        ["web", root, port] => {
            port.parse().map_err(|_| io::Error::other("bad port")).and_then(|p| web::serve(Path::new(root), p))
        }
        ["preview", root, size, out, screen, ref keys @ ..] => preview(root, size, out, screen, keys),
        ["games", root, system, ref title @ ..] => games(Path::new(root), system, title.first().copied()),
        _ => {
            eprintln!("usage: mistry serve\n       mistry on|off|status\n       mistry pin\n       mistry shortcuts\n       mistry web [ROOT PORT]\n       mistry preview ROOT WIDTHxHEIGHT OUT.png home|FRAME.png [KEY...]\n       mistry games ROOT SYSTEM [TITLE]");
            process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("mistry: {e}");
        process::exit(1);
    }
}

/// How to open the web page, for somebody with a terminal.
fn pin(root: &Path) -> io::Result<String> {
    if !root.join("mistry/web_enabled").exists() {
        return Ok("The web page is off. Turn it on in Mistry's settings, on the TV.".into());
    }
    let address = web::address().unwrap_or_else(|| "this MiSTer".into());
    Ok(format!("http://{address}:{}\nPIN: {}", web::PORT, web::pin(root)?))
}

fn key(name: &str) -> Option<Key> {
    Some(match name {
        "up" => Key::Up,
        "down" => Key::Down,
        "left" => Key::Left,
        "right" => Key::Right,
        "select" => Key::Select,
        "back" => Key::Back,
        "menu" => Key::Menu,
        "previous" => Key::Previous,
        "next" => Key::Next,
        "mark" => Key::Mark,
        "lists" => Key::Lists,
        "versions" => Key::Versions,
        _ => return None,
    })
}

enum Event {
    Message(String),
    Gone,
    Cover(CoverId, Option<Image>),
    Games(&'static System, Vec<Title>),
    /// Changed on the web page.
    Favourites,
}

struct Workers {
    covers: Sender<CoverJob>,
    library: Sender<&'static System>,
    web: Option<web::Server>,
    events: Sender<Event>,
    turn: u64,
}

impl Workers {
    /// Turns the web manager on or off, and remembers it for the next start.
    fn set_web(&mut self, on: bool) -> io::Result<()> {
        let mark = Path::new(ROOT).join("mistry/web_enabled");
        if on && self.web.is_none() {
            if !Path::new(ROOT).join("mistry/web/index.html").exists() {
                return Err(io::Error::other("The web manager is not installed"));
            }
            let events = self.events.clone();
            let marked = move || drop(events.send(Event::Favourites));
            self.web = Some(web::Server::start(Path::new(ROOT), web::PORT, Box::new(marked))?);
            fs::write(mark, "")?;
        } else if !on {
            self.web = None;
            let _ = fs::remove_file(mark);
        }
        Ok(())
    }

    fn web_state(&self) -> Web {
        if self.web.is_none() {
            return Web::Off;
        }
        match web::pin(Path::new(ROOT)) {
            Ok(pin) => Web::On { address: web::address().map(|a| format!("http://{a}:{}", web::PORT)), pin },
            Err(e) => Web::Failed(e.to_string()),
        }
    }
}

struct CoverJob {
    /// Which input asked for it.
    turn: u64,
    id: CoverId,
    source: Source,
    w: i32,
    h: i32,
}

/// Decoding a cover takes tens of milliseconds, so the menu does not wait.
fn cover_loader(events: Sender<Event>) -> Sender<CoverJob> {
    let (jobs, queue) = mpsc::channel::<CoverJob>();
    thread::spawn(move || {
        device::give_way();
        let mut waiting: Vec<CoverJob> = Vec::new();
        loop {
            if waiting.is_empty() {
                let Ok(job) = queue.recv() else { return };
                waiting.push(job);
            }
            waiting.extend(queue.try_iter());
            // What was asked for last is what is on screen now.
            let last = waiting.iter().map(|job| job.turn).max();
            let next = waiting.iter().position(|job| Some(job.turn) == last).unwrap_or(0);
            let job = waiting.remove(next);
            let path = job.source.path(Path::new(ROOT));
            let image = path.and_then(|p| Image::read_png(&p)).map(|i| i.fitted(job.w, job.h));
            if events.send(Event::Cover(job.id, image)).is_err() {
                return;
            }
        }
    });
    jobs
}

/// Reading a folder with thousands of zips for the first time takes seconds.
fn librarian(events: Sender<Event>) -> Sender<&'static System> {
    let (jobs, queue) = mpsc::channel();
    thread::spawn(move || {
        device::give_way();
        if let Err(e) = shortcuts::refresh(Path::new(ROOT)) {
            eprintln!("cannot write the shortcuts: {e}");
        }
        for system in queue {
            if events.send(Event::Games(system, shelf::read(Path::new(ROOT), system))).is_err() {
                return;
            }
        }
    });
    jobs
}

/// What happened and was not dealt with yet.
struct Inbox {
    from: Receiver<Event>,
    waiting: VecDeque<Event>,
}

impl Inbox {
    fn next(&mut self) -> Option<Event> {
        self.waiting.pop_front().or_else(|| self.from.recv().ok())
    }

    /// Whether the main program said something.
    fn message(&mut self) -> bool {
        self.waiting.extend(self.from.try_iter());
        self.waiting.iter().any(|e| matches!(e, Event::Message(_) | Event::Gone))
    }
}

/// The picture in motion.
struct Moving<'a> {
    canvas: &'a Image,
    device: &'a Device,
    client: &'a mut UnixStream,
    inbox: &'a mut Inbox,
}

impl slide::Screen for Moving<'_> {
    fn copy(&mut self, lines: Range<i32>, top: i32) {
        self.device.present(self.canvas, top, &[Rect::new(0, lines.start, self.canvas.w, lines.len() as i32)]);
    }

    fn show(&mut self, line: i32) -> io::Result<()> {
        link::send(self.client, format!("line\t{line}").as_bytes())
    }

    fn wait_frame(&mut self) {
        self.device.wait_frame();
    }

    fn key_waiting(&mut self) -> bool {
        self.inbox.message()
    }
}

fn serve() -> io::Result<()> {
    if UnixStream::connect(SOCKET).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AddrInUse, "already running"));
    }
    let _ = fs::remove_file(SOCKET);
    let listener = UnixListener::bind(SOCKET)?;
    fs::set_permissions(SOCKET, fs::Permissions::from_mode(0o600))?;
    let device = Device::open()?;
    let (events, from) = mpsc::channel();
    let mut inbox = Inbox { from, waiting: VecDeque::new() };
    let mut workers = Workers {
        covers: cover_loader(events.clone()),
        library: librarian(events.clone()),
        web: None,
        events: events.clone(),
        turn: 0,
    };
    if Path::new(ROOT).join("mistry/web_enabled").exists() {
        if let Err(e) = workers.set_web(true) {
            eprintln!("cannot start the web manager: {e}");
        }
    }
    let mut app = App::new(ROOT.into());
    // One client at a time: the main program, which restarts with every core.
    for client in listener.incoming() {
        let client = client?;
        let mut reader = client.try_clone()?;
        let events = events.clone();
        thread::spawn(move || {
            while let Ok(message) = link::receive(&mut reader) {
                let _ = events.send(Event::Message(message));
            }
            let _ = events.send(Event::Gone);
        });
        if let Err(e) = session(&mut app, &device, client, &mut inbox, &mut workers) {
            eprintln!("session: {e}");
        }
    }
    Ok(())
}

fn session(
    app: &mut App,
    device: &Device,
    mut client: UnixStream,
    inbox: &mut Inbox,
    workers: &mut Workers,
) -> io::Result<()> {
    let trace = Path::new("/tmp/mistry-trace").exists();
    let mut osd = Vec::new();
    // The line of video memory at the top of the screen, and how far the picture moved last.
    let (mut top, mut reach) = (0, 0);
    loop {
        // Before the next key comes, a copy of the picture goes where it can move from again.
        if let Some(canvas) = app.canvas().filter(|_| reach != 0) {
            let place = slide::better(top, reach, canvas.h, device.lines(canvas.w));
            if let Some(place) = place.filter(|_| !inbox.message()) {
                let mut moving = Moving { canvas, device, client: &mut client, inbox };
                if slide::copy_away(&mut moving, canvas.h, place)? {
                    top = place;
                }
            }
        }
        let Some(event) = inbox.next() else { return Ok(()) };
        let start = Instant::now();
        let (name, input) = match event {
            Event::Gone => {
                app.handle(Input::Closed);
                return Ok(());
            }
            Event::Cover(id, image) => ("cover".to_string(), Input::Cover(id, image)),
            Event::Games(system, games) => (format!("games {}", system.id), Input::Games(system, games)),
            Event::Favourites => ("favourites".to_string(), Input::Favourites),
            Event::Message(message) => {
                let fields: Vec<&str> = message.splitn(6, '\t').collect();
                let input = match fields[..] {
                    ["pause", core, w, h, states, title] => Input::Pause {
                        core: core.into(),
                        title: title.into(),
                        w: number(w)?,
                        h: number(h)?,
                        states: states.into(),
                        frame: device.capture(),
                    },
                    ["home", w, h] => Input::Home { w: number(w)?, h: number(h)? },
                    ["loading", w, h] => Input::Loading { w: number(w)?, h: number(h)? },
                    ["progress", done] => Input::Progress(done.parse().ok()),
                    ["key", name] if key(name).is_some() => Input::Key(key(name).unwrap()),
                    ["closed"] => Input::Closed,
                    ["dump", path] => {
                        dump(app, device, &osd, Path::new(path))?;
                        continue;
                    }
                    _ => {
                        eprintln!("unknown message: {message:?}");
                        continue;
                    }
                };
                (message, input)
            }
        };
        if matches!(input, Input::Pause { .. } | Input::Home { .. } | Input::Loading { .. } | Input::Closed) {
            (top, reach) = (0, 0);
        }
        let mut from_main = !matches!(input, Input::Cover(..) | Input::Games(..) | Input::Favourites);
        workers.turn += 1;
        let mut effects = VecDeque::from(app.handle(input));
        while let Some(effect) = effects.pop_front() {
            match effect {
                Effect::Web(change) => {
                    let changed = change.map_or(Ok(()), |on| workers.set_web(on));
                    let state = changed.map_or_else(|e| Web::Failed(e.to_string()), |()| workers.web_state());
                    effects.extend(app.handle(Input::Web(state)));
                }
                Effect::Screen(damage) => {
                    let drawn = start.elapsed();
                    osd.clear();
                    device.present(app.canvas().expect("a screen was drawn"), top, &damage);
                    link::send(&mut client, b"screen")?;
                    if trace {
                        let area: i32 = damage.iter().map(|r| r.w * r.h).sum();
                        eprintln!("{name:?} drawn {:.1} ms, shown {:.1} ms, {area} px", ms(drawn), ms(start.elapsed()));
                    }
                }
                // It takes a while: the covers can be read meanwhile, and the next key can come.
                Effect::Slide(_) if !effects.is_empty() => effects.push_back(effect),
                Effect::Slide(by) => {
                    let drawn = start.elapsed();
                    let canvas = app.canvas().expect("a screen was drawn");
                    reach = by;
                    let Some(slide) = Slide::new(top, by, canvas.h, device.lines(canvas.w)) else {
                        // No place to move to: it appears where the next one can move from.
                        top = slide::better(top, by, canvas.h, device.lines(canvas.w)).unwrap_or(top);
                        device.present(canvas, top, &[canvas.rect()]);
                        link::send(&mut client, format!("line\t{top}").as_bytes())?;
                        if trace {
                            eprintln!(
                                "{name:?} drawn {:.1} ms, shown {:.1} ms, no slide",
                                ms(drawn),
                                ms(start.elapsed())
                            );
                        }
                        continue;
                    };
                    link::send(&mut client, b"done")?;
                    from_main = false;
                    let frames = slide::run(&slide, &mut Moving { canvas, device, client: &mut client, inbox })?;
                    top = slide.to();
                    if trace {
                        let (drawn, all) = (ms(drawn), ms(start.elapsed()));
                        eprintln!("{name:?} drawn {drawn:.1} ms, slid in {:.1} ms, {frames} frames", all - drawn);
                    }
                }
                Effect::Osd(image) => {
                    link::send(&mut client, &[b"osd\t", &image[..]].concat())?;
                    osd = image;
                    if trace {
                        eprintln!("{name:?} osd {:.1} ms", ms(start.elapsed()));
                    }
                }
                Effect::Close => link::send(&mut client, b"close")?,
                Effect::Classic => link::send(&mut client, b"classic")?,
                Effect::Exit => link::send(&mut client, b"exit")?,
                Effect::SaveState(slot) => link::send(&mut client, format!("save\t{}", slot + 1).as_bytes())?,
                Effect::LoadState(slot) => link::send(&mut client, format!("load\t{}", slot + 1).as_bytes())?,
                Effect::KeepPicture { states, slot, frame } => {
                    thread::spawn(move || {
                        if let Err(e) = states::keep_picture(Path::new(ROOT), &states, slot, &frame) {
                            eprintln!("cannot keep the picture of a save state: {e}");
                        }
                    });
                }
                Effect::Load(choice) => {
                    // The main program waits for as long as it takes.
                    link::send(&mut client, b"busy")?;
                    from_main = false;
                    match choice.launcher(Path::new(ROOT), &env::temp_dir()) {
                        Ok(path) => link::send(&mut client, format!("launch\t{}", path.display()).as_bytes())?,
                        Err(e) => {
                            eprintln!("cannot start {:?}: {e}", choice.title());
                            effects.extend(app.handle(Input::NotMade));
                            from_main = true;
                        }
                    }
                    if trace {
                        eprintln!("{name:?} made in {:.1} ms", ms(start.elapsed()));
                    }
                }
                Effect::Scan(system) => {
                    let _ = workers.library.send(system);
                }
                Effect::LoadCover { id, source, w, h } => {
                    let _ = workers.covers.send(CoverJob { turn: workers.turn, id, source, w, h });
                }
            }
        }
        if from_main {
            link::send(&mut client, b"done")?;
        }
    }
}

fn ms(d: std::time::Duration) -> f64 {
    d.as_secs_f64() * 1000.0
}

fn number(s: &str) -> io::Result<i32> {
    s.parse()
        .ok()
        .filter(|n| (1..=4096).contains(n))
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, format!("bad size {s:?}")))
}

/// For the device tests: what is on screen as `path`, and the state as text.
fn dump(app: &App, device: &Device, osd: &[u8], path: &Path) -> io::Result<()> {
    let game = || device.capture().map(|f| f.scaled_nearest(960, 720)).unwrap_or(Image::new(960, 720, 0xFF00_0000));
    let image = match app.canvas() {
        _ if !osd.is_empty() => with_osd(game(), osd),
        Some(canvas) => canvas.clone(),
        None => game(),
    };
    image.write_png(path)?;
    fs::write(path.with_extension("txt"), app.describe())
}

/// Rebuilds the blending in the cores' osd.v, at twice the size.
fn with_osd(mut frame: Image, osd: &[u8]) -> Image {
    let (left, top) = (frame.w / 2 - 256, frame.h / 2 - 128);
    for y in 0..256 {
        for x in 0..512 {
            let p = &mut frame.px[((top + y) * frame.w + left + x) as usize];
            let on = osd[(y / 16 * 256 + x / 2) as usize] >> (y / 2 % 8) & 1 == 1;
            *p = 0xFF00_0000 | (*p >> 3 & 0x1F1F1F) | 0x200000 | if on { 0xC0C0C0 } else { 0 };
        }
    }
    frame
}

/// Lists the games of a system, or prints the file that launches one.
fn games(root: &Path, system: &str, title: Option<&str>) -> io::Result<()> {
    let missing = |what: &str| io::Error::new(io::ErrorKind::NotFound, format!("no {what:?}"));
    let system = library::system(system).ok_or_else(|| missing(system))?;
    let games = library::scan(root, system);
    let Some(title) = title else {
        games.iter().for_each(|g| println!("{}\t{}", g.title, g.path));
        return Ok(());
    };
    let choices = || shelf::read(root, system).into_iter().flat_map(|title| title.choices());
    let as_it_is = games.iter().find(|g| g.title == title).map(|game| Choice { game: game.clone(), patch: None });
    let choice = as_it_is.or_else(|| choices().find(|choice| choice.title() == title)).ok_or_else(|| missing(title))?;
    println!("{}", choice.launcher(root, &env::temp_dir())?.display());
    Ok(())
}

/// Draws a screen without a MiSTer. ROOT is a folder laid out like the SD card.
fn preview(root: &str, size: &str, out: &str, screen: &str, keys: &[&str]) -> io::Result<()> {
    let bad = |what: &str| io::Error::new(io::ErrorKind::InvalidInput, format!("bad {what}"));
    let (w, h) = size.split_once('x').ok_or_else(|| bad("size"))?;
    let (w, h) = (number(w)?, number(h)?);
    let mut app = App::new(root.into());
    let mut inputs = vec![if screen == "home" {
        Input::Home { w, h }
    } else {
        let frame = Some(Image::read_png(Path::new(screen)).ok_or_else(|| bad("frame"))?);
        let title = "F-Zero (USA)";
        Input::Pause { core: "SNES".into(), title: title.into(), w, h, states: format!("SNES/{title}"), frame }
    }];
    for name in keys {
        inputs.push(Input::Key(key(name).ok_or_else(|| bad("key"))?));
    }
    let mut osd = None;
    for input in inputs {
        let mut effects = VecDeque::from(app.handle(input));
        while let Some(effect) = effects.pop_front() {
            match effect {
                Effect::LoadCover { id, source, w, h } => {
                    let image = source.path(Path::new(root)).and_then(|p| Image::read_png(&p));
                    effects.extend(app.handle(Input::Cover(id, image.map(|i| i.fitted(w, h)))));
                }
                Effect::Web(change) => {
                    let on = Web::On { address: Some("http://192.168.1.20:8779".into()), pin: "123456".into() };
                    effects.extend(app.handle(Input::Web(if change == Some(true) { on } else { Web::Off })));
                }
                Effect::Scan(system) => {
                    effects.extend(app.handle(Input::Games(system, shelf::read(Path::new(root), system))));
                }
                Effect::Osd(image) => osd = Some(image),
                Effect::Screen(_) | Effect::Slide(_) => osd = None,
                _ => {}
            }
        }
    }
    let grid = Grid::new(w, h);
    eprintln!("{}; {}x{} games per screen", app.describe(), grid.columns, grid.rows);
    let image = match osd {
        Some(osd) => {
            with_osd(Image::read_png(Path::new(screen)).ok_or_else(|| bad("frame"))?.scaled_nearest(960, 720), &osd)
        }
        None => app.canvas().ok_or_else(|| bad("screen"))?.clone(),
    };
    image.write_png(Path::new(out))
}
