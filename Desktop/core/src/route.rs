use crate::{Mode, Profile};
use serde_json::{json, Value};
use std::io;
use std::path::Path;

pub fn configuration(cfg: &Profile, tor_port: u16, engines: &Path) -> io::Result<Value> {
    cfg.validate()?;
    let mut outbounds = vec![json!({
        "type":"socks","tag":"tor","server":"127.0.0.1","inet4_bind_address":"127.0.0.1","server_port":tor_port,"version":"5"
    })];
    let last = if let Some((host, port)) = cfg.relay()? {
        outbounds.push(json!({
            "type":"socks","tag":"relay","server":host,"server_port":port,"version":"5","detour":"tor"
        }));
        "relay"
    } else {
        "tor"
    };
    let mut inbounds = vec![json!({
        "type":"mixed","tag":"local","listen":"127.0.0.1","listen_port":cfg.port
    })];
    let mut rules = vec![];
    let tun = cfg.mode == Mode::Tunnel;
    if tun {
        inbounds.push(json!({
            "type":"tun","tag":"tunnel","interface_name":"DeltaTorX",
            "address":["172.28.97.1/30","fd8a:9f05:79e::1/126"],
            "auto_route":true,"strict_route":true,"stack":"system","mtu":1400,"dns_mode":"hijack","dns_address":["172.28.97.2","fd8a:9f05:79e::2"]
        }));
        let paths = ["tor/tor", "tor/pluggable_transports/lyrebird"].map(|file| {
            let path = engines.join(format!("{file}{}", std::env::consts::EXE_SUFFIX));
            let full=path.to_string_lossy()
                .trim_start_matches(r"\\?\")
                .replace('/', std::path::MAIN_SEPARATOR_STR);
            let escaped = full.chars().flat_map(|c| if r"\.+*?()|[]{}^$".contains(c) {vec!['\\',c]} else {vec![c]}).collect::<String>();
            format!("(?i)^{escaped}$")
        });
        // Only the two bundled transport programs may leave via the physical interface.
        outbounds.push(json!({"type":"direct","tag":"uplink","domain_resolver":"bootstrap"}));
        rules.push(
            json!({"inbound":"tunnel","process_path_regex":paths,"action":"route","outbound":"uplink"}),
        );
        rules.push(json!({"inbound":"tunnel","port":53,"action":"hijack-dns"}));
    }
    // Tor carries TCP. Never fall back to a direct connection for unsupported UDP.
    rules.push(json!({"network":"udp","action":"reject"}));
    let mut data = json!({
        "log":{"level":"warn"},
        "inbounds":inbounds,"outbounds":outbounds,
        "route":{"auto_detect_interface":tun,"rules":rules,"final":last}
    });
    if tun {
        // A/AAAA answers are synthetic. Restore the original hostname on the
        // TCP flow and let the final SOCKS peer resolve it. Only the explicit
        // direct outbound resolves names using the physical interface.
        data["dns"] = json!({"servers":[{
            "type":"fakeip","tag":"mapped","inet4_range":"198.18.0.0/15","inet6_range":"2001:2::/48"
        },{
            "type":"https","tag":"bootstrap","server":"1.1.1.1","path":"/dns-query",
            "tls":{"enabled":true,"server_name":"cloudflare-dns.com"}
        },{
            "type":"https","tag":"remote","server":"1.1.1.1","path":"/dns-query",
            "tls":{"enabled":true,"server_name":"cloudflare-dns.com"},"detour":last
        }],"rules":[{"query_type":["A","AAAA"],"action":"route","server":"mapped","rewrite_ttl":1}],
              "final":"remote","cache_capacity":1024,"timeout":"6s"});
    }
    Ok(data)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn manual_and_system_listen_only_on_loopback() {
        for mode in [Mode::System, Mode::Socks] {
            let cfg = Profile {
                mode,
                ..Default::default()
            };
            let v = configuration(&cfg, 9001, Path::new(".")).unwrap();
            assert_eq!(v["inbounds"].as_array().unwrap().len(), 1);
            assert_eq!(v["inbounds"][0]["listen"], "127.0.0.1");
            assert_eq!(v["route"]["final"], "tor");
            assert_eq!(v["outbounds"][0]["server_port"], 9001);
            assert!(v["dns"].is_null());
        }
    }
    #[test]
    fn tunnel_and_dns_use_the_extra_hop() {
        let cfg = Profile {
            mode: Mode::Tunnel,
            chain: "example.org:8080".into(),
            ..Default::default()
        };
        let v = configuration(&cfg, 9090, Path::new("/engine")).unwrap();
        assert_eq!(v["route"]["final"], "relay");
        assert_eq!(v["outbounds"][1]["detour"], "tor");
        assert_eq!(v["dns"]["servers"][2]["detour"], "relay");
        assert_eq!(v["inbounds"][1]["strict_route"], true);
        assert_eq!(v["route"]["rules"][0]["inbound"], "tunnel");
        assert_eq!(v["route"]["rules"][2]["action"], "reject");
    }
}
