// Command gate supplies one optional unprivileged SSTP hop to the Rust router.
// Its only OS network connections are to loopback. DNS runs inside PPP.
package main

import (
	"context"
	"crypto/tls"
	"crypto/x509"
	"encoding/binary"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"net"
	"net/netip"
	"os"
	"regexp"
	"strconv"
	"time"

	"github.com/xen0bit/veepin/sstp"
	"golang.org/x/net/proxy"
	"golang.zx2c4.com/wireguard/tun"
	"golang.zx2c4.com/wireguard/tun/netstack"
)

var gateHost = regexp.MustCompile("^[a-z0-9]([a-z0-9-]{0,61}[a-z0-9])?\\.opengw\\.net$")

func port(input string) (int, error) {
	p, e := strconv.ParseUint(input, 10, 16)
	if e != nil || p == 0 {
		return 0, errors.New("invalid port")
	}
	return int(p), nil
}

type device struct{ link tun.Device }

func (d device) Name() string { return "memory" }
func (d device) Read(b []byte) (int, error) {
	var size [1]int
	_, e := d.link.Read([][]byte{b}, size[:], 0)
	return size[0], e
}
func (d device) Write(b []byte) (int, error) {
	if len(b) < 20 || b[0]>>4 != 4 {
		return 0, errors.New("expected IPv4")
	}
	_, e := d.link.Write([][]byte{b}, 0)
	if e != nil {
		return 0, e
	}
	return len(b), nil
}
func (d device) Close() error { return d.link.Close() }

func stack(ip net.IP, resolvers []net.IP) (*sstp.Device, *netstack.Net, error) {
	local, valid := netip.AddrFromSlice(ip.To4())
	if !valid || !local.IsGlobalUnicast() {
		return nil, nil, errors.New("bad IPCP address")
	}
	var dns []netip.Addr
	for _, r := range resolvers {
		if a, ok := netip.AddrFromSlice(r.To4()); ok && a.IsGlobalUnicast() {
			dns = append(dns, a)
		}
	}
	if len(dns) == 0 {
		dns = []netip.Addr{netip.MustParseAddr("1.1.1.1"), netip.MustParseAddr("9.9.9.9")}
	}
	link, n, err := netstack.CreateNetTUN([]netip.Addr{local}, dns, 1320)
	if err != nil {
		return nil, nil, err
	}
	return sstp.Wrap(device{link}), n, nil
}

// Only the bundled Tor endpoint receives the VPN Gate hostname. The inner
// TLS session still checks the directory hostname against the OS trust store.
func carrier(ctx context.Context, tor int, addr string, cfg *tls.Config) (*tls.Conn, error) {
	d, err := proxy.SOCKS5("tcp", net.JoinHostPort("127.0.0.1", strconv.Itoa(tor)), nil, proxy.Direct)
	if err != nil {
		return nil, err
	}
	raw, err := d.(proxy.ContextDialer).DialContext(ctx, "tcp", addr)
	if err != nil {
		return nil, err
	}
	c := tls.Client(raw, cfg)
	if until, ok := ctx.Deadline(); ok {
		c.SetDeadline(until)
	}
	if err = c.HandshakeContext(ctx); err != nil {
		raw.Close()
		return nil, err
	}
	return c, nil
}

type session interface {
	Close() error
	Wait(context.Context) error
}

func connect(ctx context.Context, host string, p, tor int, roots *x509.CertPool) (session, *netstack.Net, error) {
	if !gateHost.MatchString(host) || p <= 0 || p > 65535 || tor < 1024 || tor > 65535 {
		return nil, nil, errors.New("bad VPN Gate endpoint")
	}
	var n *netstack.Net
	var sock *tls.Conn
	cfg := sstp.Config{
		Server: host, Port: p, Username: "vpn", Password: "vpn", RootCAs: roots, Logger: slog.New(slog.DiscardHandler),
		Carrier: func(ctx context.Context, addr string, cfg *tls.Config) (*tls.Conn, error) {
			var err error
			sock, err = carrier(ctx, tor, addr, cfg)
			return sock, err
		},
		Device: func(ip net.IP, dns []net.IP) (*sstp.Device, error) {
			var link *sstp.Device
			var err error
			link, n, err = stack(ip, dns)
			return link, err
		},
	}
	s, _, err := sstp.Dial(ctx, cfg)
	if err != nil {
		return nil, nil, err
	}
	if err = sock.SetDeadline(time.Time{}); err != nil {
		s.Close()
		return nil, nil, err
	}
	return s, n, nil
}

func serve(c net.Conn, n *netstack.Net) {
	defer c.Close()
	c.SetDeadline(time.Now().Add(20 * time.Second))
	var buf [260]byte
	read := func(k int) bool { _, err := io.ReadFull(c, buf[:k]); return err == nil }
	if !read(2) || buf[0] != 5 {
		return
	}
	methods := int(buf[1])
	if !read(methods) {
		return
	}
	ok := false
	for _, m := range buf[:methods] {
		ok = ok || m == 0
	}
	if !ok {
		c.Write([]byte{5, 255})
		return
	}
	if _, err := c.Write([]byte{5, 0}); err != nil {
		return
	}
	if !read(4) || buf[0] != 5 || buf[1] != 1 || buf[2] != 0 {
		return
	}
	var host string
	switch buf[3] {
	case 1:
		if !read(4) {
			return
		}
		host = net.IP(buf[:4]).String()
	case 3:
		if !read(1) || buf[0] == 0 {
			return
		}
		size := int(buf[0])
		if !read(size) {
			return
		}
		host = string(buf[:size])
	default:
		c.Write([]byte{5, 8, 0, 1, 0, 0, 0, 0, 0, 0})
		return
	}
	if !read(2) {
		return
	}
	p := binary.BigEndian.Uint16(buf[:2])
	ctx, cancel := context.WithTimeout(context.Background(), 13*time.Second)
	target, err := n.DialContext(ctx, "tcp4", net.JoinHostPort(host, strconv.Itoa(int(p))))
	cancel()
	if err != nil {
		c.Write([]byte{5, 4, 0, 1, 0, 0, 0, 0, 0, 0})
		return
	}
	defer target.Close()
	if _, err = c.Write([]byte{5, 0, 0, 1, 0, 0, 0, 0, 0, 0}); err != nil {
		return
	}
	c.SetDeadline(time.Time{})
	go func() {
		io.Copy(target, c)
		if half, ok := target.(interface{ CloseWrite() error }); ok {
			half.CloseWrite()
		} else {
			target.Close()
		}
	}()
	io.Copy(c, target)
}

func run(args []string) error {
	if len(args) != 4 {
		return errors.New("expected VPN Gate hostname, service port, Tor port and loopback port")
	}
	p, e := port(args[1])
	if e != nil {
		return e
	}
	tor, e := port(args[2])
	if e != nil {
		return e
	}
	listen, e := port(args[3])
	if e != nil || listen < 1024 || listen == tor {
		return errors.New("bad local port")
	}
	ctx, cancel := context.WithTimeout(context.Background(), 42*time.Second)
	defer cancel()
	s, n, e := connect(ctx, args[0], p, tor, nil)
	if e != nil {
		return e
	}
	defer s.Close()
	l, e := net.Listen("tcp4", net.JoinHostPort("127.0.0.1", args[3]))
	if e != nil {
		return e
	}
	defer l.Close()
	go func() { s.Wait(context.Background()); l.Close() }()
	slots := make(chan struct{}, 256)
	for {
		c, e := l.Accept()
		if e != nil {
			return e
		}
		select {
		case slots <- struct{}{}:
			go func() { defer func() { <-slots }(); serve(c, n) }()
		default:
			c.Close()
		}
	}
}
func main() {
	if err := run(os.Args[1:]); err != nil {
		fmt.Fprintln(os.Stderr, err)
		os.Exit(1)
	}
}
