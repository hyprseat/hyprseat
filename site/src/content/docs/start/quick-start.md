---
title: Quick start
description: A first seat, from the command line or the app.
---

## From the command line

```sh
hyprseat doctor                     # 1. what is missing (changes nothing)
hyprseat devices                    # 2. the USB devices and ports you can give away
hyprseat lend HDMI-A-1              # 3. take a monitor off your desktop, for the seats
hyprseat start tv --output HDMI-A-1 --device 3-7:1532:0098 --device 3-10   # 4. a seat
hyprseat status
```

The TV now shows a login screen. The mouse on port `3-7`, and whatever is plugged into port
`3-10`, work there and nowhere else. Someone signs in, and gets their own Hyprland desktop.

```sh
hyprseat stop tv
```

ends the seat. Its devices come back to you; the TV stays free for the next seat.
`hyprseat reclaim HDMI-A-1` puts it back on your desktop.

:::tip[Which device is which]
`hyprseat identify` waits for a key, a button or a movement, and names the device it came from. It
does not read what you press.
:::

## From the app

Open it with `hyprseat-app`, its icon in your bar's tray, or **Super+Alt+H**.

1. **New seat**: give it a name.
2. Pick its screens.
3. Pick its keyboard and mouse by using them: press a key on the keyboard, move the mouse.
4. Start. The seat's screen shows its number, name and colour while it starts, then the login
   screen.

The seat's card in **Seats** stops it, moves devices to it, or opens its page.

## Next

- [Concepts](/hyprseat/start/concepts/): what a seat, a lease and a claim are.
- [Devices](/hyprseat/guides/devices/): sharing a headset, a webcam, a USB stick.
- [Setups](/hyprseat/guides/setups/): saving what runs, so it comes back by itself.
