# Fer — Etapa C3.23
## Proteção do Live USB e recuperação segura atrás de hub

### Contexto do Surface Go
O usuário confirmou que o Surface Go possui uma única porta USB-C e utiliza um hub/adaptador para conectar dois dispositivos USB-A: o pendrive de teste FAT32 e o pendrive que contém a ISO Live do Fer.

O `usb.txt` mostra:
- Hub USB de quatro portas, VID:PID `1a86:8095`.
- Pendrive de teste `0781:5567`, volume FAT32 `FEDORA-W.S-L`, 7,68 GiB.
- Live USB SanDisk Cruzer Blade, VID:PID `346d:5678`, com volume ISO9660 `ISOIMAGE`.
- Timeouts de transferência, `GET_STATUS` com timeout, endpoints em `STALL`, remoções e enumerações repetidas.

### Alterações
1. `Drive` passa a guardar `boot_protected`.
2. Ao montar um volume `ISO9660` ou com nome `ISOIMAGE`, o dispositivo é marcado como protegido.
3. Em falha lenta de I/O, um dispositivo protegido recebe diagnóstico explícito, mas não é submetido a `x.reset_device`.
4. A montagem e os handles da mídia protegida permanecem disponíveis; nenhum reset automático é solicitado por essa rotina.
5. `diag_tail()` identifica a unidade com `LIVE USB PROTEGIDO`.
6. Foram adicionados três testes estáticos de contrato.

### Limite importante
A identificação é conservadora e baseada no volume ISO9660/ISOIMAGE encontrado pelo scanner, não em uma consulta direta ao dispositivo de boot do firmware. Assim, qualquer unidade que contenha ISO9660 fica protegida. Isso favorece segurança do Live USB e pode proteger também uma unidade de dados que tenha ISO9660.

Esta etapa não corrige por si só os timeouts/STALL do hub, xHCI ou BOT/SCSI. O log aponta essas falhas como próximo alvo técnico.

### Teste no Surface Go
1. Inicializar pelo Live USB do Fer usando o hub.
2. Conectar o pendrive FAT32 de teste no outro conector do hub.
3. Abrir `/downloads/usb.txt`.
4. Confirmar que o SanDisk/ISOIMAGE aparece com `LIVE USB PROTEGIDO`.
5. Repetir leitura/cópia do FAT32 para Downloads.
6. Se ocorrer timeout no SanDisk, confirmar que aparece `reset automático bloqueado` e que o Fer não tenta resetar esse slot.
7. Enviar o novo `/downloads/usb.txt`.

### Validação nesta etapa
Somente verificações estáticas de código e integridade dos artefatos. Não houve compilação Rust nem teste físico; esses passos serão realizados pelo usuário no Surface Go.
