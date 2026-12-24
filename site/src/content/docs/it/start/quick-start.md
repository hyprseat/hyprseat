---
title: Avvio rapido
description: Una prima postazione, dalla riga di comando o dall'app.
---

## Dalla riga di comando

```sh
hyprseat doctor                     # 1. cosa manca (non cambia nulla)
hyprseat policy add user alice      # 2. un account che può sedersi a una postazione (non un admin)
hyprseat devices                    # 3. i dispositivi USB e le porte che puoi dare via
hyprseat lend HDMI-A-1              # 4. togli un monitor dal tuo desktop, per le postazioni
hyprseat start tv --output HDMI-A-1 --device 3-7:1532:0098 --device 3-10   # 5. una postazione
hyprseat status
```

Ora la TV mostra una schermata d'accesso. Il mouse sulla porta `3-7`, e qualunque cosa sia
collegata alla porta `3-10`, funzionano lì e da nessun'altra parte. `alice` accede con la password
del suo account e ha il suo desktop Hyprland. Un account che non hai aggiunto viene rifiutato, anche
il tuo: un admin non si siede a una postazione.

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

Aprila con `hyprseat-app`, con la sua icona nel tray della barra, o con **Super+Alt+H**. Prima di'
chi può sedersi a una postazione: in **Persone** scrivi il nome utente di un account di questo
computer, o sceglilo sotto, lascia scelto **Utente** e premi **Aggiungi**. Poi **Nuova postazione**:

1. **Schermi**: uno o più. Uno che è ancora sul tuo desktop viene prestato quando la postazione
   parte.
2. **Tastiera e mouse**: sceglili usandoli, premi un tasto sulla tastiera e muovi il mouse, oppure
   da un elenco.
3. **Chi**: chi arriva, da una schermata d'accesso (uno qualsiasi degli utenti delle postazioni), o
   uno di loro che entra subito, senza password.
4. **Nome e altro**: il nome, il colore, dove va il suo audio, il setup di cui fa parte.
5. **Riepilogo**: controlla e **Avvia**. Lo schermo della postazione mostra numero, nome e colore
   mentre parte, poi la schermata d'accesso o il desktop di quella persona.

![Nuova postazione, il primo passo: quali schermi](../../../../assets/shots/it/new-seat.webp)

La postazione ora è nella stanza, nella pagina **Postazioni**: la freccia apre la sua pagina, per
fermarla, riavviarla o cambiarne schermi e dispositivi.

## E poi

- [Concetti](/hyprseat/it/start/concepts/): cosa sono una postazione, un lease e un claim.
- [Dispositivi](/hyprseat/it/guides/devices/): condividere cuffie, webcam, una chiavetta.
- [Setup](/hyprseat/it/guides/setups/): salvare ciò che gira, perché torni da sé.
