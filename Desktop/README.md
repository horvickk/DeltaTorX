# DeltaTorX for Windows

Start DeltaTorX.exe as an ordinary user on Windows 10 version 2004 or newer, or
Windows 11 x64. Choose the installer or unpack the entire portable ZIP in a
trusted folder. Both versions use %LOCALAPPDATA%\DeltaTorX for settings, cached
lists, downloads and Tor state. Opening a second copy brings the existing window to the front.

## Windows controls

Minimize to send the window to the system tray. Click the icon to reopen it.
Right-click for **Open DeltaTorX**, **Disconnect** or **Quit**. Closing the
window with X quits the client. If the tray is unavailable, the window stays
accessible from the taskbar.

**Settings → General → Launch at Windows sign-in** is optional. It starts
the interface for the current user without connecting or requesting elevation.
With **Minimize to system tray** on, sign-in starts it in the tray. After
moving a portable copy, enable the option again from its new folder.

## Connecting

Choose a mode and press the power button. The first circuit may take several
minutes. Use the same button to cancel or disconnect.

- **System proxy** changes the current user's Internet settings after the local
  route passes an HTTPS check. Apps that ignore the Windows proxy are unaffected.
  Previous settings are restored on disconnect or on the next launch after a crash.
- **Full tunnel** routes TCP and handles DNS through a virtual adapter. Accept
  the Windows prompt to start the separate routing helper. The window stays open.
  Only the helper and its routing process need elevation. If you already launched
  as administrator, there is no second prompt. Automatic Tor recovery
  reuses this helper. A new manual session requests its own permission.
- **Local SOCKS5** leaves system settings unchanged. Configure each app to use
  the endpoint shown on screen, normally 127.0.0.1:9050. Enable remote DNS in that
  app. The local listener accepts SOCKS5 and HTTP CONNECT.

Full tunnel establishes the adapter before starting Tor. This prevents a live
guard connection from changing routes in the middle of a session. The tunnel
returns short-lived virtual addresses for A and AAAA queries, then sends the
original destination name to the SOCKS peer. Other DNS queries use DoH through
the selected route. The bundled Tor and bridge processes must reach the physical
network. Explicit direct rules also use it. Ordinary UDP cannot travel over Tor.
This can affect voice calls and games. Without Kill Switch, normal routing resumes when the adapter stops.

### Kill Switch

Enable **Settings → General → Kill Switch** before connecting in Full tunnel.
It is off by default. Windows Filtering Platform filters block ordinary IPv4
and IPv6 connections outside the adapter. Loopback, the bundled routing engine
and DHCP remain available. Disable app exclusions and bypass rules first.
This switch has no effect in System proxy or Local SOCKS5.

Protection starts when the elevated helper arms the filters. An unsuccessful
startup before that point leaves normal networking available. During automatic
recovery the filters stay active. If recovery fails, **Blocked** remains until
you choose **Disconnect** or quit. If the window process crashes, the surviving
helper asks before it restores access. Ending the helper itself, stopping the
filtering service or rebooting removes the temporary rules. This is session
protection, with no permanent changes to your firewall.

**Test** measures an HTTPS request to check.torproject.org, including setup
time. In Full tunnel it asks the virtual DNS server and connects through Wintun.
Other modes use the local proxy. A connection without an extra relay must return
a recognized Tor exit. The exit IP and country, if known, appear below the ring.
A failed HTTPS check can also mean the check service is unavailable. The
counters include Tor protocol traffic.

## Settings

![Windows settings](screenshots/settings.png)

- **General** selects the transport, exit country codes, listening port,
  Windows controls and Kill Switch. Exit preferences affect new circuits.
  Existing streams can continue on their original circuits. Reconnect for
  other route changes.
- **VPN Gate** lets you add one SSTP hop after Tor. Search by country, code
  or hostname. Choose a server, save and reconnect. **Tor only** removes it.
  Alternatively, enter an unauthenticated SOCKS5 relay as host:port. The two
  options are mutually exclusive. If SSTP fails, the app does not silently
  switch you to another server or send your traffic over a shorter route.
- **Economy mode** starts the preferred transport first. If it is slow, a
  second can start after seven seconds. No more than two Tor candidates run at
  once. With economy off, Automatic starts all selected candidates immediately.
  The client stops the other candidates once the first circuit is ready.
  Economy also lowers the refresh rate and requests a low-power GPU at startup.
- **Bridges** lets you select automatic transports and paste multiple custom
  bridge lines. Combined mixes bundled or cached lists. Fresh uses the 72-hour
  snapshots. DNSTT uses the bundled HTTPS resolver profiles. With memory enabled,
  the client prioritizes the last successful transport and recognizes working
  bridge fingerprints. Copy working bridges or clear this memory on the same tab.
  Recovery makes one more attempt with standard Tor settings after a failure.
- **Routes** is an ordered list. Country presets, ad blocking and direct routing
  are opt-in. The first matching rule wins. Use proxy, bypass or block followed
  by a space and a selector. Available selectors are full, domain, keyword,
  regexp, ip, port, protocol, geosite and geoip. IP filters match known literal
  destinations. For names resolved at the Tor exit, use domain or geosite rules.
  GeoIP and GeoSite snapshots are packaged with the release.
- **Apps** applies to Full tunnel. Choose whether selected executables bypass
  Tor or are the only ones using Tor. Drop EXEs, enter file names or select
  running apps. Matches apply to all processes with the same file name.
  Application exclusions precede custom destination rules. Bypassed traffic
  can expose your normal network address.
- **Tor config** accepts a restricted set of tuning options. The client owns
  listeners, authentication, process paths and the data directory.
- **Activity** retains up to 128 status events for the current session in memory.
  Recording and automatic recovery are optional.
- **Updates** checks GitHub daily by default. You can check manually and
  download an installer. DeltaTorX checks its SHA-256 digest against the GitHub
  release metadata. Close the app before launching the installer yourself.
  Windows executables are currently unsigned.

## VPN Gate and circuit map

Opening the VPN Gate tab refreshes a missing or day-old list. **Refresh**
retries manually. The app uses the same SSTP collector as Android, with
the official VPN Gate directory as fallback. The last valid list is saved
locally. A listed endpoint may be offline or may not support SSTP.
The directory downloads directly while offline and through the selected
proxy while connected.

The optional gate.exe transport connects to the selected opengw.net
hostname through Tor with certificate verification. It negotiates SSTP
and PPP using the public VPN Gate account, then carries IPv4 TCP connections
and DNS on a private in-memory IP stack. No additional Windows VPN profile
or adapter is installed. A public VPN operator sees the traffic leaving
that hop. Use HTTPS. The dashboard shows the final egress address.

![Circuit map with example data](screenshots/circuit.png)

Open **Circuit map** to follow the most active general-purpose Tor circuit
or pick a specific circuit. Tor can have several simultaneously. **Ready**
means a circuit is built with no active streams at the last sample. Data is
refreshed while viewing the map. Country markers are approximate. Hidden
bridges and unknown locations have no pins. An extra VPN or relay is shown
separately after Tor. The app uses local Tor control and GeoIP data, without
a remote map service. Stream destinations are not recorded.

## Data and network requests

The client stores preferences and bridge information locally as plain text.
Avoid including passwords in any field. There are no analytics or automatic
log uploads. Update checks and manual bridge downloads can reach GitHub directly
while disconnected. While connected, the client uses the local proxy. Automatic
bridge refresh runs at most daily after successful downloads and keeps the last
usable lists if a source is unavailable. Disconnect other VPNs before testing
a tunnel failure and check Activity for the last completed stage.

## Development

Install stable Rust MSVC, Visual Studio C++ Build Tools, Git, Go 1.27 or newer, Python 3 and
Inno Setup 6. Run these commands in PowerShell from Desktop.

    ./tools/engines.ps1
    cargo build --release --locked
    ./tools/stage.ps1
    $env:DELTATORX_TEST_ENGINES = (Resolve-Path dist/DeltaTorX/engines).Path
    cargo test --workspace --locked --release
    ./tools/package.ps1 -Version 1.3.0
    ./tools/smoke.ps1 -Version 1.3.0

The package includes third-party notices and source for the standalone sing-box
routing executable. The build verifies the pinned Tor and sing-box archives and
uses fixed versions of DNSTT and the geographic rule sets.

The optional SSTP adapter lives under gate/. The build uses go.sum,
prepares a private vendor tree, adapts the socket and packet device interfaces
of the pinned MIT-licensed veepin client, and filters duplicate SoftEther
challenges on the ordered SSTP connection. Tests cover a delayed challenge
and a loopback TLS/PPP echo. The in-memory IP stack uses wireguard-go's
netstack package.
The offline map grid derives from Natural Earth 1:110m country polygons
at revision ca96624a56bd078437bca8184e78163e5039ad19.

The portable session manager, transport profiles, Tor control client and
routing rules live in the core crate. Windows integration is behind the Host
trait. On Linux, run cargo test --locked -p deltatorx-core from Desktop.
There is no Linux package yet.

The Windows workflow uses an isolated Wintun subnet on a disposable runner.
It tests the helper lifetime, DNS, HTTP and the installed and portable copies.
An optional live check on manual dispatch requires a public Tor circuit and
checks the Tor exit, ip.me and a second HTTPS request. It does not replace the
runner's default route.

[All releases](https://github.com/horvickk/DeltaTorX/releases)
