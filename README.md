<p align="left">
  <img src="assets/pd100x_rs_logo.png" alt="PD100x-rs" height="56" />
</p>

# PD100x-rs

PD100x-rs is a cross-platform desktop application in Rust and [GPUI](https://github.com/zed-industries/gpui) for the Maono PD100X USB microphone. It reads and writes the microphone's internal DSP registers over USB HID on Linux, Windows, and macOS without Maono Link.

Testing covered a Maono PD100X with USB ID `352f:010c` and firmware `1.0.9` on Linux Wayland.

## Controls

### General

- The input meter displays 48 segments from `-60 dB` to `0 dB` with peak hold.
- The toolbar and input card control hardware mute, direct headphone monitoring, microphone gain, and headphone volume.
- The three-band tone equalizer adjusts `100 Hz`, `1000 Hz`, and `10000 Hz` from `-12.0 dB` to `+12.0 dB`, with `1 dB` steppers, `0.0 dB` snap, double-click reset, and six presets.
- The audio processing card controls noise cancellation from `0` to `40`, compressor threshold from `-40 dB` to `0 dB`, and limiter threshold from `-40 dB` to `0 dB`.
- The RGB light card controls power, mute linkage, brightness, and ten color modes.

### Equalizer

- The frequency response plot graphs `20 Hz` to `20 kHz` over `-15 dB` to `+15 dB`.
- The seven-band parametric equalizer adjusts five peak or shelf bands, one high-pass filter, and one low-pass filter, with frequency, gain, Q factor, custom mode toggle, and gain reset.

## Download

Prebuilt packages are published on the [Releases](https://github.com/itskua/PD100x-rs/releases) page whenever a `v*` tag is pushed:

- Linux: `.AppImage`, `.flatpak`, `.deb`, `.rpm`, and `.tar.gz`.
- macOS: `.dmg` and `.tar.gz`.
- Windows: `.msi` and `.zip`.

Install the Flatpak bundle with:

```bash
flatpak install --user PD100x-rs-*-linux-x86_64.flatpak
flatpak run com.pd100x.rs
```

## Build from source

Requirements:

- Rust `1.100.0`, pinned in `rust-toolchain.toml`.
- On Linux: Wayland, Vulkan, `libwayland-dev`, `libxkbcommon-dev`, `libfontconfig1-dev`, `libfreetype-dev`, and `libvulkan-dev`.
- On macOS and Windows: no extra system packages beyond the platform SDK.

```bash
git clone https://github.com/itskua/PD100x-rs.git
cd PD100x-rs
cargo build --release
./target/release/pd100x
```

Run the test suite:

```bash
cargo test
```

## Linux device permissions

The `.deb` and `.rpm` packages install the udev rule automatically. For `.AppImage`, `.flatpak`, or source builds, install a udev rule for vendor ID `352f` and reload udev if opening `/dev/hidraw*` fails with permission denied:

```bash
echo 'KERNEL=="hidraw*", ATTRS{idVendor}=="352f", MODE="0660", TAG+="uaccess"' | sudo tee /etc/udev/rules.d/99-maono-pd100x.rules
sudo udevadm control --reload-rules
sudo udevadm trigger
```

Unplug and replug the microphone if permissions do not update.

## Backups and hardware cautions

On the first complete register read, PD100x-rs saves a backup to `pd100x/backup_initial.json` inside `$XDG_CONFIG_HOME` or `~/.config` on Linux, `~/Library/Application Support` on macOS, and `%APPDATA%` on Windows. Click `Restore` in the toolbar to restore those registers.

Do not press the physical mute button or gain knob on the microphone while dragging sliders. Maono firmware may lock up its HID channel if hardware controls fire during host writes. If that happens, unplug and replug the microphone.

## Protocol references

HID packet framing and register addresses come from [firsttris/pd200x-control](https://github.com/firsttris/pd200x-control), [dgm20-linux](https://git.reiners.io/justin/dgm20-linux/raw/branch/main/PROTOCOL.md), and [shahriyardx/maono](https://github.com/shahriyardx/maono).

## License

MIT. See [LICENSE](LICENSE).
