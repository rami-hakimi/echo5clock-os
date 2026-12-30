# Recovery and rollback

Status: desk research, 2026-12-30. **Automatic rollback on real hardware is UNRESOLVED.** Nothing here was tried by us.
Labels and source keys are explained in [AGENTS.md](../AGENTS.md) and [provenance.md](provenance.md).

## In short

- **We do not know whether the stock boot loader returns to the old version when a new one fails.** Two other Echo
  models behave in opposite ways.
- The least risky plan does not depend on it: a small selector in our own ramdisk chooses between two systems.
- No plan helps if the boot loader itself is damaged. That is why it is never written.
- Existing backup tools do not save everything, and a full restore on a clock model is unproven.

## What is known

| Question | Finding | Evidence |
|---|---|---|
| Where is the slot record? | `misc` + 0x360: marker `00 41 42 42 01`, then one byte for A (0x365) and B (0x366) | [S] `GFB` brownie.md:91; `T5D` hardware-cannoli.md:67. On the clock: [I] |
| What is in a byte? | Bits 0-3 priority, 4-6 tries left, 7 "successful". No checksum | [S] same |
| Does the clock's U-Boot use it? | It contains commands to read and change it, and follows it when choosing a slot | [F], [M] `GFB` cheesecake.md:485, 509 |
| Dot 4: does it fall back? | **Yes**, after the tries run out | [S] `GFB` brownie.md:124; `T5D` issue 147 |
| Dot 3: does it fall back? | **No** | [S] `GFB` unlocking.md:2612 |
| Dot 5, with or without clock? | **Unknown** | [?] |
| Slot marked successful, but broken? | Tries are not counted, so it would never fall back | [S] Dot 4 |
| Both slots bad? | Unknown | [?] |
| Does a hang restart the device? | The watchdog restarts it after 31 s if the kernel hangs. A hung program alone does not | [M] kernel log; [F] kernel settings |

**Buttons**

| Action | Effect | Evidence |
|---|---|---|
| Volume Up at power-on | **Nothing on a stock clock.** Only after `GFB` has changed `uboot_a`: starts `boot_b` directly | [F] `GFB` cheesecake.md:213 |
| Action held from before power-on | Stock fastboot | [M] same, :428 |
| Action held 21 s in Fire OS | **Factory reset** | [M] owner reports |

**Rollback of the root filesystem alone** exists on the Dot 5: `CK` and `T5D` choose it in their ramdisk. OpenDot
(github.com/bzumik1/opendot) showed fallback on a non-clock Dot 5, with its own U-Boot.

## Possible designs, least risky first

| | Design | Writes | Must be proven on the device |
|---|---|---|---|
| 1 | **Selector in our ramdisk**, two root filesystems, counter in our own file | `userdata`, system volumes | A failed trial returns; power cut at each step |
| 2 | Design 1, plus stock tries for new boot images | Also `misc`, inactive `boot_*` | That the clock's U-Boot counts down and falls back |
| 3 | The ramdisk repairs the other boot image | Also the other `boot_*` | That a broken `boot_*` still reaches a working ramdisk |
| 4 | Selector in a changed `uboot_a` | `uboot_a` | Separate approval; a mistake needs the test pads to repair |
| 5 | Replace U-Boot | Boot loader volumes | **Ruled out** by the project rules |

**Recommendation:** design 1. It covers bad systems, but not a bad kernel or ramdisk. Those should change rarely, and only
with test-pad access, until design 2 is proven.

## What each failure would need

| Failure | Design 1 | Design 2, if tries work | Otherwise |
|---|---|---|---|
| Bad root filesystem or service | Returns | Returns | |
| Power cut while updating | Old system stays | Old system stays | |
| Kernel hang after start | Watchdog, then the same kernel again | Returns | Test pads |
| Bad kernel or ramdisk | **Not covered** | Returns | Test pads |
| Bad `uboot_*` | Not covered | Not covered | BL2 loader over test pads |
| Bad BL2 (`brhgptlk_*`) | **No known repair** | **No known repair** | Chip removal |

## Backup and restore

- `GFB`'s backup leaves out `idme_nand`, `persist`, `system_b`, `tee*`, `scp*`, `mcupm*`, `brhgptlk*`, `cache` and `userdata`
  [F, `GFB` issue 18]. `idme_nand` and `persist` are unique to each unit and cannot be replaced.
- The one reported restore was not complete [M, `GFB` issue 12]. Restoring a clock from its own backup is **unproven**.
- `GFB`'s loader runs a changed U-Boot in memory, even for its "check". That is **not** read-only, and may
  trigger the irreversible version step on old firmware [I].

## How to resolve it

Without a device:

1. Ask owners who already have a backup for two bytes of the slot record, 0x365 and 0x366. A draft waits for the owner's review.
   All their bits have a known meaning [S], so they hold nothing private. The meaning of 0x367 is unknown: do not ask for it. **It cannot settle the question**: `GFB` rewrites the record before it makes the backup (`GFB` cheesecake.py:322-338), so
   backups do not show the factory state. It can show whether tries are counted.
2. Study the U-Boot in an update file outside this repository.

With an unlocked unit, **each step approved separately**, least risky first:

1. Read the slot record. No write.
2. A deliberately failing root filesystem, with design 1.
3. A deliberately failing `boot_b` on trial, while `boot_a` stays stock and test pads are connected.

**Gate G3 stays closed until step 3 has worked repeatedly.** The simulator's update tests prove our logic, not the hardware.
