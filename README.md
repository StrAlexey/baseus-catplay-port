# Baseus BS-CG027 — CatPlay firmware port (Allwinner V851s3 + RTL8733BS)

Open-firmware port that makes a cheap Baseus wireless CarPlay dongle drive **both**
the main screen and the instrument cluster on a PSA head unit (Peugeot 508 / NAC),
by replacing the dongle's stock closed firmware with the open-source
[CatPlay](https://github.com/catplay-labs/catplay) stack.

## Why

Cheap wireless CarPlay adapters drive only one display. Their firmware does not
proxy the iPhone's CarPlay session: it opens its own and advertises a limited
feature set with no `altScreen`. On a NAC with the `06` cluster patch the dongle
then gets a single display, and the cluster stream comes first, so the picture is
drawn at the cluster's size (small, centered in the main screen).

CatPlay proxies the phone's session and advertises `altScreen` + `viewAreas`, so
the NAC offers both screens and the dongle forwards both streams. Instead of
teaching the head unit that the dongle cannot do two screens, the dongle is made
able to.

## Hardware (Baseus BS-CG027)

- SoC: Allwinner V851s3 (sun8i-v853), DDR2
- Radio: Realtek RTL8733BS (WiFi + BT)
- Storage: 16 MiB SPI NOR (Winbond W25Q128)
- No serial header; recovery is over USB FEL.

## Status

Works:

- Boots; WiFi + BT up.
- In car (Peugeot 508 / NAC 44.06): both screens come up through the dongle, each
  with the correct picture.
- Status LED driven (cyan) in normal operation.
- USB FEL recovery by holding the dongle's button at power-on (no pad shorting).

Open / in progress:

- Now-playing metadata (track title) not yet forwarded to the cluster / Music app.
- An already-paired iPhone currently needs a Bluetooth re-pair to reconnect.

## What's here

These are overlay files for
[`catplay-labs/catplay-firmware`](https://github.com/catplay-labs/catplay-firmware),
base commit `aa44339`. They are **not** a standalone buildable tree.

- `files/` holds the new files this port adds, at their real paths in the layer tree.
- `port.patch` holds the edits to files that already exist upstream.

New files (in `files/`):

- `meta-sunxi/conf/machine/v851s3-rtl8733bs.conf` — the machine: NOR boot + RTL8733BS,
  mirrored from the proven `v821b-rtl8733bs` machine.
- `meta-sunxi/recipes-kernel/sunxi-dtb/files/v851s3-rtl8733bs.dts` — board device tree.
- `meta-sunxi/recipes-bsp/u-boot/files/v851s3/v851s_defconfig_nor` — NOR boot overlay for u-boot.
- `meta-carplay/recipes-bsp/carlinkit-otalib/src/boot/fel_button.rs` — hold-button-to-FEL
  recovery: reads the ADC button on the SoC's GPADC and triggers USB recovery (FEL).
- `meta-carplay/recipes-system/c2a-debug-shell/` — optional USB recovery / telnet shell
  for bring-up (off by default).

Edited upstream files (see `port.patch`):

- u-boot defconfig + bbappend, kernel defconfig, NOR flash + kernel machine includes —
  DRAM / NOR / radio for this board.
- `carlinkit-otalib` recipe + `boot_ultra.rs` / `mod.rs` — status LED in normal mode and
  the button-to-FEL hook.
- `sunxi-dtb` recipe — register the board's device tree.

## Apply

On a checkout of `catplay-labs/catplay-firmware` at commit `aa44339`:

```sh
cd /path/to/catplay-firmware
git apply /path/to/port.patch
cp -r /path/to/this-repo/files/* .
```

## Build

Standard CatPlay firmware build with this machine, for example:

```sh
.ci/build-fw.py --firmware-dir . --catplay-dir <catplay-src> \
  --machine v851s3-rtl8733bs --target c2a-system-bundle --pack-artifacts
```

Output: `.../v851s3-rtl8733bs.c2aflash` (16 MiB NOR image).

## Flashing (USB FEL)

The V851s3 has an on-chip USB recovery mode (FEL); no serial needed.

1. Enter FEL: hold the dongle's button and power it on / replug. (A software trigger
   is also built in.)
2. Flash with [xfel](https://github.com/xboot/xfel):

```sh
xfel spinor write 0 v851s3-rtl8733bs.c2aflash
xfel reset
```

If the first `reset` reports "No FEL device found", that just means it already left
FEL and is booting. To re-flash later, enter FEL the same way and repeat.

## Caveat

A custom firmware per dongle is real reverse engineering, not a drop-in. This targets
one specific board (Baseus BS-CG027). A different adapter means bringing the SoC up
again: DRAM timings, storage type, radio drivers, pin map, LED and button, and a
flashing path. Allwinner-based adapters are the most tractable, because CatPlay already
targets that family and those SoCs have open FEL recovery.

## Credit

- [CatPlay](https://github.com/catplay-labs/catplay) and
  [catplay-firmware](https://github.com/catplay-labs/catplay-firmware) by catplay-labs —
  the firmware this port builds on.
- Context and discussion: nac_unchained issue #80.

See `NOTICE` for licensing.
