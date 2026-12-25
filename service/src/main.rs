//! Mistry service. Runs on the MiSTer next to the patched main program, which
//! sends it the player's input and shows what it draws.

mod app;
mod canvas;
mod device;
mod library;
mod link;
mod scene;
mod views;

use std::os::unix::fs::PermissionsExt;
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, Sender};
use std::time::Instant;
use std::{env, fs, io, process, thread};

use app::{App, CoverId, Effect, Input, Key};
use canvas::Image;
use device::Device;
use views::library::Grid;

const SOCKET: &str = "/tmp/mistry.sock";
const ROOT: &str = "/media/fat";

fn main() {
    let args: Vec<String> = env::args().skip(1).collect();
    let args: Vec<&str> = args.iter().map(String::as_str).collect();
    let result = match args[..] {
        ["serve"] => serve(),
        ["preview", root, size, out, screen, ref keys @ ..] => preview(root, size, out, screen, keys),
        _ => {
            eprintln!("usage: mistry serve\n       mistry preview ROOT WIDTHxHEIGHT OUT.png home|FRAME.png [KEY...]");
            process::exit(2);
        }
    };
    if let Err(e) = result {
        eprintln!("mistry: {e}");
        process::exit(1);
    }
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
        _ => return None,
    })
}

enum Event {
    Message(String),
    Gone,
    Cover(CoverId, Option<Image>),
}

struct CoverJob {
    id: CoverId,
    path: PathBuf,
    w: i32,
    h: i32,
}

/// Decoding a cover takes tens of milliseconds, so the menu does not wait.
fn cover_loader(events: Sender<Event>) -> Sender<CoverJob> {
    let (jobs, queue) = mpsc::channel::<CoverJob>();
    thread::spawn(move || {
        for job in queue {
            let image = Image::read_png(&job.path).map(|i| i.fitted(job.w, job.h));
            if events.send(Event::Cover(job.id, image)).is_err() {
                return;
            }
        }
    });
    jobs
}

fn serve() -> io::Result<()> {
    if UnixStream::connect(SOCKET).is_ok() {
        return Err(io::Error::new(io::ErrorKind::AddrInUse, "already running"));
    }
    let _ = fs::remove_file(SOCKET);
    let listener = UnixListener::bind(SOCKET)?;
    fs::set_permissions(SOCKET, fs::Permissions::from_mode(0o600))?;
    let device = Device::open()?;
    let (events, inbox) = mpsc::channel();
    let covers = cover_loader(events.clone());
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
        if let Err(e) = session(&mut app, &device, client, &inbox, &covers) {
            eprintln!("session: {e}");
        }
    }
    Ok(())
}

fn session(
    app: &mut App,
    device: &Device,
    mut client: UnixStream,
    inbox: &Receiver<Event>,
    covers: &Sender<CoverJob>,
) -> io::Result<()> {
    let trace = Path::new("/tmp/mistry-trace").exists();
    let mut osd = Vec::new();
    for event in inbox {
        let start = Instant::now();
        let (name, input) = match event {
            Event::Gone => {
                app.handle(Input::Closed);
                return Ok(());
            }
            Event::Cover(id, image) => ("cover".to_string(), Input::Cover(id, image)),
            Event::Message(message) => {
                let fields: Vec<&str> = message.splitn(6, '\t').collect();
                let input = match fields[..] {
                    ["pause", core, w, h, states, title] => Input::Pause {
                        core: core.into(),
                        title: title.into(),
                        w: number(w)?,
                        h: number(h)?,
                        states: states == "1",
                        frame: device.capture(),
                    },
                    ["home", w, h] => Input::Home { w: number(w)?, h: number(h)? },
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
        let from_main = !matches!(input, Input::Cover(..));
        for effect in app.handle(input) {
            match effect {
                Effect::Screen(damage) => {
                    let drawn = start.elapsed();
                    osd.clear();
                    device.present(app.canvas().expect("a screen was drawn"), &damage);
                    link::send(&mut client, b"screen")?;
                    if trace {
                        let area: i32 = damage.iter().map(|r| r.w * r.h).sum();
                        eprintln!("{name:?} drawn {:.1} ms, shown {:.1} ms, {area} px", ms(drawn), ms(start.elapsed()));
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
                Effect::SaveState => link::send(&mut client, b"save")?,
                Effect::LoadState => link::send(&mut client, b"load")?,
                Effect::Load(path) => link::send(&mut client, format!("launch\t{}", path.display()).as_bytes())?,
                Effect::LoadCover { id, path, w, h } => {
                    let _ = covers.send(CoverJob { id, path, w, h });
                }
            }
        }
        if from_main {
            link::send(&mut client, b"done")?;
        }
    }
    Ok(())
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
        Input::Pause { core: "SNES".into(), title: "F-Zero (USA)".into(), w, h, states: false, frame }
    }];
    for name in keys {
        inputs.push(Input::Key(key(name).ok_or_else(|| bad("key"))?));
    }
    let mut osd = None;
    for input in inputs {
        for effect in app.handle(input) {
            match effect {
                Effect::LoadCover { id, path, w, h } => {
                    app.handle(Input::Cover(id, Image::read_png(&path).map(|i| i.fitted(w, h))));
                }
                Effect::Osd(image) => osd = Some(image),
                Effect::Screen(_) => osd = None,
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
