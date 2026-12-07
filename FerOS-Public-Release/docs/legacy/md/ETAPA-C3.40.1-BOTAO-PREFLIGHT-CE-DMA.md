# C3.40.1 — botão para criar o marcador do preflight CE/DMA

## Objetivo
Permitir que o usuário inicie o preflight do QCA6174 pela interface Configurações, sem precisar criar manualmente `/downloads/wifi-ce-preflight.cfg`.

## Alterações
- Novo cartão **Wi-Fi · preparar teste CE/DMA** em Configurações → Rede.
- O cartão gera um evento de uso único no Shell.
- O laço principal grava automaticamente `/downloads/wifi-ce-preflight.cfg` com `ativar=1` e `criado_pelo_fer=1`.
- A GUI verifica se o arquivo pode ser lido e, em caso positivo, executa `ath::ce_dma_preflight()`.
- O diagnóstico continua sendo salvo em `/downloads/wifi-ce-preflight-diagnostico.txt`.
- Se a gravação falhar, a interface apresenta uma notificação de erro.

## Segurança preservada
O preflight continua limitado à reserva/validação de RAM e layout dos anéis. Esta alteração não habilita PCI bus-master, não escreve nos registradores MMIO do QCA6174, não executa reset e não carrega firmware. O marcador permanece no armazenamento, portanto a rotina opt-in existente também poderá executá-la novamente em inicializações futuras.

## Testes
- `python3 scripts/test-c3-contracts.py`: 44/44 aprovados.
- `make -n c3-build`: aprovado (somente expansão/dry-run).
- ZIP validado com `unzip -t`; nenhum `.git` empacotado.
- Compilação Rust/ISO e teste físico no Surface Go: não executados neste ambiente.

## Como usar
1. Abra **Configurações**.
2. Entre em **Rede**.
3. Toque em **Wi-Fi · preparar teste CE/DMA**.
4. Consulte `/downloads/wifi-ce-preflight-diagnostico.txt`.

A C3.40 permanece como base funcional anterior; esta é uma alteração pequena de interface/acionamento.
