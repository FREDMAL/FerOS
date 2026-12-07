# C3.135.1 — Botão de energia: a correção da versão "driver botão funcionando" (C3.119)

## O problema

Na versão em que o botão funcionava (C3.119), o motor de botões ligava o **modo ACPI** (`SCI_EN=1`) no boot e o deixava
ligado. Com o modo ACPI ligado, a pressão do botão de energia vira `PM1_STS.PWRBTN` / `Notify(PWRB, 0x80)` e o motor
ACPI da GUI a enxerga.

A C3.125 (botão de volume) passou a **desfazer** o modo ACPI (`SCI_EN=0`) sempre que não achava pinos de volume pelo
GPIO. Com `SCI_EN=0`, o firmware trata o botão de energia por SMI e o Fer não o vê mais. O botão de energia parava de
bloquear e apagar a tela. A C3.132 tentou resolver isso descartando a pressão que chega pelos dois caminhos, mas não mexeu
nesta causa.

## A correção

`userland/fer-gui/src/botoes.rs` (`Botoes::auto`):
- O modo ACPI **fica ligado**, como na C3.119. O trecho da C3.125 que chamava `set_acpi_mode(false)` foi retirado.
- O diagnóstico de volume continua: `botoes-1.txt` diz `volume chega por: ...`. Sem pinos de volume pelo GPIO, a linha
  avisa que o modo ACPI foi mantido por causa do botão de energia.
- Para quem preferir o volume pelo teclado do firmware (sem o botão de energia), `/downloads/sem-acpi.txt` continua
  deixando o modo ACPI desligado, como antes.

O resto da C3.132 (descartar a mesma pressão chegando pelos dois caminhos, não acordar com o eco) fica igual. Isso não
atrapalha o caminho ACPI.

## Testes

- `scripts/test-c31351-botao-acpi.py` (7 contratos) foi ligado ao `make test-c3-contracts`.
- `scripts/test-c3125-drivers.py`: o contrato do volume agora exige que o modo ACPI **não** seja desfeito.
- `make test-c3-contracts`: tudo passa.
- `amlcore` (host): 38 de 38. `fer-gui` compila (host, `cargo check`).

## Para conferir no Surface

1. **Botão de energia:** uma pressão bloqueia e apaga; outra, depois, acorda.
2. Em `/downloads/botoes-1.txt`, procure `modo ACPI ...SCI_EN=1` e a linha `volume chega por:`.
3. Se os botões de volume ficarem mudos (a linha diz "sem pinos de volume pelo GPIO"), me mande o `botoes-1.txt`.
