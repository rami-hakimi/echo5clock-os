//! Announces a made-up device on one network until its input ends. For `tools/discovery_test.py`.
//!
//! It opens no service, and uses a kind of its own, so that Home Assistant does not take it for a clock.

use std::io::Read;

use e5_net::{Announcer, Service};

fn main() -> Result<(), String> {
    const USE: &str = "use: announce ADDRESS/PREFIX, for example 192.0.2.5/24";
    let given = std::env::args().nth(1).ok_or(USE)?;
    let (address, prefix) = given.split_once('/').ok_or(USE)?;
    let service = Service {
        kind: "_e5test._tcp".into(),
        name: "e5-discovery-test".into(),
        address: address.parse().map_err(|_| USE)?,
        prefix: prefix.parse().ok().filter(|p| *p <= 32).ok_or(USE)?,
        port: 6053,
        facts: vec![("mac".into(), "020000000001".into())],
    };
    let announcer = Announcer::start(service).map_err(|e| e.to_string())?;
    println!("announcing");
    // Ends with whoever started it.
    let _ = std::io::stdin().read_to_end(&mut Vec::new());
    if announcer.is_running() { Ok(()) } else { Err("stopped by itself".into()) }
}
