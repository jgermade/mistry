//! Tells whether something changed in the folders of a system, so that they are read only then.
//! Nothing runs meanwhile: the kernel keeps the news until they are asked for.

#[cfg(not(target_os = "linux"))]
use std::path::PathBuf;

#[cfg(target_os = "linux")]
pub use linux::Watch;

/// The systems with news.
#[derive(Debug, PartialEq)]
pub enum News {
    #[cfg_attr(not(target_os = "linux"), allow(dead_code))]
    Of(Vec<&'static str>),
    /// Too many to tell, or in the folder that holds them all.
    All,
}

/// Without a way to know, everything is read each time.
#[cfg(not(target_os = "linux"))]
pub struct Watch;

#[cfg(not(target_os = "linux"))]
impl Watch {
    pub fn new(_games: PathBuf) -> Option<Watch> {
        None
    }

    pub fn follow(&mut self, _id: &'static str, _folders: &[PathBuf]) -> bool {
        false
    }

    pub fn news(&mut self) -> News {
        News::All
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use super::News;
    use std::collections::HashMap;
    use std::ffi::CString;
    use std::fs;
    use std::io::Read;
    use std::os::fd::{AsRawFd, FromRawFd};
    use std::os::unix::ffi::OsStrExt;
    use std::os::unix::fs::MetadataExt;
    use std::path::{Path, PathBuf};

    pub struct Watch {
        queue: fs::File,
        /// Whose folder each one is; empty for the one that holds them all.
        owners: HashMap<i32, &'static str>,
        device: u64,
    }

    impl Watch {
        pub fn new(games: PathBuf) -> Option<Watch> {
            // SAFETY: a plain call, and the descriptor it gives is nobody else's.
            let queue = unsafe {
                let fd = libc::inotify_init1(libc::IN_NONBLOCK | libc::IN_CLOEXEC);
                if fd < 0 {
                    return None;
                }
                fs::File::from_raw_fd(fd)
            };
            let device = fs::metadata(&games).ok()?.dev();
            let mut watch = Watch { queue, owners: HashMap::new(), device };
            watch.add("", &games).then_some(watch)
        }

        fn add(&mut self, id: &'static str, folder: &Path) -> bool {
            // What changes in a network drive from another computer is not told.
            if fs::metadata(folder).map_or(true, |m| m.dev() != self.device) {
                return false;
            }
            let Ok(path) = CString::new(folder.as_os_str().as_bytes()) else { return false };
            let mask = libc::IN_CREATE
                | libc::IN_DELETE
                | libc::IN_MOVED_FROM
                | libc::IN_MOVED_TO
                | libc::IN_CLOSE_WRITE
                | libc::IN_DELETE_SELF
                | libc::IN_MOVE_SELF
                | libc::IN_ONLYDIR;
            // SAFETY: the path ends in zero and outlives the call.
            let watch = unsafe { libc::inotify_add_watch(self.queue.as_raw_fd(), path.as_ptr(), mask) };
            if watch >= 0 {
                self.owners.insert(watch, id);
            }
            watch >= 0
        }

        /// To be called before reading them. False if they cannot be followed.
        pub fn follow(&mut self, id: &'static str, folders: &[PathBuf]) -> bool {
            folders.iter().all(|folder| self.add(id, folder))
        }

        pub fn news(&mut self) -> News {
            let mut found = Vec::new();
            let mut all = false;
            let mut chunk = [0u8; 16 << 10];
            while let Ok(n @ 1..) = self.queue.read(&mut chunk) {
                let mut at = 0;
                while at + 16 <= n {
                    let word = |i: usize| u32::from_ne_bytes(std::array::from_fn(|b| chunk[at + i + b]));
                    let (watch, mask) = (word(0) as i32, word(4));
                    match self.owners.get(&watch) {
                        Some(&"") | None => all = true,
                        Some(id) if !found.contains(id) => found.push(*id),
                        Some(_) => {}
                    }
                    if mask & libc::IN_IGNORED != 0 {
                        self.owners.remove(&watch);
                    }
                    at += 16 + word(12) as usize;
                }
            }
            if all {
                News::All
            } else {
                News::Of(found)
            }
        }
    }

    #[cfg(test)]
    mod tests {
        use super::*;

        #[test]
        fn tells_what_changed() {
            let root = std::env::temp_dir().join(format!("mistry-watch-{}", std::process::id()));
            let (snes, nes) = (root.join("SNES"), root.join("NES"));
            fs::create_dir_all(snes.join("Hacks")).unwrap();
            fs::create_dir_all(&nes).unwrap();
            let mut watch = Watch::new(root.clone()).unwrap();
            assert!(watch.follow("SNES", &[snes.clone(), snes.join("Hacks")]) && watch.follow("NES", &[nes.clone()]));
            assert_eq!(watch.news(), News::Of(vec![]));
            fs::write(snes.join("Hacks/a.sfc"), b"x").unwrap();
            assert_eq!(watch.news(), News::Of(vec!["SNES"]));
            fs::read(snes.join("Hacks/a.sfc")).unwrap();
            assert_eq!(watch.news(), News::Of(vec![]));
            fs::rename(snes.join("Hacks/a.sfc"), nes.join("b.nes")).unwrap();
            assert_eq!(watch.news(), News::Of(vec!["SNES", "NES"]));
            fs::create_dir(root.join("GBA")).unwrap();
            assert_eq!(watch.news(), News::All);
            assert!(!watch.follow("GBA", &[root.join("none")]));
            fs::remove_dir_all(&root).unwrap();
        }
    }
}
