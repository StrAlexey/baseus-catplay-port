# Baseus BS-CG027 — CatPlay firmware port (Allwinner V851S + RTL8733BS)

Open-firmware port that makes a cheap Baseus wireless CarPlay dongle drive **both**
the main screen and the instrument cluster on a PSA head unit (Peugeot 508 / NAC),
by replacing the dongle's stock closed firmware with the open-source
[CatPlay](https://github.com/catplay-labs/catplay) stack.

## Why

Many cheap wireless CarPlay adapters drive only one display. The stock firmware of this
one does not proxy the iPhone's CarPlay session: it opens its own and advertises a limited
feature set with no `altScreen`. On a NAC with feature `06` of
[NAC Unchained](https://github.com/Omelnyk55/nac_unchained) (the cluster map) the dongle
then gets a single display, and the cluster stream comes first, so the picture is
drawn at the cluster's size (small, centered in the main screen).

CatPlay proxies the phone's session and advertises `altScreen` + `viewAreas`, so
the NAC offers both screens and the dongle forwards both streams. Instead of
teaching the head unit that the dongle cannot do two screens, the dongle is made
able to. The second screen still needs feature `06` on the NAC.

## Hardware (Baseus BS-CG027)

- SoC: Allwinner V851S family (sun8i-v853) with 64 MB of DDR2 inside. The chip has no marking.
  It is not a V851S3, that one has 128 MB. The files here are still called `v851s3`, because
  the port started from CatPlay's V851S3 machine.
- Radio: Realtek RTL8733BS (WiFi + BT)
- Storage: 16 MiB SPI NOR (Winbond W25Q128)
- Wiring: WiFi power PE6, WiFi enable PE8, Bluetooth reset PD20, Bluetooth on UART2 (PE10-PE13),
  MFi chip on I2C3 (PH13/PH14, address 0x10), LED on PA6/PA7/PA8, button on the ADC (channel 0)
- No serial header; recovery is over USB FEL.

## HW301 (this branch)

This branch adds a second board, the SmartBox HW301 (board RSY03 V1.0). It runs on a
real HW301: [semitop7](https://github.com/StrAlexey/baseus-catplay-port/issues/1) built it,
flashed it and tried it in the car. I don't have this dongle, so my own images are only checked
on the PC.
Hardware PWM dimming has been verified on the HW301.

The board is close to the Baseus: same SoC family, same RAM settings, same radio, 16 MiB of
flash. The wiring is different, and comes from the device tree and logs of its stock firmware:

| | HW301 | Baseus |
|---|---|---|
| Flash | Boya BY25Q128 | Winbond W25Q128 |
| WiFi enable | PH13 | PE8 |
| Bluetooth enable | PH14 | PD20 |
| Bluetooth UART2 | PE12/PE13, no RTS/CTS | PE10-PE13 |
| MFi chip | I2C1, PE8/PE9 | I2C3, PH13/PH14 |
| LED (red, green, blue) | PE7, PH11, PH0 | PA6, PA7, PA8 |
| Button | none | ADC channel 0 |

PE10 and PE11 are held low, as the stock kernel does. The flash is read over two lines instead
of four, because the kernel cannot switch this chip to four. Bluetooth runs without flow
control, so its config file differs in one bit.

Only the HW301 build applies the V851S driver patch. Its Kconfig enables PWM and PWM-driven LEDs.
All boards use a red background in debug builds and a black background in release builds.
The Baseus keeps its steady cyan GPIO indicator.

The status LEDs use active-low PWM on PH11 (channel 4), PE7 (7) and PH0 (0).
The V851S driver uses the 24 MHz oscillator and 24,000 ticks per period (1 kHz).
The brightness range remains 0–255. To check a running build over SSH, run
`cat /sys/kernel/debug/pwm`. Expect one controller at `2000c00.pwm` with
channels 0, 4 and 7 enabled and a period of 1,000,000 ns.

| HW301 LED | Connection state |
|---|---|
| White | Booting |
| Blue | Searching for a saved iPhone or pairing over Bluetooth |
| Pulsing blue | Waiting for an iPhone without actively searching |
| Purple | Bluetooth connected, establishing the initial wireless CarPlay session |
| Green | Active session with both the car and iPhone |
| Pulsing green | Reconnecting after a CarPlay session ended |
| Red | Connection error or reconnect deadline exceeded |

Both pulses fade out over 1.2 seconds and back in over 1.2 seconds.
The NAC night setting limits brightness to 64 at night and 255 during the day.
The HW301's physical channel order for `multi_intensity` is green, red, blue.

Build it like the Baseus, with the other machine name:

```sh
mkdir -p out
.ci/build-fw.py --firmware-dir . --catplay-dir <catplay-src> --alias hw301 \
  --machine v851se-rtl8733bs-hw301 --artifacts-output out
```

Output: `out/tmp-c2a/v851se-rtl8733bs-hw301/v851se-rtl8733bs-hw301.c2aflash`.

Flashing is the same as below, but there is no button. So if a bad image
does not boot, the way back is to short a pin of the flash chip to GND while plugging the
dongle in. For this board
[semitop7's notes](https://github.com/semitop7/hw301-carplay#2-over-fel) use pin 2 (DO), with a
script that saves the stock firmware twice and compares the copies. Do that before you write
anything.

## Status

Works:

- Boots; WiFi + BT up.
- In car (Peugeot 508 / NAC 44.06): both screens come up through the dongle, each
  with the correct picture.
- Status LED driven (cyan) in normal operation.
- USB FEL recovery by holding the dongle's button at power-on, as long as this firmware boots.
- Track title, artist, album and cover on the head unit and the cluster.
- Route data from the iPhone: the name of the navigation app, the route and its maneuvers
  reach the head unit. Checked with Waze, Google Maps, Apple Maps and Yandex Navigator.
  Waze gives only its name and the start and end of the route, no maneuvers.
- The iPhone reconnects by itself after power-up, and pairs without a code (the head unit
  does not show the dongle's screen until the user asks for it, so a code could not be seen).
- Pairing and logs survive a power cut.
- WiFi on a 40 MHz channel, like the stock firmware, with a fallback to 20 MHz.

Known limits:

- For some tracks the iPhone first sends a placeholder cover and the real one about 10 s
  later. The dongle forwards what it gets.
- Route data: arrival and a reconnect in the middle of a route are not tested.
- After flashing, unplug the dongle for a few seconds: Bluetooth does not come up after a
  warm restart.
- Tested with one car (Peugeot 508, NAC 44.06) and one iPhone.

## What's here

These are overlay files for
[`catplay-labs/catplay-firmware`](https://github.com/catplay-labs/catplay-firmware),
base commit `aa44339`. They are **not** a standalone buildable tree.

- `files/` holds the new files this port adds, at their real paths in the layer tree.
- `port.patch` holds the edits to files that already exist upstream.
- `catplay.patch` holds the changes to the CatPlay program itself,
  [`catplay-labs/catplay`](https://github.com/catplay-labs/catplay), base commit `bcbc40e`.

New files (in `files/`):

- `meta-sunxi/conf/machine/v851s3-rtl8733bs.conf` — the machine: NOR boot + RTL8733BS,
  mirrored from the proven `v821b-rtl8733bs` machine.
- `meta-sunxi/recipes-kernel/sunxi-dtb/files/v851s3-rtl8733bs.dts` — board device tree.
- `v851se-rtl8733bs-hw301.conf` and `v851se-rtl8733bs-hw301.dts`, next to those two — the HW301.
- `meta-sunxi/recipes-bsp/u-boot/files/v851s3/v851s_defconfig_nor` — NOR boot overlay for u-boot.
- `meta-carplay/recipes-bsp/carlinkit-otalib/src/boot/fel_button.rs` — hold-button-to-FEL
  recovery: reads the ADC button on the SoC's GPADC and triggers USB recovery (FEL).
- `meta-carplay/recipes-system/c2a-debug-shell/` — optional USB recovery / telnet shell
  for bring-up (off by default).
- `meta-sunxi/recipes-kernel/linux-sunxi/files/drivers/spi/0004-...patch` — fix for the SPI
  flash driver. A DMA whose length is not word aligned never finished and hung the flash, so
  nothing written to `/persist` survived.

Edited upstream files (see `port.patch`):

- u-boot defconfig + bbappend, kernel defconfig, NOR flash + kernel machine includes —
  DRAM / NOR / radio for this board.
- `carlinkit-otalib` recipe + `boot_ultra.rs` / `mod.rs` — status LED in normal mode and
  the button-to-FEL hook.
- `sunxi-dtb` recipe — register the device trees of both boards.
- `boot_platform.rs` — the button check runs only on the Baseus, the HW301 has no button;
  the HW301 gets its own LED colour.
- `c2a-firmware-rtl8733bs.bb` — switches Bluetooth flow control off for the HW301.
- `linux-sunxi` recipe — add the SPI flash fix. `/persist` is JFFS2 with 64 KiB blocks.
- `hostapd_templates.rs` / `hostapd_boot.rs` — the 40 MHz channel and its fallback.
- `catplay.sh` — optional periodic sync of `/persist`.

Changes to the program (see `catplay.patch`):

- Now playing: title, artist, album and cover are passed to the car. Every cover gets a new
  transfer id, because the NAC caches covers by id.
- An offered cover is answered with Pause and accepted 0.2 s later, as the NAC itself does
  (`CATPLAY_COVER_HOLD_MS` changes the delay).
- Route data: the dongle asks the iPhone for it and passes it on to a car that asks. A car
  that asks in the middle of a route gets the current state first. If the iPhone does not
  accept the request, the dongle connects again without it. Roads and destinations are not logged.
- Bluetooth: code-free pairing, automatic reconnect, and pairing again when the iPhone has
  forgotten the dongle.
- The dongle asks the head unit for the screen when it is plugged in, and shows a start picture.
- The cluster gets its own day/night state.
- The log is kept in `/persist/catplay_c2a.log`: 5 files of 64 KiB at most, oldest dropped first.

## Apply

On a checkout of `catplay-labs/catplay-firmware` at commit `aa44339`:

```sh
cd /path/to/catplay-firmware
git apply /path/to/port.patch
cp -r /path/to/this-repo/files/* .
```

On a checkout of `catplay-labs/catplay` at commit `bcbc40e`:

```sh
cd /path/to/catplay
git apply /path/to/catplay.patch
```

## Build

Standard CatPlay firmware build with this machine (it runs in Docker), for example:

```sh
mkdir -p out
.ci/build-fw.py --firmware-dir . --catplay-dir <catplay-src> --alias baseus \
  --machine v851s3-rtl8733bs --artifacts-output out
```

Output: `out/tmp-c2a/v851s3-rtl8733bs/v851s3-rtl8733bs.c2aflash` (16 MiB NOR image).

## Flashing (USB FEL)

The SoC has an on-chip USB recovery mode (FEL); no serial needed. The tool is
[xfel](https://github.com/xboot/xfel).

1. Enter FEL: hold the dongle's button while plugging it in. If that does not work (the
   button needs a firmware that boots), short CLK (pin 6) to GND (pin 4) of the flash chip
   while plugging it in, then let go.
2. Save the stock firmware first, it is the only way back. Keep the file private:

```sh
xfel spinor read 0 0x1000000 stock.bin
```

3. Flash:

```sh
xfel spinor write 0 v851s3-rtl8733bs.c2aflash
xfel reset
```

Writing the whole image also erases the pairing. To update and keep it, write only the part
between `boot0` and `/persist` (0x20000 to 0xF20000):

```sh
dd if=v851s3-rtl8733bs.c2aflash of=kernel.bin bs=65536 skip=2 count=240
xfel spinor write 0x20000 kernel.bin
```

If the first `reset` reports "No FEL device found", that just means it already left
FEL and is booting.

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
- Context and discussion: [nac_unchained issue #80](https://github.com/Omelnyk55/nac_unchained/issues/80).

See `NOTICE` for licensing.
