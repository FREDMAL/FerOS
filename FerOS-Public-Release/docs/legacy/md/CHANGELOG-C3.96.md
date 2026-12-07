# C3.96 — Endurecimento do planejador do pool físico

- O planejador agora recusa mais de 128 reservas em vez de truncar silenciosamente a lista.
- Intervalos reservados vazios ou invertidos bloqueiam a seleção automática do pool.
- O alinhamento do início usa aritmética verificada (`checked_add`) para evitar overflow.
- Reservas desordenadas e sobrepostas continuam sendo consumidas de forma monotônica, sem criar lacunas dentro das regiões protegidas.
- A exclusão de EFI Runtime da C3.95 permanece obrigatória; mapa EFI ausente/ambíguo/malformado mantém o fallback `.bss`.
- Adicionados testes de regressão para capacidade, intervalos inválidos e sobreposição.

## Segurança e limites

Nenhuma tabela Root/Context VT-d foi publicada. Nenhum registrador PCI/VT-d foi escrito. Bus-master, DMA, CE, firmware e reset continuam desativados. Esta etapa endurece somente o planejamento do pool; não comprova isolamento DMA nem funcionamento do QCA6174.

## Validação

Executar `python3 scripts/test-c396-pool-reservation-hardening.py` e os contratos C3.91–C3.95. Build Rust/ISO e boot físico dependem do ambiente Fedora do usuário.
