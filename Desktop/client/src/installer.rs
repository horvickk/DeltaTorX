//! The worker owns curl and the partial file. Only a complete, verified file
//! can acquire the installer name. The UI never waits for the worker.
use super::{message, request, Update, RELEASES};
use sha2::{Digest, Sha256};
use std::{
    fs::{self, File},
    io::{self, Read, Seek},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    sync::{
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

pub(super) const LIMIT: u64 = 160 * 1024 * 1024;
const STALL: Duration = Duration::from_secs(30);

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Stage {
    Download(u64),
    Verify(u64),
}

pub struct Transfer {
    pub stage: Stage,
    pub size: u64,
    pub started: Instant,
    cancel: Arc<AtomicBool>,
    progress: Receiver<Stage>,
    result: Receiver<io::Result<PathBuf>>,
}

impl Transfer {
    pub(super) fn start(update: Update, root: PathBuf, port: Option<u16>) -> io::Result<Self> {
        if !cfg!(windows) {
            return Err(message("Windows installer only."));
        }
        let tag = &update.tag;
        let name = format!("deltatorx-{tag}-windows-x64-setup.exe");
        let mut cmd = request(port)?;
        cmd.args([
            "--location",
            "--max-redirs",
            "5",
            "--proto-redir",
            "=https",
            "--connect-timeout",
            "20",
            "--max-time",
            "1200",
            "--max-filesize",
            &update.size.to_string(),
            "--output",
            "-",
        ])
        .arg(format!("{RELEASES}{tag}/{name}"));

        let (tx, progress) = mpsc::channel();
        let (done, result) = mpsc::channel();
        let cancel = Arc::new(AtomicBool::new(false));
        let stop = cancel.clone();
        let size = update.size;
        thread::Builder::new()
            .name("installer".into())
            .spawn(move || {
                let result = run(cmd, &root.join(name), &update, &stop, STALL, |stage| {
                    let _ = tx.send(stage);
                });
                let _ = done.send(result);
            })?;
        Ok(Self {
            stage: Stage::Download(0),
            size,
            started: Instant::now(),
            cancel,
            progress,
            result,
        })
    }

    pub fn cancel(&self) {
        self.cancel.store(true, Ordering::Release);
    }

    pub fn cancelling(&self) -> bool {
        self.cancel.load(Ordering::Acquire)
    }

    pub(super) fn poll(&mut self) -> Option<io::Result<PathBuf>> {
        if let Some(stage) = self.progress.try_iter().last() {
            self.stage = stage;
        }
        match self.result.try_recv() {
            Ok(r) => Some(r),
            Err(mpsc::TryRecvError::Empty) => None,
            Err(mpsc::TryRecvError::Disconnected) => {
                Some(Err(message("Update worker stopped. Retry the download.")))
            }
        }
    }
}

impl Drop for Transfer {
    fn drop(&mut self) {
        self.cancel();
    }
}

fn run(
    mut cmd: Command,
    target: &Path,
    update: &Update,
    cancel: &AtomicBool,
    stall: Duration,
    report: impl Fn(Stage),
) -> io::Result<PathBuf> {
    let check = || {
        if cancel.load(Ordering::Acquire) {
            Err(message("Download cancelled."))
        } else {
            Ok(())
        }
    };
    check()?;
    let temp = target.with_extension("part");
    // Open the path with the native filesystem API, including non-ASCII
    // Windows profile names. Give curl only an inherited output handle.
    match fs::remove_file(&temp) {
        Ok(()) => (),
        Err(e) if e.kind() == io::ErrorKind::NotFound => (),
        Err(e) => return Err(e),
    }
    let mut file = File::options()
        .create_new(true)
        .write(true)
        .read(true)
        .open(&temp)?;
    let result = (|| {
        let mut child = cmd
            .stdin(Stdio::null())
            .stdout(file.try_clone()?)
            .stderr(Stdio::null())
            .spawn()?;
        drop(cmd);
        // Closing the Windows process also terminates an in-flight curl.
        #[cfg(windows)]
        let _job = crate::platform::job(&child).ok();
        let mut received = 0;
        let mut changed = Instant::now();
        let transfer = (|| loop {
            check()?;
            if let Some(status) = child.try_wait()? {
                return match status.code() {
                    Some(0) => Ok(()),
                    Some(28) => Err(message("Download timed out. Retry the download.")),
                    Some(22) => Err(message(
                        "GitHub could not serve the installer. Try again later.",
                    )),
                    Some(23) => Err(message(
                        "Could not write the installer. Check available disk space.",
                    )),
                    Some(63) => Err(message("Installer exceeds the published size.")),
                    _ => Err(io::Error::other(format!(
                        "Installer download failed ({status}). Try again."
                    ))),
                };
            }
            let size = file.metadata()?.len();
            if size > update.size {
                return Err(message("Installer exceeds the published size."));
            }
            if size > received {
                received = size;
                changed = Instant::now();
                report(Stage::Download(size));
            } else if changed.elapsed() >= stall {
                return Err(message(
                    "No download progress for 30 seconds. Retry the download.",
                ));
            }
            thread::sleep(Duration::from_millis(100));
        })();
        if let Err(e) = transfer {
            let _ = child.kill();
            let _ = child.wait();
            return Err(e);
        }
        drop(child);
        if file.metadata()?.len() != update.size {
            return Err(message("Incomplete installer. Retry the download."));
        }
        report(Stage::Verify(0));
        file.rewind()?;
        let mut hasher = Sha256::new();
        let mut buf = [0; 64 * 1024];
        let mut read = 0;
        loop {
            check()?;
            let n = file.read(&mut buf)?;
            if n == 0 {
                break;
            }
            hasher.update(&buf[..n]);
            read += n as u64;
            if read > update.size {
                return Err(message("Installer size changed during verification."));
            }
            if read % (1024 * 1024) == 0 || read == update.size {
                report(Stage::Verify(read));
            }
        }
        if read != update.size || format!("{:x}", hasher.finalize()) != update.digest {
            return Err(message(
                "SHA-256 mismatch. Installer discarded. Check for updates again.",
            ));
        }
        check()?;
        Ok(())
    })();
    drop(file);
    let outcome = result.and_then(|_| fs::rename(&temp, target));
    if outcome.is_err() {
        let _ = fs::remove_file(&temp);
    }
    outcome.map(|_| target.to_owned())
}

#[cfg(test)]
mod tests {
    use super::*;
    use deltatorx_core::probe::system_curl;
    use std::{io::Write, net::TcpListener};

    fn exercise(
        name: &str,
        body: &'static [u8],
        stall: bool,
        cancel_at: Option<Stage>,
    ) -> io::Result<()> {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}/setup", listener.local_addr().unwrap());
        let mut command = system_curl().unwrap();
        command.args([
            "-q",
            "--silent",
            "--no-buffer",
            "--noproxy",
            "*",
            "--max-time",
            "5",
            "--output",
            "-",
            &url,
        ]);
        let server = thread::spawn(move || {
            listener.set_nonblocking(true).unwrap();
            let deadline = Instant::now() + Duration::from_secs(6);
            let mut stream = loop {
                if let Ok((stream, _)) = listener.accept() {
                    break stream;
                }
                assert!(
                    Instant::now() < deadline,
                    "curl never contacted the local test server"
                );
                thread::sleep(Duration::from_millis(10));
            };
            stream.set_nonblocking(false).unwrap();
            stream
                .set_read_timeout(Some(Duration::from_secs(6)))
                .unwrap();
            let mut buf = [0; 1024];
            let _ = stream.read(&mut buf);
            let len = if stall { 3 } else { body.len() };
            write!(stream, "HTTP/1.1 200 OK\r\nContent-Length: {len}\r\n\r\n").unwrap();
            stream.write_all(body).unwrap();
            if stall {
                // The worker must terminate the waiting curl, closing this connection.
                let _ = stream.read(&mut buf);
            }
        });
        let root =
            std::env::temp_dir().join(format!("DeltaTorX Тест {} {name}", std::process::id()));
        fs::create_dir_all(&root).unwrap();
        let target = root.join("setup.exe");
        let update = Update {
            tag: "v1.4.0".into(),
            size: 3,
            digest: format!("{:x}", Sha256::digest(b"abc")),
        };
        fs::write(target.with_extension("part"), b"stale").unwrap();
        let stop = AtomicBool::new(false);
        let result = run(
            command,
            &target,
            &update,
            &stop,
            Duration::from_secs(2),
            |stage| {
                if Some(stage) == cancel_at {
                    stop.store(true, Ordering::Release);
                }
            },
        );
        server.join().unwrap();
        assert!(!target.with_extension("part").exists());
        assert_eq!(target.exists(), result.is_ok());
        if result.is_ok() {
            assert_eq!(fs::read(&target).unwrap(), b"abc");
        }
        fs::remove_dir_all(root).unwrap();
        result.map(|_| ())
    }

    #[test]
    fn only_publish_a_complete_verified_file() {
        exercise("ok", b"abc", false, None).unwrap();
        let corrupt = exercise("corrupt", b"xyz", false, None).unwrap_err();
        assert!(corrupt.to_string().contains("SHA-256"));
        let short = exercise("short", b"a", false, None).unwrap_err();
        assert!(short.to_string().contains("Incomplete"));
    }

    #[test]
    fn stalled_download_and_cancelled_hash_clean_up() {
        let stalled = exercise("stall", b"a", true, None).unwrap_err();
        assert!(stalled.to_string().contains("No download progress"));
        let partial = exercise("partial", b"a", true, Some(Stage::Download(1))).unwrap_err();
        assert!(partial.to_string().contains("cancelled"));
        let cancelled = exercise("cancel", b"abc", false, Some(Stage::Verify(0))).unwrap_err();
        assert!(cancelled.to_string().contains("cancelled"));
    }
}
