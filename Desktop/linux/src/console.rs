use crate::settings::{choose, edit};
use deltatorx_core::Phase;
use deltatorx_linux::{profile, state_dir, Client, Reply, Request, VERSION};
use std::{
    io::{self, IsTerminal},
    sync::{
        atomic::{AtomicBool, Ordering},
        Arc,
    },
    thread,
    time::{Duration, Instant},
};

fn status(s: &Reply) {
    let state = &s.state;
    match state.phase {
        Phase::Online => {
            println!(
                "Подключено · {} · 127.0.0.1:{} · {} с",
                state.transport.map(|t| t.label()).unwrap_or("Tor"),
                s.port,
                state.started.map(|t| t.elapsed().as_secs()).unwrap_or(0)
            );
            let ms = |v: Option<u64>| v.map(|n| format!("{n} мс")).unwrap_or_else(|| "—".into());
            println!(
                "Выход {} {}  ·  TCP {}  ·  HTTPS {}",
                state.ip.map(|ip| ip.to_string()).unwrap_or_default(),
                state.country.as_deref().unwrap_or(""),
                ms(state.ping_ms),
                ms(state.https_ms)
            );
            if !state.hop.is_empty() {
                println!("Дополнительный узел · {}", state.hop)
            }
            println!(
                "↓ {} КиБ/с  ↑ {} КиБ/с  ·  Всего ↓ {} КиБ  ↑ {} КиБ",
                state.down_speed / 1024,
                state.up_speed / 1024,
                state.read / 1024,
                state.written / 1024
            );
        }
        Phase::Idle => println!("Отключено"),
        Phase::Connecting => println!("Подключение…"),
        Phase::Stopping => println!("Отключение…"),
        Phase::Blocked => println!(
            "Kill Switch блокирует трафик. Для снятия блокировки выполните deltatorx-cli --off."
        ),
        Phase::Error => println!("Ошибка подключения"),
    }
    if !state.message.is_empty() {
        println!("{}", state.message)
    }
}

fn connect(client: &Client) -> io::Result<()> {
    let current = client.ensure()?;
    let own = matches!(current.state.phase, Phase::Idle | Phase::Error);
    let cancel = Arc::new(AtomicBool::new(false));
    signal_hook::flag::register(libc::SIGINT, cancel.clone())?;
    let mut result = client.call(Request::Start)?;
    let mut last = String::new();
    while result.state.phase == Phase::Connecting {
        if cancel.load(Ordering::Relaxed) {
            if own {
                disconnect(client)?;
            }
            return Err(io::Error::other("Ожидание отменено."));
        }
        let progress = if result.state.gate_pending {
            "VPN Gate SSTP".into()
        } else if result.state.measuring {
            "HTTPS".into()
        } else {
            result
                .state
                .candidates
                .iter()
                .map(|(k, n)| format!("{} {n}%", k.label()))
                .collect::<Vec<_>>()
                .join(" · ")
        };
        if progress != last && io::stderr().is_terminal() {
            eprintln!("Подключение · {progress}");
            last = progress;
        }
        thread::sleep(Duration::from_millis(250));
        result = client.call(Request::Status)?;
    }
    if result.state.phase != Phase::Online {
        let msg = result.state.message;
        return Err(io::Error::other(if msg.is_empty() {
            "Подключение прервано.".into()
        } else {
            msg
        }));
    }
    status(&result);
    println!("Сеанс работает в фоне. Отключение — deltatorx-cli --off");
    Ok(())
}
fn disconnect(client: &Client) -> io::Result<()> {
    if client.current()?.is_none() && state_dir()?.join("proxy-backup.json").is_file() {
        // After a crash the daemon lock must be acquired before recovery.
        client.ensure()?;
    }
    if client.current()?.is_some() {
        let mut reply = client.call(Request::Stop)?;
        let start = Instant::now();
        while !matches!(reply.state.phase, Phase::Idle | Phase::Error) {
            if start.elapsed() > Duration::from_secs(110) {
                return Err(io::Error::other(
                    "Отключение ещё не завершено. Проверьте --status.",
                ));
            }
            thread::sleep(Duration::from_millis(100));
            let Some(status) = client.current()? else {
                break;
            };
            reply = status;
        }
    }
    println!("Отключено");
    Ok(())
}
fn menu(client: &Client) -> io::Result<()> {
    loop {
        let r = client.current()?.unwrap_or_default();
        let active = !matches!(r.state.phase, Phase::Idle | Phase::Error);
        let cfg = profile(&state_dir()?)?;
        println!(
            "\nDeltaTorX {VERSION} · {:?} · {}",
            cfg.mode,
            cfg.transport.label()
        );
        status(&r);
        let action = if active {
            "отключиться"
        } else {
            "подключиться"
        };
        println!("1  Настройки\n2  Пропустить настройки и {action}\n3  Журнал\n4  Проверить соединение\n5  Цепочки Tor\n0  Выйти без изменений");
        match choose(5)? {
            0 => return Ok(()),
            1 => edit(client)?,
            2 => {
                let now = client.current()?.unwrap_or_default();
                if active == matches!(now.state.phase, Phase::Idle | Phase::Error) {
                    continue;
                }
                return if active {
                    disconnect(client)
                } else {
                    connect(client)
                };
            }
            3 => {
                for line in r.state.log.iter() {
                    println!("{line}")
                }
            }
            4 if r.state.phase == Phase::Online => {
                client.call(Request::Ping)?;
                let start = Instant::now();
                loop {
                    thread::sleep(Duration::from_millis(300));
                    let r = client.call(Request::Status)?;
                    if (!r.state.measuring && !r.state.pinging)
                        || start.elapsed() > Duration::from_secs(35)
                    {
                        break;
                    }
                }
            }
            5 if r.state.phase == Phase::Online => {
                client.call(Request::Inspect)?;
                thread::sleep(Duration::from_millis(500));
                for circuit in client.call(Request::Status)?.state.circuits.iter() {
                    let hops = circuit
                        .hops
                        .iter()
                        .map(|h| format!("{} ({})", h.name, h.country.as_deref().unwrap_or("?")))
                        .collect::<Vec<_>>();
                    println!(
                        "#{}  {}  ·  {} потоков",
                        circuit.number,
                        hops.join(" → "),
                        circuit.streams
                    );
                }
            }
            _ => println!("Сначала подключитесь."),
        }
    }
}

pub fn run() -> io::Result<()> {
    let args: Vec<_> = std::env::args().skip(1).collect();
    if args.len() > 1 {
        return Err(io::Error::other("Укажите один флаг. См. --help."));
    }
    match args.first().map(String::as_str) {
        Some("--version"|"-V")=>println!("DeltaTorX {VERSION}"),
        Some("--help"|"-h")=>println!("deltatorx-cli [--on | --off | --status | --settings | --quit | --version]\nБез флагов — цифровое меню. --on ждёт проверки HTTPS, --off отключает, --quit также закрывает трей и службу."),
        Some("--daemon")=>return deltatorx_linux::serve(),
        Some("--tunnel-worker")=>return deltatorx_linux::worker(),
        arg=>{
            let client=Client::new()?;
            match arg {
                Some("--on")=>connect(&client)?,
                Some("--off")=>disconnect(&client)?,
                Some("--status")=>status(&client.current()?.unwrap_or_default()),
                Some("--settings")=>edit(&client)?,
                Some("--quit")=>if client.current()?.is_some(){client.call(Request::Quit)?;},
                None=>menu(&client)?,
                _=>return Err(io::Error::other("Неизвестный флаг. См. --help.")),
            }
        }
    }
    Ok(())
}
