# FerOS C3.182 — sensor de rotação e animação ao girar a tela

Base: C3.181.

## O que muda
- **Rotação automática**: gire o tablet e a tela acompanha (paisagem, retrato e os dois de cabeça para baixo).
- **Animação**: a imagem de antes gira até a posição nova enquanto a nova aparece por cima, girando junto. Dura
  420 ms (520 ms para 180°), com fundo preto e curva suave. Vale para qualquer troca: sensor, painel rápido ou Ajustes.
- **Trava**: com o sensor funcionando, o botão "Rotação" do painel rápido liga e desliga a rotação automática.
  Ele mostra "automática" ou "travada 90°". A escolha fica em `/downloads/rotacao.cfg` (`auto=0/1`). Destravar já
  gira para onde o tablet está. Sem o sensor, o botão gira a tela à mão como antes.
- **Não muda à toa**: tablet deitado na mesa não gira, perto das diagonais nada muda, e a orientação nova precisa
  se manter por 400 ms.

## Como funciona
O acelerômetro do Surface Go 1 não fica num I2C comum: ele mora atrás do **Intel Integrated Sensor Hub** (ISH,
PCI 8086:9D35), um processador do chipset com firmware que vem no BIOS. O novo crate `sensorcore` (lógica pura,
testada no host) tem as quatro camadas:
1. **IPC** por registradores: campainhas e 32 registradores de mensagem de cada lado. A partida segue a mesma ordem
   do Linux: host pronto, acordar, o firmware avisa um reset, o host responde. Se o aviso não vier em 10 s, o host
   pede o reset.
2. **ISHTP**: mensagens de barramento (versão, lista de clientes, propriedades pelo GUID, conexão), partes de até
   124 bytes e créditos de controle de fluxo. Sem DMA, como no Linux por padrão.
3. **Cliente HID do ISH**: lista os dispositivos, lê os descritores e acha o que tem o acelerômetro 3D. Lê a
   propriedade, liga o sensor (D0, todos os eventos, 100 ms) e recebe os relatórios. Se o firmware não publicar
   sozinho, pede um relatório a cada 250 ms.
4. **Orientação**: da gravidade para a rotação, com histerese, tempo de confirmação e o tablet deitado ignorado.

A GUI (`fer-gui/src/rotacao.rs`) acha o ISH, tira de D3, mapeia a BAR0 e chama o driver a cada volta do laço, sem
interrupção. O kernel passa a liberar o 8086:9D35 (só a BAR0, sem DMA). A animação (`fer-core/src/rotanim.rs`)
trabalha no espaço físico da tela. O shell guarda o canvas de antes da troca, e a GUI gira e mistura as duas imagens
direto no framebuffer (ou na camada do App Server). Se um quadro passar de 16 ms, o resto da animação sai em blocos
de 2×2. O plano de vídeo por hardware é escondido durante a animação.

## Arquivos
- `/downloads/sensor-diag.txt`: o que o driver fez em cada etapa (partida do firmware, clientes, dispositivos HID,
  propriedade e descritor do acelerômetro), a última gravidade, o ângulo e a orientação.
- `/downloads/rotacao.cfg`: `auto=0` trava; `sensor=0` desliga o driver; `eixos=-y,x` corrige um sensor montado de
  outro jeito (padrão `x,y`).

## Validação
- `sensorcore`: 12 testes. O principal roda o driver inteiro contra um firmware ISH simulado: partida, reset
  respondido com o número certo, HBM, dois clientes, dois dispositivos HID (o sensor de luz é pulado), descritor em
  partes, créditos conferidos dos dois lados, sensor ligado e gravidade lida. Também testados: reset pedido pelo
  host, firmware que só responde a pedidos, reset no meio do uso, firmware morto, parser (incluindo seletores
  antigos e intervalo em µs), orientação e eixos.
- `fer-core`: animação (começa exatamente no quadro antigo e termina exatamente no novo, meio misturado e reduzido,
  passo 2×2) e rotação automática/trava/quadro guardado no shell. Desempenho: 14,8 ms por quadro em 1800×1200 no
  host (4,5 ms com 2×2).
- Kernel: testes de PCI passam. `cargo check` da GUI e do media-svc. Contrato C3.182 14/14. As falhas antigas
  continuam as mesmas (fer-core 12, netcore 1, kernel `revoke_validates_the_mask`, contratos c3169/c372–c376/c381/c392).
- **Não validado no Surface Go.** É a primeira vez que o FerOS fala com o ISH. Se não girar, o
  `sensor-diag.txt` diz em que etapa parou. Os sentidos dos eixos também podem precisar de `eixos=` no aparelho
  (a convenção usada é a dos sensores HID do Windows).
