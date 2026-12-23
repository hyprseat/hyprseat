---
title: Devices
description: Giving and sharing devices, USB sticks, sound and webcams.
---

See [Concepts](/hyprseat/start/concepts/#devices-claims) for what a claim is.

## Find the device

```sh
hyprseat devices     # ports, hubs and devices, what each is, who holds it
hyprseat identify    # press a key or move a mouse: it names that device
```

`devices` also lists a seat's device that is unplugged, with the name it had, and what the kernel
tells of each (battery, speed, the power it asks for). Serial numbers are not shown.

## Give and take back

```sh
hyprseat assign 3-7:1532:0098 tv   # move it to a running seat now, even in use
hyprseat unassign 3-7:1532:0098    # give it back to you
```

A device moved to another seat is revoked first: whatever had it open stops receiving from it.

Your desktop always keeps a keyboard and a mouse, as it keeps a screen: its last ones stay, the way
back in. Built-in keyboards and touchpads never move. On a desktop PC, where none is built in, plug
in a keyboard and a mouse for each seat.

## Bluetooth keyboards and mice

A Bluetooth keyboard or mouse already paired from your desktop (its settings, or `bluetoothctl`)
can go to a seat too. It is named by its address, `bt:<address>`, and listed while it is
connected, with its battery when it reports one:

```sh
hyprseat devices                      # bt:a4:c1:38:0e:5f:21 ... keyboard
hyprseat assign bt:a4:c1:38:0e:5f:21 tv
hyprseat start tv --output HDMI-A-1 --device bt:a4:c1:38:0e:5f:21 --device bt:f0:1d:bc:22:7a:40
```

It stays the seat's when it turns off and connects again, through whichever adapter. Pairing stays
yours: Hyprseat never pairs, connects or forgets a device. Moving it does not drop the connection:
the device is made anew in the kernel, so what had it open stops receiving from it. If it is your
desktop's last keyboard or mouse, it stays, as a USB one does.

## Share

```sh
hyprseat share 3-8:046d:0aaf tv seat0     # a headset: in tv's sound and in yours
hyprseat share 4-5.3:0951:1666 tv:ro      # a stick: tv may only read it
hyprseat unshare 3-8:046d:0aaf
```

A shared device goes to the seats named, together, and nobody else (`seat0` is your desktop):

- a **sound card** or **microphone** shows in each one's own sound, named with "(shared)";
- a **webcam** opens to each;
- a **stick** is mounted for each user (`:ro`: read-only for that seat).

Input is never shared: a keyboard or a mouse belongs to one seat at a time.

## USB sticks

A stick given to a seat is mounted for that seat's user only, in `/run/media/<user>/<label>`. A
shared stick gets one door per user, the files shown as each one's own.

```sh
hyprseat media                 # the filesystems mounted for seats and shares
hyprseat eject 4-5.3:0951:1666 # close your side; it says when it can be unplugged
hyprseat eject /run/media/$USER/STICK/notes.txt   # a path inside it works too
hyprseat mount 4-5.3:0951:1666 # open it again
```

`eject` refuses while one of your programs has something open there, and names it; `--force`
closes it anyway (what was not saved is lost). An admin can close someone else's side with
`--user <user>`; with `--wait` they are told which of their files are open, and it is ejected by
itself once they close them.

In a file manager, a custom action `hyprseat eject %f` ejects the stick a file is on.

### Encrypted sticks

A stick encrypted with LUKS (as GNOME Disks or `cryptsetup luksFormat` make them) shows as
**locked** in Drives. **Unlock…** asks its passphrase, and then it opens as any stick. It locks
again when it is ejected, when the seat stops, when it moves to another seat or is unplugged: who
gets it next types the passphrase again.

```sh
hyprseat unlock 4-5.3:0951:1666   # asks the passphrase, not shown as you type
```

The passphrase goes to the service and on to `cryptsetup`, on its standard input: never in a
command line or a log. Admins and whoever has the stick may unlock it.

### Formatting

**Format…** in Drives, or `hyprseat format`, erases a stick and makes one new filesystem on it:

| | |
|---|---|
| exFAT (the default) | opens on Windows, macOS, Linux, TVs and cameras; files of any size |
| FAT32 | opens on almost anything, older devices too; files up to 4 GB |
| ext4 | Linux only: it keeps owners and permissions |

```sh
hyprseat format 4-5.3:0951:1666 --fs exfat --label PHOTOS   # asks to type yes; --yes skips it
```

It refuses while something is open there. A seat's user formats the seat's own stick; a shared one,
an admin. exFAT needs `exfatprogs`, FAT32 `dosfstools`.

## Sound

Each screen's sound (HDMI, DisplayPort) **follows its monitor** by default: the seat holding it,
or the admins when no seat does.

```sh
hyprseat audio                      # where each screen's sound goes
hyprseat audio HDMI-A-1 desk        # send it to another seat, until that seat ends
hyprseat audio HDMI-A-1 follow      # back to following its monitor
```

A seat without its own sound hears only what is given or shared with it; a microphone likewise.

On a laptop, a screen on the integrated graphics' ports (often the USB-C ones) has its sound in
the same sound card as the speakers and the microphone. That card stays yours: Hyprseat plays the
seat's sound on that screen's output alone, and only while a seat's user hears it. Meanwhile the
screen's output still shows in your own sound settings; choosing it there plays nothing while the
seat plays (whoever starts first plays).
