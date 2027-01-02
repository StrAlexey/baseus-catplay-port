# SmartBox HW301 — CatPlay firmware port (Allwinner V851SE + RTL8733BS)

The same CatPlay port for another dongle, the SmartBox HW301 (board RSY03 V1.0). It has its
own files and its own build: nothing here is used by the Baseus, and nothing from the Baseus
folder is needed here.

[semitop7](https://github.com/StrAlexey/baseus-catplay-port/issues/1) built it, flashed it and
uses it in a Peugeot 2008. The LED states and the PWM driver are theirs. I don't have this
dongle, so my own images are only checked on the PC.

## Hardware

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

## LED

| LED | State |
|---|---|
| White | Booting |
| Blue | Searching for a saved iPhone or pairing over Bluetooth |
| Pulsing blue | Waiting for an iPhone without actively searching |
| Purple | Bluetooth connected, starting the first CarPlay session |
| Green | Active session with both the car and the iPhone |
| Pulsing green | Reconnecting after a CarPlay session ended |
| Red | Connection error, or no iPhone found within a minute |

Both pulses fade out over 1.2 seconds and back in over 1.2 seconds. The head unit's night
setting limits brightness to 64 of 255 at night.

The LED runs on active-low PWM: PH11 (channel 4), PE7 (7) and PH0 (0), at 1 kHz from the 24 MHz
oscillator. To check a running build, run `cat /sys/kernel/debug/pwm`: expect one controller at
`2000c00.pwm` with channels 0, 4 and 7 enabled and a period of 1,000,000 ns. The order of
`multi_intensity` is green, red, blue.

## Apply

On a checkout of `catplay-labs/catplay-firmware` at commit `aa44339`, separate from the one you
use for the Baseus:

```sh
cd /path/to/catplay-firmware
git apply /path/to/this-repo/hw301/port.patch
cp -r /path/to/this-repo/hw301/files/* .
```

On a separate checkout of `catplay-labs/catplay` at commit `bcbc40e`:

```sh
cd /path/to/catplay
git apply /path/to/this-repo/hw301/catplay.patch
```

What the patches do is described in the [main README](../README.md#whats-here). On top of that,
this set has the LED logic, the PWM driver, a black start screen and the board's device tree.

## Build

```sh
mkdir -p out
.ci/build-fw.py --firmware-dir . --catplay-dir <catplay-src> --alias hw301 \
  --machine v851se-rtl8733bs-hw301 --artifacts-output out
```

Output: `out/tmp-c2a/v851se-rtl8733bs-hw301/v851se-rtl8733bs-hw301.c2aflash`.

## Flashing

The commands are the same as in the [main README](../README.md#flashing-usb-fel), but this board
has no button. So if a bad image does not boot, the way back is to short a pin of the flash chip
to GND while plugging the dongle in.
[semitop7's notes](https://github.com/semitop7/hw301-carplay#2-over-fel) use pin 2 (DO), with a
script that saves the stock firmware twice and compares the copies. Do that before you write
anything.
