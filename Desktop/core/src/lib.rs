//! Network and session logic shared by desktop front ends.
mod control;
pub mod probe;
pub mod bridges;
mod loopback;
mod tunnel;
mod profile;
mod route;
mod session;
mod socks;

pub use profile::{Mode, Profile, Transport, Split, DEFAULT_TORRC};
pub use session::{run, self_test, Command, Host, Phase, Snapshot};
pub use socks::ping;
pub use route::configuration as route_config;

use std::io;

fn invalid(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, why.into())
}
pub use route::isolated_tun;
pub use loopback::tun as check_adapter;
