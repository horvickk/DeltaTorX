# DeltaTorX for Windows

The desktop client is written in Rust. It includes a portable network core, an
egui interface and Windows adapters for process lifetime and proxy settings.
It does not require .NET, a browser or a Rust installation.

## Getting started

Use Windows 10 version 2004 or later, or Windows 11 on x64. Choose the installer
or extract the entire portable ZIP to a trusted directory. Launch DeltaTorX.exe.
Use only one copy at a time. The installer and portable copy share settings and
Tor state under %LOCALAPPDATA%\DeltaTorX.

Choose a mode and press the power button. Disconnect with the same button.
The initial connection can take a few minutes. The progress display shows the
first ready Tor circuit. A failed latency test can indicate a destination or
relay problem even when Tor is connected.

- System proxy is the default. DeltaTorX switches the current user's Windows
  Internet settings only after the Tor circuit and loopback listener are ready.
  Applications that ignore system proxies are unaffected. Previously saved
  settings are restored on disconnect or on the next launch after a crash.
- Local SOCKS5 leaves Windows network settings alone. Configure the app you want
  to use with the displayed endpoint (default 127.0.0.1:9050). Prefer remote DNS
  in that app. The local listener accepts SOCKS5 and HTTP CONNECT.
- Full tunnel requires launching DeltaTorX as administrator. It uses a virtual
  adapter for TCP and remote DNS over HTTPS. The Tor and bridge processes must
  reach the underlying network to maintain the circuit. Tor does not carry
  general UDP. Voice calls, games and some other apps may fail in this mode.
  This is not an always-on kill switch. Normal routing resumes after shutdown.

## Settings

Automatic races Direct, obfs4 and Snowflake and stops the remaining processes
when a circuit is ready. You can also choose WebTunnel or supply a single bridge.
The bundled bridge snapshots come from this repository's Android assets.
Leave the exit field empty for Tor's default choice or enter a two-letter country
preference. Tor may choose another exit if the requested country is unavailable.

The optional Proxy Chain field accepts a SOCKS5 endpoint without credentials.
The relay is the hop after Tor. This release has no SSTP server directory.
Bridge and relay settings are saved as plain text in the current user's folder.
Do not put passwords or other sensitive material in these fields.

Latency measures a TCP CONNECT through Tor (and the configured relay, if present)
to 1.1.1.1:443 on connection and when you click Test. Download and upload counters
come from Tor and include protocol overhead. There are no analytics or automatic
log uploads. Close the client before updating or uninstalling it.

## Development

From this directory on Windows, install stable Rust MSVC, Visual Studio C++ Build
Tools, Git, Python 3 and Inno Setup 6. Run the following in PowerShell.

    ./tools/engines.ps1
    cargo build --release --locked
    ./tools/stage.ps1
    $env:DELTATORX_TEST_ENGINES = (Resolve-Path dist/DeltaTorX/engines).Path
    cargo test --workspace --locked --release
    ./tools/package.ps1 -Version 1.1.0
    ./tools/smoke.ps1 -Version 1.1.0

The package script includes third-party notices and corresponding source for the
standalone sing-box routing executable. The hashes for the official Tor Expert
Bundle and sing-box are checked before extraction. No application signing key is
stored in the repository. Windows executables are currently unsigned.

The core directory contains the portable session manager, configuration,
Tor control client, SOCKS5 tests and routing plan. Hardware and Windows
integration live behind the Host trait. On Linux, run `cargo test --locked -p deltatorx-core`
from the Desktop directory. A Linux package is not included in this release.

[All releases](https://github.com/horvickk/DeltaTorX/releases)
