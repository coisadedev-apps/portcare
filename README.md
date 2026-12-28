<p align="center">
  <img src="assets/portcare_512.png" width="128" alt="PortCare icon">
</p>

<h1 align="center">PortCare</h1>

<p align="center">
  <b>English</b> · <a href="README.pt-BR.md">Português</a>
</p>

<p align="center">
  <a href="https://apps.microsoft.com/detail/9PPB6R9W4VZR">
    <img src="https://get.microsoft.com/images/en-us%20dark.svg" width="200" alt="Get it from Microsoft">
  </a>
</p>

Small Windows app that helps you find out which USB ports fail.

You give each USB port a name, like "front, left". The app keeps track of what worked and what failed in each one. The Microsoft Store version has a free 7-day trial.

- **Guided setup:** plug a flash drive into one port at a time. The app finds the port and asks you to name it.
- **Step-by-step test:** choose a port, plug something in and see the result.
- **History:** see when each port worked, failed or lost its connection.
- **Failure alerts:** the app stays next to the clock and tells you if a port you added fails.
- **Speed tip:** if a USB 3 device connects at USB 2 speed, the app shows which faster ports are free.
- Menus and messages are in Portuguese when Windows is in Portuguese, and in English otherwise.

## What it doesn't claim

Windows can't tell an empty working port from a dead one. PortCare only says a port worked after it sees a device connect to it. It only points to a probable fault when the same device fails in one port and works in another.

## Privacy

Port names and history stay on your computer, and nothing is sent. USB access is read-only: the app doesn't change your devices, open your files or need administrator rights. See the [privacy policy](PRIVACY.md).

## Building

You need Rust and the Windows target. On Fedora:

```bash
sudo dnf install mingw64-rust   # also installs mingw64-gcc
cargo test
cargo build --release --target x86_64-pc-windows-gnu
```

The executable is `target/x86_64-pc-windows-gnu/release/portcare.exe`. It needs Windows 10 or later. `packaging/` has the recipe for the Store package.

## Support

Questions or found a bug? Open an [issue](https://github.com/coisadedev-apps/portcare/issues) or email igorgphotoarte@gmail.com.

## License

Code under [GPL-3.0](LICENSE).

The "PortCare" name and the app icon are **not** covered by the license. Forks must use another name and another icon.
