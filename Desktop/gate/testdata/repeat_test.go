// This test is built inside the adapted PPP package by prepare.py.
package ppp

import "testing"

type sentFrames struct{ count int }

func (f *sentFrames) SendPPP([]byte) error {
	f.count++
	return nil
}

func TestSoftEtherRepeatedChallenge(t *testing.T) {
	frames := new(sentFrames)
	s := New("vpn", "vpn", frames, nil)
	s.phase = phaseAuth
	body := make([]byte, 17)
	body[0] = 16
	send := func(id byte) {
		p := cpPacket{Code: chapChallenge, ID: id, Body: body}
		s.Receive(encodeFrame(ProtocolCHAP, p.marshal()))
	}
	send(0)
	send(0)
	if frames.count != 1 {
		t.Fatal("duplicate response on the ordered SSTP connection")
	}
	// The first challenge may be retransmitted even after Success, before
	// the peer has received the client's first IPCP Configure-Request.
	s.phase = phaseIPCP
	send(0)
	if frames.count != 1 || s.phase != phaseIPCP {
		t.Fatal("delayed challenge interrupted IPCP")
	}
	body[1]++
	send(0)
	send(1)
	if frames.count != 3 {
		t.Fatal("a fresh challenge was ignored")
	}
}
