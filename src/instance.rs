//! One copy of the program at a time. The second one passes the project to open to the first one and ends.
//!
//! Priority is decided by a file lock, which the system also releases after the program crashes. Messages go through a local TCP socket; a
//! password from the user's file rejects foreign programs.

use std::fs::{File, TryLockError};
use std::hash::{BuildHasher, Hasher};
use std::io::{Read, Write};
use std::net::{Ipv4Addr, TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(2);

pub enum Start {
    First(Server),
    /// The program is already running; `true` when it received the message.
    Running(bool),
}

pub struct Server {
    lock: File,
    listener: TcpListener,
    token: String,
}

/// Takes the place of the first copy or passes `project` to it.
pub fn start(dir: &Path, project: Option<&Path>) -> std::io::Result<Start> {
    std::fs::create_dir_all(dir)?;
    let lock = File::options().create(true).truncate(false).write(true).open(dir.join("instance.lock"))?;
    let address = dir.join("instance.json");
    match lock.try_lock() {
        Ok(()) => {
            let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
            let token = token();
            write_private(&address, &serde_json::to_vec(&(listener.local_addr()?.port(), &token))?)?;
            Ok(Start::First(Server { lock, listener, token }))
        }
        Err(TryLockError::WouldBlock) => {
            let project = project.map(|p| std::path::absolute(p).unwrap_or_else(|_| p.to_owned()));
            // The first copy may have just started and not be listening yet.
            let start = Instant::now();
            while start.elapsed() < 2 * TIMEOUT {
                if send(&address, project.as_deref()).is_ok() {
                    return Ok(Start::Running(true));
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(Start::Running(false))
        }
        Err(TryLockError::Error(e)) => Err(e),
    }
}

fn send(address: &Path, project: Option<&Path>) -> std::io::Result<()> {
    let (port, token): (u16, String) = serde_json::from_slice(&std::fs::read(address)?)?;
    let mut s = TcpStream::connect_timeout(&(Ipv4Addr::LOCALHOST, port).into(), TIMEOUT)?;
    s.set_read_timeout(Some(TIMEOUT))?;
    s.write_all(&serde_json::to_vec(&(token, project))?)?;
    s.shutdown(std::net::Shutdown::Write)?;
    let mut reply = [0; 2];
    s.read_exact(&mut reply)
}

impl Server {
    /// Receives messages as long as `on_start` returns `true`. The lock lasts as long as this function.
    pub fn serve(self, mut on_start: impl FnMut(Option<PathBuf>) -> bool) {
        for s in self.listener.incoming() {
            let Ok(mut s) = s else {
                std::thread::sleep(Duration::from_millis(100));
                continue;
            };
            let mut data = vec![];
            let read = s.set_read_timeout(Some(TIMEOUT)).and_then(|()| (&s).take(64 * 1024).read_to_end(&mut data));
            let Ok((token, project)) = serde_json::from_slice::<(String, Option<PathBuf>)>(&data) else { continue };
            if read.is_err() || token != self.token {
                continue;
            }
            let go_on = on_start(project);
            let _ = s.write_all(b"ok");
            if !go_on {
                return;
            }
        }
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        // A child process that is just being started has a copy of the handle for a moment, so just closing the file does not always
        // release the lock right away.
        let _ = self.lock.unlock();
    }
}

fn token() -> String {
    // `RandomState` draws its keys from the system generator.
    let part = || std::collections::hash_map::RandomState::new().build_hasher().finish();
    format!("{:016x}{:016x}", part(), part())
}

/// The password file can be read only by its owner.
fn write_private(path: &Path, data: &[u8]) -> std::io::Result<()> {
    let _ = std::fs::remove_file(path);
    let mut o = File::options();
    o.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut o, 0o600);
    o.open(path)?.write_all(data)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_start_is_passed_to_the_first() {
        let t = tempfile::tempdir().unwrap();
        let Start::First(server) = start(t.path(), None).unwrap() else { panic!("the place is free") };
        let (port, _): (u16, String) =
            serde_json::from_slice(&std::fs::read(t.path().join("instance.json")).unwrap()).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let thread = std::thread::spawn(move || {
            server.serve(|p| {
                let last = p.is_none();
                tx.send(p).unwrap();
                !last
            })
        });
        // A message without the password is ignored.
        let mut s = TcpStream::connect((Ipv4Addr::LOCALHOST, port)).unwrap();
        s.write_all(br#"["bad","/foreign"]"#).unwrap();
        drop(s);
        let project = t.path().join("żółw house/a.ccsproj");
        assert!(matches!(start(t.path(), Some(&project)).unwrap(), Start::Running(true)));
        assert_eq!(rx.recv().unwrap(), Some(project));
        assert!(matches!(start(t.path(), None).unwrap(), Start::Running(true)));
        assert_eq!(rx.recv().unwrap(), None);
        // After the first copy ends, the next one takes its place.
        thread.join().unwrap();
        assert!(matches!(start(t.path(), None).unwrap(), Start::First(_)));
    }
}
