use deltatorx_core::{Host, Mode};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Child, Command};

pub struct Platform;

pub fn state_dir() -> io::Result<PathBuf> {
    #[cfg(windows)]
    let dir = std::env::var_os("LOCALAPPDATA").map(PathBuf::from);
    #[cfg(not(windows))]
    let dir = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")));
    dir.map(|d| d.join("DeltaTorX"))
        .ok_or_else(|| io::Error::other("No application data folder."))
}

#[cfg(windows)]
#[path = "windows.rs"]
mod os;
#[cfg(windows)]
pub use os::{elevated as is_admin, job, restore};

// Kept deliberately separate from Windows. The portable core and UI can be
// tested on Linux without accessing the host's network configuration.
#[cfg(not(windows))]
pub fn restore(_: &Path) -> io::Result<()> {
    Ok(())
}

impl Host for Platform {
    fn prepare(&self, _command: &mut Command) {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            if _command
                .get_program()
                .to_string_lossy()
                .ends_with("sing-box.exe")
            {
                _command.env("GOMAXPROCS", "2").env("GOMEMLIMIT", "96MiB");
            }
            _command.creation_flags(0x08000000); // CREATE_NO_WINDOW
        }
    }
    fn supervise(&self, _child: &Child) -> io::Result<Box<dyn Send>> {
        #[cfg(windows)]
        {
            os::job(_child)
        }
        #[cfg(not(windows))]
        {
            Ok(Box::new(()))
        }
    }
    fn proxy(&self, _state: &Path, _port: u16) -> io::Result<Box<dyn Send>> {
        #[cfg(windows)]
        {
            os::install(_state, _port)
        }
        #[cfg(not(windows))]
        {
            Err(io::Error::other(
                "System proxy is only available on Windows.",
            ))
        }
    }
    #[cfg(windows)]
    fn elevate(
        &self,
        cfg: &deltatorx_core::Profile,
        tor_port: u16,
    ) -> io::Result<Option<std::net::TcpStream>> {
        if is_admin() && !cfg.kill_switch {
            return Ok(None);
        }
        crate::elevation::request(cfg, tor_port).map(Some)
    }
    fn check_mode(&self, mode: Mode) -> io::Result<()> {
        #[cfg(windows)]
        let _ = mode;
        #[cfg(not(windows))]
        if mode != Mode::Socks {
            return Err(io::Error::other("Select Local SOCKS on this platform."));
        }
        Ok(())
    }
}
