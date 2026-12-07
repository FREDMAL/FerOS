# Fer — Etapa C3.25
## Endurecimento do núcleo xHCI (Command Ring, Transfer Events, STALL e DMA ordering)

### Base
`Fer-v0.24.1-Etapa-C3.24-Diagnostico-Topologia-USB.zip`

### Escopo executado
Esta etapa implementa o máximo seguro da revisão estrutural possível sem executar o kernel no hardware:
1. Command Ring Abort com escrita de CRCR em 64 bits, dequeue pointer do próximo TRB, cycle state e timeout de 5 segundos.
2. Estado fatal do controlador se CRCR.CRR não for negado após abort; novos comandos e `poll` ficam bloqueados para não continuar usando um Command Ring em estado desconhecido.
3. Associação exata de Transfer Events à TD: cada submissão guarda todos os TRB pointers e `wait_xfer` só aceita evento cujo pointer pertence à TD ativa.
4. Recuperação de endpoint Halted com sequência xHCI/USB: Reset Endpoint -> CLEAR_FEATURE(ENDPOINT_HALT) no dispositivo -> Set TR Dequeue Pointer.
5. `msc.rs` passa a usar a rotina única de recuperação para evitar duplicação e ordem incorreta de CLEAR_FEATURE.
6. Barreiras de ordenação DMA para publicação de TRBs antes do doorbell e consumo de eventos após observar o dword de controle/cycle.
7. Testes estáticos de contrato para os novos invariantes.

### Achados corrigidos
- Antes, `abort_command_ring` escrevia apenas `1 << 2` no CRCR por uma escrita de 32 bits. O Linux usa uma escrita de 64 bits com um dequeue pointer válido porque alguns controladores exigem ambos os dwords na operação de abort.
- Antes, `wait_xfer` aceitava qualquer evento de erro do mesmo slot/DCI, mesmo quando o pointer não pertencia à TD atual. Agora o evento precisa apontar para um TRB realmente submetido pela operação em espera.
- Antes, a rotina `reset_endpoint` não enviava CLEAR_FEATURE(ENDPOINT_HALT) ao dispositivo. A recuperação agora segue a sequência necessária para endpoint Halted.

### Comparação com Linux
A implementação adota os mesmos princípios observáveis no Linux xHCI:
- abort do Command Ring com CRCR de 64 bits e pointer válido;
- espera pela parada efetiva do Command Ring;
- associação de eventos de transferência ao TRB/TD correspondente;
- recuperação explícita do estado Halted do endpoint.

Referência técnica: Linux `drivers/usb/host/xhci-ring.c` e especificação xHCI 1.2b. O Fer continua sendo um driver próprio e não uma cópia do driver Linux.

### Itens não implementados nesta etapa
- Driver de interrupção de hub e processamento completo dos Port Status Change Events.
- Clear TT Buffer para dispositivos full/low-speed atrás de hubs high-speed.
- Mapeamento DMA/cache maintenance portátil para plataformas não coerentes.
- Várias transferências simultâneas por endpoint, URB-like queueing e cancelamento completo.
- Rework completo de BOT/UAS e SCSI.

### Validação
- Contratos estáticos: 33/33 aprovados.
- `bash -n scripts/setup-c3-host.sh`: aprovado.
- `make -n c3-build`: aprovado (somente dry-run).
- `as --64 kernel/src/trap.S`: aprovado.
- Patch dry-run contra a base C3.24: a ser verificado na geração do pacote.
- Não foi executada compilação Rust, ISO, QEMU nem teste físico. `cargo`/`rustc` não estão disponíveis neste ambiente.
- O teste final de compatibilidade e estabilidade será feito no Surface Go pelo usuário.

### Procedimento no Surface Go
1. Compilar a C3.25 e inicializar pelo Live USB.
2. Manter o mesmo hub e os dois pendrives, sem formatar.
3. Verificar que a unidade Live continua protegida.
4. Copiar um arquivo pequeno do FAT32 para Downloads.
5. Se falhar, salvar o novo `usb.txt`; observar mensagens de `Command Ring Abort`, `transferência`, `STALL` e endpoints Bulk.
6. Repetir a cópia e reprodução MP3 somente se a primeira leitura for estável.

### Resultado
Correções de lógica xHCI aplicadas e verificações estáticas aprovadas. A correção do erro 5 e a estabilidade física ainda não estão confirmadas.
