//! Shows the simulated update and rollback cases as text. The same cases are checked by e5-update's tests.

use e5_update::record::Contents;
use e5_update::sim::{SimStore, sign_with_test_key};
use e5_update::{Boot, Health, Image, Manifest, Slot, SlotRecord, SlotStore, Volume, boot, confirm, install};

const NOW: i64 = 1_767_605_940;
const HEALTHY: Health = Health { clock: true, buttons: true, services: true, network: false };

struct Release {
    text: String,
    signature: [u8; 64],
    key: [u8; 32],
    boot: Vec<u8>,
    system: Vec<u8>,
}

fn release(version: u32) -> Release {
    let (boot, system) = (vec![version as u8; 500], vec![!version as u8; 3000]);
    let manifest = Manifest { version, expires: NOW + 86_400, boot: Image::of(&boot), system: Image::of(&system) };
    let text = manifest.to_text();
    let (signature, key) = sign_with_test_key(text.as_bytes());
    Release { text, signature, key, boot, system }
}

fn fresh() -> Result<SimStore, String> {
    let r = release(1);
    let mut store = SimStore::default();
    let contents = Contents { version: 1, boot: Image::of(&r.boot), system: Image::of(&r.system) };
    store
        .write(Volume::Boot(Slot::A), &r.boot)
        .and_then(|()| store.write(Volume::System(Slot::A), &r.system))
        .and_then(|()| SlotRecord::new(Slot::A, contents).save(&mut store))
        .map_err(|_| "simulated flash failed")?;
    Ok(store)
}

fn update(store: &mut SimStore, r: &Release, installed: u32) -> Result<Slot, String> {
    let manifest =
        Manifest::verify(r.text.as_bytes(), &r.signature, &r.key, installed, Some(NOW)).map_err(|e| e.to_string())?;
    install(store, &manifest, &r.boot, &r.system).map_err(|e| e.to_string())
}

fn start(store: &mut SimStore) -> Result<String, String> {
    Ok(match boot(store).map_err(|_| "power failed")? {
        Boot::Start { slot, version, trial } => {
            format!("starts version {version} from slot {slot:?}{}", if trial { ", on trial" } else { "" })
        }
        Boot::Rescue => "starts the rescue system".into(),
    })
}

/// Prints each case.
pub fn demonstrate() -> Result<(), String> {
    println!("All storage here is simulated. Nothing can reach a device.\n");

    println!("1. A good update");
    let mut s = fresh()?;
    println!("   before: {}", start(&mut s)?);
    println!("   installed into slot {:?}", update(&mut s, &release(2), 1)?);
    println!("   then: {}", start(&mut s)?);
    confirm(&mut s, &HEALTHY).map_err(|e| e.to_string())?;
    println!("   healthy without network, so kept: {}\n", start(&mut s)?);

    println!("2. An update whose clock never draws");
    let mut s = fresh()?;
    update(&mut s, &release(2), 1)?;
    for attempt in 1..=3 {
        println!("   start {attempt}: {}", start(&mut s)?);
        let result = confirm(&mut s, &Health { clock: false, ..HEALTHY });
        if let Err(e) = result {
            println!("            not kept: {e}");
        }
    }

    println!("\n3. Power cut at every step of an installation");
    let (mut old, mut new, mut cut) = (0, 0, 0);
    loop {
        let mut s = fresh()?;
        s.steps_left = Some(cut);
        let done = update(&mut s, &release(2), 1).is_ok();
        s.steps_left = None;
        match boot(&mut s) {
            Ok(Boot::Start { version: 1, .. }) => old += 1,
            Ok(Boot::Start { version: 2, .. }) => new += 1,
            other => return Err(format!("after a cut at step {cut}: {other:?}")),
        }
        if done {
            break;
        }
        cut += 1;
    }
    println!("   {cut} cut points: the old version started {old} times, the complete new one {new} time(s)\n");

    println!("4. Updates that are refused");
    let mut s = fresh()?;
    let mut changed = release(2);
    changed.text = changed.text.replace("version 2", "version 3");
    println!("   changed after signing: {}", update(&mut s, &changed, 1).unwrap_err());
    println!("   older version: {}", update(&mut s, &release(2), 7).unwrap_err());
    let mut swapped = release(2);
    swapped.system[0] ^= 1;
    println!("   other image: {}", update(&mut s, &swapped, 1).unwrap_err());
    println!("   afterwards: {}", start(&mut s)?);
    Ok(())
}
