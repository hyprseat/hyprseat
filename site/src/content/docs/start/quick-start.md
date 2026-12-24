---
title: Quick start
description: A first seat, from the command line or the app.
---

## From the command line

```sh
hyprseat doctor                     # 1. what is missing (changes nothing)
hyprseat policy add user alice      # 2. an account that may sit at a seat (not an admin's)
hyprseat devices                    # 3. the USB devices and ports you can give away
hyprseat lend HDMI-A-1              # 4. take a monitor off your desktop, for the seats
hyprseat start tv --output HDMI-A-1 --device 3-7:1532:0098 --device 3-10   # 5. a seat
hyprseat status
```

The TV now shows a login screen. The mouse on port `3-7`, and whatever is plugged into port
`3-10`, work there and nowhere else. `alice` signs in with the password of her account, and gets her
own Hyprland desktop. An account that was not added is refused there, yours too: an admin does not
sit at a seat.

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

Open it with `hyprseat-app`, its icon in your bar's tray, or **Super+Alt+H**. First say who may sit
at a seat: in **People**, write the user name of an account of this computer, or pick it below,
leave **User** chosen and press **Add**. Then **New seat**:

1. **Screens**: one or more. One that is still on your desktop is lent when the seat starts.
2. **Keyboard and mouse**: pick them by using them, press a key on the keyboard and move the mouse,
   or choose from a list.
3. **Who**: whoever comes, at a login screen (any of the seat users), or one of them who goes in at
   once, without a password.
4. **Name and more**: its name, its colour, where its sound goes, the setup it belongs to.
5. **Summary**: check it and **Start**. The seat's screen shows its number, name and colour while
   it starts, then the login screen or that person's desktop.

![New seat, the first step: which screens](../../../assets/shots/en/new-seat.webp)

The seat is now in the room, on the **Seats** page: its arrow opens its page, to stop it, restart it
or change its screens and devices.

## Next

- [Concepts](/hyprseat/start/concepts/): what a seat, a lease and a claim are.
- [Devices](/hyprseat/guides/devices/): sharing a headset, a webcam, a USB stick.
- [Setups](/hyprseat/guides/setups/): saving what runs, so it comes back by itself.
