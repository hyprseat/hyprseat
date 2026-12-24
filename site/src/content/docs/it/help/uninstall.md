---
title: Disinstallare
description: Togliere Hyprseat, e cosa resta.
---

Prima ferma le postazioni (`hyprseat status`, `hyprseat stop <postazione>`) e rimetti i tuoi
schermi (`hyprseat reclaim <output>`).

Dai pacchetti AUR:

```sh
sudo pacman -Rns hyprseat hyprseat-compositor   # o hyprseat-git hyprseat-compositor-git
```

Togliendoli si spengono prima la schermata d'accesso e i servizi, e si tolgono la regola polkit e
la policy del bus. Se ne va anche la policy (senza la `n` di `-Rns`, pacman la mette da parte).
Ciò che resta è [qui sotto](#cosa-resta).

Dai sorgenti:

```sh
sudo scripts/install.sh uninstall       # Hyprseat: servizio, comandi, interfaccia, servizi utente
sudo scripts/dev-install.sh uninstall   # il compositor con le patch e i file di sistema
```

## `install.sh uninstall`

- spegne prima [la schermata d'accesso](/hyprseat/it/guides/login-screen/), così SDDM non resta mai
  puntato su un compositor che non c'è più;
- disabilita e toglie `hyprseatd.service` e i servizi utente `hyprseat-provide` e
  `hyprseat-panel`;
- toglie comandi e aiutanti da `/opt/hyprseat/bin` e i loro collegamenti in `/usr/local/bin`,
  l'interfaccia (`/etc/xdg/quickshell/hyprseat`), le voci del launcher, l'icona, le pagine man e i
  completamenti.

## `dev-install.sh uninstall`

- toglie `/opt/hyprseat` (Hyprland e Aquamarine con le patch) e la sessione
  **Hyprland (Hyprseat)**;
- toglie i servizi PAM (solo se sono i file che aveva installato), la regola polkit, la policy del bus
  e `/etc/sysusers.d/hyprseat.conf`;
- tiene la policy (`/etc/hyprseat`).

## Cosa resta

- Dai sorgenti, la policy (`/etc/hyprseat`): i tuoi admin, gli utenti delle postazioni e le porte
  permesse, come li trova la prossima installazione. `sudo rm -r /etc/hyprseat` la toglie.
- Gli account di sistema `hyprseat-audio` e `hyprseat-greeter`: i loro uid possono possedere file.
  `sudo userdel hyprseat-audio && sudo userdel hyprseat-greeter` li toglie.
- `/var/lib/hyprseat` (setup salvati e ciò che il servizio ricordava); toglilo a mano.
- Nella home di ognuno, `~/.config/hyprseat` (le sue impostazioni) e `~/.local/state/hyprseat` (dove
  stavano gli schermi che ha prestato, le ultime postazioni fermate). Per chi ha spento **Icona e
  pannello all'accesso**, anche il collegamento `~/.config/systemd/user/hyprseat-panel.service`.
- Se yay ha installato la 1.0.0-beta.1 o una versione precedente, il suo pacchetto di debug:
  `sudo pacman -Rns hyprseat-debug` (o `hyprseat-git-debug`).
- Il tuo Hyprland normale e la tua configurazione, che Hyprseat non ha mai cambiato.

Esci da **Hyprland (Hyprseat)** prima di togliere il compositor, ed entra nella sessione
**Hyprland** normale. Se la schermata d'accesso prestava gli schermi, dopo riavvia il computer: SDDM
torna alla sua quando riparte.
