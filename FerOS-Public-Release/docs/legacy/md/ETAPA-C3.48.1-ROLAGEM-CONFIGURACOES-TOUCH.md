# C3.48.1 — Rolagem por toque em Configurações → Rede

## Problema
A página Rede e Internet contém vários cartões e a lista ultrapassa a altura disponível. Sem rolagem, os cartões inferiores, incluindo a ação de alocação/teste da arena DMA C3.48, ficavam fora da área visível e inacessíveis.

## Alterações
- Rolagem vertical por gesto de arrastar na coluna de cartões.
- Barra de rolagem vertical visível, com indicador proporcional ao conteúdo e destaque durante o gesto.
- Recorte visual da área de conteúdo para impedir cartões de desenharem sobre o cabeçalho e a barra lateral.
- Hit-testing limitado à área visível; cartões fora da tela não recebem toques acidentais.
- Toque simples continua ativando o cartão; o gesto vertical move a lista.
- Ao trocar de página, a rolagem retorna ao topo.
- A ação C3.48 permanece a mesma; não houve alteração na lógica de alocação DMA nem ativação do rádio.

## Testes
- `python3 scripts/test-c3-contracts.py`: 56 testes aprovados.
- `make -n c3-build`: aprovado (dry-run).
- `bash -n scripts/setup-c3-host.sh`: aprovado.
- ZIP íntegro e sem `.git`.
- Compilação Rust/ISO não executada neste ambiente.
