//! Draws the simulated device.

// Without a window nothing is clicked; the click map stays for its tests.
#![cfg_attr(not(feature = "window"), allow(dead_code))]

use e5_core::panel::View;
use e5_hal::{Button, Finding, MicState, SpeakerPolicy};
use e5_net::State;
use e5_time::Trust;

use crate::canvas::Canvas;
use crate::sim::Sim;

pub const WIDTH: usize = 900;
pub const HEIGHT: usize = 676;

const CENTRE: (f32, f32) = (450.0, 235.0);
const PITCH: f32 = 20.0;
const LEFT: f32 = CENTRE.0 - PITCH * 10.5;
const TOP: f32 = CENTRE.1 - PITCH * 2.0 + 12.0;

/// A place that can be clicked.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Target {
    /// A button on the device.
    Device(Button),
    /// The hardware mute switch.
    Mute,
    /// A simulator control, as a command.
    Command(&'static str),
}

const DEVICE_BUTTONS: [(Target, f32, f32, &str); 4] = [
    (Target::Device(Button::VolumeUp), 450.0, 62.0, "+"),
    (Target::Device(Button::VolumeDown), 450.0, 122.0, "-"),
    (Target::Device(Button::Action), 385.0, 92.0, "."),
    (Target::Mute, 515.0, 92.0, "X"),
];
const BUTTON_RADIUS: (f32, f32) = (22.0, 14.0);

const CONTROLS: [(&str, &str); 16] = [
    ("Alarm +1 min", "@alarm"),
    ("Timer 90 s", "timer 90"),
    ("Message", "message Hello from Echo5Clock OS"),
    ("12/24 h", "@hours"),
    ("Dark room", "light 1"),
    ("Lamp", "light 120"),
    ("Daylight", "light 5000"),
    ("Speed", "@speed"),
    ("Power cut", "powercut 30"),
    ("Time sync", "sync"),
    ("Next board", "@board"),
    ("Mute fault", "mute broken"),
    ("Wi-Fi setup", "wifi setup"),
    ("Router on/off", "@router"),
    ("New Wi-Fi password", "wifi password new"),
    ("Crash the link", "link crash"),
];

fn control_box(i: usize) -> (i32, i32, i32, i32) {
    (20 + (i % 4) as i32 * 217, 534 + (i / 4) as i32 * 34, 209, 28)
}

/// What is at a point of the window.
pub fn target_at(x: f32, y: f32) -> Option<Target> {
    let device = DEVICE_BUTTONS
        .iter()
        .find(|(_, bx, by, _)| ((x - bx) / BUTTON_RADIUS.0).powi(2) + ((y - by) / BUTTON_RADIUS.1).powi(2) <= 1.0);
    device.map(|b| b.0).or_else(|| {
        let hit = |i: &usize| {
            let (bx, by, w, h) = control_box(*i);
            (bx..bx + w).contains(&(x as i32)) && (by..by + h).contains(&(y as i32))
        };
        (0..CONTROLS.len()).find(hit).map(|i| Target::Command(CONTROLS[i].1))
    })
}

/// Screen strength for a PWM duty: eyes and monitors are not linear, LEDs are.
fn strength(duty: u8) -> f32 {
    (f32::from(duty) / 255.0).powf(1.0 / 2.2)
}

/// Draws everything.
pub fn draw(sim: &Sim) -> Canvas {
    let mut c = Canvas::new(WIDTH, HEIGHT, 0x20_2428);
    body(&mut c, sim);
    display(&mut c, sim);
    status(&mut c, sim);
    for (i, (label, _)) in CONTROLS.iter().enumerate() {
        let (x, y, w, h) = control_box(i);
        c.rect((x, y, w, h), 0x3a_4048);
        c.text((x + 10, y + 9), 2, label, 0xe6_e8ea);
    }
    c
}

fn body(c: &mut Canvas, sim: &Sim) {
    let ring = sim.controls.ring;
    let colour = u32::from(ring.0) << 16 | u32::from(ring.1) << 8 | u32::from(ring.2);
    let peak = ring.0.max(ring.1).max(ring.2);
    if peak > 0 {
        // Twelve lights around the base, seen as light on the table.
        let bright = [16, 8, 0].iter().fold(0, |all, s| all | ((colour >> s & 255) * 255 / u32::from(peak)) << s);
        for i in 0..12 {
            let angle = i as f32 * std::f32::consts::TAU / 12.0;
            c.glow((CENTRE.0 + 215.0 * angle.cos(), 392.0 + 24.0 * angle.sin()), 70.0, bright, strength(peak) * 0.8);
        }
    }
    c.ellipse((CENTRE.0, 228.0), (310.0, 172.0), 0x2f_353c, 1.0);
    c.ellipse((CENTRE.0, 222.0), (304.0, 164.0), 0x3b_434c, 1.0);
    c.ellipse((CENTRE.0, 92.0), (150.0, 58.0), 0x2b_3036, 1.0);
    for (target, x, y, label) in DEVICE_BUTTONS {
        let muted = target == Target::Mute && sim.controls.mic == MicState::Muted;
        c.ellipse((x, y), BUTTON_RADIUS, if muted { 0xa0_2020 } else { 0x4a_525c }, 1.0);
        if label == "." {
            c.ellipse((x, y), (4.0, 4.0), 0xe6_e8ea, 1.0);
        } else {
            c.text((x as i32 - 4, y as i32 - 7), 3, label, 0xe6_e8ea);
        }
    }
}

fn display(c: &mut Canvas, sim: &Sim) {
    let place = |led: usize| match led {
        105 => (LEFT + PITCH * 22.4, TOP),
        106 => (LEFT + PITCH * 22.4, TOP + PITCH * 4.0),
        _ => (LEFT + PITCH * ((led / 5) as f32 + 0.5), TOP + PITCH * (led % 5) as f32),
    };
    for led in 0..107 {
        c.ellipse(place(led), (5.0, 5.0), 0x33_3a42, 1.0);
    }
    for led in 0..107 {
        let light = strength(sim.display.led(led));
        if light > 0.0 {
            c.glow(place(led), 17.0, 0xcf_e8ff, light * 0.55);
            c.ellipse(place(led), (6.5, 6.5), 0xf2_f9ff, light);
        }
    }
}

fn status(c: &mut Canvas, sim: &Sim) {
    let panel = &sim.rt.panel;
    let trust = match panel.trust(sim.uptime_ms) {
        Trust::Unknown => "unknown",
        Trust::Synced => "synced",
        Trust::Coasting => "running without sync",
    };
    let lux = sim.controls.lux.map_or("sensor broken".into(), |l| format!("{l:.0} lux"));
    let mic = match sim.controls.mic {
        MicState::Muted => "muted",
        MicState::Live => "live",
        MicState::Unknown => "unknown",
    };
    let next = panel.alarms().next().map_or("none".into(), |(id, at)| {
        let t = panel.tz().local(at);
        format!("no. {id} at {:02}-{:02} {:02}:{:02}", t.month, t.day, t.hour, t.minute)
    });
    let profile = sim.rt.profile();
    let SpeakerPolicy::Muted(speaker) = profile.speaker();
    let display = match &profile.display {
        Finding::Found(chip) => format!("{chip:?}"),
        _ => "not used".into(),
    };
    let View { level, sound, .. } = &sim.view;
    let wanted = sound.map_or("none".into(), |s| format!("{s:?} tone"));
    let wifi = match sim.home.wifi.state() {
        State::NotSetUp => "not set up".into(),
        State::Joining => "connecting".into(),
        State::Online => "connected".into(),
        State::Waiting(why) => format!("{why}").to_lowercase(),
        State::Setup => sim.home.page().map_or("setup is open".into(), |a| format!("setup at {a}")),
    };
    let link = match &sim.home.link {
        Some(link) => format!("{} connected", link.joined()),
        None => "off".into(),
    };
    let left = [
        format!("Time: {trust}"),
        format!("Next alarm: {next}"),
        format!("Light: {lux}, level {level}"),
        format!("Microphone: {mic}{}", if sim.home.talk.is_listening() { ", listening" } else { "" }),
        format!("Wi-Fi: {wifi}"),
    ];
    let right = [
        format!("Volume: {}", panel.volume()),
        format!("Display chip: {display}"),
        format!("Sound wanted: {wanted}"),
        format!("Home Assistant: {link}"),
        sim.note.clone(),
    ];
    for (x, lines) in [(20, left), (470, right)] {
        for (i, line) in lines.iter().enumerate() {
            c.text((x, 424 + i as i32 * 17), 2, line, 0xc4_cad0);
        }
    }
    c.text((20, 510), 2, &format!("Speaker off: {speaker}"), 0xe0_b060);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn clicks_find_their_target() {
        assert_eq!(target_at(385.0, 92.0), Some(Target::Device(Button::Action)));
        assert_eq!(target_at(515.0, 92.0), Some(Target::Mute));
        for (i, (_, command)) in CONTROLS.iter().enumerate() {
            let (x, y, w, h) = control_box(i);
            assert!(x + w <= WIDTH as i32 && y + h <= HEIGHT as i32);
            assert_eq!(target_at((x + 1) as f32, (y + 1) as f32), Some(Target::Command(command)));
        }
        assert_eq!(target_at(-1.0, -1.0), None);
    }

    #[test]
    fn text_fits_the_window() {
        let mut sim = Sim::new(1_767_605_940_000, None, None, false, crate::home::Options::default()).unwrap();
        for board in ["common", "other", "unknown"] {
            crate::command::run(&mut sim, &format!("board {board}")).unwrap();
            let c = draw(&sim);
            let edge = (0..HEIGHT).all(|y| c.pixels[y * WIDTH + WIDTH - 1] == 0x20_2428);
            assert!(edge, "something reaches the right edge");
        }
    }
}
