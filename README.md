# PingWall

A visual multi-host ping monitor for Linux, based on the concept of
[vmPing](https://github.com/R-Smith/vmPing) (MIT). Written in Rust with egui.
Runs natively on Wayland and X11, without root.

## Installation

You need Linux and Rust 1.95 or newer (via [rustup](https://rustup.rs)).

```bash
./install.sh
```

This builds a release version, puts `pingwall` in `~/.local/bin` and adds a launcher to the app menu.

## Features

- Grid of probe tiles; set the number of columns with a slider (1–10). Tiles turn green (up), red (down), orange (indeterminate/error), yellow (slow) or grey (inactive).
- Probe types: **Ping** (ICMP, IPv4/IPv6), **TCP port** (`host:port`, `[v6]:port`), **DNS lookup** (forward and reverse) and **Traceroute**. Type `/` in an empty field or click the type label to switch.
- Per tile: output you can select and copy, Sent/Received/Lost, alias, isolated view (separate window), drag to reorder, close.
- Comment tiles (`# text`) and labels per host (`host # label`).
- Start/Stop All, Multi-input (F2), Favorites with groups, Aliases.
- Status history (F12) with filtering, sorting and export to CSV, tab- or space-separated text.
- Traceroute window (Ctrl+T), Flood host (Ctrl+F), new window (Ctrl+N), Help (F1), Options (F10).
- Options: interval, timeout, down threshold, high latency detection (dynamic/fixed), TTL, packet size or custom data, Don't Fragment, popups (desktop notifications), email (SMTP/STARTTLS), sounds, logging (per host and status changes), always on top, startup behavior, themes with custom colors.
- Command line: `pingwall [-i interval] [-w timeout] [-minimized] [host…] [file…]`

## How it works

ICMP uses *ping sockets* (`SOCK_DGRAM`/`IPPROTO_ICMP`). These do not require root,
as long as `net.ipv4.ping_group_range` includes your group (the default on Fedora).
Messages such as "TTL expired" and "host unreachable" come from the socket's error queue (`IP_RECVERR`).
Traceroute works the same way.

Settings, favorites and aliases are stored in `~/.config/pingwall/config.json` (mode 600).

## Differences from vmPing

- Popups are desktop notifications (`notify-send`). On Wayland, an app cannot place its own windows in the bottom-right corner of the screen.
- No system tray: GNOME does not have one by default.
- The compositor decides the window position (Wayland).
- A flood also counts the replies received and shows the packets per second.

## Development

```bash
cargo run -- -i 1 10.10.10.1 1.1.1.1 example.com:443
```

Debugging aid: `PINGWALL_SCREENSHOT=/path/shot.ppm` (optionally with `PINGWALL_SCREENSHOT_DELAY=6`
and `PINGWALL_DEBUG_OPEN=options:email,trace:1.1.1.1,history`) takes a screenshot and then closes the app.

## License

PingWall is released under the [MIT License](LICENSE).

The concept comes from [vmPing](https://github.com/R-Smith/vmPing) by Ryan Smith (also MIT). PingWall is an
independent implementation and contains no vmPing code. The Rust crates it uses have their own licenses.
