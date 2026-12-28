//! Record the previous values before the first desktop write. Only restore
//! keys which still contain our value, including after an interrupted install.
use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    path::{Path, PathBuf},
    process::Command,
};

#[derive(Serialize, Deserialize, Clone, Copy)]
enum Backend {
    Gnome,
    Plasma5,
    Plasma6,
}

fn backend() -> io::Result<Backend> {
    if std::env::var_os("DBUS_SESSION_BUS_ADDRESS").is_none() {
        return Err(io::Error::other(
            "System proxy needs a desktop session. Choose Local SOCKS5.",
        ));
    }
    let desktop = std::env::var("XDG_CURRENT_DESKTOP")
        .unwrap_or_default()
        .to_ascii_lowercase();
    if desktop.contains("kde") || desktop.contains("plasma") {
        Ok(
            if std::env::var("KDE_SESSION_VERSION").as_deref() == Ok("5") {
                Backend::Plasma5
            } else {
                Backend::Plasma6
            },
        )
    } else {
        Ok(Backend::Gnome)
    }
}
#[derive(Serialize, Deserialize)]
struct Change {
    key: String,
    old: String,
    new: String,
}

fn run(name: &str, args: &[&str]) -> io::Result<String> {
    let out = Command::new(name)
        .args(args)
        .output()
        .map_err(|e| io::Error::other(format!("{name}: {e}. Select Local SOCKS5 instead.")))?;
    if !out.status.success() {
        return Err(io::Error::other(format!(
            "Cannot change desktop proxy via {name}. Choose Local SOCKS5."
        )));
    }
    Ok(String::from_utf8_lossy(&out.stdout)
        .trim_end_matches('\n')
        .to_string())
}

impl Backend {
    fn access(self, key: &str, value: Option<&str>) -> io::Result<String> {
        match self {
            Self::Gnome => {
                let (scope, key) = key.rsplit_once('.').unwrap_or(("", key));
                let schema = format!("org.gnome.system.proxy{scope}");
                match value {
                    Some(v) => run("gsettings", &["set", &schema, key, v]),
                    None => run("gsettings", &["get", &schema, key]),
                }
            }
            Self::Plasma5 | Self::Plasma6 => {
                let suffix = if matches!(self, Self::Plasma5) {
                    "5"
                } else {
                    "6"
                };
                let mut args = vec![
                    "--file",
                    "kioslaverc",
                    "--group",
                    "Proxy Settings",
                    "--key",
                    key,
                ];
                if let Some(v) = value {
                    if v == "__DTX_UNSET__" {
                        args.push("--delete")
                    } else {
                        args.push("--");
                        args.push(v)
                    }
                    run(&format!("kwriteconfig{suffix}"), &args)
                } else {
                    args.extend(["--default", "__DTX_UNSET__"]);
                    run(&format!("kreadconfig{suffix}"), &args)
                }
            }
        }
    }
    fn notify(self) -> io::Result<()> {
        if !matches!(self, Self::Gnome) {
            run(
                "dbus-send",
                &[
                    "--session",
                    "--type=signal",
                    "/KIO/Scheduler",
                    "org.kde.KIO.Scheduler.reparseSlaveConfiguration",
                    "string:",
                ],
            )?;
        }
        Ok(())
    }
    fn plan(self, port: u16) -> Vec<(&'static str, String)> {
        if matches!(self, Self::Gnome) {
            let mut keys = vec![
                ("use-same-proxy", "false".into()),
                ("ignore-hosts", "['localhost', '127.0.0.0/8', '::1']".into()),
                (".http.use-authentication", "false".into()),
            ];
            for (host, p) in [
                (".http.host", ".http.port"),
                (".https.host", ".https.port"),
                (".socks.host", ".socks.port"),
            ] {
                keys.extend([(host, "'127.0.0.1'".into()), (p, port.to_string())]);
            }
            keys.push(("mode", "'manual'".into()));
            keys
        } else {
            let proxy = format!("http://127.0.0.1 {port}");
            vec![
                ("httpProxy", proxy.clone()),
                ("httpsProxy", proxy),
                ("socksProxy", format!("socks://127.0.0.1 {port}")),
                ("NoProxyFor", "localhost,127.0.0.1,::1".into()),
                ("ReversedException", "false".into()),
                ("ProxyType", "1".into()),
            ]
        }
    }
}

pub fn check() -> io::Result<()> {
    let b = backend()?;
    b.access(b.plan(9050).last().unwrap().0, None)?;
    Ok(())
}
const JOURNAL: &str = "proxy-backup.json";
pub fn restore(root: &Path) -> io::Result<()> {
    let file = root.join(JOURNAL);
    let data = match fs::read(&file) {
        Ok(bytes) => bytes,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e),
    };
    let (b, changes): (Backend, Vec<Change>) = serde_json::from_slice(&data)?;
    let mut failed = None;
    for c in changes.iter().rev() {
        let result = (|| -> io::Result<()> {
            if b.access(&c.key, None)? == c.new {
                b.access(&c.key, Some(&c.old))?;
                if b.access(&c.key, None)? != c.old {
                    return Err(io::Error::other("Cannot restore desktop proxy."));
                }
            }
            Ok(())
        })();
        if let Err(e) = result {
            failed = Some(e)
        }
    }
    b.notify()?;
    if let Some(e) = failed {
        return Err(e);
    }
    fs::remove_file(file)
}
struct Guard(PathBuf);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = restore(&self.0);
    }
}

pub fn install(root: &Path, port: u16) -> io::Result<Box<dyn Send>> {
    restore(root)?;
    let b = backend()?;
    let mut changes = vec![];
    for (key, new) in b.plan(port) {
        let old = b.access(key, None)?;
        if old != new {
            changes.push(Change {
                key: key.into(),
                old,
                new,
            })
        }
    }
    let tmp = root.join("proxy-backup.tmp");
    fs::write(&tmp, serde_json::to_vec(&(b, &changes))?)?;
    fs::rename(tmp, root.join(JOURNAL))?;
    let guard = Guard(root.into());
    for c in changes {
        b.access(&c.key, Some(&c.new))?;
        if b.access(&c.key, None)? != c.new {
            return Err(io::Error::other("Desktop rejected proxy settings."));
        }
    }
    b.notify()?;
    Ok(Box::new(guard))
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn restores_previous_desktop_and_preserves_user_changes() {
        // A fresh subprocess with the file backend cannot touch the user's
        // dconf session. Also exercise the recovery path after an unclean exit.
        if std::env::var_os("DTX_TEST_GSETTINGS").is_none() {
            if Command::new("gsettings")
                .arg("list-schemas")
                .output()
                .ok()
                .is_none_or(|o| {
                    !String::from_utf8_lossy(&o.stdout).contains("org.gnome.system.proxy")
                })
            {
                return;
            }
            let dir = std::env::temp_dir().join(format!("DTX gsettings-{}", std::process::id()));
            crate::private(&dir).unwrap();
            let status = Command::new(std::env::current_exe().unwrap())
                .args([
                    "--exact",
                    "proxy::tests::restores_previous_desktop_and_preserves_user_changes",
                ])
                .env_clear()
                .env("PATH", "/usr/bin:/bin")
                .env("DTX_TEST_GSETTINGS", "1")
                .env("XDG_CONFIG_HOME", &dir)
                .env("HOME", &dir)
                .env("GSETTINGS_BACKEND", "keyfile")
                .env("DBUS_SESSION_BUS_ADDRESS", "disabled:")
                .status()
                .unwrap();
            let _ = fs::remove_dir_all(dir);
            assert!(status.success());
            return;
        }
        assert_eq!(std::env::var("GSETTINGS_BACKEND").as_deref(), Ok("keyfile"));
        let root = PathBuf::from(std::env::var_os("XDG_CONFIG_HOME").unwrap());
        let b = Backend::Gnome;
        b.access(".http.host", Some("'before.local'")).unwrap();
        let session = install(&root, 9050).unwrap();
        assert_eq!(b.access("mode", None).unwrap(), "'manual'");
        assert_eq!(b.access(".http.port", None).unwrap(), "9050");
        b.access(".https.host", Some("'manual.local'")).unwrap();
        drop(session);
        assert_eq!(b.access("mode", None).unwrap(), "'none'");
        assert_eq!(b.access(".http.host", None).unwrap(), "'before.local'");
        assert_eq!(b.access(".https.host", None).unwrap(), "'manual.local'");
        std::mem::forget(install(&root, 9111).unwrap());
        restore(&root).unwrap();
        assert!(!root.join(JOURNAL).exists());
        assert_eq!(b.access(".http.host", None).unwrap(), "'before.local'");
    }
}
