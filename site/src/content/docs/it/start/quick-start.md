---
title: Avvio rapido
description: Una prima postazione, dalla riga di comando o dall'app.
---

## Dalla riga di comando

```sh
hyprseat doctor                     # 1. cosa manca (non cambia nulla)
hyprseat devices                    # 2. i dispositivi USB e le porte che puoi dare via
hyprseat lend HDMI-A-1              # 3. togli un monitor dal tuo desktop, per le postazioni
hyprseat start tv --output HDMI-A-1 --device 3-7:1532:0098 --device 3-10   # 4. una postazione
hyprseat status
```

Ora la TV mostra una schermata d'accesso. Il mouse sulla porta `3-7`, e qualunque cosa sia
collegata alla porta `3-10`, funzionano lì e da nessun'altra parte. Qualcuno accede e ha il suo
desktop Hyprland.

```sh
hyprseat stop tv
```

chiude la postazione. I suoi dispositivi tornano a te; la TV resta libera per la prossima
postazione. `hyprseat reclaim HDMI-A-1` la rimette sul tuo desktop.

:::tip[Quale dispositivo è quale]
`hyprseat identify` aspetta un tasto, un clic o un movimento e nomina il dispositivo da cui è
arrivato. Non legge cosa premi.
:::

## Dall'app

Aprila con `hyprseat-app`, con la sua icona nel tray della barra, o con **Super+Alt+H**.

1. **Nuova postazione**: dalle un nome.
2. Scegli i suoi schermi.
3. Scegli tastiera e mouse usandoli: premi un tasto sulla tastiera, muovi il mouse.
4. Avvia. Lo schermo della postazione mostra numero, nome e colore mentre parte, poi la schermata
   d'accesso.

La scheda della postazione in **Postazioni** la ferma, le sposta dispositivi o apre la sua pagina.

## E poi

- [Concetti](/hyprseat/it/start/concepts/): cosa sono una postazione, un lease e un claim.
- [Dispositivi](/hyprseat/it/guides/devices/): condividere cuffie, webcam, una chiavetta.
- [Setup](/hyprseat/it/guides/setups/): salvare ciò che gira, perché torni da sé.
