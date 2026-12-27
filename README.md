# PingWall

Een visuele multi-ping-monitor voor Linux, gebaseerd op het concept van
[vmPing](https://github.com/R-Smith/vmPing) (MIT). Geschreven in Rust met egui.
Draait native op Wayland en X11, zonder root.

## Installeren

Je hebt Linux en Rust 1.95 of nieuwer nodig (via [rustup](https://rustup.rs)).

```bash
./install.sh
```

Dit bouwt een release-versie, zet `pingwall` in `~/.local/bin` en voegt een launcher toe aan het app-menu.

## Functies

- Raster van probe-tegels; het aantal kolommen stel je in met een schuifregelaar (1–10). Tegels kleuren groen (up), rood (down), oranje (indeterminate/error), geel (slow) of grijs (inactive).
- Probe-types: **Ping** (ICMP, IPv4/IPv6), **TCP-poort** (`host:poort`, `[v6]:poort`), **DNS lookup** (forward en reverse) en **Traceroute**. Typ `/` in een leeg veld of klik op het type-label om te wisselen.
- Per tegel: uitvoer die je kunt selecteren en kopiëren, Sent/Received/Lost, alias, isolated view (eigen venster), slepen om te herordenen, sluiten.
- Comment-tegels (`# tekst`) en labels per host (`host # label`).
- Start/Stop All, Multi-input (F2), Favorieten met groepen, Aliassen.
- Status history (F12) met filter, sorteren en export naar CSV, tab of spatie.
- Traceroute-venster (Ctrl+T), Flood host (Ctrl+F), nieuw venster (Ctrl+N), Help (F1), Options (F10).
- Options: interval, timeout, down-drempel, detectie van hoge latency (dynamic/fixed), TTL, pakketgrootte of eigen data, Don't Fragment, popups (desktopmeldingen), e-mail (SMTP/STARTTLS), geluiden, logging (per host en statuswijzigingen), always on top, startgedrag, thema's met eigen kleuren.
- Command line: `pingwall [-i interval] [-w timeout] [-minimized] [host…] [bestand…]`

## Hoe het werkt

ICMP gaat via *ping sockets* (`SOCK_DGRAM`/`IPPROTO_ICMP`). Daarvoor hoef je geen root te zijn,
zolang `net.ipv4.ping_group_range` jouw groep bevat (dat is de standaard op Fedora).
Meldingen als "TTL expired" en "host onbereikbaar" komen uit de error-queue van de socket (`IP_RECVERR`).
Op dezelfde manier werkt traceroute.

Instellingen, favorieten en aliassen staan in `~/.config/pingwall/config.json` (modus 600).

## Verschillen met vmPing

- Popups zijn desktopmeldingen (`notify-send`). Op Wayland kan een app zelf geen vensters rechtsonder op het scherm plaatsen.
- Geen system tray: GNOME heeft standaard geen tray.
- De vensterpositie bepaalt de compositor (Wayland).
- Een flood telt ook de ontvangen replies en toont de pakketten per seconde.

## Ontwikkelen

```bash
cargo run -- -i 1 10.10.10.1 1.1.1.1 example.com:443
```

Hulpmiddel voor debugging: `PINGWALL_SCREENSHOT=/pad/shot.ppm` (optioneel met `PINGWALL_SCREENSHOT_DELAY=6`
en `PINGWALL_DEBUG_OPEN=options:email,trace:1.1.1.1,history`) maakt een screenshot en sluit de app daarna af.

## Licentie

PingWall valt onder de [MIT-licentie](LICENSE).

Het concept komt van [vmPing](https://github.com/R-Smith/vmPing) van Ryan Smith (ook MIT). PingWall is een
onafhankelijke implementatie en bevat geen code van vmPing. De gebruikte Rust-crates hebben hun eigen licenties.
