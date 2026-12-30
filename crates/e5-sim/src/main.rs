//! Desktop simulator for Echo5Clock OS.
//!
//! It runs the same clock code the device would, on simulated hardware. It cannot reach a real Echo.

mod canvas;
mod command;
mod picture;
mod sim;
mod updates;
#[cfg(feature = "window")]
mod window;

use std::process::ExitCode;

const USAGE: &str = "\
Echo5Clock simulator

  e5-sim [--zone TZ] [--state FILE] [--cold]   open the window
  e5-sim --script FILE                         run commands from a file, with no window
  e5-sim --updates                             show the simulated update and rollback cases

  --zone TZ     POSIX time zone rule, for example CET-1CEST,M3.5.0,M10.5.0/3 (default UTC0)
  --state FILE  keep alarms and settings in FILE between runs
  --cold        start with the time unknown, as after a power cut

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
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        let mut value = || args.next().ok_or(format!("{arg} needs a value"));
        match arg.as_str() {
            "--zone" => zone = Some(value()?),
            "--state" => state = Some(std::path::PathBuf::from(value()?)),
            "--script" => script = Some(value()?),
            "--cold" => cold = true,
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
        return command::run_script(&mut sim::Sim::new(1_767_605_940_000, zone, None, cold)?, &text);
    }
    let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_err(|e| e.to_string())?;
    open(sim::Sim::new(now.as_millis() as i64, zone, state, cold)?)
}

#[cfg(feature = "window")]
fn open(sim: sim::Sim) -> Result<(), String> {
    window::run(sim)
}

#[cfg(not(feature = "window"))]
fn open(_: sim::Sim) -> Result<(), String> {
    Err("built without a window; use --script or --updates".into())
}
