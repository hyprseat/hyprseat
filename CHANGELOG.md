# Changes

## Unreleased

**Seats and the other screens**
- A program at a seat could read, and change, what every other screen shows: the other seats' and your
  desktop's. Now the service has the kernel refuse the reading (a small BPF program), and a desktop
  whose program shows another screen's picture on its own is ended. The admin whose seat it is gets a
  notice, also with the notices to the seats off, and within a day if they were away. After this
  upgrade sign out of the seats once, or restart the computer: of a program left running by who signed
  out before it, the service knows nothing.
- It needs BPF's security module in the kernel (`bpf` in `/sys/kernel/security/lsm`; Arch's kernels
  have it). Without it the seats work as before, and `hyprseat doctor` and the System page say that
  they are not kept apart. New: libbpf, and clang to build.
- When a seat ends, what it left on its screens goes with it: another's picture could stay there, live.
- Your desktop no longer crashes when the kernel refuses a seat its screen, as it does while you are on
  a text console, nor when screens are lent and taken back while you are there, nor when a program asks
  for a VR headset, which now gets it.
- A screen you plug in while a seat's monitor is off no longer takes that seat's place on the graphics
  card. A seat that ends while you are on a text console gives its screens back when you return.
- A screen that your configuration takes back from a seat comes back also when its monitor was switched
  off and on meanwhile: it stayed with the seat until that was stopped.
- When systemd has no room to keep the seats across a restart of the service (an old copy of its unit
  in /etc), the log says so, and what to do.

**What is typed at a seat stays at the seat**
- What is typed at a seat no longer reaches the computer's text console, nor do Ctrl+Alt+F-keys and
  SysRq from a seat's keyboard: only the seat's desktop or login screen hears it, also while the
  service restarts. A key pressed just as a keyboard is plugged in, as the seat starts, or as someone
  signs in or out there, can still reach it, and a seat user who means to can undo this (with code of
  their own in their desktop, or a controller that has ordinary keys): keep signing out of text
  consoles when seats are in use. Controllers still reach games as before.
- A seat user's own code in their desktop could refuse a keyboard, keep its copy of it and read what
  the next person at the seat types, their password included. What a desktop does not take is now
  cut off at once.
- A keyboard or mouse unplugged and plugged in again while the service restarts works at its seat
  again. Before, the seat's desktop refused it.
- Passwords and the passphrases of sticks stay out of core dumps: of the service, the program that
  signs people in, `hyprseat unlock` and, once it has passed a passphrase on, the interface's bridge.
  Nor can other programs of the same account (root's aside) read them from the memory of the last
  two.

**Sticks: Format erased the wrong one**
- With more than one stick on a seat's hub, or another one plugged in meanwhile, Format could erase
  a stick that was not the one named. Now it erases that one or nothing: also when it is pulled out
  or swapped for another of the same model, or its card is changed, while the question is on the
  screen or while it is being formatted. The question says how big it is, where, and what is on it.
  Taken out before it is ready, it is said to be erased and to be formatted again.
- A card taken out of its reader without ejecting it was still taken for the one in there: what was
  not written to it yet went to the next card, which lost its files. Now it closes at once, like a
  stick that is pulled out, and the next card opens as itself. A reader that starts again, as when the
  computer wakes up, has two seconds to find its card, and a disc drive twenty: its files stay open.
- Of two sticks on a hub, each is ejected, unlocked and listed by itself; before, ejecting one
  closed both, and a stick already open was also shown as one to format.
- A stick ejected, pulled out and put back within two seconds opens: it stayed closed, as if it were
  still the one just ejected.
- Moving or sharing a stick or its hub, or signing out, in the middle of a format left it erased
  and without a filesystem. Now it is neither moved nor shared until it is ready, and a seat that
  stops waits for it, a minute at most; so does the service.
- What is plugged into the port of a device that a seat is still waiting for is no longer listed as
  that seat's.
- Format's dialog stays until it is done and says what went wrong; Tab reaches the name too. In
  Drives a reader with no card in it says so, Eject anyway… says all that it closes, and the
  buttons stay inside a small window with large text.
- A name the filesystem cannot have is refused before anything is erased (exFAT takes 11 letters,
  not 15; ext4 16, where an accented one counts as two). A disk of more than 2 TB is formatted to
  its end. A stick made ext4 at a seat can be written on other computers too.
- For scripts: `media` names the drive itself, not the hub or port its seat has; `devices` says a
  drive's disks (`disks`) and what it was given or shared with (`claim`); `format` takes the disk
  that was seen (`disk`). `hyprseat format` says that nothing is plugged in, or that it is a hub,
  before it asks.

**Sticks that do not open**
- An NTFS stick that Windows did not eject opens, to be read only, and Drives says why. Before, it did
  not open at all: the page called it not formatted, next to the button that erases it, and the log
  got a line every two seconds.
- A stick that needs a repair, or of a kind Hyprseat does not open (a Mac's, BitLocker, a disk of a
  RAID), says so on the Drives page, in the panel at a seat and in `hyprseat media`: also when the
  computer's system was upgraded and has to be restarted first, when another of its disks is missing,
  and when nothing on it is recognised. A write-protected one says it is read only, and opens although
  it was not ejected.
- An encrypted stick says why when the passphrase is right and what is inside does not open, and
  `hyprseat unlock` then fails.
- A stick that does not open, or is locked, shows in the panel of the seat it is given to or shared with
  at once. It could take until something else changed.
- An ext4 stick can no longer ask the kernel to stop when it finds an error in it.

**Your desktop keeps what it needs**
- Its last keyboard stays with it in three more cases: two keyboards moved together, one moved while
  a seat that has the other starts, and the one on a hub or a device that is shared (shared devices
  type for nobody). The keys of a gaming mouse no longer count as a keyboard.
- A hub with a half on a port inside the computer is refused, whoever asks. Before, moving or sharing
  it took that port too. With `allow-port` in `policy.conf`, one of the two ports of a USB 3 connector
  is enough, and a device there can be given while its hub is off.
- A seat asked for all the screens of your desktop is refused before any goes. Before, all but the
  last went off, for nobody.
- After one refusal (your only screen, asked for a seat) the service no longer forgets your desktop:
  before, no seat could start until you signed out.

**Seats**
- A restart of the service leaves the seats' screens on. Before, they went off for some seconds, until
  the desktop that lends them was back at it.
- A restart of the service, or a crash, leaves the seats their sound, what you sent to another seat too:
  it is back in a few seconds. Before, whoever was at one heard nothing until they signed out and in
  again; and while the service had a seat's panel open, it took a minute and a half to come back.
- A seat locked from its panel can be unlocked after a restart of the service. Before, its lock screen
  ended with the service, and nobody at the seat could unlock it. The restart of this upgrade still does
  that: first have the seats unlocked that were locked from their panel.
- A restart of the service does not wait for a desktop that hangs. Before, each one at a seat held it up
  ten seconds, and after a minute and a half systemd ended the service, and every seat with it.
- Reloading your desktop's configuration no longer takes back the screens you lent: before, the seats
  on them went dark, and stayed so.
- Signing out of a seat with its screen off, or with nobody signed in at your desktop, no longer ends
  the seat: its login screen comes up when the screen does.
- A desktop at a seat that does not answer for a while (the computer is out of breath, or just back
  from a suspend) goes on when it does. Before, it was closed with all its programs. One that hangs
  for good stops in seconds, however many devices it has.
- A USB 3 hub (a monitor's, a dock's) is two devices to the computer. The seat that has it keeps both
  when one of the two goes off, or the whole hub was off when the seat started: before, its keyboard
  and mouse could go to your desktop. When someone signs out both are plugged again: a webcam on the
  hub no longer stays open to who left.
- A seat whose screen cannot be lent for now asks for it until it has it, and at once when a screen
  comes on: somebody else's session or a text console is in front, as it can be after a suspend, its
  TV is off, or your desktop has no other screen on. Before, it could stay dark until you signed out.
- A TV switched off and on while a text console or another session is in front lights up again at its
  seat. Before, it stayed dark.
- A seat's login screen that ends by itself is started again, up to three times in a minute: before,
  the seat ended. A desktop that crashes just as its screen goes, or as the computer wakes, leaves its
  seat at the login screen too.
- When someone signs out, the sticks on the seat's hub are closed before the hub is plugged again:
  before, what was written to them last could be lost.
- Who gives a device to a seat that is ending hears so at once, and whoever asks something of a seat
  that is stuck hears so within a minute or two: before, the request waited for as long as it took.
- Should the service end in the middle of moving a device to a seat, the device works at your desktop
  again once the service is back. Before, it worked nowhere.
- On a projector, or a TV, that does not give its size, everything was twice as large: at 1024×768 a
  seat had room for half a window. Now its scale is 1, or 2 on a 4K one.
- A seat whose desktop ends as it starts has not started, and you are told why. Before, the app and
  `hyprseat start` said that it ran. A screen whose graphics card only shows pictures, as a USB dock's
  (DisplayLink), cannot have a seat.
- A program that runs out of memory no longer ends every seat with it.
- Sound at a seat has the priority it has on your desktop: it no longer breaks up when the computer
  is busy. When its user's PipeWire starts over, the sound comes back; before, the seat stayed silent
  until they signed out.
- What is plugged in at a seat plays first, then the seat's own screen, then what is sent to it or
  shared with it, until its user picks another. Before, which of the last three played could change at
  each sign-in.
- Each output at a seat keeps its own volume. Before, they all had the one set last: headphones could
  come back as loud as the TV. After this upgrade each starts once at full volume: set them again.
- One user's sound holds up nobody else's. Before, a program of theirs could keep every seat's sound,
  and signing in and out, waiting.
- A setup you apply that gives a seat a device now shared ends the share first. Before, its seat did
  not start, the first time.
- A setup that starts by itself waits up to two minutes for a screen still off, then tells you which
  seat did not start, and why. A seat starts although the hub with its keyboard is not on yet. Before,
  that seat stayed off, and only the log said so.

**Bluetooth keyboards and mice**
- One that is paired with the computer can go to a seat before it is turned on: admins find it in
  the app and in `hyprseat devices`, as off, and it goes to its seat when it connects. Two of the
  same name are told apart by their address.
- A seat's Bluetooth device that is not connected is said to be off, no longer unplugged; one that is
  not paired any more is said so.
- The main seat's last Bluetooth keyboard and mouse stay with it while they are asleep, too.
- Of what BlueZ keeps the service reads a device's name and kind, never the keys of its pairing. Seat
  users do not see the devices that are off and no seat has; `hyprseat report` leaves them out.

**Signing in at a seat**
- A session at a seat has what one at the computer's own login screen has: your language, or the
  computer's (programs and dates were in English at every seat), what your shell sets at login
  (`PATH`, flatpak's applications, `umask` and limits), your home as the folder terminals open in.
- When a login is refused, the service's log says why, and so does the login screen if its theme
  shows messages (Plasma's Breeze does not): too many wrong passwords, and for how long; an account
  that has expired, whose password must be changed, or that has none.
- GNOME's keyring opens with the login, and so does KDE's wallet in Hyprseat's desktop. With a
  Hyprland configuration of your own, KDE's needs one more line in it: the guide on seats has it.
- A login has two minutes, for a finger on a reader or a second factor, and the seat goes on
  meanwhile. Before, the seat did nothing else until it ended, and after 30 seconds it refused even
  the right password, without a word.
- Whoever has a Hyprland configuration of their own gets it at a seat, also when their home opens
  with the login, or when `XDG_CONFIG_HOME` or `HYPRLAND_CONFIG` says where it is. An old
  `hyprland.conf`, which Hyprland no longer reads, no longer keeps Hyprseat's desktop from them.
- Who is already using another seat is told so after their password, not to anyone who types their
  name.
- A desktop that hangs is ended in a few seconds when its seat stops, with whatever its user had
  opened: some of it could go on running with nobody there.

**Installing and upgrading**
- The packages bring uwsm, which starts the **Hyprland (Hyprseat)** session, pipewire-pulse, the
  seats' sound, and libnotify, which shows the notices. Before, on a computer without the first two,
  that session did not start and the seats were silent. An install from source says when one of those
  two is missing.
- When pacman refuses a system upgrade because of a library Hyprseat was built with, the guide has the
  two commands that get it through (Troubleshooting).
- Going from `hyprseat` to `hyprseat-git`, or back: the new package prints the commands that put back
  the policy, the services and the login screen.
- No debug package any more: yay installed it too, eight times Hyprseat's size. An old one goes with
  `sudo pacman -Rns hyprseat-debug` (or `hyprseat-git-debug`).
- bash, zsh and fish complete every option of `hyprseat`, and whole names: a device's (its Bluetooth
  address, what follows the first colon of a USB one) and a setup's with spaces in it. fish offers
  each word in its place.
- `hyprseat doctor` and pacman's hook say so when Hyprseat's Hyprland does not start for a lost
  symbol, and when its `hyprctl` does not start, which the login screen lends through. pacman guards
  hyprctl's libraries too (hyprwire, readline).
- For a desktop started without systemd, `hyprseat doctor` gives the line that Hyprland's configuration
  takes now. Before, it gave one that kept all of `hyprland.lua` from loading.
- With `sudo`, `hyprseat doctor` speaks of you, not of root, and a start says to ask without it.
  Before, both said that root is not an admin.
- Hyprseat works without the stock `hyprland` package: it finds the `hyprctl` its own compositor
  brings.
- From source, a newer compositor installs over the old one, and the uninstall keeps `/etc/hyprseat`
  and says how to remove it. `build-compositor.sh` with a kept directory builds the release and the
  patches it says, for the libraries the system has now.
- The service starts on a computer without any sound card.

**What a seat user may do to the computer**
- A seat's user could have the service open any file of the computer to the account the seats' sound
  runs as, the policy too: the service would then not start again. Now it opens to it that user's
  own PipeWire, and nothing a link leads to.
- Whoever a stick is no longer shared with, or who ejected it, could keep it open by mounting something
  of their own over their folder. After a crash of the service, a mount with a name in another encoding
  left every stick open to who had it before.
- No account can keep the others from the service, and who has too many connections open is told so.
  Before, one with a thousand of them left it deaf, to admins too, and with every seat's stick closed
  under who was using it; and a home or a program at a seat that never answered, or a line without an
  end, could stop part of it or fill the computer's memory.
- An encrypted stick can no longer keep the computer busy for hours, with all its memory: how much
  work its passphrase takes to try is written on it. Now that has a minute and a half and 1 GB, one
  passphrase at a time for each person.
- A seat's keyboard layout is told to admins and to who sits there; `hyprseat recover` is for admins.
- On an Arch with no `/etc/dbus-1/system.d`, as a new install is, seat users could still reach
  Bluetooth: the service makes the directory now. `hyprseat doctor` fails, and names the file, when
  what keeps seat users off the computer is missing, changed, or not read by the system bus.

**The login screen**
- What is set to start with everybody's desktop (`systemctl --global enable`: a bar, Hyprseat's own
  icon) no longer starts on the login screens too, the computer's and the seats'.
- `hyprseat login-screen on` and `off`, Settings and the guide say when the change counts: once SDDM or
  the computer restarts, or from the second sign-out.
- `login-screen on` is refused where SDDM is not the display manager, and says how to use it. Where
  another one took SDDM's place while it was on, `hyprseat login-screen`, `hyprseat doctor`, Settings
  and the panel say that it lends nothing.

**The interface**
- The window is never larger than the screen it opens on. Before, its edges were cut where the screen
  is lower than 780 pixels: a laptop with 1366x768, or Full HD at 150%.
- In a small window, on a 1024x768 screen or with the largest text, every page and question is all
  there: one column, the buttons under the title, a long question that scrolls between its title and
  its buttons. Before, words and buttons ran out at the right, or over each other. So with the
  launcher of Hyprseat's own desktop, whose last lines were under the screen's edge.
- **Restart** asks first when somebody is at the seat, since what is open there closes. Before, one press
  ended their desktop.
- **Save what runs now** works where a seat's screen has sound, and keeps what you typed when it is
  refused. Before, it was, unless you unticked the sound of every screen.
- **Show** (and `hyprseat show`) puts a seat's name on any screen. Before, on many it never came up:
  Full HD at scale 1 is one.
- Press-a-key (and `hyprseat identify`) hears a device plugged in, or turned on, while it waits.
- The search says which device a move is about, by its port or address.
- **Move** opens its list of seats where all of it is in the window, and scrolls it when they are more
  than fit. Before, the last rows' opened under the window's edge.
- **Open** finds a stick's folder whatever its name has in it: a `#` or a `%`, too.
- With two admins signed in, each with their own colours, the seats' stay as the last one has them.
  Before, the two interfaces went on changing them back.
- A device's name is shown as it is, never as markup; so is a file's in a notice.
- The devices a new seat may take keep the keyboard's place in the list while it is looked at again.
- **Icon and panel at sign-in** can be turned off, for you alone, and stays off. Before, it went back on
  by itself.
- The scales of a screen follow the language chosen for the app: in English 1.25, whatever the
  computer's language.
- The main seat's row names all its kinds of devices, without cutting the last.
- A screen reader reads all there is on a page: titles, states, what the rows say. Before, it was
  told the buttons and little else.
- The panel and the icon cost next to nothing while nobody looks at them. Before, they started a
  dozen programs every two seconds to ask who was signed in; now the system tells them.

**For contributors**
- `tests/e2e/vm/run.sh` runs the end-to-end tests and the interface's in a clean Arch Linux virtual
  machine: no test accounts or kernel modules on your computer. GitHub runs them so at each push to
  `main`.
- For maintainers: `scripts/release.sh` goes on from where it stopped, and wants the end-to-end tests
  green as well as the CI: it waits for both before it tags.

**Documentation**
- The site and the README show the interface, in English and in Italian. The quick start follows the
  New seat steps as they are now, and the pages say who may do what.

## 1.0.0-beta.1 — 2026-12-23

**A restart keeps the seats**
- Restarting the service (`sudo systemctl restart hyprseatd`, as an upgrade asks) no longer ends
  the seats: whoever works at one keeps their desktop, screens, keyboard and mouse, or their login
  screen, and the new service takes the seat over. A crash keeps them too: systemd starts the
  service again. `systemctl stop`, an uninstall and turning the computer off still end every seat
  first. Sound has a short gap, sticks are mounted again, shares end. The upgrade to this version
  still ends them, once: the old service cannot hand them over.
- memory.json and setups.json say which layout they are in. One written by a newer Hyprseat is left
  as it is after a downgrade, not written over.

**Privacy between seats**
- Who is not an admin sees, of the seats that are not theirs, only the name, the number and colour,
  and whether someone is in: not who, nor their screens and devices. The service leaves it out of
  what it answers (`status`, `outputs`, `devices`), not only the interface: `hyprseat status` says
  "free" or "in use", the Seats page "Free" or "In use", and such a seat does not open.
- The setups say who sits where: they are the admins'. The Setups page is theirs, and
  `hyprseat setups` tells anyone else so.
- The People page and the search no longer tell a seat user where the others are, and
  `hyprseat show` on another seat's screen no longer names that seat.
- Linux itself still tells any local account who is signed in where (`loginctl`, `who`): Hyprseat
  hides what it tells.

**What a seat user may do to the computer**
- Seat users can no longer change the computer for everyone: its network, disks, software and
  firmware, power profile, clock and smart cards ask for an admin's password; switching the
  computer's consoles, taking its power key and choosing the next boot are refused, like suspending
  it. An admin gives one back with a rule of their own before Hyprseat's (`49-local.rules`).
- Seat users can no longer reach Bluetooth, where anyone could pair, connect or forget the
  computer's devices: Hyprseat writes a bus policy for them beside its polkit rule, and removing
  Hyprseat removes it. Pairing stays the admins'.
- Garbled or oversized requests to the service are refused as such, with tests that feed it
  thousands. CI checks the dependencies with cargo-deny: known vulnerabilities, licences, sources.

**Bluetooth keyboards and mice**
- Bluetooth keyboards and mice, paired from your desktop, can go to a seat: `bt:<address>` wherever
  a device goes (`start --device`, `assign`, `unassign`, `identify`, the app). `hyprseat devices`
  lists them while they are connected, with their battery; they stay the seat's when they connect
  again. Moving one keeps the connection: its driver takes it again, so what had it open stops
  receiving from it. Your desktop's last keyboard or mouse stays here, Bluetooth too.
- `hyprseat report` writes what to attach to a bug report: versions, `doctor`, graphics cards, the
  USB tree and Bluetooth devices, counts of seats and setups, the service's last log lines. Account
  names, home folders, the computer's name and hardware addresses are replaced; serial numbers are
  never read.

**The interface**
- The Seats page opens on the room: the computer's screens drawn where the desktop has them, each
  seat's in its colour with its number, name and who sits there. A free screen is dashed, a seat
  waiting for its screen dashed in amber; picking a screen lights it.
- Under the room, one calm row per seat: who sits there, the devices in words, the state in grey.
  Only a seat waiting for its screen, stopping or not responding gets a coloured label. Past eight
  seats the list comes first, under a strip of the room.
- Someone at a seat sees their own seat in full and, of the others, the number, colour, name and
  whether it is free; their sidebar has their seat and their drives, and so does the search.
- The quick panel: sentence-case headings, the setup as a segmented choice, a ⋯ menu per seat, Lend
  and Take back alike, the login screen named once, by its switch, and New seat… as a quiet button.
- The sidebar counts only System's problems. DESIGN.md says how the interface is drawn: the button
  looks, corners, type, spacing, seat colours, and colour only for exceptions.
- On the Devices page, tick several devices and move them, give them back to the main seat or share
  them from one bar, with one Undo. The Share dialog takes several devices: a seat where they differ
  keeps what each has.
- Buttons come in four looks: main, tonal, quiet and destructive. A disabled one keeps its text
  readable on a dashed outline, instead of fading to a third of its contrast.
- The new seat's steps show each step's whole name, and the keyboard step's pulse stays in its card.
- Notices and the "service not responding" banner no longer hide a page's last row: the page
  scrolls past them.
- Drives are called drives everywhere. The seat page wraps long lines instead of cutting them, and
  its keyboard button says "Keyboard layout…".

**API v1**
- The service's API only grows from here: ops and fields are added, never removed or changed. What
  the service sends is read leniently (a client ignores a field it does not know), what it is asked
  strictly; the service's reference page says so.

**Releases and upgrades**
- A pacman hook warns when an upgrade, such as a forced one, leaves Hyprseat's Hyprland unable to
  start, and names the missing library, before the next boot finds the seats and the login screen
  without it.
- The -git package's version follows beta and release-candidate tags (`1.0.0beta.1.r0.g…`).
- `scripts/release.sh <version>`: a release in one command, from the version bump to the AUR
  packages; `--dry-run` shows every step and what it would change, and does none.

## 0.3.3-alpha — 2026-12-23

- The two packages of 0.3.2-alpha could not be installed together: the desktop session's new
  starter had the name of the seats' session helper (`hyprseat-session`). It is now
  `hyprseat-start-hyprland`, and a test fails when the two packages install the same program.

## 0.3.2-alpha — 2026-12-23

Its packages conflict with each other: use 0.3.3-alpha.

**Ready for a desktop PC**
- Your desktop keeps its last keyboard and mouse, as it keeps its last screen: no seat can take
  them, so a PC with no built-in keyboard never locks you out. The Devices page marks them "Stays
  here", the new seat's keyboard step says why.
- The troubleshooting page said `allow-port` lets a port the firmware calls fixed: it lets one the
  firmware says nothing about, common on desktop PCs; a fixed one takes a hub.

**Surviving a system upgrade**
- `hyprseat-compositor` (and `-git`) depends on the libraries it links by soname
  (`libdisplay-info.so=4-64`), so pacman refuses an upgrade that would take one away instead of leaving Hyprseat's Hyprland
  unable to start. That happened with libdisplay-info 0.4: the login screen did not come up.
- The login screen falls back to the system's Hyprland, else SDDM's weston, when Hyprseat's cannot
  start: a login screen that lends no screens rather than none.
- `hyprseat doctor` names the library Hyprseat's Hyprland misses.
- The **Hyprland (Hyprseat)** session starts the system's Hyprland, with your configuration, when
  Hyprseat's cannot start: your desktop, lending nothing, instead of a session that ends at once.
- Removing the packages also removes the polkit rule hyprseatd wrote from its policy.

**A desktop for someone without their own**
- Whoever signs in at a seat without a Hyprland configuration gets Hyprseat's desktop, barebone:
  Super+Space the apps (a launcher of the interface's, open at sign-in), Super+Enter a terminal
  (Settings → Terminal, `hyprseat settings terminal`; else the first installed), Super+B their
  browser, the usual window and workspace keys, Super+Shift+E to sign out. Hyprland's example
  configuration (kitty, dolphin, hyprlauncher) is no longer written in their home.
- The login screen and that desktop type with the computer's keyboard layout (localectl), not
  always US: a password is typed as on the console.
- Super+L locks it (with hyprlock).

**Small things that were missing**
- Encrypted sticks (LUKS): locked in Drives, **Unlock…** (or `hyprseat unlock`) asks the
  passphrase and it opens as any stick; it locks again when ejected, when the seat stops, when it
  moves or goes. The passphrase reaches cryptsetup on its standard input only.
- **Format…** (or `hyprseat format`): a seat's user erases their stick and makes exFAT, FAT32 or
  ext4 on it, named; refused while something is open there.
- **Show** on a free screen: the service lights it a moment with its name (drawn straight on it,
  through a lease from the desktop, as nobody), so that you know which one is the projector
  before giving it to a seat. A seat that takes it meanwhile ends the show.
- A seat's keyboard layout: `hyprseat keyboard <seat> <layout> [<variant>]`, or **Keyboard…** under
  its devices, for a guest with another keyboard. It holds at its login screen and in Hyprseat's
  desktop, at once; a user's own Hyprland configuration keeps its own.
- `hyprseat doctor` says what an upgrade left running an older version (the service, the
  interface, your desktop's Hyprland) and how to restart it; a rebuild that changed nothing in a
  program is not counted.
- The shell completions (bash, zsh, fish) know `notices`, `settings`, `colour` and `layout`; a test
  now fails when a command is missing from them or from the man page.

**A seat's layout at its login screen**
- A seat's kept layout (scale, rotation, place, mode) is put at its login screen too, not only once
  someone signs in: a rotated or scaled screen shows the login screen the way it will show the
  desktop.

**A monitor's sound on the integrated graphics' ports**
- A seat's screen on a laptop's integrated graphics (an Intel USB-C port) now brings its sound to
  the seat, as one on the NVIDIA card's ports did. That sound card is also the laptop's speakers
  and microphone, so it stays the desktop's: the audio broker plays on that screen's output alone,
  and only while the seat's user hears it.

## 0.3.1-alpha — 2026-12-17

**Where a seat's screens go**
- `hyprseat layout`, and **Layout…** on a seat's page: drag a seat's screens where they are on the
  desk, and pick each one's scale, rotation, resolution and refresh rate. Kept by seat; applied in
  the desktop of whoever signs in there, again when a screen is plugged in and when their Hyprland
  configuration is reloaded. Admins and the seat's own user may change it.
- A screen the user's own Hyprland configuration places stays theirs, shown locked. Hyprland
  patch 0009 adds `hyprctl monitorrules`: the monitor rules, whether the configuration said each,
  and the monitors each matches.

**A screen taken back goes where it was**
- When a screen is lent, the desktop's other screens that Hyprland places itself move up into its
  place. Taken back, they go back where they were, and it comes back where it was; only if
  something else is there now does Hyprland place it. Before, it came back on top of another
  screen (Hyprland's overlap warning), or in another order.
- Taking back a screen no longer pushes the screens Hyprland places itself after it (a laptop panel
  ended right of every other screen), and the screens Hyprseat moves keep everything their own
  rule says: bit depth, colours, VRR, not only mode, position, scale and turn. Hyprland patch 0010
  adds `inherit = true` to `hl.monitor`: a rule given at runtime starts as the one the screen has.
  Seats' layouts use it too.
- Lending or taking back a screen no longer slides the desktop's other screens (and their windows)
  to new places and back: they stay where they are.
- A screen lent after another took that one's workspaces with it: taken back, it pulled them off
  the first one, which came back on a new empty workspace. Each screen now takes back only its own.

**Seats on two graphics cards**
- A seat's screens can be on different graphics cards: on a hybrid laptop, one on Intel's ports and
  one on NVIDIA's. The desktop lends each card's screens in a lease of that card; the seat's
  compositor drives them all, one card drawing and the others showing its picture through a copy.
  A card's screens can go back to the desktop and come again while the others stay.
- Aquamarine patch 0012: a supervised session drives several cards (`DRM_DEVICE` names a card's
  slot; `HELLO` says the compositor can). The lease agent holds a lease per card, and its messages
  name the card. `start` no longer refuses screens on different cards, nor the app.

## 0.3.0-alpha — 2026-12-17

**A new interface** (Quickshell, in the colours of your desktop), in place of the GTK app
- A window: seats, screens, devices, drives, setups, people, the system, settings; a quick panel by
  your bar (attached to Caelestia's), opened from the tray icon or Super+Alt+P; the service's
  notices as the desktop's notifications; a first start that walks through what is needed.
- A seat's screens show its number, name and colour while it starts, at its login screen and as it
  ends, instead of black; a seat whose compositor hangs says "Not responding".
- Its shortcuts and window rules are added to Hyprland while it runs, never written into a
  configuration; `hyprseat pieces` prints them for those who want them in theirs.
- `hyprseat doctor` also checks Hyprland's integration and the panel's start.
- `hyprseat-app` now opens the interface (`--page`, `--seat`, `--panel`, `--background`) and is its
  bridge to the service; it needs Quickshell, no more GTK or libadwaita.

**Sturdier** (M8)
- A seat starts in about 1.4 s and stops in 1.5 s: the ports it takes are replugged together.
- Back from a suspend, every seat restores its screens by itself, once your desktop has the
  graphics card again; screens the console moved to other outputs during the suspend are sorted
  out first.
- A screen the kernel keeps refusing (a console switch, a suspend) no longer makes a compositor
  retry at full speed: the retries are spaced out up to a second, and nothing is drawn meanwhile.
- `start` refuses screens on two graphics cards with a clear message; the app does not offer them.
- The service creates `/run/udev/rules.d` itself (it failed on a fresh boot without it).

**Documentation and packages**
- A guide, in English and Italian: https://hyprseat.github.io/hyprseat/. The app's Guide opens
  it, in its language.
- Packages for Arch Linux (AUR): `hyprseat` from the releases and `hyprseat-git` from main, each
  with its patched compositor (`hyprseat-compositor`, in `/opt/hyprseat`).
- A daily check of Hyprland's and Aquamarine's releases: whether the patches still apply and
  build, in an issue labelled `upstream`.

**Fixed**
- After a resume from suspend the laptop panel could stay black (input and the lock screen still
  working) until logging out: when the driver refuses to restore a screen, the compositor now turns
  it off and lights it again. Logging out of that state no longer crashes the compositor.

## 0.2.0-alpha — 2026-12-16

**Devices of every kind, given or shared**
- A seat takes a device, a whole hub, or a port (whatever is plugged in there, now and later);
  `assign` moves one to a running seat, even in use.
- `share` gives a device to several seats at once, the admin's own desktop too (`seat0`): sound
  cards and microphones in each one's audio, webcams, security keys, USB sticks (read-only for
  some, with `:ro`).
- USB sticks are mounted for their seat's users in `/run/media/<user>`; `eject`, `mount`, `media`.
- A system sound broker (PipeWire as `hyprseat-audio`): each seat hears only what is its own; a
  monitor's HDMI sound follows its seat, or goes where `audio` sends it.
- A seat may have several monitors: it runs on those plugged in and takes the others as they come.

**The app**
- `hyprseat-app`: seats, devices (picked by using them), drives, sound, people, the system, saved
  setups; English and Italian.
- The seat user's panel: their sticks, Eject, Lock, Sign out; it shows itself when a stick comes
  in. A tray icon (StatusNotifierItem) opens it, the app and its settings.
- Settings: language, size (90% to 200%), colours, the tray icon; for admins, the login screen.
- Setups: what runs, saved to come back to, by hand, with your session, or when their screens are
  on.
- `identify` (a device named by using it), `show` (a seat's name on its screens), `watch`.

**The screens' owner**
- The login screen lends screens: SDDM's login screen can run on Hyprseat's compositor, so that
  seats keep their screens while nobody is signed in (`hyprseat login-screen on`, or Settings).

**Installing**
- `scripts/build-compositor.sh` builds the patched Aquamarine and Hyprland; `scripts/install.sh`
  installs Hyprseat with its services, accounts (`hyprseat-audio`, `hyprseat-greeter`), launcher
  entries, a man page and shell completions.

**Other**
- The service's refusals reach the app in its language.
- `hyprseat help`, `--version`.
- A thread of the service that panics restarts the whole service, which recovers from the real
  state.

## 0.1.0-alpha — 2026-12-15

First public alpha.
- A monitor of your running Hyprland desktop lent to a seat (a DRM lease, through a small
  Hyprland patch), on the same GPU, without logout; given back where it was.
- Seats run their own compositor under supervision (an Aquamarine patch): they survive losing the
  lease and get the screen back.
- Login screens on seats (SDDM's greeter), login and logout through PAM, each user in a logind
  session of their own.
- Input isolated per seat by USB port and device, restored without unplugging.
- Seat users cannot suspend or power off the computer; suspend and resume with seats running.
- The `hyprseat` command line: `start`, `stop`, `status`, `devices`, `lend`, `reclaim`, `recover`,
  `doctor`, `policy`.
