#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]
#[cfg(windows)]
mod desktop;
#[cfg(windows)]
mod elevation;
#[cfg(windows)]
mod firewall;
mod icon;
mod maintenance;
#[cfg(not(target_os = "linux"))]
mod platform;
#[cfg(target_os = "linux")]
use deltatorx_linux as platform;
#[cfg(target_os = "linux")]
mod linux;
mod view;

use deltatorx_core::{self as core, Command, Profile, Snapshot};
use std::fs::{self, OpenOptions};
use std::io;
use std::path::PathBuf;
use std::sync::{mpsc, Arc, Mutex};

pub const VERSION: &str = match option_env!("DELTATORX_VERSION") {
    Some(v) => v,
    None => env!("CARGO_PKG_VERSION"),
};

fn engines() -> io::Result<PathBuf> {
    Ok(std::env::current_exe()?.parent().unwrap().join("engines"))
}

fn main() {
    if let Err(e) = launch() {
        let message = e.to_string();
        eprintln!("{message}");
        #[cfg(windows)]
        if !std::env::args().any(|a| a.starts_with("--")) {
            use windows_sys::Win32::UI::WindowsAndMessaging::{MessageBoxW, MB_ICONERROR};
            let title = "DeltaTorX\0".encode_utf16().collect::<Vec<_>>();
            let body = message.encode_utf16().chain([0]).collect::<Vec<_>>();
            unsafe {
                MessageBoxW(
                    std::ptr::null_mut(),
                    body.as_ptr(),
                    title.as_ptr(),
                    MB_ICONERROR,
                );
            }
        }
        std::process::exit(1);
    }
}

fn launch() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<_> = std::env::args().collect();
    #[cfg(windows)]
    if args.get(1).is_some_and(|x| x == "--check-elevation") {
        return Ok(elevation::verify()?);
    }
    #[cfg(windows)]
    if args
        .get(1)
        .is_some_and(|x| x == "--tunnel-worker" || x == "--test-tunnel-worker")
    {
        if args.len() != 4 {
            return Err("Invalid tunnel arguments.".into());
        }
        return Ok(elevation::serve(
            &engines()?,
            args[2].parse()?,
            args[3].parse()?,
            args[1] == "--test-tunnel-worker",
        )?);
    }
    #[cfg(target_os = "linux")]
    if let Some(arg) = args.get(1) {
        if matches!(
            arg.as_str(),
            "--on" | "--off" | "--status" | "--quit" | "--version" | "--help"
        ) {
            use std::os::unix::process::CommandExt;
            return Err(
                std::process::Command::new(platform::sibling("deltatorx-cli")?)
                    .args(&args[1..])
                    .exec()
                    .into(),
            );
        }
    }
    let test = args.iter().any(|a| a == "--self-test");
    let preview = args.iter().any(|a| a == "--preview");
    let idle_test = args.iter().any(|a| a == "--idle-check");
    let root = if test || preview || idle_test {
        std::env::temp_dir().join(format!("DeltaTorX check {}", std::process::id()))
    } else {
        platform::state_dir()?
    };
    #[cfg(target_os = "linux")]
    platform::private(&root)?;
    #[cfg(not(target_os = "linux"))]
    fs::create_dir_all(&root)?;
    if test {
        let result = core::self_test(&platform::Platform, &engines()?, &root);
        if let Err(e) = &result {
            let _ = fs::write("smoke-error.txt", e.to_string());
        }
        let _ = fs::remove_dir_all(&root);
        return Ok(result?);
    }
    let lock = OpenOptions::new()
        .create(true)
        .truncate(false)
        .read(true)
        .write(true)
        .open(root.join("instance.lock"))?;
    if let Err(e) = fs2::FileExt::try_lock_exclusive(&lock) {
        if e.kind() == io::ErrorKind::WouldBlock || e.raw_os_error() == Some(33) {
            #[cfg(windows)]
            desktop::show_existing();
            #[cfg(target_os = "linux")]
            linux::focus(&root);
            return Ok(());
        }
        return Err(e.into());
    }
    #[cfg(not(target_os = "linux"))]
    platform::restore(&root)?;
    let path = root.join("settings.json");
    #[cfg(target_os = "linux")]
    let mut settings = if preview || idle_test {
        Profile::default()
    } else {
        platform::profile(&root)?
    };
    #[cfg(not(target_os = "linux"))]
    let mut settings: Profile = fs::read(&path)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    #[cfg(windows)]
    if !idle_test && !preview {
        settings.startup = desktop::startup()
    }
    if idle_test {
        settings.updates = false;
        settings.bridge_updates = false;
    }
    let (tx, rx) = mpsc::channel::<Command>();
    let status = Arc::new(Mutex::new(Snapshot::default()));
    #[cfg(target_os = "linux")]
    let connection = if preview || idle_test {
        None
    } else {
        let Some(link) = linux::Connection::open(&root, &settings)? else {
            return Ok(());
        };
        Some(link)
    };
    #[cfg(not(target_os = "linux"))]
    let worker = {
        let shared = status.clone();
        let dir = root.clone();
        let bin = engines()?;
        std::thread::spawn(move || core::run(platform::Platform, bin, dir, rx, shared))
    };
    #[allow(unused_mut)]
    let mut native = eframe::NativeOptions {
        viewport: eframe::egui::ViewportBuilder::default()
            .with_inner_size([850., 614.])
            .with_min_inner_size([780., 580.])
            .with_icon(eframe::egui::IconData {
                rgba: icon::rgba(),
                width: 64,
                height: 64,
            }),
        ..Default::default()
    };
    #[cfg(not(target_os = "linux"))]
    if settings.economy {
        native.wgpu_options.desired_maximum_frame_latency = Some(1);
        if let eframe::egui_wgpu::WgpuSetup::CreateNew(device) = &mut native.wgpu_options.wgpu_setup
        {
            device.power_preference = eframe::wgpu::PowerPreference::LowPower;
            let make = device.device_descriptor.clone();
            device.device_descriptor = Arc::new(move |adapter| {
                let mut descriptor = make(adapter);
                descriptor.memory_hints = eframe::wgpu::MemoryHints::MemoryUsage;
                descriptor
            });
        }
    }
    let result = eframe::run_native(
        "DeltaTorX",
        native,
        Box::new(move |cc| {
            #[allow(unused_mut)]
            let mut app =
                view::App::new(cc, settings, path, tx, status.clone(), preview, idle_test);
            #[cfg(target_os = "linux")]
            if let Some(link) = connection {
                app.link = Some(link.attach(cc.egui_ctx.clone(), rx, status));
            }
            Ok(Box::new(app))
        }),
    );
    // run_native drops the UI sender on close. Wait for the worker's guards
    // before exiting so an active system proxy can be restored.
    #[cfg(not(target_os = "linux"))]
    let joined = worker.join();
    #[cfg(not(target_os = "linux"))]
    platform::restore(&root)?;
    drop(lock);
    if preview || idle_test {
        let _ = fs::remove_dir_all(root);
    }
    #[cfg(not(target_os = "linux"))]
    if joined.is_err() {
        return Err("The connection worker stopped unexpectedly.".into());
    }
    result?;
    Ok(())
}

#[cfg(test)]
mod tests {
    #[test]
    fn engine_smoke() {
        if let Some(bin) = std::env::var_os("DELTATORX_TEST_ENGINES") {
            let dir = std::env::temp_dir().join(format!("DeltaTorX smoke {}", std::process::id()));
            let outcome = super::core::self_test(
                &super::platform::Platform,
                std::path::Path::new(&bin),
                &dir,
            );
            let _ = std::fs::remove_dir_all(dir);
            outcome.unwrap();
        }
    }
}
