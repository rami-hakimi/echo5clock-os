//! Desktop simulator for Echo5Clock OS.
//!
//! It runs the same clock code the device would, on simulated hardware. It cannot reach a real Echo.

mod canvas;
mod command;
mod home;
mod picture;
mod sim;
mod updates;
#[cfg(feature = "window")]
mod window;

use std::process::ExitCode;

const USAGE: &str = "\
Echo5Clock simulator

  e5-sim [--zone TZ] [--state FILE] [--cold] [NETWORK]
                                               open the window
  e5-sim --script FILE                         run commands from a file, with no window
  e5-sim --headless [the same options]         run without a window; commands from the terminal
  e5-sim --updates                             show the simulated update and rollback cases

  --zone TZ     POSIX time zone rule, for example CET-1CEST,M3.5.0,M10.5.0/3 (default UTC0)
  --state FILE  keep alarms and settings in FILE between runs
  --cold        start with the time unknown, as after a power cut

NETWORK, all on this computer only:
  --home-assistant [ADDRESS]  accept Home Assistant (default 127.0.0.1:6053)
  --setup-page [ADDRESS]      serve the Wi-Fi setup page while setup is open (default 127.0.0.1:8053)
  --microphone FILE.wav       sound for the simulated microphone (16 kHz, one channel, 16 bits)
  --announce                  let Home Assistant on this computer find the clock (Linux only)
  --wake-word MODEL.json      a microWakeWord model; off until switched on with the command
                              wake on, or on the setup page. Recommended: Okay Nabu
With --state FILE, passwords and keys are kept in FILE with .secrets added.

Commands can be typed in the terminal while the window is open. Type help for a list.
";

fn main() -> ExitCode {
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(message) => {
            eprintln!("error: {message}");
            ExitCode::FAILURE
        }
    }
}

fn run() -> Result<(), String> {
    let (mut zone, mut state, mut script, mut cold) = (None, None, None, false);
    let (mut home, mut headless) = (home::Options { online: true, ..Default::default() }, false);
    let mut args = std::env::args().skip(1).peekable();
    while let Some(arg) = args.next() {
        if let "--home-assistant" | "--setup-page" = arg.as_str() {
            let (place, port) = if arg == "--setup-page" { (&mut home.page, 8053) } else { (&mut home.link, 6053) };
            let address = args.next_if(|a| !a.starts_with("--")).unwrap_or(format!("127.0.0.1:{port}"));
            *place = Some(address.parse().map_err(|_| format!("{address}: use an address such as 127.0.0.1:{port}"))?);
            continue;
        }
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--zone" => zone = Some(value()?),
            "--state" => state = Some(std::path::PathBuf::from(value()?)),
            "--script" => script = Some(value()?),
            "--announce" => home.announce = true,
            "--wake-word" => home.wake_model = Some(value()?.into()),
            "--cold" => cold = true,
            "--headless" => headless = true,
            "--microphone" => {
                let path = value()?;
                let data = std::fs::read(&path).map_err(|e| format!("{path}: {e}"))?;
                home.microphone = e5_audio::wav::read(&data).map_err(|e| format!("{path}: {e}"))?;
            }
            "--updates" => return updates::demonstrate(),
            "--help" | "-h" => {
                print!("{USAGE}");
                return Ok(());
            }
            _ => return Err(format!("unknown option {arg}\n\n{USAGE}")),
        }
    }
    if let Some(path) = script {
        let text = std::fs::read_to_string(&path).map_err(|e| format!("{path}: {e}"))?;
        // A fixed start time makes every run the same.
        home.online = false;
        return command::run_script(&mut sim::Sim::new(1_767_605_940_000, zone, None, cold, home)?, &text);
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?;
    home.secrets = state.as_ref().map(|p| {
        let mut name = p.clone().into_os_string();
        name.push(".secrets");
        name.into()
    });
    let sim = sim::Sim::new(now.as_millis() as i64, zone, state, cold, home)?;
    if headless { command::run_typed(sim) } else { open(sim) }
}

#[cfg(feature = "window")]
fn open(sim: sim::Sim) -> Result<(), String> {
    window::run(sim)
}

#[cfg(not(feature = "window"))]
fn open(_: sim::Sim) -> Result<(), String> {
    Err("built without a window; use --headless, --script or --updates".into())
}
