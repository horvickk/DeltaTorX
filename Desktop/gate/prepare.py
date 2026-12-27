"""Add injectable I/O to the pinned SSTP implementation without modifying the Go module cache."""
import json
import pathlib
import shutil
import subprocess

out = pathlib.Path("build").resolve()
out.mkdir(exist_ok=True)


def module(name):
    data = subprocess.check_output(["go", "list", "-mod=readonly", "-m", "-json", name])
    return pathlib.Path(json.loads(data)["Dir"])


def adapt(file, changes):
    source = file.read_text(encoding="utf-8")
    for before, after in changes:
        if source.count(before) != 1:
            raise ValueError(f"{file.name} does not match the pinned SSTP source at {before}")
        source = source.replace(before, after)
    file.write_text(source, encoding="utf-8")


subprocess.run(["go", "mod", "vendor"], check=True)
veepin = pathlib.Path("vendor/github.com/xen0bit/veepin")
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
# SoftEther repeats CHAP until it sees IPCP. On a slow, ordered SSTP stream,
# a duplicate can arrive after Success. Sending a second response at that
# point aborts IPCP. Remember the exact request, retaining verification and
# still processing any new challenge. No passwords or frames in diagnostics.
adapt(veepin / "internal/ppp/session.go", [
    ('authChallenge, peerChallenge [mschap.ChallengeLen]byte', '''challengeID byte
    haveChallenge bool
    authChallenge, peerChallenge [mschap.ChallengeLen]byte'''),
    ('s.authChallenge = ac', '''if s.haveChallenge && pkt.ID == s.challengeID && ac == s.authChallenge {
            return
        }
        s.challengeID, s.haveChallenge = pkt.ID, true
        s.authChallenge = ac'''),
    ('fmt.Errorf("ppp: peer closed the link")', 'fmt.Errorf("ppp: peer closed the link at phase %d", s.phase)'),
])
shutil.copyfile("testdata/repeat_test.go", veepin / "internal/ppp/repeat_test.go")
# The loopback integration test uses the same device abstraction on the server.
adapt(veepin / "sstp/server.go", [
    ('type ServerConfig struct {', 'type ServerConfig struct {\n    Device *Device'),
    ('tun, err := dataplane.OpenTUN(cfg.TUNName)', 'tun := cfg.Device\n    if tun == nil { return nil, fmt.Errorf("missing test device") }'),
])
# Include attribution with both portable and installed builds.
with (out / "gate-licenses.txt").open("w", encoding="utf-8") as notices:
    for name in sorted(set(subprocess.check_output(
        ["go", "list", "-mod=readonly", "-deps", "-f", "{{if and .Module (not .Module.Main)}}{{.Module.Path}}{{end}}", "."],
        text=True).split())):
        base = module(name)
        license_file = next(p for p in (base / "LICENSE", base / "COPYING", base / "LICENSE.txt") if p.exists())
        print(name, license_file.read_text(encoding="utf-8"), sep="\n", file=notices)
