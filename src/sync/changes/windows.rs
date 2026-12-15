use super::*;
use std::{io, os::windows::ffi::OsStrExt, time::Duration};
use windows_sys::Win32::{
    Foundation::{HANDLE, INVALID_HANDLE_VALUE, WAIT_FAILED, WAIT_OBJECT_0},
    Networking::WinSock::*,
    Storage::FileSystem::*,
    System::Threading::WaitForMultipleObjects,
};

pub struct Watch {
    directory: HANDLE,
    incoming: WSAEVENT,
}

fn socket_error() -> io::Error {
    // SAFETY: reads only the calling thread's error state.
    io::Error::from_raw_os_error(unsafe { WSAGetLastError() })
}

impl Watch {
    pub fn new(path: &Path) -> Result<Self> {
        let parent = path.parent().context("missing parent")?;
        let name: Vec<_> = parent.as_os_str().encode_wide().chain([0]).collect();
        // SAFETY: name is NUL terminated. Drop owns the returned handle.
        let directory = unsafe {
            FindFirstChangeNotificationW(
                name.as_ptr(),
                0,
                FILE_NOTIFY_CHANGE_FILE_NAME
                    | FILE_NOTIFY_CHANGE_LAST_WRITE
                    | FILE_NOTIFY_CHANGE_SIZE,
            )
        };
        if directory == INVALID_HANDLE_VALUE {
            return Err(io::Error::last_os_error().into());
        }
        Ok(Self {
            directory,
            incoming: WSA_INVALID_EVENT,
        })
    }

    pub fn listen(&mut self, listener: &Socket) -> Result<()> {
        // SAFETY: the listener has initialized Winsock. Keep the event alive
        // across waits and close it after the listener drops.
        unsafe {
            if self.incoming == WSA_INVALID_EVENT {
                self.incoming = WSACreateEvent();
                if self.incoming == WSA_INVALID_EVENT {
                    return Err(socket_error().into());
                }
            }
            if WSAEventSelect(listener.as_raw_socket() as _, self.incoming, FD_ACCEPT as _) != 0 {
                return Err(socket_error().into());
            }
        }
        Ok(())
    }

    pub fn wait(&mut self, listener: Option<&Socket>, timeout: Duration) -> Result<bool> {
        let handles = [self.directory, self.incoming as HANDLE];
        let count = if listener.is_some() { 2 } else { 1 };
        let ms = timeout.as_millis().min(u128::from(u32::MAX - 1)) as u32;
        // SAFETY: both handles remain owned by this watch throughout the wait.
        unsafe {
            let event = WaitForMultipleObjects(count, handles.as_ptr(), 0, ms);
            if event == WAIT_FAILED {
                return Err(io::Error::last_os_error().into());
            }
            if event == WAIT_OBJECT_0 {
                if FindNextChangeNotification(self.directory) == 0 {
                    return Err(io::Error::last_os_error().into());
                }
                return Ok(true);
            }
            if event == WAIT_OBJECT_0 + 1
                && let Some(socket) = listener
            {
                let mut events = WSANETWORKEVENTS::default();
                if WSAEnumNetworkEvents(socket.as_raw_socket() as _, self.incoming, &mut events)
                    != 0
                {
                    return Err(socket_error().into());
                }
            }
        }
        Ok(false)
    }
}

#[cfg(test)]
fn detach(stream: &std::net::TcpStream) -> Result<()> {
    use std::os::windows::io::AsRawSocket;
    // SAFETY: accepted sockets inherit the listener's event association.
    if unsafe { WSAEventSelect(stream.as_raw_socket() as _, 0, 0) } != 0 {
        return Err(socket_error().into());
    }
    Ok(())
}

impl Drop for Watch {
    fn drop(&mut self) {
        // SAFETY: these handles have a single owner and no pending waits.
        unsafe {
            FindCloseChangeNotification(self.directory);
            if self.incoming != WSA_INVALID_EVENT {
                WSACloseEvent(self.incoming);
            }
        }
    }
}

#[test]
fn repeated_accepts_wake_the_runner() -> Result<()> {
    use std::{
        io::{Read, Write},
        net::{TcpListener, TcpStream},
    };
    let dir = tempfile::tempdir()?;
    let mut watch = Watch::new(&dir.path().join("db"))?;
    let listener = TcpListener::bind(("127.0.0.1", 0))?;
    watch.listen(&listener)?;
    for _ in 0..2 {
        let mut client = TcpStream::connect(listener.local_addr()?)?;
        let start = std::time::Instant::now();
        assert!(!watch.wait(Some(&listener), Duration::from_secs(5))?);
        assert!(start.elapsed() < Duration::from_secs(4));
        let (mut stream, _) = listener.accept()?;
        detach(&stream)?;
        stream.set_nonblocking(false)?;
        stream.set_read_timeout(Some(Duration::from_secs(1)))?;
        client.write_all(b"ok")?;
        let mut bytes = [0; 2];
        stream.read_exact(&mut bytes)?;
        assert_eq!(&bytes, b"ok");
    }
    Ok(())
}
