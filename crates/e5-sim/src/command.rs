//! The simulator's small command language, shared by scripts, the terminal and the window's buttons.

use e5_core::settings::read_time;
use e5_core::{Days, Refused};
use e5_display::HourMode;
use e5_hal::mock::MockBoard;
use e5_hal::{Button, MicState};
use e5_time::Civil;

use crate::picture;
use crate::sim::Sim;

pub const HELP: &str = "\
time YYYY-MM-DD HH:MM[:SS]   set the true local time and let the clock learn it
sync                         a time server answers
zone RULE                    POSIX time zone rule
hours 12|24                  clock style
alarm HH:MM [DAYS]           once, daily, weekdays, weekend or mon,thu,...
alarms                       list alarms
on ID / off ID / delete ID   change an alarm
timer LENGTH                 90, 90s, 5m or 1h
message TEXT                 show text
press BUTTON / hold BUTTON   action, up or down
mute on|off|broken           the hardware mute switch
light LUX|broken             room light
bright auto|1-255            display level
powercut [LENGTH]            pull the plug, for a while
board common|other|unknown   fit other hardware and restart
display broken|ok            make display writes fail
advance LENGTH               move time on
show                         print the display
snapshot FILE.png            save the window's picture
expect time HH:MM | unknown | ringing | quiet | dark
quit";

/// What the caller has to do after a command.
#[derive(Debug, PartialEq, Eq)]
pub enum Outcome {
    /// Print this, if anything.
    Text(String),
    /// Stop the simulator.
    Quit,
}

/// Runs a script. Stops at the first command that fails.
pub fn run_script(sim: &mut Sim, text: &str) -> Result<(), String> {
    for (number, line) in text.lines().enumerate() {
        let line = line.split_once('#').map_or(line, |(before, _)| before).trim();
        if line.is_empty() {
            continue;
        }
        println!("> {line}");
        match run(sim, line).map_err(|e| format!("line {}: {line}: {e}", number + 1))? {
            Outcome::Text(text) if text.is_empty() => {}
            Outcome::Text(text) => println!("{}", text.trim_end()),
            Outcome::Quit => break,
        }
    }
    Ok(())
}

/// Runs one command.
pub fn run(sim: &mut Sim, line: &str) -> Result<Outcome, String> {
    let (name, rest) = line.trim().split_once(' ').unwrap_or((line.trim(), ""));
    let rest = rest.trim();
    let refused = |e: Refused| e.to_string();
    let up = sim.uptime_ms;
    let mut reply = String::new();
    match name {
        "" => {}
        "help" => reply = HELP.into(),
        "quit" | "exit" => return Ok(Outcome::Quit),
        "time" => {
            let civil = Civil::parse(rest).ok_or("use YYYY-MM-DD HH:MM")?;
            let at = sim.rt.panel.tz().instants(civil).ok_or("no such time")?.first();
            sim.set_true_ms(at * 1000);
            if !sim.sync() {
                return Err("the clock refused that time as impossible".into());
            }
        }
        "sync" => {
            if !sim.sync() {
                return Err("the clock refused the time".into());
            }
        }
        "zone" => sim.rt.panel.set_zone(rest).map_err(|e| e.to_string())?,
        "hours" => sim.rt.panel.set_hours(match rest {
            "12" => HourMode::H12,
            "24" => HourMode::H24,
            _ => return Err("use 12 or 24".into()),
        }),
        "alarm" => {
            let (time, days) = rest.split_once(' ').unwrap_or((rest, "once"));
            let (hour, minute) = read_time(time).ok_or("use HH:MM")?;
            let days = Days::parse(days.trim()).ok_or("unknown days")?;
            reply = format!("alarm {}", sim.rt.panel.add_alarm(hour, minute, days).map_err(refused)?);
        }
        "alarms" => reply = list_alarms(sim),
        "on" | "off" => sim.rt.panel.enable_alarm(number(rest)?, name == "on").map_err(refused)?,
        "delete" => sim.rt.panel.remove_alarm(number(rest)?).map_err(refused)?,
        "timer" => {
            let seconds = u32::try_from(length(rest)? / 1000).map_err(|_| "too long")?;
            reply = format!("timer {}", sim.rt.panel.start_countdown(seconds, up).map_err(refused)?);
        }
        "message" => sim.rt.panel.show_message(rest).map_err(refused)?,
        "press" | "hold" => {
            let button = match rest {
                "action" => Button::Action,
                "up" => Button::VolumeUp,
                "down" => Button::VolumeDown,
                _ => return Err("use action, up or down".into()),
            };
            sim.button(button, true);
            sim.advance(if name == "hold" { e5_core::panel::HOLD_MS + 100 } else { 100 });
            sim.button(button, false);
        }
        "mute" => {
            sim.controls.mic = match rest {
                "on" => MicState::Muted,
                "off" => MicState::Live,
                "broken" => MicState::Unknown,
                _ => return Err("use on, off or broken".into()),
            }
        }
        "light" => {
            sim.controls.lux = match rest {
                "broken" => None,
                _ => Some(rest.parse().ok().filter(|l: &f32| l.is_finite() && *l >= 0.0).ok_or("use a number of lux")?),
            }
        }
        "bright" => sim.rt.panel.set_brightness(match rest {
            "auto" => None,
            _ => Some(rest.parse().ok().filter(|l| *l > 0).ok_or("use auto or 1 to 255")?),
        }),
        "powercut" => sim.power_cut(if rest.is_empty() { 0 } else { length(rest)? }),
        "board" => sim.fit_board(match rest {
            "common" => MockBoard::common(),
            "other" => MockBoard::tas_lp(),
            "unknown" => {
                let mut board = MockBoard::common();
                board.compatible = Ok(vec!["amzn,something-else".into()]);
                board
            }
            _ => return Err("use common, other or unknown".into()),
        }),
        "display" => {
            sim.display.fail_chip = match rest {
                "broken" => Some(1),
                "ok" => None,
                _ => return Err("use broken or ok".into()),
            }
        }
        "advance" => sim.advance(length(rest)?),
        "show" => reply = show(sim),
        "snapshot" => {
            std::fs::write(rest, picture::draw(sim).to_png()).map_err(|e| format!("{rest}: {e}"))?;
            reply = format!("wrote {rest}");
        }
        "expect" => expect(sim, rest)?,
        _ => return Err("unknown command; type help".into()),
    }
    // Everything but a power cut lets the device notice and save the change.
    if name != "powercut" && name != "board" {
        sim.step(0);
        sim.save();
    }
    Ok(Outcome::Text(reply))
}

fn number(text: &str) -> Result<u32, String> {
    text.parse().map_err(|_| "use an alarm number".into())
}

/// Reads a length such as `90`, `90s`, `5m` or `1h`, up to 31 days. Returns milliseconds.
fn length(text: &str) -> Result<u64, String> {
    let (digits, unit) = match text.char_indices().last() {
        Some((i, 's')) => (&text[..i], 1),
        Some((i, 'm')) => (&text[..i], 60),
        Some((i, 'h')) => (&text[..i], 3600),
        _ => (text, 1),
    };
    let seconds = digits.parse::<u64>().ok().and_then(|n| n.checked_mul(unit)).filter(|s| *s <= 31 * 86_400);
    seconds.map(|s| s * 1000).ok_or("use a length such as 90, 5m or 1h".into())
}

fn list_alarms(sim: &Sim) -> String {
    let next = sim.rt.panel.alarms().next();
    let mut out = String::new();
    for a in sim.rt.panel.alarms().alarms() {
        let state = if !a.enabled {
            "off"
        } else if next.is_some_and(|n| n.0 == a.id) {
            "next"
        } else {
            "on"
        };
        out += &format!("{}  {:02}:{:02}  {}  {state}\n", a.id, a.hour, a.minute, a.days);
    }
    if out.is_empty() { "no alarms".into() } else { out }
}

/// The display as a person would see it, read back from the mock chips.
fn show(sim: &Sim) -> String {
    let mark = |led| if sim.display.led(led) > 0 { '#' } else { '.' };
    let mut out = String::new();
    for y in 0..5 {
        out.extend((0..21).map(|x| mark(x * 5 + y)));
        match y {
            0 => out.extend([' ', mark(105)]),
            4 => out.extend([' ', mark(106)]),
            _ => {}
        }
        out.push('\n');
    }
    out + &format!("level {}  ring {:?}  sound wanted {:?}", sim.view.level, sim.controls.ring, sim.view.sound)
}

fn expect(sim: &Sim, what: &str) -> Result<(), String> {
    let local = sim.rt.panel.now(sim.uptime_ms).map(|t| sim.rt.panel.tz().local(t));
    let dark = (0..107).all(|led| sim.display.led(led) == 0);
    let (ok, found) = match what.split_once(' ').unwrap_or((what, "")) {
        ("time", t) => {
            let want = read_time(t).ok_or("use HH:MM")?;
            (local.is_some_and(|c| (c.hour, c.minute) == want), format!("time is {local:?}"))
        }
        ("unknown", _) => (local.is_none(), format!("time is {local:?}")),
        ("ringing", _) => (sim.rt.panel.is_ringing(), "it is quiet".into()),
        ("quiet", _) => (!sim.rt.panel.is_ringing(), "it is ringing".into()),
        ("dark", _) => (dark, "the display is lit".into()),
        _ => return Err("unknown expectation".into()),
    };
    if ok { Ok(()) } else { Err(found) }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sim() -> Sim {
        Sim::new(1_767_605_940_000, None, None, false).unwrap()
    }

    #[test]
    fn the_demo_script_passes() {
        run_script(&mut sim(), include_str!("../scripts/tour.txt")).unwrap();
    }

    #[test]
    fn a_script_reports_the_failing_line() {
        let error = run_script(&mut sim(), "# comment\n\nexpect ringing\n").unwrap_err();
        assert!(error.starts_with("line 3:"), "{error}");
    }

    #[test]
    fn bad_commands_are_refused() {
        for bad in [
            "alarm 25:00",
            "alarm",
            "alarm 07:00 someday",
            "timer 0",
            "timer -5",
            "timer 99999999999999999999h",
            "timer \u{e9}",
            "time tomorrow",
            "zone Berlin",
            "hours 13",
            "press mute",
            "light nan",
            "light -1",
            "bright 0",
            "bright 256",
            "off 9",
            "advance 32000h",
            "board x",
            "fly",
            "snapshot /no/such/dir/x.png",
            "expect nothing",
        ] {
            assert!(run(&mut sim(), bad).is_err(), "{bad:?} was accepted");
        }
    }

    #[test]
    fn a_week_passes_correctly() {
        let mut s = sim();
        run(&mut s, "time 2026-03-27 06:59").unwrap();
        run(&mut s, "zone CET-1CEST,M3.5.0,M10.5.0/3").unwrap();
        run(&mut s, "time 2026-03-27 06:59").unwrap();
        run(&mut s, "alarm 07:00 weekdays").unwrap();
        run(&mut s, "advance 61").unwrap();
        run(&mut s, "expect ringing").unwrap();
        run(&mut s, "hold action").unwrap();
        // Over the weekend and the change to summer time.
        run(&mut s, "time 2026-03-30 06:59:30").unwrap();
        run(&mut s, "expect quiet").unwrap();
        run(&mut s, "advance 31").unwrap();
        run(&mut s, "expect ringing").unwrap();
    }
}
