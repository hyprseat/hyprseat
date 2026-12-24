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
tells of each (battery, speed, the power it asks for). Serial numbers are not shown. `identify` also
hears a Bluetooth keyboard or mouse you turn on while it waits.

In the app they are on the **Devices** page, by seat or by port, and **Find by pressing a key** is
`identify`:

![The Devices page: the main seat's devices, those that stay and those that can move](../../../assets/shots/en/devices.webp)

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
can go to a seat too, even before you turn it on. If you paired it with `bluetoothctl`, trust it as
well (`trust <address>`): otherwise it may not connect by itself when you turn it on. It is named by
its address, `bt:<address>`, and listed with its battery when it reports one:

```sh
hyprseat devices                      # bt:a4:c1:38:0e:5f:21 ... keyboard
hyprseat assign bt:a4:c1:38:0e:5f:21 tv
hyprseat start tv --output HDMI-A-1 --device bt:a4:c1:38:0e:5f:21 --device bt:f0:1d:bc:22:7a:40
```

One that is not connected is listed as `off`; until a seat has it, only admins see it. Given to a
seat, it goes there when you turn it on. Hyprseat finds the paired ones in BlueZ's files: it takes
the name of each and what it is, never the keys of its pairing.

It stays the seat's when it turns off and connects again, through whichever adapter. Pairing stays
yours: Hyprseat never pairs, connects or forgets a device. A seat's device that is not paired any
more, or was paired with an adapter the computer no longer has, is listed as `unpaired`: pair it
again and it goes back to its seat, or take it from the seat with `unassign`.

Moving it does not drop the connection: the device is made anew in the kernel, so what had it open
stops receiving from it. If it is your desktop's last keyboard or mouse, it stays, as a USB one does,
even while it is off.

## Share

```sh
hyprseat share 3-8:046d:0aaf tv seat0     # a headset: in tv's sound and in yours
hyprseat share 4-5.3:0951:1666 tv:ro      # a stick: tv may only read it
hyprseat unshare 3-8:046d:0aaf
```

A shared device goes to the seats named, together, and nobody else (`seat0` is your desktop):

- a **sound card** or **microphone** shows in each one's own sound, named with "(shared)";
- a **webcam** opens to each, one at a time: while one uses it, the others find it busy;
- a **stick** is mounted for each user (`:ro`: read-only for that seat).

A hub is shared with all that is on it: in Drives, **Shares…** and **Stop sharing** on a stick there are
about the hub.

Input is never shared: a keyboard or a mouse belongs to one seat at a time. Those on a hub you share
type for nobody while it is shared, so a hub with your desktop's last ones cannot be.

![Sharing a headset: which seats use it](../../../assets/shots/en/share.webp)

## USB sticks

A stick given to a seat is mounted for that seat's user only, in `/run/media/<user>/<label>`. A
shared stick gets one door per user, the files shown as each one's own.

```sh
hyprseat media                 # what is open for seats and shares, and what does not open
hyprseat eject 4-5.3:0951:1666 # close your side; it says when it can be unplugged
hyprseat eject /run/media/$USER/STICK/notes.txt   # a path inside it works too
hyprseat mount 4-5.3:0951:1666 # open it again
```

![The Drives page: a stick with two files open, a shared disk, a stick that can be unplugged](../../../assets/shots/en/drives.webp)

`eject` refuses while one of your programs has something open there, and names it; `--force`
closes it anyway (what was not saved is lost). An admin can close someone else's side with
`--user <user>`; with `--wait` they are told which of their files are open, and it is ejected by
itself once they close them.

In a file manager, a custom action `hyprseat eject %f` ejects the stick a file is on.

A card in its reader is like a stick here: eject it before you take it out. If you do not, its files
close and what was not written to it yet is lost; the card you put in next is not touched by that, and
opens by itself.

### A stick that does not open

Drives, and `hyprseat media`, say why:

| | |
|---|---|
| **Read only** | It was not ejected where it was used last (pulled out of a seat, too), or it has errors in it. Its files open, but nothing is written on it. [Check it](#check-a-stick) to write on it again: ejecting it now does not change that. |
| **It may need a repair** | It has errors that keep it shut. [Checking it](#check-a-stick) may save what is on it. |
| **A program still has it open** | From before it was ejected all the same, or from before it moved. It opens as soon as that program closes its files, or when it is unplugged and plugged in again. |
| **Not all of its disks are there** | Its filesystem is on several disks (btrfs). It opens once they are all plugged in at the seat. |
| **Write-protected** | It cannot open without writing something on it first. Move its lock switch, then plug it in again. |
| **Restart the computer** | Nothing is wrong with the stick: the computer's system was upgraded, and until it is restarted it cannot open one more kind of drive. |
| **Another kind of drive** | It is made for something Hyprseat does not open: a Mac's disk (APFS, HFS+), a BitLocker one, a disk of a RAID or LVM. Its files may well be fine: plug it into a computer that opens it. |
| **Nothing on it is recognised** | It may be new, encrypted in a way Hyprseat does not know (VeraCrypt), or damaged. |

None of these is an empty stick: formatting erases what is on it.

#### Check a stick

While it is at no seat, and not open on your own desktop either:

- one of Windows (NTFS, exFAT, FAT): on Windows, right-click it, *Properties*, *Tools*, *Check*. On
  Linux, for NTFS, `sudo ntfsfix -d /dev/sdb1`: without `-d` it stays marked, and opens read only
  again;
- one of Linux (ext4, btrfs…): with its own tool, `sudo fsck /dev/sdb1` for ext4.

A Windows computer with *fast startup* on leaves a disk so each time it is turned off: restart it
instead, then eject the disk.

### Encrypted sticks

A stick encrypted with LUKS (as GNOME Disks or `cryptsetup luksFormat` make them) shows as
**locked** in Drives. **Unlock…** asks its passphrase, and then it opens as any stick. It locks
again when it is ejected, when the seat stops, when it moves to another seat or is unplugged: who
gets it next types the passphrase again. If the passphrase is right and what is in it does not open,
it says why, for the same reasons as [any other](#a-stick-that-does-not-open), and goes on saying it
beside **Unlock…**.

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

It says which stick it is, how big and what is on it before it asks. Only that stick is erased: if it
was unplugged, or another one is in its place by the time you answer, nothing is. On a hub, name the
stick, not the hub; in a card reader with more than one slot, leave in only the card to format. A name
has up to 11 letters (16 on ext4, where an accented one counts as two).

It refuses while something is open there. Until it is ready, neither it nor the hub it is on can be
moved or shared, and a seat you stop waits for it, a minute at most. Taken out before that, it is
erased, and has to be formatted again.

A seat's user formats the seat's own stick; a shared one, an admin. exFAT needs `exfatprogs`, FAT32
`dosfstools`.

## Sound

Each screen's sound (HDMI, DisplayPort) **follows its monitor** by default: the seat holding it,
or the admins when no seat does.

```sh
hyprseat audio                      # where each screen's sound goes
hyprseat audio HDMI-A-1 desk        # send it to another seat, until that seat ends
hyprseat audio HDMI-A-1 follow      # back to following its monitor
```

Hyprseat finds a screen's sound by the name its monitor reports. **Two monitors that report the same
name**, as two of the same model do, cannot be told apart while both are connected: neither has
sound, and `hyprseat audio` does not list them. Give the seat headphones or speakers of its own, or
use a different monitor.

A seat without its own sound hears only what is given or shared with it; a microphone likewise.

Where a seat has several outputs, headphones or speakers plugged in there play first, then its
screen, what was sent to it, what is shared with it. Its user can pick another in the panel, and each
keeps its own volume.

On a laptop, a screen on the integrated graphics' ports (often the USB-C ones) has its sound in
the same sound card as the speakers and the microphone. That card stays yours: Hyprseat plays the
seat's sound on that screen's output alone, and only while a seat's user hears it. Meanwhile the
screen's output still shows in your own sound settings; choosing it there plays nothing while the
seat plays (whoever starts first plays).
