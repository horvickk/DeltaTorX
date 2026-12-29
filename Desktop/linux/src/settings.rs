use deltatorx_core::{downloads, Mode, Phase, Profile, Split, Transport, DEFAULT_TORRC, PRESETS};
use deltatorx_linux::{profile, state_dir, Client};
use std::{
    fs,
    io::{self, Write},
};

fn line(prompt: &str) -> io::Result<String> {
    print!("{prompt} > ");
    io::stdout().flush()?;
    let mut buffer = String::new();
    if io::stdin().read_line(&mut buffer)? == 0 {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(buffer.trim().to_owned())
}
pub fn choose(max: usize) -> io::Result<usize> {
    loop {
        if let Ok(n) = line("Выбор")?.parse::<usize>() {
            if n <= max {
                return Ok(n);
            }
        }
        println!("Введите число от 0 до {max}.");
    }
}
fn select<T>(entries: &[T], label: impl Fn(&T) -> String) -> io::Result<Option<&T>> {
    for (i, v) in entries.iter().enumerate() {
        println!("{}  {}", i + 1, label(v));
    }
    println!("0  Назад");
    Ok(choose(entries.len())?.checked_sub(1).map(|i| &entries[i]))
}
fn lines(title: &str) -> io::Result<String> {
    println!("{title}. По одной строке, пустая строка завершает ввод.");
    let mut out = Vec::new();
    loop {
        let s = line("")?;
        if s.is_empty() {
            break;
        }
        out.push(s)
    }
    Ok(out.join("\n"))
}
fn yes(value: bool) -> &'static str {
    if value {
        "вкл"
    } else {
        "выкл"
    }
}
fn racers(cfg: &mut Profile) -> io::Result<()> {
    while let Some(t) = select(&Transport::RACERS, |t| {
        format!("{} · {}", t.label(), yes(cfg.racers.contains(t)))
    })? {
        if !cfg.racers.contains(t) {
            cfg.racers.push(*t)
        } else if cfg.racers.len() > 1 {
            cfg.racers.retain(|v| v != t)
        } else {
            println!("Нужен хотя бы один транспорт.")
        }
    }
    Ok(())
}
fn chain(cfg: &mut Profile, client: &Client) -> io::Result<()> {
    println!(
        "1  Только Tor\n2  SOCKS5\n3  Каталог VPN Gate SSTP\n4  Ввести узел VPN Gate\n0  Назад"
    );
    match choose(4)? {
        1 => {
            cfg.chain.clear();
            cfg.gate.clear();
        }
        2 => {
            cfg.chain = line("Адрес SOCKS5 (host:port)")?;
            cfg.gate.clear();
        }
        3 => {
            let root = state_dir()?;
            let reply = client.current()?.unwrap_or_default();
            let path = root.join(downloads::FILE);
            let mut list = fs::read_to_string(&path)
                .map(|s| downloads::unpack(&s).0)
                .unwrap_or_default();
            if list.is_empty() || downloads::due(&path) {
                let proxy = match reply.state.phase {
                    Phase::Online => Some(reply.port),
                    Phase::Idle | Phase::Error => None,
                    _ => {
                        println!("Обновление каталога недоступно во время смены подключения.");
                        return Ok(());
                    }
                };
                match downloads::refresh(&root, proxy) {
                    Ok((new, _)) => list = new,
                    Err(e) => println!("{e}"),
                }
            }
            if let Some(server) = select(&list, |s| format!("{}  {}", s.country, s.endpoint))? {
                cfg.gate.clone_from(&server.endpoint);
                cfg.chain.clear();
            }
        }
        4 => {
            cfg.gate = line("Сервер (имя.opengw.net:443)")?;
            cfg.chain.clear();
        }
        _ => {}
    }
    Ok(())
}
fn routes(cfg: &mut Profile) -> io::Result<()> {
    println!("{}\n1  Заменить правила\n2  Добавить исключения для страны\n3  Блокировать рекламу\n4  Блокировать QUIC\n5  Очистить\n0  Назад",cfg.routes);
    let mut add = |rule: &str| {
        if !cfg.routes.lines().any(|r| r.trim() == rule) {
            if !cfg.routes.is_empty() {
                cfg.routes.push('\n')
            }
            cfg.routes.push_str(rule)
        }
    };
    match choose(5)? {
        1 => cfg.routes = lines("Правила, например block domain:ads.example")?,
        2 => {
            if let Some((_, code, rules)) = select(PRESETS, |p| p.0.into())? {
                for r in format!("domain:{code} geoip:{code} {rules}").split_whitespace() {
                    add(&format!("bypass {r}"))
                }
            }
        }
        3 => add("block geosite:category-ads-all"),
        4 => add("block protocol:quic"),
        5 => cfg.routes.clear(),
        _ => {}
    }
    Ok(())
}

pub fn edit(client: &Client) -> io::Result<()> {
    let root = state_dir()?;
    let original = profile(&root)?;
    let mut p = original.clone();
    loop {
        println!("\nНастройки · изменения вступят в силу при следующем подключении, страна выхода — сразу.");
        let labels = [
            format!("Режим · {:?}", p.mode),
            format!("Транспорт · {}", p.transport.label()),
            format!("Порт · {}", p.port),
            format!(
                "Страны выхода · {}",
                if p.exit.is_empty() { "Auto" } else { &p.exit }
            ),
            format!("Экономия ресурсов · {}", yes(p.economy)),
            format!("Восстановление · {}", yes(p.recovery)),
            format!("Запоминать мосты · {}", yes(p.memory)),
            format!("Автовыбор · {} транспортов", p.racers.len()),
            format!("Свои мосты · {}", p.custom_bridge.lines().count()),
            format!("Дополнительный узел · {}{}", p.gate, p.chain),
            format!("Правила маршрутизации · {}", p.routes.lines().count()),
            format!("Приложения · {:?}", p.split),
            format!("Kill Switch для Full tunnel · {}", yes(p.kill_switch)),
            "Конфигурация Tor".into(),
            format!("Журнал · {}", yes(p.logging)),
            format!("Автообновление мостов · {}", yes(p.bridge_updates)),
            format!("Проверка обновлений GUI · {}", yes(p.updates)),
            format!("Запуск при входе · {}", yes(p.startup)),
            format!("Запуск в трее · {}", yes(p.tray)),
            "Отменить изменения".into(),
        ];
        for (i, label) in labels.iter().enumerate() {
            println!("{:2}  {label}", i + 1);
        }
        println!(" 0  Сохранить и вернуться");
        match choose(labels.len())? {
            0 => {
                if let Err(e) = p.validate() {
                    println!("{e}");
                    continue;
                }
                if p != original {
                    client.ensure()?;
                    client.save(&original, &p)?;
                }
                return Ok(());
            }
            1 => {
                if let Some(mode) = select(&[Mode::Socks, Mode::System, Mode::Tunnel], |m| {
                    match m {
                        Mode::Socks => "Локальный SOCKS5 + HTTP",
                        Mode::System => "Системный прокси",
                        Mode::Tunnel => "Full tunnel (polkit)",
                    }
                    .into()
                })? {
                    p.mode = *mode
                }
            }
            2 => {
                if let Some(t) = select(
                    &[
                        Transport::Auto,
                        Transport::Direct,
                        Transport::Obfs4,
                        Transport::Snowflake,
                        Transport::WebTunnel,
                        Transport::Vanilla,
                        Transport::Meek,
                        Transport::Dnstt,
                        Transport::Combined,
                        Transport::Fresh,
                        Transport::Custom,
                    ],
                    |t| t.label().into(),
                )? {
                    p.transport = *t
                }
            }
            3 => match line("Порт 1024–65535")?.parse::<u16>() {
                Ok(n) if n >= 1024 => p.port = n,
                _ => println!("Недопустимый порт"),
            },
            4 => {
                let countries = [
                    "Auto",
                    "DE",
                    "NL",
                    "FI",
                    "FR",
                    "SE",
                    "CH",
                    "US",
                    "GB",
                    "JP",
                    "PL",
                    "Другие страны",
                ];
                if let Some(code) = select(&countries, |s| s.to_string())? {
                    p.exit = match *code {
                        "Auto" => String::new(),
                        "Другие страны" => {
                            line("Коды через запятую")?.to_ascii_uppercase()
                        }
                        c => c.into(),
                    }
                }
            }
            5 => p.economy = !p.economy,
            6 => p.recovery = !p.recovery,
            7 => p.memory = !p.memory,
            8 => racers(&mut p)?,
            9 => {
                p.custom_bridge = lines("Мосты")?;
                if !p.custom_bridge.is_empty() {
                    p.transport = Transport::Custom;
                }
            }
            10 => chain(&mut p, client)?,
            11 => routes(&mut p)?,
            12 => {
                if let Some(mode) = select(&[Split::Off, Split::Bypass, Split::Only], |v| {
                    match v {
                        Split::Off => "Выключить",
                        Split::Only => "Только выбранные через Tor",
                        Split::Bypass => "Выбранные в обход Tor",
                    }
                    .into()
                })? {
                    p.split = *mode;
                    if *mode != Split::Off {
                        p.processes = lines("Имена исполняемых файлов, например firefox")?
                    }
                }
            }
            13 => p.kill_switch = !p.kill_switch,
            14 => {
                println!(
                    "{}\n1  Заменить\n2  Восстановить стандартные\n0  Назад",
                    p.template
                );
                match choose(2)? {
                    1 => p.template = lines("Параметры torrc")?,
                    2 => p.template = DEFAULT_TORRC.into(),
                    _ => {}
                }
            }
            15 => p.logging = !p.logging,
            16 => p.bridge_updates = !p.bridge_updates,
            17 => p.updates = !p.updates,
            18 => p.startup = !p.startup,
            19 => p.tray = !p.tray,
            _ => return Ok(()),
        }
    }
}
