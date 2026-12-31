# DeltaTorX

DeltaTorX runs on **Android**, **Windows x64** and **Linux**. Download the
[latest release](https://github.com/horvickk/DeltaTorX/releases/latest) for your platform.

## Linux desktop and CLI

[Linux install and build guide](Desktop/linux/README.md) · x86_64 and aarch64

Run `deltatorx` for the desktop dashboard or `deltatorx-cli` for the numbered
terminal menu. Both share settings, the tray and one background connection.
Use `deltatorx-cli --on`, `--status`, `--off` or `--quit` from any terminal.
The Linux default is local SOCKS5. The desktop proxy and full tunnel are opt-in.

## Windows desktop

![DeltaTorX desktop dashboard](Desktop/screenshots/windows.png)

Launch the Rust client normally. Choose System proxy, Local SOCKS5 or Full
tunnel. Full tunnel requests Windows permission for a separate helper and
checks an HTTPS connection through the virtual adapter. Press Test to
repeat the check. Economy mode limits automatic selection to two Tor clients.

The Windows app shows **TCP PING** and **HTTPS** separately. Ordinary Tor
connections use the same ping destination as Android. Minimize keeps the app
on the taskbar. **X** hides the window in the tray and keeps the connection
running. Right-click the tray icon and choose **Quit** to exit.

![Circuit map with sample relays](Desktop/screenshots/circuit.png)

The [desktop guide](Desktop/README.md) covers bridge lists, split tunneling,
routing presets, Tor settings, the SOCKS5 relay, automatic update checks and
build instructions. The portable Rust core is tested on Windows and Linux.

## Android

**Starting with v1.2.0**, the app is named DeltaTorX and uses
`io.horvickk.deltatorx`. Android installs it separately from the older
`io.horvickk.deltator` package. Disconnect the old app and copy your settings
before removing it. Open the new app to grant VPN permission.

The Android app is built on one idea. **Connecting should
just work, and it should be fast — even on networks that try to block Tor.** Instead of
gambling on a single bridge, it races several connection methods at the same time, it
remembers which bridges actually worked for you, and it runs a speed-tuned Tor core with
multi-path streams.

No account, no registration, no setup: install, tap the ring, you are on Tor.

## Android features

### A connect that actually happens

- **Parallel racing** — up to four full Tor clients start at once, each on its own ports
  with its own bridges: direct (`vanilla`), `obfs4`, `webtunnel`, and a fourth over *the
  bridges that already worked for you*. The first one to reach a working circuit wins, the
  rest are stopped, and the VPN is brought up on the winner. You watch the race live,
  per runner, in the notification.
- **Memory bridges** — every bridge that survived a real connection is stored per
  transport, together with per-bridge success counts, and raced again on the next connect.
  The app gets faster at connecting *on your network*, not in general. A fresh install is
  seeded with a shared list of known-good bridges, so even the very first connect benefits.
- **Big-list modes when the network is hostile** — **Fresh** fires all six 72-hour
  collector bridge lists at once; **Combined** (the default) races every cached list
  together. Bridge order is reshuffled on every attempt, so a bad bridge never poisons two
  connects in a row.
- **Failure never dead-ends** — if a connect fails, the app retries once automatically
  with a conservative fallback configuration; a stalled racer is dropped by a timeout, and
  the next recovery reuses what the last one learned. After a network drop the tunnel is
  recovered in place instead of reconnecting from zero.

### A faster Tor core

The bundled Tor is the [Delta-Kronecker/tor](https://github.com/the-Delta-Kronecker/tor) fork,
built for speed rather than parity with stock defaults:

- **Conflux multi-path streams** — traffic flows over linked multi-leg circuits; the fork
  exposes knobs stock Tor has no equivalent for (set count, legs per set, RTT-ranked set
  selection), so streams ride the fastest combinations instead of a single path.
- **Bootstrap tuning** — padding off, microdescriptors, zero initial consensus-download
  delays, early directory fetch, more parallel bootstrap tries, and a fixed circuit-build
  timeout instead of Tor's slow self-learning. The directory consensus — normally the
  slowest part of a cold connect — is fetched the moment Tor starts.
- **Circuit economics** — more entry guards and pending circuits, longer circuit reuse,
  and stream timeouts tuned so a slow circuit is abandoned instead of stalling a page.

The stock-like conservative template stays on hand: the automatic failure retry falls back
to it (with Conflux off), and every value is editable in the in-app torrc template editor.

### Eleven ways to connect

`auto` (the race — recommended) · `vanilla` · `obfs4` · `webtunnel` · `snowflake` ·
`dnstt` (DNS-tunneling transport) · `meek_lite` (domain-fronted transport) · `fresh` ·
`combined` · `direct` (no bridge at all) · `custom` (paste your own bridge lines).

**AUTO RACERS** decides which transports take part in `auto` — drop `webtunnel` on a
network without IPv6, for example. At least one stays ticked; the memory runner joins by
itself once it has proven bridges, and **RUN MEMORY** can turn the memory twin off for a
single-transport connect. If a race ends with nothing working and Snowflake was not among
the racers, the app offers to enable it in one tap — Snowflake is often the one transport
that still gets through on heavily filtered networks.

### Routes, NekoBox style

- **Country defaults** — on first launch the app asks which country you are in and fills
  the route list the way NekoBox does: BitTorrent goes direct, ads are blocked, and the
  country's own sites (by domain and by IP) bypass Tor. For Russia that is
  `geosite:category-ru`, `category-gov-ru`, `ru-available-only-inside`, Yandex, VK and
  Mail.ru, every Russian TLD (`.ru .su .рф .москва .рус .дети .онлайн .сайт .орг .ком
  .moscow .tatar .yandex`) and `geoip:ru`.
- **Your own rules** — domains (`geosite:`, `domain:`, `full:`, `keyword:`, `regexp:`),
  IPs (`geoip:`, CIDR), ports and protocols (`bittorrent`, `tls`, `http`), each sent to
  Proxy (Tor), Bypass or Block. First match wins; edits apply without reconnecting.
- **How it decides** — the site name is read from TLS SNI / HTTP Host, blocked names
  fail at DNS, bypassed names are resolved by your local network so they get domestic
  addresses, and UDP to bypassed addresses goes direct instead of being dropped.
- **Lists** — the runetfreedom `geosite.dat`/`geoip.dat` lists the presets use are
  bundled at build time; *Update rules* fetches fresh ones.

### Everything else

- **Exit country, live** — pick any countries; the app steers even *existing* circuits
  over the control port, so you can change country without reconnecting, and it verifies
  the real exit IP afterwards and shows the country and address.
- **Connection latency** — the home screen shows a TCP connect time through Tor.
  For an active Proxy Chain it shows the round-trip time to the SSTP server instead.
- **Proxy chain over VPN Gate** — choose a public SSTP server by country, test the
  available servers on demand and fall back to another server if the selected one fails.
- **Split tunneling** — per installed app: through the tunnel, or bypass.
- **Proxy-only mode** — no VPN interface: Tor runs and any SOCKS5-capable app points at
  the endpoint shown on screen.
- **Bridges under your control** — lists refresh daily from
  [OnionHop-Bridges-Collector](https://github.com/center2055/OnionHop-Bridges-Collector)
  with a bundled offline copy, per-mode bridge stats, and a zip export of the working
  list to move a known-good setup to another device. DNSTT uses the bundled list.
- **Built-in updater** — checks on opening the app and periodically in the background.
  Open **Controls → App updates → Check now** to check manually. A downloaded update stays
  on the home screen and can be installed offline. Tapping the ready notification opens the
  installer or guides you to the Android permission screen. Android asks you to confirm.
  **Later** hides the prompt until your next visit. If the download or installation fails,
  the update remains available with a retry action.
- **Stays out of your way** — live up/down speed and totals in the notification (even
  with the app swiped away, with disconnect actions right in the notification), a
  per-transport log viewer with filters, and a first-run notice in Persian, English and
  Russian.
- **No accounts, no analytics, no telemetry, no crash reporting** on the main builds.

## Install

Grab the asset you need from the
[releases page](https://github.com/horvickk/DeltaTorX/releases).

| Asset | Use it on | Size |
|---|---|---|
| `deltatorx-vX.Y.Z-linux-x86_64.tar.gz` | Linux x86_64, desktop and CLI | see release |
| `deltatorx-vX.Y.Z-linux-aarch64.tar.gz` | Linux ARM64, desktop and CLI | see release |
| `deltatorx-vX.Y.Z-windows-x64-setup.exe` | Windows 10 2004+ or Windows 11 x64, per-user installation | see release |
| `deltatorx-vX.Y.Z-windows-x64-portable.zip` | Windows x64, extract and open DeltaTorX.exe | see release |
| `deltatorx-vX.Y.Z-arm64-v8a.apk` | almost every phone and tablet made in the last decade | ~22 MB |
| `deltatorx-vX.Y.Z-armeabi-v7a.apk` | 32-bit ARM devices | ~22 MB |
| `deltatorx-vX.Y.Z-universal.apk` | Android if you are unsure which ARM build to use | ~38 MB |

The Android app requires Android 7.0 (API 24) or newer. `x86` Android payloads
only contain the tunnel component, so the app is meant for real ARM devices, not emulators.

## Using the app (Android)

- **The ring** is the whole interface: tap to connect, tap again to reconnect. Everything
  else lives behind the hamburger drawer.
- **Notification** shows live down/up speed and running totals, plus disconnect actions —
  including a chain-aware disconnect when a proxy chain is running.
- **Stop vs disconnect**: *Stop VPN* tears the tunnel down but keeps Tor warm, so the next
  connect skips the slow parts; *Disconnect* ends the session and the next connect is a
  fresh race.
- **ADVANCED** holds the connection mode dropdown, the AUTO RACERS list, custom bridge
  input, exit countries, per-mode bridge stats with the zip export, the torrc template
  editor, and the connection log with per-transport filters.
- **Drawer** holds the location picker, the connection mode (VPN / proxy-only), split
  tunneling and the rest.

## Technical notes

Everything below is implementation detail; none of it is needed to use the app.

### How the race works

On connect, up to four Tor clients start in parallel, each on its own port and data
directory with its own `torrc`:

| Runner | Pluggable transport | Bridges |
|---|---|---|
| `vanilla` | none | direct bridges |
| `obfs4` | lyrebird | obfs4 bridges |
| `webtunnel` | lyrebird | webtunnel bridges |
| `memory` | inherited per bridge | the bridges that worked last time |

The first runner to bootstrap to 100% wins, the others are stopped, and the VPN is brought
up on the winner. `fresh` and `combined` are the same machinery with bigger lists: fresh
is all six 72-hour collector lists at once, combined is every cached list except fresh.

### The memory runner

`memory` has no list of its own. Whenever a runner proves a bridge (win or loss — every
bridge a runner provened, including in races it lost, is kept), it is stored per transport
with a success count, in a bounded pool (300 per transport; runners draw 150 lines,
memory takes the newest fifty unshuffled, and re-proven bridges move to the front). The
next connect starts a runner over exactly those bridges. A fresh install is seeded from
the bundled `CombinedMemory.txt` snapshot. `RUN MEMORY`
turns the memory twin off for single-transport connects.

### The Tor fork

The core is built from [Delta-Kronecker/tor](https://github.com/the-Delta-Kronecker/tor).
Beyond stock Tor it carries the Conflux management surface — `ConfluxEnabled`,
`ConfluxClientUX`, `ConfluxNumSets`, `ConfluxNumLinkedSets`, `ConfluxNumLegs`,
`ConfluxSetSelection`, `ConfluxSetRttPct` as real torrc options — which the shipped
template uses to keep 32 prebuilt sets of 2 legs each and to pick sets by best RTT. The
speed template also zeroes the bootstrap download delays, fetches directory info early,
raises guards and pending circuits, disables padding and switches to microdescriptors. A
conservative error-fallback template (Conflux off, longer timeouts) is applied
automatically when a connect fails, and every value is editable in the app's torrc
template editor.

### Bridge sources

Lists come from the collector repo and resolve in this order: the cached list on the
device, then the copy bundled inside the APK, then the network. `webtunnel` is assembled
from `webtunnel.txt` and `webtunnel_ipv6.txt`, merged by fingerprint and alternating so
both sources survive the per-runner line cap; a republished bridge with a newer `ver=`
replaces its older twin in place, because a stale webtunnel protocol version fails the
handshake. Bridge counts shown in the app are distinct bridges, not file lines.

### Why exit-country pinning actually works

Three settings, all required together: `StrictNodes 0` (with `1`, Tor refuses every circuit
not exiting through the selected nodes and bootstrap stalls at 50%; with `0` the list is a
strong preference that always allows a circuit to complete); a generated geoip database
(the bundled core ships none — it is built on demand from the APK's own range table, for
the selected countries only, as both `geoip` and `geoip6`); and a circuit-build timeout
that is long enough for country-pinned circuits to finish (the stock-style 20 s timeout
abandoned them). Once bootstrapped, exit countries are re-applied live over the control
port, steering existing circuits without a reconnect.

### Latency and Proxy Chain

The initial Tor ping measures a SOCKS5 TCP connection to `1.1.1.1:443` through the
active Tor core. In VPN mode the existing health checks refresh this value. In
proxy-only mode it runs once per connection. A refused destination shows `PING N/A`. The app
reduces idle checks and reads traffic counters every 15 seconds with the screen off.

Tap **↻ PING** next to the transport to repeat the measurement on the current
connection. The button waits for the current probe to finish. A manual test
does not start a new connection, trigger recovery or reset the health-check timer.

Proxy Chain opens the [SSTP list](https://github.com/the-Delta-Kronecker/Vpn-Gate)
and falls back to the [VPN Gate directory](https://www.vpngate.net/api/iphone/).
Directory entries are candidates and may lack SSTP support. The last successful
list is available offline. Background updates require network access and enough
battery. If the direct request fails, an active Tor connection can retry it.

**TEST** measures the full SSTP negotiation through Tor, with up to four sessions
at once. Closing the sheet cancels the tests. The original Tor VPN stays up during
the initial negotiation. Once the chain is active, its ping measures a single
SSTP Echo round trip on that session. Neither measurement uses ICMP.

### What is inside the app

On Android, `libtor` (the fork), `libobfs4proxy` (lyrebird) and `hev-socks5-tunnel`
(tun2socks) are compiled into the APK with the NDK — no external Tor install, no companion
app. The app's own traffic is excluded from its tunnel (`addDisallowedApplication`).

### Building

Everything is built by Gradle and the NDK from `Android/`; the toolchain is pinned in the
build files (`compileSdk 36`, `ndk 29.0.14206865`, JDK 17).

```bash
./Android/gradlew -p Android assembleDebug     # per-ABI debug APKs
./Android/gradlew -p Android assembleRelease   # signed per-ABI release APKs + universal
```

Native code lives in `Android/app/src/main/cpp`: `hev-socks5-tunnel` is vendored and built
with `ndk-build`; `Application.mk` sets `APP_ABI := arm64-v8a armeabi-v7a x86 x86_64`.

The ARM64 Tor executable uses 16 KB load alignment. To rebuild the bundled
Delta Tor 0.4.9.11 core on Linux, set `ANDROID_NDK_HOME` to NDK r27c and run
`bash Android/scripts/build-tor-arm64.sh` from the repository root. The output
`libtor.so` is the executable for `Android/app/src/main/jniLibs/arm64-v8a/`.
Android extracts it at install time so the service can launch it. Both APK
workflows check every 64-bit ELF load segment and run `zipalign -c -P 16`.

Release signing reads the keystore from `ANDROID_KEYSTORE_FILE` plus the
`ANDROID_KEYSTORE_PASSWORD`, `ANDROID_KEY_PASSWORD`, `ANDROID_KEY_ALIAS` and
`ANDROID_KEYSTORE_STORE_TYPE` environment variables. For a local build, drop an ignored
`keystore.properties` at the Gradle root (`Android/keystore.properties`). Never commit a
keystore.

### CI

| Workflow | Trigger | Does |
|---|---|---|
| `android-build.yml` | push to `main`/`android`/`test`, Android PR, manual | unit tests, debug APK, sources and native symbols as artifacts |
| `tor-arm64.yml` | manual | rebuild the ARM64 core as a reviewable artifact |
| `windows-build.yml` | Windows branch, desktop PR, manual or release | Rust tests on Linux and Windows, installer, portable ZIP and offline package checks |
| `linux-build.yml` | desktop PR, manual or release | x86_64 and ARM64 builds, CLI and tunnel tests, desktop preview and archives |
| `release.yml` | tag `v*`, manual with a tag input or explicit release commit | verified Android, Windows and Linux packages, SHA-256 checksums and GitHub release |

A release from a merge requires both a commit subject of exactly
`[release] vX.Y.Z` on `main` and a change to the versioned release notes
in `releases/vX.Y.Z.md`. The legacy `Android/releases/` location is also supported.
Ordinary merges do not start a release.

Debug builds use `io.horvickk.deltatorx.debug` and install alongside the release
with separate settings. Both versions use the same local proxy port by default.
Disconnect one before starting the other.

### Privacy

- No account, no analytics, no telemetry, no crash reporting on the main builds.
- The app downloads bridge, VPN Gate and routing lists and checks for updates.
  These requests may go directly over the device network.
- Tor connectivity checks and VPN Gate sessions use the running Tor core. The
  exit location check uses the local proxy. Apps and destinations excluded by
  split tunneling or bypass rules can use the underlying network.

## License

DeltaTor is licensed under the **MIT License** — see [`LICENSE`](LICENSE).

Third-party components keep their own licenses: Tor and lyrebird are BSD 3-Clause,
`hev-socks5-tunnel` is MIT, and the exact terms of every vendored component are in its own
`LICENSE` file.
