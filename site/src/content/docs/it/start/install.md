---
title: Installazione
description: Cosa serve a Hyprseat, e come compilarlo e installarlo.
---

## Arch Linux: da AUR

```sh
yay -S hyprseat          # le release; o hyprseat-git, il branch main di Hyprseat
```

Ognuno porta il suo compositor con le patch (`hyprseat-compositor`, o `hyprseat-compositor-git`):
Hyprland e Aquamarine con le patch di Hyprseat, in `/opt/hyprseat`, accanto al tuo Hyprland, che
resta com'è. Compilarlo richiede qualche minuto. Poi:

```sh
sudo systemctl enable --now hyprseatd
sudo hyprseat policy add admin $USER            # gestisci tu le postazioni
sudo systemctl --global enable hyprseat-provide hyprseat-panel
```

Esci e scegli **Hyprland (Hyprseat)** in SDDM. È il tuo Hyprland, con la tua configurazione, sul
compositor con le patch; la sessione normale resta lì come via di ritorno.

Il pacchetto installa gli stessi file di [un'installazione dai sorgenti](#cosa-fa-linstallazione),
nelle cartelle del sistema (`/usr`, `/etc`), e conserva negli aggiornamenti la policy
(`/etc/hyprseat/policy.conf`) e i servizi PAM. Da solo non abilita nulla: lo fanno i tre comandi
qui sopra. Toglierlo spegne prima [la schermata d'accesso](/hyprseat/it/guides/login-screen/).

## Dai sorgenti

### Cosa serve

- **Un compositor con le patch**: Hyprland 0.57 e Aquamarine 0.16 con la serie di patch in
  [`patches/`](https://github.com/hyprseat/hyprseat/tree/main/patches) (pubblicate anche come
  branch `hyprseat/*` dei fork `hyprseat/Hyprland` e `hyprseat/aquamarine`). Viene compilato per
  `/opt/hyprseat`, accanto al tuo Hyprland, che resta com'è.
- SDDM e il suo greeter (`sddm-greeter-qt6`), polkit, systemd-logind, PipeWire.
- Un toolchain Rust e ciò che serve a compilare Hyprland (su Arch: le dipendenze di build del
  pacchetto `hyprland`: cmake, ninja, hyprutils, hyprlang, hyprcursor, hyprgraphics,
  hyprwayland-scanner, hyprwire).
- Per l'interfaccia: Quickshell 0.2 o più recente e il font Material Symbols
  (`ttf-material-symbols-variable` su Arch). Per lo schermo di una postazione mentre parte e si
  chiude: pango e cairo.
- Gli schermi di una postazione vengono da una sola scheda video. Su un portatile con due schede
  (Intel e NVIDIA), `hyprseat outputs` mostra quale porta sta su quale.

### Compilare e installare

```sh
git clone https://github.com/hyprseat/hyprseat && cd hyprseat
scripts/build-compositor.sh ~/hyprseat-stage          # Aquamarine e Hyprland con le patch (come te, qualche minuto)
sudo scripts/dev-install.sh install ~/hyprseat-stage  # in /opt/hyprseat, più la sessione "Hyprland (Hyprseat)"
sudo scripts/install.sh                               # compila e installa Hyprseat, con i suoi servizi
```

Poi esci e scegli **Hyprland (Hyprseat)** in SDDM. È il tuo Hyprland, con la tua configurazione,
sul compositor con le patch. La sessione normale resta lì come via di ritorno.

### Cosa fa l'installazione

`install.sh`:

- mette il servizio, la riga di comando e i loro aiutanti in `/opt/hyprseat/bin`, con `hyprseat`
  e `hyprseat-app` collegati in `/usr/local/bin`;
- mette l'interfaccia in `/etc/xdg/quickshell/hyprseat`;
- abilita `hyprseatd.service` e due servizi utente per tutti, che partono con una sessione
  Hyprland sotto uwsm: `hyprseat-provide` (presta i tuoi schermi alle postazioni) e
  `hyprseat-panel` (l'icona nel tray e il pannello). Senza uwsm, metti `hyprseat-app --background`
  nel tuo avvio automatico;
- crea due account di sistema: `hyprseat-audio` (il broker dell'audio) e `hyprseat-greeter` (le
  schermate d'accesso delle postazioni);
- ti rende admin di una nuova policy (`/etc/hyprseat/policy.conf`);
- aggiunge i servizi PAM `hyprseat` e `hyprseat-login`, le pagine man (`man hyprseat`,
  `man hyprseatd`) e i completamenti della shell (bash, zsh, fish).

Non cambia nessuna tua configurazione: né i file di Hyprland, né la configurazione di SDDM.

## Chi può sedersi a una postazione

Chi usa una postazione accede con un normale account di questo computer, aggiunto come utente
delle postazioni: nell'interfaccia, **Persone**, oppure

```sh
hyprseat policy add user alice
```

Un utente delle postazioni non è mai root e mai admin. Vedi
[Concetti](/hyprseat/it/start/concepts/#la-policy).

## Controllare

```sh
hyprseat doctor
```

dice cosa serve a una postazione e cosa manca, senza cambiare nulla.

## Lingua

L'interfaccia parla inglese e italiano: quella del tuo locale (`LANG`, `LANGUAGE`), o quella scelta
nelle sue Impostazioni.
