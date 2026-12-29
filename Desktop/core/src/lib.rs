//! Network and session logic shared by desktop front ends.
pub mod bridges;
mod circuit;
mod control;
pub mod downloads;
pub mod gate;
pub use circuit::{Circuit, Hop};
mod loopback;
pub mod probe;
mod profile;
mod route;
mod session;
mod socks;
mod tunnel;

pub use profile::{Mode, Profile, Split, Transport, DEFAULT_TORRC};
pub use route::{configuration as route_config, PRESETS};
pub use session::{run, self_test, Command, Host, Phase, Snapshot};
pub use socks::ping;

use std::io;

fn invalid(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, why.into())
}
pub use loopback::tun as check_adapter;
pub use route::isolated_tun;
