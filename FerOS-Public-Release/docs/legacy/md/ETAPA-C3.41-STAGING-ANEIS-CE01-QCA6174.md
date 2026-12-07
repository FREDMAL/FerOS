# Etapa C3.41 — staging CPU-only dos anéis CE0/CE1 do QCA6174

## Objetivo
Preparar e validar os descritores dos canais de controle usados pelo BMI sem publicar os endereços ao QCA6174. Esta etapa reduz o risco antes de qualquer configuração MMIO/Bus Master.

## Mudanças
- Reutiliza a arena DMA contígua e abaixo de 4 GiB validada na C3.40.
- Monta em RAM os 16 descritores TX do CE0, apontando para os slots de envio.
- Monta em RAM os 32 descritores RX do CE1, apontando para os buffers de recepção.
- Inicializa `addr`, `nbytes=0` e `flags=0` em cada descritor.
- Confere limites de cada buffer, endereços de 32 bits e faz leitura de retorno dos descritores.
- Executa fence de memória após o staging.
- Mantém a execução opt-in pelo botão existente em Configurações → Rede.

## Limites de segurança
- Não habilita PCI bus-master.
- Não escreve na BAR/MMIO nem nos registradores CE.
- Não executa cold/warm reset.
- Não carrega firmware nem envia comandos BMI.
- Os descritores permanecem apenas na memória do host; o dispositivo não os conhece nesta etapa.

## Diagnóstico esperado
`/downloads/wifi-ce-preflight-diagnostico.txt` deve terminar com:
- `CE0 TX=16 descritores; CE1 RX=32 descritores`
- `C3.41 descritores: OK`
- `C3.41 concluida: anéis CE0/CE1 preparados em RAM...`

## Validação nesta sessão
- `python3 scripts/test-c3-contracts.py`: 46/46 aprovados.
- `make -n c3-build`: executado como dry-run.
- ZIP testado com `unzip -t`.
- Não foi possível executar `cargo test`, compilação Rust, ISO ou QEMU: `cargo`/`rustc` não estão disponíveis neste ambiente.
- Teste físico no Surface Go ainda pendente.

## Próximo passo
Após o usuário validar o staging, auditar reset e DMA/coerência e planejar uma ativação mínima dos CE0/CE1 com logs persistentes e caminho de abort seguro. Não habilitar bus-master automaticamente nesta etapa.
