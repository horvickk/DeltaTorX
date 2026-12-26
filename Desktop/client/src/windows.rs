use serde::{Deserialize, Serialize};
use std::{
    fs, io,
    mem::{size_of, zeroed},
    os::windows::io::{AsRawHandle, FromRawHandle, OwnedHandle},
    path::{Path, PathBuf},
    process::Child,
    ptr::{null, null_mut},
};
use windows_sys::Win32::{
    Foundation::GlobalFree, Networking::WinInet::*, System::JobObjects::*, UI::Shell::IsUserAnAdmin,
};

pub fn elevated() -> bool {
    unsafe { IsUserAnAdmin() != 0 }
}

/// Closing the last job handle also ends descendants, including bridge transports.
/// There is no global process search or termination by executable name.
pub fn job(child: &Child) -> io::Result<Box<dyn Send>> {
    unsafe {
        let handle = CreateJobObjectW(null(), null());
        if handle.is_null() {
            return Err(io::Error::last_os_error());
        }
        let owned = OwnedHandle::from_raw_handle(handle);
        let mut info: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
        info.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        if SetInformationJobObject(
            handle,
            JobObjectExtendedLimitInformation,
            (&info as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32,
        ) == 0
            || AssignProcessToJobObject(handle, child.as_raw_handle()) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Box::new(owned))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
struct Settings {
    flags: u32,
    server: String,
    bypass: String,
}
#[derive(Serialize, Deserialize)]
struct Change {
    previous: Settings,
    applied: Settings,
}

fn options() -> [INTERNET_PER_CONN_OPTIONW; 3] {
    [
        INTERNET_PER_CONN_FLAGS,
        INTERNET_PER_CONN_PROXY_SERVER,
        INTERNET_PER_CONN_PROXY_BYPASS,
    ]
    .map(|option| INTERNET_PER_CONN_OPTIONW {
        dwOption: option,
        Value: INTERNET_PER_CONN_OPTIONW_0 {
            pszValue: null_mut(),
        },
    })
}
fn list(opts: &mut [INTERNET_PER_CONN_OPTIONW]) -> INTERNET_PER_CONN_OPTION_LISTW {
    INTERNET_PER_CONN_OPTION_LISTW {
        dwSize: size_of::<INTERNET_PER_CONN_OPTION_LISTW>() as u32,
        pszConnection: null_mut(),
        dwOptionCount: opts.len() as u32,
        dwOptionError: 0,
        pOptions: opts.as_mut_ptr(),
    }
}

// WinINet allocates query strings using GlobalAlloc. Copy the terminating
// UTF-16 string before freeing it, while the returned option list is live.
unsafe fn take(ptr: *mut u16) -> String {
    if ptr.is_null() {
        return String::new();
    }
    let mut n = 0;
    while *ptr.add(n) != 0 {
        n += 1;
    }
    let s = String::from_utf16_lossy(std::slice::from_raw_parts(ptr, n));
    GlobalFree(ptr.cast());
    s
}
fn read() -> io::Result<Settings> {
    let mut values = options();
    let mut query = list(&mut values);
    let mut size = query.dwSize;
    unsafe {
        if InternetQueryOptionW(
            null(),
            INTERNET_OPTION_PER_CONNECTION_OPTION,
            (&mut query as *mut INTERNET_PER_CONN_OPTION_LISTW).cast(),
            &mut size,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        Ok(Settings {
            flags: values[0].Value.dwValue,
            server: take(values[1].Value.pszValue),
            bypass: take(values[2].Value.pszValue),
        })
    }
}
fn apply(settings: &Settings) -> io::Result<()> {
    let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<_>>();
    let mut server = wide(&settings.server);
    let mut bypass = wide(&settings.bypass);
    let mut values = options();
    values[0].Value.dwValue = settings.flags;
    values[1].Value.pszValue = server.as_mut_ptr();
    values[2].Value.pszValue = bypass.as_mut_ptr();
    let query = list(&mut values);
    unsafe {
        if InternetSetOptionW(
            null(),
            INTERNET_OPTION_PER_CONNECTION_OPTION,
            (&query as *const INTERNET_PER_CONN_OPTION_LISTW).cast(),
            query.dwSize,
        ) == 0
        {
            return Err(io::Error::last_os_error());
        }
        InternetSetOptionW(null(), INTERNET_OPTION_SETTINGS_CHANGED, null(), 0);
        InternetSetOptionW(null(), INTERNET_OPTION_REFRESH, null(), 0);
    }
    Ok(())
}

pub fn restore(root: &Path) -> io::Result<()> {
    let path = root.join("proxy-restore.json");
    let bytes = match fs::read(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(()),
        result => result?,
    };
    let change: Change = serde_json::from_slice(&bytes)?;
    let now = read()?;
    // Do not undo a proxy switch made by another app or by the user.
    if now.server == change.applied.server && now.flags & PROXY_TYPE_PROXY != 0 {
        let mut previous = change.previous;
        if now.bypass != change.applied.bypass {
            previous.bypass = now.bypass;
        }
        apply(&previous)?;
    }
    fs::remove_file(path)
}

struct Guard(PathBuf);
impl Drop for Guard {
    fn drop(&mut self) {
        let _ = restore(&self.0);
    }
}

pub fn install(root: &Path, port: u16) -> io::Result<Box<dyn Send>> {
    restore(root)?;
    let change = Change {
        previous: read()?,
        applied: Settings {
            flags: PROXY_TYPE_DIRECT | PROXY_TYPE_PROXY,
            server: format!("127.0.0.1:{port}"),
            bypass: "localhost;127.*;[::1]".to_string(),
        },
    };
    let tmp = root.join("proxy-restore.tmp");
    let file = fs::File::create(&tmp)?;
    serde_json::to_writer(&file, &change)?;
    file.sync_all()?;
    drop(file);
    fs::rename(tmp, root.join("proxy-restore.json"))?;
    let guard = Guard(root.to_owned());
    apply(&change.applied)?;
    let current = read()?;
    if current.server != change.applied.server || current.flags & PROXY_TYPE_PROXY == 0 {
        return Err(io::Error::other("Windows did not accept the system proxy."));
    }
    Ok(Box::new(guard))
}

#[test]
fn hosted_proxy_round_trip() {
    // Opt in only on the disposable Windows runner. Never modify a developer's proxy.
    if std::env::var("RUNNER_ENVIRONMENT").as_deref() != Ok("github-hosted")
        || std::env::var("DTX_TEST_WINDOWS_PROXY").as_deref() != Ok("1")
    {
        return;
    }
    let dir = std::env::temp_dir().join(format!("DTX proxy {}", std::process::id()));
    fs::create_dir_all(&dir).unwrap();
    let before = read().unwrap();
    let socket = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
    let port = socket.local_addr().unwrap().port();
    let guard = install(&dir, port).unwrap();
    let during = read().unwrap();
    drop(guard);
    let after = read().unwrap();
    assert_eq!(during.server, format!("127.0.0.1:{port}"));
    assert_eq!(before, after);
    assert!(!dir.join("proxy-restore.json").exists());
    fs::remove_dir(dir).unwrap();
    println!("WinINet settings restored on hosted Windows runner.");
}
