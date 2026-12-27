package main

import (
	"context"
	"crypto/ecdsa"
	"crypto/elliptic"
	"crypto/rand"
	"crypto/x509"
	"encoding/pem"
	"fmt"
	"io"
	"math/big"
	"net"
	"net/netip"
	"testing"
	"time"

	"github.com/xen0bit/veepin/sstp"
	"golang.org/x/net/proxy"
)

func loop(t *testing.T) *net.TCPListener {
	l, e := net.ListenTCP("tcp4", &net.TCPAddr{IP: net.IPv4(127, 0, 0, 1)})
	if e != nil {
		t.Fatal(e)
	}
	t.Cleanup(func() { l.Close() })
	return l
}
func must(t *testing.T, e error) {
	t.Helper()
	if e != nil {
		t.Fatal(e)
	}
}

// A mock Tor listener refuses any SOCKS request that sends an IP address,
// a different target or a different port. It has no Internet fallback.
func fakeTor(l *net.TCPListener, dest string) {
	for {
		c, e := l.Accept()
		if e != nil {
			return
		}
		go func() {
			defer c.Close()
			c.SetDeadline(time.Now().Add(14 * time.Second))
			var b [260]byte
			read := func(k int) bool { _, e := io.ReadFull(c, b[:k]); return e == nil }
			if !read(3) || string(b[:3]) != "\x05\x01\x00" {
				return
			}
			c.Write([]byte{5, 0})
			if !read(5) || string(b[:4]) != "\x05\x01\x00\x03" {
				return
			}
			n := int(b[4])
			if !read(n+2) || string(b[:n+2]) != "lab.opengw.net\x01\xbb" {
				return
			}
			remote, e := net.DialTimeout("tcp", dest, 2*time.Second)
			if e != nil {
				return
			}
			defer remote.Close()
			c.Write([]byte{5, 0, 0, 1, 0, 0, 0, 0, 0, 0})
			go io.Copy(remote, c)
			io.Copy(c, remote)
		}()
	}
}

// The client and server each use their own memory-only IP stack. A real TCP
// echo traverses SOCKS5, the test TLS server, SSTP and authenticated PPP.
func TestTunnel(t *testing.T) {
	key, e := ecdsa.GenerateKey(elliptic.P256(), rand.Reader)
	must(t, e)
	cert := &x509.Certificate{SerialNumber: big.NewInt(9), DNSNames: []string{"lab.opengw.net"}, NotBefore: time.Now().Add(-time.Hour), NotAfter: time.Now().Add(time.Hour)}
	der, e := x509.CreateCertificate(rand.Reader, cert, cert, &key.PublicKey, key)
	must(t, e)
	keyBytes, e := x509.MarshalECPrivateKey(key)
	must(t, e)
	cp := pem.EncodeToMemory(&pem.Block{Type: "CERTIFICATE", Bytes: der})
	trust := x509.NewCertPool()
	trust.AppendCertsFromPEM(cp)
	dev, serverNet, e := stack(net.ParseIP("10.9.0.1"), nil)
	must(t, e)
	echo, e := serverNet.ListenTCPAddrPort(netip.MustParseAddrPort("10.9.0.1:8888"))
	must(t, e)
	defer echo.Close()
	go func() {
		c, e := echo.Accept()
		if e == nil {
			defer c.Close()
			io.Copy(c, c)
		}
	}()
	reserved := loop(t)
	p := reserved.Addr().(*net.TCPAddr).Port
	dest := reserved.Addr().String()
	reserved.Close()
	server, e := sstp.NewServer(sstp.ServerConfig{ListenIP: "127.0.0.1", ListenPort: p, Device: dev, Cert: cp, Key: pem.EncodeToMemory(&pem.Block{Type: "EC PRIVATE KEY", Bytes: keyBytes}), Users: map[string]string{"vpn": "vpn"}})
	must(t, e)
	defer server.Close()
	go server.ListenAndServe()
	tor := loop(t)
	go fakeTor(tor, dest)
	time.Sleep(250 * time.Millisecond)
	ctx, cancel := context.WithTimeout(context.Background(), 12*time.Second)
	defer cancel()
	port := tor.Addr().(*net.TCPAddr).Port
	if _, _, e := connect(ctx, "lab.opengw.net", 443, port, x509.NewCertPool()); e == nil {
		t.Fatal("untrusted certificate accepted")
	}
	s, n, e := connect(ctx, "lab.opengw.net", 443, port, trust)
	must(t, e)
	defer s.Close()
	l := loop(t)
	go func() {
		if c, e := l.Accept(); e == nil {
			serve(c, n)
		}
	}()
	d, e := proxy.SOCKS5("tcp", l.Addr().String(), nil, proxy.Direct)
	must(t, e)
	c, e := d.(proxy.ContextDialer).DialContext(ctx, "tcp", "10.9.0.1:8888")
	must(t, e)
	defer c.Close()
	c.SetDeadline(time.Now().Add(5 * time.Second))
	_, e = fmt.Fprint(c, "hello")
	must(t, e)
	var b [5]byte
	_, e = io.ReadFull(c, b[:])
	must(t, e)
	if string(b[:]) != "hello" {
		t.Fatal("invalid tunnel payload")
	}
}
func TestRejectInvalidEndpoint(t *testing.T) {
	for _, h := range []string{"localhost", "bad.opengw.net.evil", "127.0.0.1", "a/b.opengw.net", "-a.opengw.net"} {
		if gateHost.MatchString(h) {
			t.Fatal(h)
		}
	}
}
