//! The window.

use std::sync::mpsc;
use std::time::Instant;

use e5_display::HourMode;
use e5_hal::{Button, MicState};
use minifb::{Key, KeyRepeat, MouseButton, MouseMode, Window, WindowOptions};

use crate::command::{self, Outcome};
use crate::picture::{self, HEIGHT, Target, WIDTH};
use crate::sim::Sim;

const SPEEDS: [u64; 4] = [1, 10, 60, 600];
const BOARDS: [&str; 3] = ["common", "other", "unknown"];

/// Things only the window keeps track of.
#[derive(Default)]
struct Choices {
    speed: usize,
    board: usize,
}

/// Runs until the window is closed.
pub fn run(mut sim: Sim) -> Result<(), String> {
    let mut window = Window::new("Echo5Clock simulator", WIDTH, HEIGHT, WindowOptions::default())
        .map_err(|e| format!("cannot open a window: {e}"))?;
    window.set_target_fps(30);
    println!("Keys: Space action (hold to stop an alarm), Up/Down volume, M mute, Esc quit. Type help for commands.");

    let (sender, typed) = mpsc::channel();
    std::thread::spawn(move || {
        for line in std::io::stdin().lines().map_while(Result::ok) {
            if sender.send(line).is_err() {
                break;
            }
        }
    });

    let mut choices = Choices::default();
    let mut mouse_was_down = false;
    let mut held: Option<Button> = None;
    let mut keys = [
        (Key::Space, Button::Action, false),
        (Key::Up, Button::VolumeUp, false),
        (Key::Down, Button::VolumeDown, false),
    ];
    let mut last = Instant::now();
    while window.is_open() && !window.is_key_down(Key::Escape) {
        for line in typed.try_iter() {
            match command::run(&mut sim, &line) {
                Ok(Outcome::Quit) => return Ok(()),
                Ok(Outcome::Text(text)) if text.is_empty() => {}
                Ok(Outcome::Text(text)) => println!("{text}"),
                Err(e) => println!("{e}"),
            }
        }

        let mouse_down = window.get_mouse_down(MouseButton::Left);
        if mouse_down && !mouse_was_down {
            let at = window.get_mouse_pos(MouseMode::Discard).and_then(|(x, y)| picture::target_at(x, y));
            match at {
                Some(Target::Device(button)) => {
                    sim.button(button, true);
                    held = Some(button);
                }
                Some(Target::Mute) => toggle_mute(&mut sim),
                Some(Target::Command(text)) => click(&mut sim, &mut choices, text),
                None => {}
            }
        } else if !mouse_down && let Some(button) = held.take() {
            sim.button(button, false);
        }
        mouse_was_down = mouse_down;

        for (key, button, was_down) in &mut keys {
            let down = window.is_key_down(*key);
            if down != *was_down {
                sim.button(*button, down);
                *was_down = down;
            }
        }
        if window.is_key_pressed(Key::M, KeyRepeat::No) {
            toggle_mute(&mut sim);
        }

        // Whole milliseconds only, so that rounding does not make the clock drift.
        let passed = last.elapsed().as_millis() as u64;
        last += std::time::Duration::from_millis(passed);
        let speed = SPEEDS[choices.speed];
        // After the computer slept, catch up at most a minute at once; the next sync corrects the rest.
        sim.advance(passed.min(60_000) * speed);
        if passed > 60_000 && speed == 1 {
            sim.set_true_ms(now_ms());
            sim.sync();
        }
        let canvas = picture::draw(&sim);
        window.update_with_buffer(&canvas.pixels, WIDTH, HEIGHT).map_err(|e| e.to_string())?;
    }
    sim.save();
    Ok(())
}

fn now_ms() -> i64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn toggle_mute(sim: &mut Sim) {
    sim.controls.mic = if sim.controls.mic == MicState::Muted { MicState::Live } else { MicState::Muted };
}

fn click(sim: &mut Sim, choices: &mut Choices, text: &str) {
    let line = match text {
        "@alarm" => {
            let Some(now) = sim.rt.panel.now(sim.uptime_ms) else {
                sim.note = "Time unknown: sync first".into();
                return;
            };
            let t = sim.rt.panel.tz().local(now + 60);
            format!("alarm {:02}:{:02}", t.hour, t.minute)
        }
        "@hours" => {
            let twelve = sim.rt.panel.settings(sim.uptime_ms).hours == HourMode::H12;
            format!("hours {}", if twelve { 24 } else { 12 })
        }
        "@router" => format!("wifi {}", if sim.home.radio.points[0].on { "off" } else { "on" }),
        "@speed" => {
            choices.speed = (choices.speed + 1) % SPEEDS.len();
            sim.note = format!("Speed: {} times", SPEEDS[choices.speed]);
            return;
        }
        "@board" => {
            choices.board = (choices.board + 1) % BOARDS.len();
            format!("board {}", BOARDS[choices.board])
        }
        other => other.into(),
    };
    sim.note = match command::run(sim, &line) {
        Ok(_) => line,
        Err(e) => e,
    };
}
