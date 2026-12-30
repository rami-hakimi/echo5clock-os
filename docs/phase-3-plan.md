# Phase 3 plan: look at the clock without changing it

Status: **step 1 is ready for the owner to do. Steps 2 to 4 are not approved.** Nothing may be connected or opened. The form is at
the end.

## Goal

Find out what this unit is and which firmware it has, so that a later unlock can be judged. Phase 3 cannot
read memory, volumes or the slot record: a locked clock does not show them.

## Never in Phase 3

- No unlock, root, flash, or BL2 loader. `GFB`'s "check" counts as these: it runs a changed U-Boot.
- No fastboot command except the `getvar` questions below.
- **No +5 V to the board.** Never touch pad 6: 12 V is reported there.
- Do not hold Action in running Fire OS: after 21 s it is a factory reset.
- Do not say "check for software updates", and do not set up a clock that has never been set up. Either may update it.
- Do not open the case beyond the rubber foot.

## Step 1: look, without tools

| Do | Learn |
|---|---|
| Note whether it was ever set up, and on which Wi-Fi | Whether an update is likely |
| If it is already set up: Alexa app, Devices, the clock, Settings, About | Fire OS number |
| `python tools/diagnose.py --app-number NUMBER` | Which known build it is |
| Then keep it off Wi-Fi, if you can do without it | No further update |

**Do not connect an offline clock just to read its number.** Labels and the box do not show the version [M].

The way the number is decoded was worked out from 12 examples [I]. An unlisted build means its low-level firmware is
unknown, and unlocking must wait.

**Step 1 sheet.** Fill it in and send it. Do not write down the serial number, the MAC address, the Wi-Fi name or your account.

```
Model on the underside (C4E8S3 or other):
Bought new / used:
Ever unlocked or changed, as far as you know:   yes / no / unknown
Ever set up with an Amazon account:             yes / no / unknown
On Wi-Fi now:                                   yes / no
If not, when last, roughly:
Fire OS number from the Alexa app:              (leave empty if the clock is offline)
Date read:
```

- "Unlocked before" matters: a used clock may not be stock.
- If the app shows no number, stop there. Do not reset, set up again or update the clock to get one.
- The app's About page also shows the serial number. Do not send a screenshot of it.

**STOP.** Report the result. Steps 2 to 4 need the case foot removed and are approved separately.

## Step 2: test pads, clock unplugged

Peel off the glued rubber foot. Turn the clock so that the power inlet is at the top:

| | Left | Middle | Right |
|---|---|---|---|
| Top | 1: maybe receive [?] | 2: transmit [M] | 3: unknown |
| Middle | 4: unknown | 5: ground [M] | **6: 12 V reported. Cover it** |
| Bottom | 7: USB D+ [M] | 8: USB D- [M] | 9: unknown |

**Turned upside down it looks the same, with 12 V on the other side.** Confirm ground with a meter: pad 5 must connect to
the outside of the power plug. Take a photo, but keep serial numbers out of it.

**STOP** if anything differs.

## Step 3: listen to the serial line

1. With the clock powered and pad 6 covered, measure pad 2 against pad 5. **Its voltage is unknown.** Choose an
   adapter for that voltage.
2. Unplug. Connect only ground and the adapter's **receive** wire to pad 2. Leave the adapter's transmit wire and power
   wire unconnected.
3. Record at 921600 baud, 8N1, to a file. Plug the clock in. Record for two minutes.

Expect little: the stock kernel's serial output is switched off [M], so probably only the boot loader speaks. No public log
of it was found.

**STOP.** Run the diagnostic tool below.

## Step 4: ask fastboot, only if step 3 left questions

Holding Action from before power-on starts the boot loader's own fastboot [M]. It answers on a locked clock. Connect ground,
D+ and D- only; cut or insulate the cable's +5 V wire.

Ask one at a time, and nothing else:

```
fastboot getvar product
fastboot getvar unlock_status
fastboot getvar secure
fastboot getvar current-slot
fastboot getvar antirback_tee_version
fastboot getvar antirback_lk_version
fastboot getvar version-bootloader
```

- Do not use `getvar all`: it prints private values.
- On Linux, stop ModemManager first. It may send text to new ports by itself.
- These rollback numbers do not show which firmware the clock was sold with.
- Afterwards unplug the clock. Nothing was written.

Risk: low, not zero. The questions change nothing by design [F], but we have not tested that ourselves.

**STOP. Phase 3 ends here.**

## Reading the results

```powershell
python tools\diagnose.py serial.txt fastboot.txt --redacted report.txt
```

- Works offline and only reads files. It cannot open a serial port or a USB device.
- Removes serial numbers, network addresses, keys and other values unique to your clock. Of the fastboot answers it keeps only a fixed list.
- Tested on made-up data, and on two logs published by other owners. Those logs are not in this repository.
- **Read `report.txt` before sharing it.** Never commit the original files.

## What Phase 3 decides

| Result | Next |
|---|---|
| Known build with matching low-level firmware | An unlock can be planned, as its own approval |
| Launch firmware (NS6555 or older) | Unlocking would include an irreversible step. Decide separately |
| Unknown build | Wait, or find others with the same build |
| Rollback still unresolved | Always the case after Phase 3. See [recovery.md](recovery.md) |

## Approval form

```
Unit (your own name for it, not the serial number):
Still stock, never unlocked:      yes / no
Ever set up / connected to Wi-Fi: yes / no
Fire OS number, if known:
Approved steps:                   1 / 2 / 3 / 4
I accept that opening the foot may damage it, and the remaining risk of steps 2-4:
Date:
```
