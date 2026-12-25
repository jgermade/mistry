//! Turns Mistry on and off. The only thing that changes is `main=` in the
//! `[MiSTer]` section of `MiSTer.ini`; without it the stock program runs alone.

use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

pub const PROGRAM: &str = "mistry/MiSTer_mistry";
/// Goes before a `main=` that was there already, to put it back later.
const KEPT: &str = ";mistry;";

fn section(line: &str) -> Option<&str> {
    line.trim_start().strip_prefix('[').and_then(|rest| rest.split(']').next())
}

fn main_value(line: &str) -> Option<&str> {
    let (key, value) = line.split_once('=')?;
    key.trim().eq_ignore_ascii_case("main").then(|| value.split(';').next().unwrap_or("").trim())
}

fn is_ours(line: &str) -> bool {
    main_value(line).is_some_and(|value| value.eq_ignore_ascii_case(PROGRAM))
}

fn is_on(ini: &str) -> bool {
    let mut common = false;
    let mut on = false;
    for line in ini.lines() {
        if let Some(name) = section(line) {
            common = name.eq_ignore_ascii_case("MiSTer");
        } else if common && main_value(line).is_some() {
            on = is_ours(line);
        }
    }
    on
}

fn turned_off(ini: &str) -> String {
    ini.split_inclusive('\n')
        .filter(|line| !is_ours(line))
        .map(|line| line.strip_prefix(KEPT).unwrap_or(line))
        .collect()
}

fn turned_on(ini: &str) -> String {
    let ini = turned_off(ini);
    let end = if ini.contains("\r\n") { "\r\n" } else { "\n" };
    let ours = format!("main={PROGRAM}{end}");
    let mut out = String::with_capacity(ini.len() + 64);
    let (mut common, mut added) = (false, false);
    for line in ini.split_inclusive('\n') {
        if let Some(name) = section(line) {
            common = name.eq_ignore_ascii_case("MiSTer");
        } else if common && main_value(line).is_some() {
            out.push_str(KEPT);
        }
        out.push_str(line);
        if common && !added {
            if !line.ends_with('\n') {
                out.push_str(end);
            }
            out.push_str(&ours);
            added = true;
        }
    }
    if added {
        out
    } else {
        format!("[MiSTer]{end}{ours}{out}")
    }
}

/// The new file replaces the old one in one step: a power cut leaves one or the other.
pub fn replace(path: &Path, text: &[u8]) -> io::Result<()> {
    let new = path.with_extension("ini.mistry-new");
    let mut file = File::create(&new)?;
    file.write_all(text)?;
    file.sync_all()?;
    fs::rename(&new, path)
}

// The file may have comments in any encoding, so bytes map to characters one to one.
fn read(path: &Path) -> io::Result<String> {
    match fs::read(path) {
        Ok(bytes) => Ok(bytes.into_iter().map(char::from).collect()),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(String::new()),
        Err(e) => Err(e),
    }
}

fn bytes(text: &str) -> Vec<u8> {
    text.chars().map(|c| c as u8).collect()
}

pub fn status(root: &Path) -> io::Result<bool> {
    Ok(is_on(&read(&root.join("MiSTer.ini"))?))
}

pub fn set(root: &Path, on: bool) -> io::Result<()> {
    let path = root.join("MiSTer.ini");
    let old = read(&path)?;
    if on && !root.join(PROGRAM).is_file() {
        return Err(io::Error::other(format!("{PROGRAM} is missing: run the update script")));
    }
    let new = if on { turned_on(&old) } else { turned_off(&old) };
    if new == old {
        return Ok(());
    }
    if on && !is_on(&old) {
        replace(&root.join("mistry/MiSTer.ini"), &bytes(&old))?;
    }
    replace(&path, &bytes(&new))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn on_and_off_leaves_the_file_as_it_was() {
        for ini in [
            "[MiSTer]\r\nvideo_mode=8 ; main=no\r\n;main=x\r\n\r\n[N64]\r\nmain=other\r\n",
            "; first\n[mister]\nMain = MiSTer_other\nfb_size=0\n[SNES]\nfb_size=1",
            "[SNES]\nfb_size=1\n[MiSTer]\n",
        ] {
            assert!(!is_on(ini));
            let on = turned_on(ini);
            assert!(is_on(&on), "{on}");
            assert_eq!(on.lines().filter(|line| is_ours(line)).count(), 1);
            assert_eq!(turned_on(&on), on);
            assert_eq!(turned_off(&on), ini);
        }
    }

    #[test]
    fn other_programs_stay() {
        let on = turned_on("[MiSTer]\nmain=one\n[N64]\nmain=two\n");
        assert_eq!(on, format!("[MiSTer]\nmain={PROGRAM}\n;mistry;main=one\n[N64]\nmain=two\n"));
    }

    #[test]
    fn works_without_the_section() {
        for ini in ["", "[SNES]\nfb_size=1\n", "[MiSTer]"] {
            assert!(is_on(&turned_on(ini)), "{ini}");
        }
    }

    #[test]
    fn files_are_replaced_and_kept() {
        let root = std::env::temp_dir().join(format!("mistry-install-{}", std::process::id()));
        fs::create_dir_all(root.join("mistry")).unwrap();
        let ini = root.join("MiSTer.ini");
        let old = b"[MiSTer]\r\n; caf\xe9 \xc3\xa9\r\n";
        fs::write(&ini, old).unwrap();
        assert!(set(&root, true).is_err(), "nothing to run yet");
        assert_eq!(fs::read(&ini).unwrap(), old);
        fs::write(root.join(PROGRAM), "").unwrap();
        set(&root, true).unwrap();
        assert!(status(&root).unwrap());
        assert_eq!(fs::read(root.join("mistry/MiSTer.ini")).unwrap(), old);
        set(&root, false).unwrap();
        assert_eq!(fs::read(&ini).unwrap(), old);
        fs::remove_dir_all(&root).unwrap();
    }
}
