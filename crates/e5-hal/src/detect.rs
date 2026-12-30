//! Finds which chip variants a unit has.
//!
//! Boards mix vendors, and some parts share an address (an LP5036 and an IS31FL3246 ring both sit at
//! 0x31), so an answer alone proves nothing. A part counts as found only if it answers, a known driver
//! is bound to it, and no rival answers. Anything else leaves the part unused.
//!
//! Addresses: `docs/phase-1-research.md` section 2.2.

use crate::HalError;
use crate::profile::{Amplifier, DisplayChip, Finding, MicAdc, Profile, RingChip};

/// Read-only questions detection asks about a board.
pub trait BoardProbe {
    /// The device tree's `compatible` strings.
    fn compatible(&self) -> Result<Vec<String>, HalError>;
    /// Whether a chip answers at an address.
    fn answers(&self, bus: u8, address: u8) -> Result<bool, HalError>;
    /// Name of the driver the kernel bound there.
    fn driver(&self, bus: u8, address: u8) -> Option<String>;
}

const LED_BUS: u8 = 0;
const AMP_BUS: u8 = 3;
const ADC_BUS: u8 = 4;

/// (address, driver name, part)
type Candidate<T> = (u8, &'static str, T);

const RINGS: &[Candidate<RingChip>] = &[
    (0x31, "lp5036", RingChip::Lp5036),
    (0x31, "is31fl3246", RingChip::Is31fl3246),
    (0x36, "aw21036", RingChip::Aw21036),
];
const AMPS: &[Candidate<Amplifier>] = &[(0x38, "max98396", Amplifier::Max98396), (0x3e, "tas2764", Amplifier::Tas2764)];
const ADCS: &[Candidate<MicAdc>] = &[(0x10, "ak5704", MicAdc::Ak5704), (0x4c, "tlv320adc5140", MicAdc::Tlv320adc5140)];

/// Display chips in frame order.
const AW_DISPLAY: [u8; 3] = [0x34, 0x37, 0x35];
const LP_DISPLAY: [u8; 3] = [0x30, 0x32, 0x33];

/// Looks at the board. If it is not a cheesecake, nothing on it is probed or used.
pub fn detect(probe: &dyn BoardProbe) -> Profile {
    let board_ok = probe.compatible().is_ok_and(|names| names.iter().any(|n| is_cheesecake(n)));
    if !board_ok {
        return Profile { board_ok, display: refused(), ring: refused(), amplifier: refused(), mic_adc: refused() };
    }
    Profile {
        board_ok,
        display: find_display(probe),
        ring: find_one(probe, LED_BUS, RINGS),
        amplifier: find_one(probe, AMP_BUS, AMPS),
        mic_adc: find_one(probe, ADC_BUS, ADCS),
    }
}

fn refused<T>() -> Finding<T> {
    Finding::Unknown("board is not a cheesecake".into())
}

/// `amzn,cheesecake`, alone or with a board revision such as `-dvt`.
fn is_cheesecake(compatible: &str) -> bool {
    compatible.strip_prefix("amzn,cheesecake").is_some_and(|rest| rest.is_empty() || rest.starts_with('-'))
}

fn find_one<T: Copy>(probe: &dyn BoardProbe, bus: u8, candidates: &[Candidate<T>]) -> Finding<T> {
    let mut addresses: Vec<u8> = candidates.iter().map(|c| c.0).collect();
    addresses.dedup();
    let mut present = Vec::new();
    for address in addresses {
        match probe.answers(bus, address) {
            Ok(true) => present.push(address),
            Ok(false) => {}
            Err(_) => return Finding::BusError,
        }
    }
    match present[..] {
        [] => Finding::Missing,
        [address] => {
            let driver = probe.driver(bus, address);
            let known = candidates.iter().find(|c| c.0 == address && Some(c.1) == driver.as_deref());
            known.map_or_else(|| Finding::Unknown(describe(bus, address, driver)), |c| Finding::Found(c.2))
        }
        _ => Finding::Ambiguous(format!("answers at {present:02x?} on bus {bus}")),
    }
}

fn find_display(probe: &dyn BoardProbe) -> Finding<DisplayChip> {
    let mut sets = Vec::new();
    for set in [AW_DISPLAY, LP_DISPLAY] {
        let mut count = 0;
        for address in set {
            match probe.answers(LED_BUS, address) {
                Ok(yes) => count += usize::from(yes),
                Err(_) => return Finding::BusError,
            }
        }
        if count > 0 {
            sets.push((set, count));
        }
    }
    let set = match sets[..] {
        [] => return Finding::Missing,
        [(set, 3)] => set,
        [(_, n)] => return Finding::Ambiguous(format!("only {n} of 3 display chips answered")),
        _ => return Finding::Ambiguous("two display chip sets answered".into()),
    };
    let drivers = set.map(|address| probe.driver(LED_BUS, address));
    let same = |name: &str| drivers.iter().all(|d| d.as_deref() == Some(name));
    if set == AW_DISPLAY && same("aw21036") {
        Finding::Found(DisplayChip::Aw21036)
    } else if set == LP_DISPLAY && same("lp5036") {
        Finding::Found(DisplayChip::Lp5036)
    } else if set == LP_DISPLAY && same("is31fl3246") {
        Finding::Found(DisplayChip::Is31fl3246)
    } else {
        Finding::Unknown(format!("display drivers {drivers:?}"))
    }
}

fn describe(bus: u8, address: u8, driver: Option<String>) -> String {
    format!("{bus}-{address:04x} bound to {}", driver.as_deref().unwrap_or("nothing"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::mock::MockBoard;
    use crate::profile::SpeakerPolicy;

    #[test]
    fn reported_units_are_recognised() {
        for (board, display, ring, amp, adc) in [
            (MockBoard::common(), DisplayChip::Aw21036, RingChip::Lp5036, Amplifier::Max98396, MicAdc::Ak5704),
            (MockBoard::tas_lp(), DisplayChip::Lp5036, RingChip::Is31fl3246, Amplifier::Tas2764, MicAdc::Tlv320adc5140),
        ] {
            let p = detect(&board);
            assert_eq!(p.display, Finding::Found(display));
            assert_eq!(p.ring, Finding::Found(ring));
            assert_eq!(p.amplifier, Finding::Found(amp));
            assert_eq!(p.mic_adc, Finding::Found(adc));
            assert_eq!(p.display_ceiling(), 255);
        }
    }

    #[test]
    fn other_boards_are_left_alone() {
        for name in ["amzn,cannoli", "amzn,cheesecake2", "xamzn,cheesecake", ""] {
            let board =
                MockBoard { compatible: Ok(vec![name.into(), "mediatek,mt8519".into()]), ..MockBoard::common() };
            let p = detect(&board);
            assert!(!p.board_ok && p.display_ceiling() == 0 && !p.microphones_allowed(), "{name}");
            assert_eq!(board.probes.get(), 0, "nothing may be probed on {name:?}");
        }
        let unreadable = MockBoard { compatible: Err(HalError::Io), ..MockBoard::common() };
        assert!(!detect(&unreadable).board_ok);
    }

    #[test]
    fn doubt_disables_the_part_only() {
        let mut two_amps = MockBoard::common();
        two_amps.add(3, 0x3e, "tas2764");
        let p = detect(&two_amps);
        assert!(matches!(p.amplifier, Finding::Ambiguous(_)));
        assert_eq!(p.display_ceiling(), 255, "the clock still works");

        let mut strange = MockBoard::common();
        strange.add(4, 0x10, "newchip");
        assert!(!detect(&strange).microphones_allowed());

        let mut unbound = MockBoard::common();
        unbound.unbind(0, 0x31);
        assert!(matches!(detect(&unbound).ring, Finding::Unknown(_)), "a shared address needs a driver name");
    }

    #[test]
    fn a_partial_or_mixed_display_stays_dark() {
        let mut two = MockBoard::common();
        two.remove(0, 0x35);
        assert!(matches!(detect(&two).display, Finding::Ambiguous(_)));
        let mut mixed = MockBoard::common();
        mixed.add(0, 0x37, "lp5036");
        assert!(matches!(detect(&mixed).display, Finding::Unknown(_)));
        let mut both = MockBoard::common();
        both.add(0, 0x30, "lp5036");
        assert!(matches!(detect(&both).display, Finding::Ambiguous(_)));
        for board in [two, mixed, both] {
            assert_eq!(detect(&board).display_ceiling(), 0);
        }
    }

    #[test]
    fn a_dead_bus_is_not_a_missing_part() {
        let board = MockBoard { dead_bus: Some(0), ..MockBoard::common() };
        let p = detect(&board);
        assert_eq!((p.display, p.ring), (Finding::BusError, Finding::BusError));
        assert_eq!(p.amplifier, Finding::Found(Amplifier::Max98396));
    }

    #[test]
    fn unreported_display_chip_is_held_low() {
        let mut board = MockBoard::tas_lp();
        for address in LP_DISPLAY {
            board.add(0, address, "is31fl3246");
        }
        assert_eq!(detect(&board).display_ceiling(), 32);
    }

    #[test]
    fn no_hardware_permits_sound() {
        for board in [MockBoard::common(), MockBoard::tas_lp(), MockBoard::empty()] {
            let SpeakerPolicy::Muted(reason) = detect(&board).speaker();
            assert!(!reason.is_empty());
        }
    }
}
