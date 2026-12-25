//! Save states: the core writes them, the main program puts them in `savestates/`.
//! Mistry only reads that folder; its own part is a picture of each one.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::canvas::Image;

pub const SLOTS: usize = 4;

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Slot {
    pub used: bool,
    /// When it was saved, by the MiSTer's clock.
    pub when: String,
    pub modified: u64,
    /// Only when it was taken with this very state.
    pub picture: Option<PathBuf>,
}

fn seconds(path: &Path) -> Option<u64> {
    let modified = fs::metadata(path).ok()?.modified().ok()?;
    Some(modified.duration_since(UNIX_EPOCH).ok()?.as_secs())
}

fn picture_path(root: &Path, name: &str, slot: usize) -> PathBuf {
    root.join("mistry/states").join(format!("{name}_{}.png", slot + 1))
}

/// `name` is the state's path under `savestates/`, without slot and extension.
pub fn slots(root: &Path, name: &str) -> [Slot; SLOTS] {
    std::array::from_fn(|i| {
        let file = |end: &str| seconds(&root.join("savestates").join(format!("{name}{end}.ss")));
        // Slot 1 had no number in old versions, and the main program still reads it.
        let old = || if i == 0 { file("") } else { None };
        let Some(modified) = file(&format!("_{}", i + 1)).or_else(old) else {
            return Slot::default();
        };
        // The state reaches the card a moment after its picture. Any other distance
        // means that it was saved without Mistry later on.
        let picture = Some(picture_path(root, name, i))
            .filter(|p| seconds(p).is_some_and(|taken| (taken.saturating_sub(5)..taken + 30).contains(&modified)));
        Slot { used: true, when: local_time(modified), modified, picture }
    })
}

pub fn newest(slots: &[Slot; SLOTS]) -> usize {
    (0..SLOTS).rev().max_by_key(|&i| slots[i].modified).unwrap_or(0)
}

pub fn keep_picture(root: &Path, name: &str, slot: usize, frame: &Image) -> std::io::Result<()> {
    let path = picture_path(root, name, slot);
    fs::create_dir_all(path.parent().unwrap_or(root))?;
    frame.scaled_nearest(320, 240).write_png(&path)
}

fn local_time(at: u64) -> String {
    const MONTHS: [&str; 12] = ["Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec"];
    let at = at as libc::time_t;
    // SAFETY: both pointers are valid for the call; tm is plain data.
    let tm = unsafe {
        let mut tm: libc::tm = std::mem::zeroed();
        libc::localtime_r(&at, &mut tm);
        tm
    };
    format!("{} {} {:02}:{:02}", tm.tm_mday, MONTHS[tm.tm_mon.clamp(0, 11) as usize], tm.tm_hour, tm.tm_min)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_picture_belongs_to_one_state() {
        let root = std::env::temp_dir().join(format!("mistry-states-{}", std::process::id()));
        fs::create_dir_all(root.join("savestates/SNES")).unwrap();
        assert!(slots(&root, "SNES/Game").iter().all(|s| !s.used));

        keep_picture(&root, "SNES/Game", 1, &Image::new(256, 224, 0xFF336699)).unwrap();
        let state = root.join("savestates/SNES/Game_2.ss");
        fs::write(&state, b"state").unwrap();
        let found = slots(&root, "SNES/Game");
        assert_eq!(found.iter().map(|s| s.used).collect::<Vec<_>>(), [false, true, false, false]);
        assert!(found[1].picture.is_some() && found[1].when.contains(':'), "{found:?}");
        assert_eq!(newest(&found), 1);

        // Saved again from the classic menu ten minutes later: the picture is stale.
        let later = std::time::SystemTime::now() + std::time::Duration::from_secs(600);
        fs::File::options().append(true).open(&state).unwrap().set_modified(later).unwrap();
        assert!(slots(&root, "SNES/Game")[1].picture.is_none());
        assert_eq!(newest(&Default::default()), 0);
        fs::remove_dir_all(&root).unwrap();
    }
}
