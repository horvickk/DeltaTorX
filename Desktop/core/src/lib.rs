//! Network and session logic shared by desktop front ends.
mod control;
mod loopback;
mod tunnel;
mod profile;
mod route;
mod session;
mod socks;

pub use profile::{Mode, Profile, Transport};
pub use session::{run, self_test, Command, Host, Phase, Snapshot};
pub use socks::ping;

use std::io;

fn invalid(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidInput, why.into())
}
