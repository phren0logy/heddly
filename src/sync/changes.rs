//! Wake the sync loop on SQLite or policy writes. The loop checks the
//! committed data version and reloads policy, so duplicate events are fine.
use anyhow::{Context, Result};
use std::path::Path;

#[cfg(target_os = "linux")]
pub struct Watch {
    fd: std::os::fd::OwnedFd,
}

#[cfg(target_os = "linux")]
impl std::os::fd::AsFd for Watch {
    fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
        self.fd.as_fd()
    }
}
#[cfg(target_os = "linux")]
impl Watch {
    pub fn new(db: &Path) -> Result<Self> {
        use rustix::fs::inotify::{self, CreateFlags, WatchFlags};
        let fd = inotify::init(CreateFlags::CLOEXEC | CreateFlags::NONBLOCK)?;
        inotify::add_watch(
            &fd,
            db.parent().context("missing parent")?,
            WatchFlags::MODIFY
                | WatchFlags::CLOSE_WRITE
                | WatchFlags::MOVED_TO
                | WatchFlags::DELETE
                | WatchFlags::CREATE,
        )?;
        Ok(Self { fd })
    }

    pub fn drain(&mut self) -> Result<()> {
        let mut buf = [std::mem::MaybeUninit::uninit(); 8192];
        let mut events = rustix::fs::inotify::Reader::new(&self.fd, &mut buf);
        while events.next().is_ok() {}
        Ok(())
    }
}

#[cfg(target_os = "macos")]
pub use mac::Watch;

#[cfg(target_os = "macos")]
mod mac {
    use super::*;
    use rustix::event::kqueue::{Event, EventFilter, EventFlags, VnodeEvents, kevent, kqueue};
    use std::{
        fs::File,
        os::fd::{AsRawFd, OwnedFd},
        path::PathBuf,
    };

    pub struct Watch {
        // Drop the queue before any registered file.
        fd: OwnedFd,
        _directory: File,
        _wal: Option<File>,
        db: PathBuf,
    }

    impl std::os::fd::AsFd for Watch {
        fn as_fd(&self) -> std::os::fd::BorrowedFd<'_> {
            self.fd.as_fd()
        }
    }

    impl Watch {
        pub fn new(db: &Path) -> Result<Self> {
            use std::os::unix::fs::OpenOptionsExt;
            let directory = File::open(db.parent().context("missing parent")?)?;
            let mut path = db.as_os_str().to_owned();
            path.push("-wal");
            let mut watch = Self {
                fd: kqueue()?,
                _directory: directory,
                _wal: None,
                db: db.to_owned(),
            };
            // The directory covers atomic policy replacement and WAL creation.
            // Arm it before looking for the WAL, including the first write.
            watch.register(&watch._directory)?;
            match File::options()
                .read(true)
                .custom_flags(rustix::fs::OFlags::NOFOLLOW.bits() as i32)
                .open(path)
            {
                Ok(file) => {
                    watch._wal = Some(file);
                    watch.register(watch._wal.as_ref().unwrap())?;
                }
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => (),
                Err(e) => return Err(e.into()),
            }
            Ok(watch)
        }
        fn register(&self, file: &File) -> Result<()> {
            let filter = EventFilter::Vnode {
                vnode: file.as_raw_fd(),
                flags: VnodeEvents::WRITE | VnodeEvents::DELETE | VnodeEvents::RENAME,
            };
            let event = Event::new(
                filter,
                EventFlags::ADD | EventFlags::CLEAR,
                std::ptr::null_mut(),
            );
            let mut empty: [Event; 0] = [];
            // SAFETY: both registered files live inside Watch and outlive fd.
            unsafe {
                kevent(&self.fd, &[event], &mut empty[..], None)?;
            }
            Ok(())
        }
        pub fn drain(&mut self) -> Result<()> {
            // Re-arm before dropping the old queue. A checkpoint may replace
            // the WAL. The caller checks policy and data_version after this.
            *self = Self::new(&self.db)?;
            Ok(())
        }
    }
}

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::Watch;

/// The listening socket the runner waits on alongside library changes.
#[cfg(unix)]
pub type Socket = dyn std::os::fd::AsFd;
#[cfg(windows)]
pub type Socket = dyn std::os::windows::io::AsRawSocket;

#[cfg(unix)]
impl Watch {
    pub fn wait(
        &mut self,
        listener: Option<&Socket>,
        timeout: std::time::Duration,
    ) -> Result<bool> {
        use rustix::event::{PollFd, PollFlags, Timespec, poll};
        let socket = listener.map(|s| s.as_fd());
        let mut fds = vec![PollFd::new(&*self, PollFlags::IN)];
        if let Some(socket) = &socket {
            fds.push(PollFd::new(socket, PollFlags::IN));
        }
        poll(&mut fds, Some(&Timespec::try_from(timeout)?))?;
        if fds[0].revents().is_empty() {
            return Ok(false);
        }
        self.drain()?;
        Ok(true)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn wait(watch: &mut Watch) -> Result<()> {
        assert!(watch.wait(None, std::time::Duration::from_secs(5))?);
        Ok(())
    }

    #[test]
    fn database_and_atomic_policy_writes_wake_the_runner() -> Result<()> {
        let home = tempfile::tempdir()?;
        let path = home.path().join("library.db");
        crate::Library::create(&path)?;
        let mut library = crate::Library::open(&path)?;
        let mut watch = Watch::new(&path)?;
        library.create_tag("first")?;
        wait(&mut watch)?;
        library.create_tag("second")?;
        wait(&mut watch)?;
        super::super::set_enabled(&path, false)?;
        wait(&mut watch)?;
        Ok(())
    }
}
