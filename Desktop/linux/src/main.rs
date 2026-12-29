#[cfg(target_os = "linux")]
mod console;
#[cfg(target_os = "linux")]
mod settings;

#[cfg(target_os = "linux")]
fn main() {
    if let Err(e) = console::run() {
        if e.kind() != std::io::ErrorKind::UnexpectedEof {
            eprintln!("DeltaTorX · {e}");
            std::process::exit(1);
        }
        std::process::exit(1);
    }
}

#[cfg(not(target_os = "linux"))]
fn main() {
    eprintln!("deltatorx-cli requires Linux.");
    std::process::exit(1);
}
