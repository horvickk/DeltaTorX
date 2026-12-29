# DeltaTorX for Linux

The Linux GUI uses the same Rust dashboard, settings and circuit map as
Windows. Both Linux clients control a single background session. Closing the
window releases the GUI and keeps the session alive. Run `deltatorx` to reopen
it, or use the tray. On a headless server the CLI works without X11, Wayland
or a tray host.

## Install

Extract the Linux tarball for your architecture. Keep the two executables
and the engines directory together. Run one of these from the extracted
DeltaTorX directory.

| Command | Installation |
| --- | --- |
| `./install.sh` | Current user, commands in `~/.local/bin`. Add it to PATH if needed. |
| `sudo ./install.sh --system` | All users, commands in `/usr/local/bin`. Enables the polkit helper for full tunnel. |
| `./deltatorx` or `./deltatorx-cli` | Portable use without installing, for SOCKS5 and desktop proxy. |

Always run the clients as your regular user. The builds target glibc Linux,
x86_64 and aarch64. The CLI needs curl and a working CA certificate store.
The GUI uses OpenGL on Wayland or X11. The optional tray uses StatusNotifierItem
on the session bus. Plasma and the Waybar tray support it. GNOME may require
an AppIndicator extension. Desktop autostart uses the XDG autostart directory.
On niri, ensure the session runs XDG autostart entries or start
`deltatorx --startup` from the compositor.

On Arch, install the runtime components as needed.

```sh
sudo pacman -S --needed curl ca-certificates libglvnd libxkbcommon wayland libx11 libxrandr libxi libxcursor
# Full tunnel and optional Kill Switch
sudo pacman -S --needed polkit nftables
```

A polkit authentication agent must be running in the desktop session for
full tunnel. A standalone Wayland compositor may need a separate agent.

## Console

| Command | Effect |
| --- | --- |
| `deltatorx-cli` | Numbered menu in Russian. Choose 1 to edit, 2 to connect or disconnect, 0 to leave the session unchanged. |
| `deltatorx-cli --on` | Connect once, wait for the HTTPS check and return to the shell. Repeating it preserves an active connection. |
| `deltatorx-cli --off` | Disconnect and restore the previous network settings. The tray stays available. |
| `deltatorx-cli --settings` | Change the shared profile. The settings menu uses 0 to save and 20 to cancel. |
| `deltatorx-cli --status` | Show state, endpoint, exit IP, measured latency and traffic. |
| `deltatorx-cli --quit` | Disconnect, close the window and exit the background service and tray. |

Menu choices use numbers. Custom hosts, ports, bridge lines, routing rules and
Tor directives accept literal values. The session keeps running after the
terminal closes. The session ends on explicit disconnect or when the operating
system stops your user processes. Settings, cached bridges and Tor state live
in `$XDG_STATE_HOME/DeltaTorX` (default `~/.local/state/DeltaTorX`). The
control socket is in this private directory. The profile is plain JSON.
Only changed exit countries are applied to an existing session. Reconnect for
other routing or transport changes.

## Traffic and permissions

- **Local SOCKS5** is the Linux default. Configure individual apps to use
  `socks5h://127.0.0.1:9050` for remote DNS. The same port accepts HTTP CONNECT.
  Other applications keep their normal routes.
- **System proxy** changes GNOME GSettings or Plasma 5/6 KIO settings after
  HTTPS verification. Apps must honor those settings. GNOME needs gsettings
  and desktop schemas. Plasma needs kreadconfig, kwriteconfig and dbus-send.
  Disconnect restores unchanged keys. A journal supports recovery on the
  next daemon start after a crash.
- **Full tunnel** requires a system installation, /dev/net/tun and pkexec.
  Only the routing helper and its sing-box child are elevated. TCP and DNS
  use the virtual interface. Ordinary UDP is rejected unless a direct rule
  applies. Use Linux executable names such as firefox for app selection.
  Process detection depends on /proc visibility. Excluded applications and
  bypass rules can expose the normal network address.
  The bundled gVisor stack handles TCP without requiring an inbound firewall
  exception for DeltaTorX. The tunnel uses routing table 4478040, rule priorities
  starting at 8900 and synthetic IPv4 addresses in `198.19.0.0/16`. These rules
  take priority over VPN rules starting at 9000. Running two tunnels does
  not guarantee that Tor connects through the other VPN.
- **Kill Switch** requires nftables and full tunnel without exclusions or
  bypass rules. Its temporary inet table affects the host, including other
  users and remote administration. Avoid using it over SSH. It allows the
  tunnel, loopback, marked router traffic, DHCP and IPv6 neighbor discovery.
  The helper keeps the table through Tor retries and a blocked state.
  Disconnect or quit removes it. Losing the daemon closes the helper channel
  and removes protection. If the helper itself is forcibly killed, an
  administrator can inspect `sudo nft list table inet deltatorx` and remove
  that table with `sudo nft delete table inet deltatorx` after quitting.
  Never flush the entire ruleset.

The GUI offers all desktop transports, bridge memory and refresh, custom
torrc options, routing presets, VPN Gate SSTP or a second SOCKS5 relay,
independent TCP and HTTPS checks, activity and the offline circuit map.
The GUI checks for a matching Linux archive and verifies its size and SHA-256.
To update, quit the service and run the installer in the new extracted folder.
Your state directory is retained.

## Build from the repository

From Desktop, use stable Rust, GCC, Go 1.27+, Python 3, Git, curl, GnuPG,
tar and the usual GNU utilities. Run `bash tools/linux-build.sh` to verify
and stage the engines, build both binaries, run offline engine checks and
create the tarball under dist/release. The Tor Expert Bundle signature,
sing-box digest, data revisions, transport versions and Rust lockfile are
checked as part of the build. No existing system Tor daemon is required.

For CLI-only development use `cargo build -p deltatorx-cli --locked --release`.
The GUI crate and its rendering dependencies are excluded. Copy the staged
engines directory next to the executable to connect. Run
`cargo test --workspace --locked` for Rust tests and
`python3 tools/linux-smoke.py` after a release build for the offline CLI
lifecycle test. It uses isolated state and local engine fixtures.
