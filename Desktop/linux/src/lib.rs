//! Linux desktop and CLI share one unprivileged user session.
#![cfg(target_os = "linux")]
mod daemon;
mod proxy;
mod tray;
mod tunnel;
pub use daemon::{serve, Client, Reply, Request};
pub use tunnel::worker;

use deltatorx_core::{Host, Mode, Profile};
use std::{
    env, fs, io,
    os::unix::{
        fs::{DirBuilderExt, MetadataExt, PermissionsExt},
        process::CommandExt,
    },
    path::{Path, PathBuf},
    process::{Child, Command},
};

pub const VERSION: &str = match option_env!("DELTATORX_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

pub fn sibling(name: &str) -> io::Result<PathBuf> {
    Ok(env::current_exe()?.with_file_name(name))
}

fn xdg(var: &str, fallback: &str) -> io::Result<PathBuf> {
    env::var_os(var)
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            env::var_os("HOME")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .map(|p| p.join(fallback))
        })
        .ok_or_else(|| io::Error::other("Set HOME to an absolute path."))
}

pub fn state_dir() -> io::Result<PathBuf> {
    let path = xdg("XDG_STATE_HOME", ".local/state")?.join("DeltaTorX");
    private(&path)?;
    Ok(path)
}

pub fn private(path: &Path) -> io::Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(path)?;
    let meta = path.symlink_metadata()?;
    if !meta.is_dir() || meta.uid() != unsafe { libc::geteuid() } {
        return Err(io::Error::other("Unsafe DeltaTorX state directory."));
    }
    if meta.mode() & 0o077 != 0 {
        fs::set_permissions(path, fs::Permissions::from_mode(0o700))?;
    }
    Ok(())
}

pub fn profile(root: &Path) -> io::Result<Profile> {
    let mut profile: Profile = match fs::read(root.join("settings.json")) {
        Ok(data) => serde_json::from_slice(&data)?,
        Err(e) if e.kind() == io::ErrorKind::NotFound => Profile::default(),
        Err(e) => return Err(e),
    };
    profile.startup = autostart()?.is_file();
    Ok(profile)
}
fn autostart() -> io::Result<PathBuf> {
    Ok(xdg("XDG_CONFIG_HOME", ".config")?.join("autostart/io.horvickk.DeltaTorX.desktop"))
}
fn startup(enable: bool) -> io::Result<()> {
    let path = autostart()?;
    if !enable {
        return match fs::remove_file(path) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(()),
            r => r,
        };
    }
    let exe = sibling("deltatorx")?;
    let name = exe
        .to_str()
        .filter(|s| !s.contains(['\n', '\r', '"', '\\', '`', '$']))
        .ok_or_else(|| io::Error::other("Unsupported autostart path."))?;
    if !exe.is_file() {
        return Err(io::Error::other(
            "Install deltatorx next to the CLI to enable desktop autostart.",
        ));
    }
    fs::create_dir_all(path.parent().unwrap())?;
    fs::write(path, format!("[Desktop Entry]\nType=Application\nName=DeltaTorX\nExec=\"{}\" --startup\nTerminal=false\n",name.replace('%',"%%")))
}

fn save(root: &Path, original: &Profile, new: &Profile) -> io::Result<()> {
    new.validate()?;
    if profile(root)? != *original {
        return Err(io::Error::other(
            "Settings changed in another client. Reopen settings and try again.",
        ));
    }
    let tmp = root.join("settings.tmp");
    fs::write(&tmp, serde_json::to_vec_pretty(new)?)?;
    if original.startup != new.startup {
        startup(new.startup)?;
    }
    if let Err(e) = fs::rename(tmp, root.join("settings.json")) {
        if original.startup != new.startup {
            let _ = startup(original.startup);
        }
        return Err(e);
    }
    Ok(())
}

pub struct Platform;
impl Host for Platform {
    fn prepare(&self, command: &mut Command) {
        command.process_group(0);
        if Path::new(command.get_program()).ends_with("tor/tor") {
            // The Linux Expert Bundle ships libevent and its TLS libraries
            // beside Tor. Its working directory is always the engines root.
            command.env("LD_LIBRARY_PATH", "./tor:./tor/lib");
        } else {
            command.env("GOMAXPROCS", "2").env("GOMEMLIMIT", "96MiB");
        }
        death_signal(command);
    }
    fn supervise(&self, child: &Child) -> io::Result<Box<dyn Send>> {
        // Tor can have transport descendants. Signal only the group we created.
        struct Group(i32);
        impl Drop for Group {
            fn drop(&mut self) {
                unsafe {
                    libc::kill(-self.0, libc::SIGTERM);
                }
            }
        }
        Ok(Box::new(Group(child.id() as i32)))
    }
    fn proxy(&self, root: &Path, port: u16) -> io::Result<Box<dyn Send>> {
        proxy::install(root, port)
    }
    fn check_mode(&self, mode: Mode) -> io::Result<()> {
        for file in ["engines/tor/tor", "engines/sing-box"] {
            if !sibling(file)?.is_file() {
                return Err(io::Error::other(format!(
                    "Missing {file}. Install the complete Linux bundle."
                )));
            }
        }
        match mode {
            Mode::System => proxy::check(),
            Mode::Tunnel => tunnel::check(),
            _ => Ok(()),
        }
    }
    fn elevate(&self, cfg: &Profile, port: u16) -> io::Result<Option<std::net::TcpStream>> {
        tunnel::request(cfg, port).map(Some)
    }
}

// pre_exec must only perform async-signal-safe operations.
fn death_signal(c: &mut Command) {
    let parent = std::process::id() as i32;
    unsafe {
        c.pre_exec(move || {
            if libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGTERM) != 0 {
                return Err(io::Error::last_os_error());
            }
            if libc::getppid() != parent {
                return Err(io::Error::from_raw_os_error(libc::ESRCH));
            }
            Ok(())
        });
    }
}
