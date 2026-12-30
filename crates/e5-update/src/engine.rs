//! Installing, starting and confirming.
//!
//! The running slot is never written. A new version gets a few trial starts and becomes the active one
//! only after it proves healthy; otherwise the old one starts again.

use crate::manifest::Manifest;
use crate::record::{Contents, Slot, SlotRecord};
use crate::{SlotStore, Volume, WriteFailed};

/// Starts a new version gets to prove itself.
pub const TRIAL_STARTS: u8 = 2;

/// Why an installation or confirmation did not finish.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpdateError {
    /// No valid slot record.
    NoRecord,
    /// The running version is still on trial and must be confirmed first.
    OnTrial,
    /// The images are not the ones in the manifest.
    WrongImage,
    /// A write failed.
    Write,
    /// The data read back differs from what was written.
    ReadBack,
    /// The system is not healthy enough to confirm.
    Unhealthy,
}

impl From<WriteFailed> for UpdateError {
    fn from(_: WriteFailed) -> Self {
        Self::Write
    }
}

impl std::fmt::Display for UpdateError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Self::NoRecord => "no valid slot record",
            Self::OnTrial => "the running version is still on trial",
            Self::WrongImage => "images do not match the manifest",
            Self::Write => "a write failed",
            Self::ReadBack => "data read back differs",
            Self::Unhealthy => "system is not healthy",
        })
    }
}

impl std::error::Error for UpdateError {}

/// What to start.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Boot {
    /// Start this slot.
    Start {
        /// Slot.
        slot: Slot,
        /// Its version.
        version: u32,
        /// Whether it is on trial.
        trial: bool,
    },
    /// No slot holds an intact system.
    Rescue,
}

/// Checks a new version makes about itself.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Health {
    /// The clock is drawing.
    pub clock: bool,
    /// Buttons can be read.
    pub buttons: bool,
    /// All services have stayed up for the whole trial time.
    pub services: bool,
    /// The network is up. Reported only: a router outage must not undo a good update.
    pub network: bool,
}

impl Health {
    /// Whether the version may be kept.
    pub fn good(&self) -> bool {
        self.clock && self.buttons && self.services
    }
}

/// Writes a new version to the slot that is not running and puts it on trial.
pub fn install(
    store: &mut impl SlotStore,
    manifest: &Manifest,
    boot: &[u8],
    system: &[u8],
) -> Result<Slot, UpdateError> {
    let mut record = SlotRecord::load(store).ok_or(UpdateError::NoRecord)?;
    if record.trial.is_some() {
        return Err(UpdateError::OnTrial);
    }
    if !manifest.boot.matches(boot) || !manifest.system.matches(system) {
        return Err(UpdateError::WrongImage);
    }
    let target = record.active.other();
    // First forget the old contents, so a half-written slot can never be chosen. The hash check in `boot`
    // would refuse it too; this is a second safeguard.
    record.set_contents(target, None);
    record.save(store)?;
    for (volume, data) in [(Volume::System(target), system), (Volume::Boot(target), boot)] {
        store.write(volume, data)?;
        if store.read(volume).as_deref() != Some(data) {
            return Err(UpdateError::ReadBack);
        }
    }
    let contents = Contents { version: manifest.version, boot: manifest.boot, system: manifest.system };
    record.set_contents(target, Some(contents));
    record.trial = Some(TRIAL_STARTS);
    record.save(store)?;
    Ok(target)
}

/// Chooses the slot to start and counts the trial start before it happens.
///
/// Returns an error only if power fails while the count is written; the next start calls this again.
pub fn boot(store: &mut impl SlotStore) -> Result<Boot, WriteFailed> {
    let Some(mut record) = SlotRecord::load(store) else { return Ok(Boot::Rescue) };
    if let Some(left) = record.trial {
        let slot = record.active.other();
        if left > 0
            && let Some(version) = intact(store, &record, slot)
        {
            record.trial = Some(left - 1);
            record.save(store)?;
            return Ok(Boot::Start { slot, version, trial: true });
        }
        // Out of chances, or damaged: give the new version up.
        record.trial = None;
        record.set_contents(slot, None);
        record.save(store)?;
    }
    for slot in [record.active, record.active.other()] {
        if let Some(version) = intact(store, &record, slot) {
            if slot != record.active {
                record.active = slot;
                record.save(store)?;
            }
            return Ok(Boot::Start { slot, version, trial: false });
        }
    }
    Ok(Boot::Rescue)
}

/// Keeps the version on trial if it is healthy. Without a trial there is nothing to do.
pub fn confirm(store: &mut impl SlotStore, health: &Health) -> Result<(), UpdateError> {
    let mut record = SlotRecord::load(store).ok_or(UpdateError::NoRecord)?;
    if record.trial.is_none() {
        return Ok(());
    }
    if !health.good() {
        return Err(UpdateError::Unhealthy);
    }
    record.active = record.active.other();
    record.trial = None;
    record.save(store)?;
    Ok(())
}

fn intact(store: &impl SlotStore, record: &SlotRecord, slot: Slot) -> Option<u32> {
    let contents = record.contents(slot)?;
    let ok = contents.boot.matches(&store.read(Volume::Boot(slot))?)
        && contents.system.matches(&store.read(Volume::System(slot))?);
    ok.then_some(contents.version)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::manifest::Image;
    use crate::sim::SimStore;

    const HEALTHY: Health = Health { clock: true, buttons: true, services: true, network: false };

    fn images(version: u32) -> (Manifest, Vec<u8>, Vec<u8>) {
        let (boot, system) = (vec![version as u8; 200], vec![!version as u8; 700]);
        let m = Manifest { version, expires: 0, boot: Image::of(&boot), system: Image::of(&system) };
        (m, boot, system)
    }

    /// Version 1 in slot A, slot B empty.
    fn installed() -> SimStore {
        let (m, boot, system) = images(1);
        let mut s = SimStore::default();
        s.write(Volume::Boot(Slot::A), &boot).unwrap();
        s.write(Volume::System(Slot::A), &system).unwrap();
        SlotRecord::new(Slot::A, Contents { version: 1, boot: m.boot, system: m.system }).save(&mut s).unwrap();
        s.writes.clear();
        s
    }

    fn update(s: &mut SimStore, version: u32) -> Result<Slot, UpdateError> {
        let (m, boot, system) = images(version);
        install(s, &m, &boot, &system)
    }

    fn started(s: &mut SimStore) -> (u32, bool) {
        match boot(s).unwrap() {
            Boot::Start { version, trial, .. } => (version, trial),
            Boot::Rescue => panic!("no system to start"),
        }
    }

    #[test]
    fn good_updates_alternate_slots() {
        let mut s = installed();
        for version in 2..8 {
            let running = SlotRecord::load(&s).unwrap().active;
            s.writes.clear();
            assert_eq!(update(&mut s, version), Ok(running.other()));
            assert!(s.writes.iter().all(|v| matches!(v, Volume::Boot(x) | Volume::System(x) if *x != running)));
            assert_eq!(started(&mut s), (version, true));
            confirm(&mut s, &HEALTHY).unwrap();
            assert_eq!(started(&mut s), (version, false));
        }
    }

    #[test]
    fn a_version_that_never_confirms_is_rolled_back() {
        let mut s = installed();
        update(&mut s, 2).unwrap();
        for _ in 0..TRIAL_STARTS {
            assert_eq!(started(&mut s), (2, true));
            assert_eq!(confirm(&mut s, &Health { clock: false, ..HEALTHY }), Err(UpdateError::Unhealthy));
        }
        assert_eq!(started(&mut s), (1, false));
        assert_eq!(started(&mut s), (1, false), "and stays rolled back");
        update(&mut s, 3).unwrap();
        assert_eq!(started(&mut s), (3, true), "a later update still works");
    }

    #[test]
    fn no_network_is_not_a_fault() {
        assert!(HEALTHY.good() && !HEALTHY.network);
        assert!(!Health { services: false, network: true, ..HEALTHY }.good());
    }

    #[test]
    fn refuses_a_second_update_during_a_trial_and_wrong_images() {
        let mut s = installed();
        let (m, boot_image, _) = images(2);
        assert_eq!(install(&mut s, &m, &boot_image, b"other"), Err(UpdateError::WrongImage));
        assert!(s.writes.is_empty());
        update(&mut s, 2).unwrap();
        assert_eq!(update(&mut s, 3), Err(UpdateError::OnTrial), "it would overwrite the only good version");
    }

    #[test]
    fn damage_is_noticed() {
        let mut s = installed();
        update(&mut s, 2).unwrap();
        s.damage(Volume::System(Slot::B));
        assert_eq!(started(&mut s), (1, false), "a damaged trial is skipped");

        let mut s = installed();
        update(&mut s, 2).unwrap();
        started(&mut s);
        confirm(&mut s, &HEALTHY).unwrap();
        s.damage(Volume::Boot(Slot::B));
        assert_eq!(started(&mut s), (1, false), "a damaged active slot falls back to the older one");
        s.damage(Volume::Boot(Slot::A));
        assert_eq!(boot(&mut s), Ok(Boot::Rescue));
        assert_eq!(boot(&mut SimStore::default()), Ok(Boot::Rescue));
    }

    /// Runs `job` once for every point at which power can fail and hands the result to `check`.
    fn cut_everywhere(
        start: &SimStore,
        job: impl Fn(&mut SimStore) -> bool,
        check: impl Fn(&mut SimStore, bool),
    ) -> u64 {
        for cut in 0.. {
            let mut s = start.clone();
            s.steps_left = Some(cut);
            let finished = job(&mut s);
            s.steps_left = None;
            check(&mut s, finished);
            if finished {
                return cut;
            }
        }
        unreachable!()
    }

    #[test]
    fn power_cut_at_every_step_of_an_installation() {
        let cuts = cut_everywhere(
            &installed(),
            |s| update(s, 2).is_ok(),
            |s, finished| {
                // Either the old version starts, or the complete new one. Never neither, never a mixture.
                assert_eq!(started(s), if finished { (2, true) } else { (1, false) });
                if !finished {
                    update(s, 2).expect("the update can be tried again");
                    assert_eq!(started(s), (2, true));
                }
            },
        );
        assert!(cuts > 20, "only {cuts} cut points were tried");
    }

    #[test]
    fn power_cut_at_every_step_of_trial_start_confirmation_and_rollback() {
        let mut trial = installed();
        update(&mut trial, 2).unwrap();
        cut_everywhere(&trial, |s| boot(s).is_ok(), |s, _| assert!(matches!(started(s), (2, true) | (1, false))));

        started(&mut trial);
        cut_everywhere(
            &trial,
            |s| confirm(s, &HEALTHY).is_ok(),
            |s, finished| assert_eq!(started(s), if finished { (2, false) } else { (2, true) }),
        );

        started(&mut trial); // The last chance is used up; the next start rolls back.
        cut_everywhere(&trial, |s| boot(s).is_ok(), |s, _| assert_eq!(started(s), (1, false)));
    }

    #[test]
    fn repeated_random_cuts_never_strand_the_device() {
        let mut seed = 5u64;
        let mut random = |n: u64| {
            seed = seed.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
            (seed >> 33) % n
        };
        let mut s = installed();
        let (mut newest, mut confirmed) = (1, 1);
        for _ in 0..20_000 {
            s.steps_left = Some(random(60));
            match random(3) {
                0 if update(&mut s, newest + 1).is_ok() => newest += 1,
                1 => _ = boot(&mut s),
                2 => _ = confirm(&mut s, &HEALTHY),
                _ => {}
            }
            s.steps_left = None;
            let active = SlotRecord::load(&s).expect("a valid record always survives");
            let version = active.contents(active.active).unwrap().version;
            assert!(version >= confirmed, "went back past a confirmed version");
            confirmed = version;
            assert!(intact(&s, &active, active.active).is_some(), "the active slot is always intact");
        }
        assert!(confirmed > 100, "only {confirmed} versions were confirmed");
    }
}
