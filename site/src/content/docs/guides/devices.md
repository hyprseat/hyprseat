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
