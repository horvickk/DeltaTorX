use crate::{Mode, Profile};
use serde_json::{json, Value};
use std::io;
use std::path::Path;

use crate::{invalid, Split};

pub const PRESETS:&[(&str,&str,&str)]=&[
                            ("Russia","ru","geosite:category-ru geosite:category-gov-ru geosite:yandex geosite:vk geosite:mailru domain:su domain:xn--p1ai domain:xn--80adxhks domain:xn--p1acf domain:xn--d1acj3b domain:xn--80asehdb domain:xn--80aswg domain:xn--c1avg domain:xn--j1aef domain:moscow domain:tatar domain:yandex"),
                            ("Belarus","by","domain:xn--90ais"),("Kazakhstan","kz","domain:xn--80ao21a"),
                            ("Uzbekistan","uz",""),("Ukraine","ua","domain:xn--j1amh"),
                            ("Iran","ir","geosite:category-ir domain:xn--mgba3a4f16a"),
                            ("China","cn","geosite:cn geosite:geolocation-cn domain:xn--fiqs8s"),("Turkey","tr",""),("Turkmenistan","tm","")
                        ];

pub fn processes(cfg: &Profile) -> io::Result<Vec<String>> {
    let mut names = vec![];
    for name in cfg
        .processes
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
    {
        if name.len() > 200
            || (cfg!(windows) && !name.to_ascii_lowercase().ends_with(".exe"))
            || matches!(name, "." | "..")
            || name
                .chars()
                .any(|c| c.is_control() || r"\/:*?<>|".contains(c))
            || names.len() >= 256
        {
            return Err(invalid(if cfg!(windows) {
                "Use one file name per line, such as firefox.exe."
            } else {
                "Use one executable name per line, such as firefox."
            }));
        }
        let escaped = name
            .chars()
            .flat_map(|c| {
                if r".+()[]{}^$".contains(c) {
                    vec!['\\', c]
                } else {
                    vec![c]
                }
            })
            .collect::<String>();
        names.push(if cfg!(windows) {
            format!(r"(?i)(^|[\\/]){escaped}$")
        } else {
            format!(r"(^|/){escaped}$")
        });
    }
    Ok(names)
}

pub fn rules(cfg: &Profile, last: &str) -> io::Result<Vec<Value>> {
    let mut result = Vec::new();
    if cfg.routes.len() > 65536 {
        return Err(invalid("Route rules exceed 64 KB."));
    }
    for (i, line) in cfg.routes.lines().enumerate() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let bad = || {
            invalid(format!(
                "Invalid route on line {}. Use e.g. block domain:ads.example",
                i + 1
            ))
        };
        let (action, rule) = line.split_once(' ').ok_or_else(bad)?;
        let (typ, v) = rule.trim().split_once(':').ok_or_else(bad)?;
        if v.trim() != v
            || v.is_empty()
            || v.len() > 512
            || result.len() >= 512
            || v.chars().any(char::is_control)
        {
            return Err(bad());
        }
        let mut r = match action {
            "proxy" => json!({"action":"route","outbound":last,"network":"tcp"}),
            "block" => json!({"action":"reject"}),
            "bypass" => json!({"action":"route","outbound":"uplink"}),
            _ => return Err(bad()),
        };
        match typ {
            "domain" | "full"
                if v.trim_start_matches('.').split('.').all(|s| {
                    !s.is_empty() && s.chars().all(|c| c.is_alphanumeric() || c == '-')
                }) =>
            {
                let field = if typ == "domain" {
                    "domain_suffix"
                } else {
                    "domain"
                };
                r[field] = v.trim_start_matches('.').into()
            }
            "geoip" | "geosite"
                if v.len() <= 100
                    && v.bytes()
                        .all(|b| b.is_ascii_alphanumeric() || b"-_@!".contains(&b)) =>
            {
                r["rule_set"] = format!("{typ}-{}", v.to_ascii_lowercase()).into();
            }
            "keyword" => r["domain_keyword"] = v.into(),
            "regexp" => r["domain_regex"] = v.into(),
            "ip" | "cidr" => {
                let (host, mask) = v
                    .split_once('/')
                    .map(|(a, b)| (a, Some(b)))
                    .unwrap_or((v, None));
                let addr = host.parse::<std::net::IpAddr>().map_err(|_| bad())?;
                let max = if addr.is_ipv4() { 32 } else { 128 };
                if let Some(mask) = mask {
                    if !mask.parse::<u8>().is_ok_and(|n| n <= max) {
                        return Err(bad());
                    }
                }
                r["ip_cidr"] = v.into()
            }
            "port" => {
                let n = v.parse::<u16>().map_err(|_| bad())?;
                if n == 0 {
                    return Err(bad());
                }
                r["port"] = n.into()
            }
            "protocol" if matches!(v, "tls" | "http" | "bittorrent" | "quic") => {
                r["protocol"] = v.into()
            }
            _ => return Err(bad()),
        }
        result.push(r);
    }
    Ok(result)
}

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
    let custom = crate::route::rules(cfg, last)?;
    let tun = cfg.mode == Mode::Tunnel;
    let direct = tun || custom.iter().any(|r| r["outbound"] == "uplink");
    if direct {
        outbounds.push(json!({"type":"direct","tag":"uplink","domain_resolver":"bootstrap"}));
    }
    if tun {
        let mut tunnel = json!({
            "type":"tun","tag":"tunnel","interface_name":"DeltaTorX",
            "address":["172.28.97.1/30","fd8a:9f05:79e::1/126"],
            "auto_route":true,"strict_route":true,"stack":"system","mtu":1400,"dns_mode":"hijack","dns_address":["172.28.97.2","fd8a:9f05:79e::2"]
        });
        if cfg!(target_os = "linux") {
            tunnel["stack"] = "gvisor".into();
            tunnel["iproute2_table_index"] = 0x44_54_58.into();
            tunnel["iproute2_rule_index"] = 8900.into();
        }
        inbounds.push(tunnel);
        let paths = [
            "tor/tor",
            "tor/pluggable_transports/lyrebird",
            "dnstt-client",
        ]
        .map(|file| {
            let path = engines.join(format!("{file}{}", std::env::consts::EXE_SUFFIX));
            let full = path
                .to_string_lossy()
                .trim_start_matches(r"\\?\")
                .replace('/', std::path::MAIN_SEPARATOR_STR);
            let escaped = full
                .chars()
                .flat_map(|c| {
                    if r"\.+*?()|[]{}^$".contains(c) {
                        vec!['\\', c]
                    } else {
                        vec![c]
                    }
                })
                .collect::<String>();
            if cfg!(windows) {
                format!("(?i)^{escaped}$")
            } else {
                format!("^{escaped}$")
            }
        });
        // Only the bundled transport programs may leave via the physical interface.
        rules.push(
            json!({"inbound":"tunnel","process_path_regex":paths,"action":"route","outbound":"uplink"}),
        );
        rules.insert(
            0,
            json!({"inbound":"tunnel","port":53,"action":"hijack-dns"}),
        );
        // The health probe must measure Tor even in an include-only profile.
        rules.push(json!({"inbound":"tunnel","domain":"check.torproject.org","process_name":format!("curl{}",std::env::consts::EXE_SUFFIX),"network":"tcp","action":"route","outbound":last}));
        if cfg.split != Split::Off {
            let mut scope = json!({"process_path_regex":processes(cfg)?});
            if cfg.split == Split::Only {
                scope["invert"] = true.into()
            }
            rules.push(json!({"type":"logical","mode":"and","rules":[{"inbound":"tunnel"},scope],"action":"route","outbound":"uplink"}));
        }
    }
    if custom.iter().any(|r| r.get("protocol").is_some()) {
        rules.push(json!({"action":"sniff","timeout":"250ms"}));
    }
    let names = custom
        .iter()
        .filter_map(|r| r["rule_set"].as_str())
        .collect::<std::collections::BTreeSet<_>>();
    let mut sets = vec![];
    for name in names {
        let path = engines.join("rules").join(format!("{name}.srs"));
        if !path.is_file() {
            return Err(invalid(format!("Missing rule set {name}.")));
        }
        sets.push(json!({"type":"local","tag":name,"format":"binary","path":path}));
    }
    rules.extend(custom);
    // Tor carries TCP. Never fall back to a direct connection for unsupported UDP.
    rules.push(json!({"network":"udp","action":"reject"}));
    let mut data = json!({
        "log":{"level":"warn"},
        "inbounds":inbounds,"outbounds":outbounds,
        "route":{"auto_detect_interface":tun,"rule_set":sets,"rules":rules,"final":last}
    });
    if direct {
        // A/AAAA answers are synthetic. Restore the original hostname on the
        // TCP flow and let the final SOCKS peer resolve it. Only the explicit
        // direct outbound resolves names using the physical interface.
        let mapped_v4 = if tun && cfg!(target_os = "linux") {
            "198.19.0.0/16"
        } else {
            "198.18.0.0/15"
        };
        data["dns"] = json!({"servers":[{
            "type":"fakeip","tag":"mapped","inet4_range":mapped_v4,"inet6_range":"2001:2::/48"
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

/// Keep the hosted smoke test separate from the machine's normal routes.
pub fn isolated_tun(config: &mut Value) {
    let tun = &mut config["inbounds"][1];
    tun["route_address"] = json!(["198.18.0.0/15"]);
    tun["strict_route"] = false.into();
    tun["dns_mode"] = "disabled".into();
    tun.as_object_mut().unwrap().remove("dns_address");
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
    #[cfg(target_os = "linux")]
    fn linux_tunnel_keeps_clear_of_default_vpn_routes() {
        let cfg = Profile {
            mode: Mode::Tunnel,
            ..Default::default()
        };
        let v = configuration(&cfg, 9191, Path::new("/engine")).unwrap();
        let tun = &v["inbounds"][1];
        assert_eq!(tun["stack"], "gvisor");
        assert_eq!(tun["iproute2_table_index"], 0x44_54_58);
        assert_eq!(tun["iproute2_rule_index"], 8900);
        assert_eq!(v["dns"]["servers"][0]["inet4_range"], "198.19.0.0/16");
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
        assert_eq!(v["route"]["rules"][0]["action"], "hijack-dns");
        assert_eq!(v["route"]["rules"][3]["action"], "reject");
        assert_eq!(v["outbounds"][0]["inet4_bind_address"], "127.0.0.1");
    }
    #[test]
    fn split_mode_keeps_dns_and_router_ahead_of_user_rules() {
        let mut cfg = Profile {
            mode: Mode::Tunnel,
            split: Split::Only,
            processes: "Example (x64).exe".into(),
            routes: "block domain:ad.example\nbypass ip:192.168.0.0/16\nproxy port:90".into(),
            ..Default::default()
        };
        let v = configuration(&cfg, 9001, Path::new("C:/Test (1)")).unwrap();
        assert_eq!(v["route"]["rules"][3]["rules"][1]["invert"], true);
        assert_eq!(v["route"]["rules"][4]["domain_suffix"], "ad.example");
        for bad in [
            "bypass ip:8.8.8.0/66",
            "proxy port:0",
            "bypass domain:",
            "route action:direct",
        ] {
            cfg.routes = bad.into();
            assert!(cfg.validate().is_err());
        }
    }
}

#[cfg(all(test, target_os = "linux"))]
#[test]
fn linux_executables_use_exact_case_and_path_boundaries() {
    let mut p = Profile {
        mode: Mode::Tunnel,
        split: Split::Only,
        processes: "firefox\nMy.App+".into(),
        ..Default::default()
    };
    assert_eq!(
        processes(&p).unwrap(),
        [r"(^|/)firefox$", r"(^|/)My\.App\+$"]
    );
    let cfg = configuration(&p, 9191, Path::new("/opt/Apps (test)")).unwrap();
    assert_eq!(cfg["route"]["rules"][2]["process_name"], "curl");
    assert_eq!(
        cfg["route"]["rules"][1]["process_path_regex"][0],
        r"^/opt/Apps \(test\)/tor/tor$"
    );
    for invalid in ["/usr/bin/firefox", "fire*", ".."] {
        p.processes = invalid.into();
        assert!(p.validate().is_err());
    }
}
