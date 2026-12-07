# FerOS C22.1 — toque como antes, menos calor, boot sem menu

Pedido: nova atualização; GRUB sem contagem (direto para o boot); o toque da C22 falhava ("não fica igual estava
antes"); o tablet esquentava muito na C22.

## Toque

Causa achada: na C22 cada relatório do painel ia numa mensagem do `input-svc` para a interface, e a interface lia
**um por volta** do laço. Com um quadro mais lento que 8 ms os relatórios se acumulavam: o dedo andava atrasado, e o
"soltou por tempo" (120 ms sem relatório novo) chegava antes de relatórios velhos ainda na fila, que **apertavam de
novo** (toque fantasma, arrasto preso). Com a fila do kernel cheia, o serviço ainda esperava e perdia relatórios.

Correção: os relatórios vão por um **anel na memória compartilhada** (um produtor, um consumidor, sem mensagem por
relatório). A interface lê tudo o que chegou a cada volta e junta os movimentos: fica sempre a posição mais nova, e
cada "toca" e "solta" é entregue na ordem, no ponto onde o dedo encostou. Testado no QEMU com um painel sintético
(o QEMU não tem o painel I2C): 13 gestos, 13 "toca" e 13 "solta" na interface, sempre alternando, cada "toca" no
ponto certo. **No Surface Go só você pode confirmar.**

## Calor

A C22 trouxe processos novos acordando à toa:
- `input-svc` acordava a cada 2 ms e lia o sensor de rotação (MMIO do ISH) 500 vezes por segundo → agora dorme até
  o próximo compromisso (8 ms tocando, 20 ms parado; sensor a cada 20 ms);
- `usb-svc` acordava a cada 5 ms parado → 20 ms;
- `audio-svc` dava uma volta a cada 5 ms mesmo sem som → 20 ms quando nada toca;
- `acpi-svc` acordava a cada 10 ms (os botões só são lidos a cada 25 ms) → 25 ms;
- a interface acordava a cada 8 ms com toque presente → 16 ms sem dedo na tela (tocando continua imediato).

Medido no `make test-gui` (contadores do kernel a cada 30 s, mesmo roteiro): veja `evidencias/C22.1/regressoes.txt`.

## GRUB sem contagem

- Instalação nova: `grub.cfg` com `timeout=0` e `timeout_style=hidden`.
- **Quem já está instalado** (com o `grub.cfg` antigo de 2 s): a atualização grava `timeout=0` e
  `timeout_style=hidden` no `grubenv`; o `load_env` do `grub.cfg` lê o `grubenv` depois do `set timeout`, então vale
  já no boot da versão nova. O cão de guarda continua: uma versão que não sobe volta sozinha para a anterior.
- Mídia de instalação (ISO/pendrive): também entra direto.
