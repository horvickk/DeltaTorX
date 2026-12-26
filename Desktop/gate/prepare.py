"""Add injectable I/O to the pinned SSTP implementation without modifying the Go module cache."""
import json
import pathlib
import subprocess

out = pathlib.Path("build").resolve()
out.mkdir(exist_ok=True)
replace = {}


def module(name):
    data = subprocess.check_output(["go", "list", "-m", "-json", name])
    return pathlib.Path(json.loads(data)["Dir"])


def adapt(file, changes):
    source = file.read_text(encoding="utf-8")
    for before, after in changes:
        if source.count(before) != 1:
            raise ValueError(f"{file.name} does not match the pinned SSTP source at {before}")
        source = source.replace(before, after)
    result = out / file.name
    result.write_text(source, encoding="utf-8")
    replace[str(file)] = str(result)


veepin = module("github.com/xen0bit/veepin")
# Keep the library's TLS, SSTP and PPP validation. Substitute only the connected
# carrier socket and an in-memory layer-3 device. No OS VPN or direct dialer.
adapt(veepin / "sstp/sstp.go", [
    ('"github.com/xen0bit/veepin/dataplane"', ''),
    ('type Config struct {', '''type Device struct { tunDevice }
func Wrap(dev tunDevice) *Device { return &Device{dev} }
type Config struct {
    Carrier func(context.Context, string, *tls.Config) (*tls.Conn, error)
    Device func(net.IP, []net.IP) (*Device, error)'''),
    ('tlsConn, err := dialTLS(ctx, addr, tlsCfg)', '''if cfg.Carrier == nil || cfg.Device == nil {
        return nil, client.Result{}, fmt.Errorf("missing tunnel adapter")
    }
    tlsConn, err := cfg.Carrier(ctx, addr, tlsCfg)'''),
    ('dataplane.OpenTUN(cfg.TUNName)', 'cfg.Device(s.assignedIP, s.dns)'),
    ('atomic.Pointer[dataplane.TUN]', 'atomic.Pointer[Device]'),
    ('outboundLoop(tun *dataplane.TUN)', 'outboundLoop(tun *Device)'),
])
# The loopback integration test uses the same device abstraction on the server.
adapt(veepin / "sstp/server.go", [
    ('type ServerConfig struct {', 'type ServerConfig struct {\n    Device *Device'),
    ('tun, err := dataplane.OpenTUN(cfg.TUNName)', 'tun := cfg.Device\n    if tun == nil { return nil, fmt.Errorf("missing test device") }'),
])
(out / "overlay.json").write_text(json.dumps({"Replace": replace}), encoding="utf-8")
# Include attribution with both portable and installed builds.
with (out / "gate-licenses.txt").open("w", encoding="utf-8") as notices:
    for name in sorted(set(subprocess.check_output(
        ["go", "list", "-deps", "-f", "{{if and .Module (not .Module.Main)}}{{.Module.Path}}{{end}}", "."],
        text=True).split())):
        base = module(name)
        license_file = next(p for p in (base / "LICENSE", base / "COPYING", base / "LICENSE.txt") if p.exists())
        print(name, license_file.read_text(encoding="utf-8"), sep="\n", file=notices)
