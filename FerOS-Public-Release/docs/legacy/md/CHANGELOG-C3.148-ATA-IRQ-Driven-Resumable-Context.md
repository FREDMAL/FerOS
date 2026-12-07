# FerOS C3.148 — ATA True IRQ-driven PIO & Resumable Driver Context

## Objetivo

Fazer o `disk-svc` Ring 3 suspender o contexto depois de emitir um comando ATA PIO e
retomar exatamente depois da syscall quando a IRQ14 do controlador primário chegar.

## Implementação

- Nova syscall `SYS_DRV_IRQ_WAIT` (57), restrita ao slot reservado `DRV_SLOT`.
- Novo retorno interno `RAW_DRV_IRQ_WAIT` para devolver o controle ao chamador do driver
  sem encerrar o processo e sem descartar seu `UserCtx`.
- O kernel aguarda o evento com `sti; hlt`; não consulta os registradores ATA durante
  a espera. Quando a IRQ14 chega, valida o ticket, reconhece a conclusão e grava o
  retorno no `UserCtx` salvo antes de reentrar no driver.
- `AtaPioState` diferencia comando armado, IRQ recebida e IRQ reconhecida; permite
  rearmar fases subsequentes da mesma operação e rejeita tickets antigos.
- READ aguarda IRQ antes de `insw`. WRITE aguarda IRQ para DRQ, envia `outsw`, aguarda
  conclusão do setor e aguarda também a conclusão do FLUSH CACHE.
- IDENTIFY durante o boot continua com IRQ mascarada no dispositivo e polling, pois
  ainda não existe ticket de operação ATA ativo.
- Timeout de 3 segundos. Se a IRQ não chega, o pedido falha e o `disk-svc` é encerrado
  para impedir que uma interrupção atrasada seja confundida com uma requisição futura.

## Limitações conhecidas

- A chamada VFS do cliente ainda é síncrona e mantém o BKL durante `drv_call`; esta
  etapa suspende e retoma o contexto do driver, mas ainda não permite que a chamada
  de arquivo do cliente concorra com outras operações de disco.
- Não há DMA/Bus Master IDE; a transferência de dados continua PIO via `insw`/`outsw`.
- Não foi possível executar compilação Rust, geração de ISO ou QEMU neste ambiente,
  pois `cargo`, `rustc` e `rustfmt` não estão instalados. Os testes executados são
  contratos estáticos e validação estrutural, não prova de funcionamento em hardware.

## Verificações

- C3.148: 14/14 contratos estáticos.
- C3.147: 12/12.
- C3.146: 11/11.
- C3.145: 12/12.
- C3.144: 9/9.
- C3.143: 7/7.
- C3.142: 14/14.
- C3.141: 14/14.
- C3.140: 25/25.
- C3.139: 19/19.
- Build inputs: 15/15.
