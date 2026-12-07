# Fer — Etapa C3.24
## Diagnóstico da topologia USB e contenção de falhas no hub

### Evidência recebida do Surface Go após C3.23
- A proteção ISO9660/ISOIMAGE foi registrada no `usb.txt`.
- A cópia do pendrive FAT32 para `/downloads` ainda retorna erro 5.
- O hub aparece com VID:PID `1a86:8095`, 4 portas.
- O log mostra dois slots com o mesmo VID:PID e rotas distintas (um route `0x0`, outro `0x4`), o que pode representar hubs em cascata e não necessariamente duplicação do mesmo dispositivo.
- O `GET_STATUS` falha em uma porta do hub.
- Há timeout de leitura em 128 blocos, seguido de redução do limite para 8 KiB e 4 KiB.
- O dispositivo SanDisk recebe remoção/reenumeração em uma das tentativas.

### Alterações
1. `xhcicore::Dev` já expõe rota, profundidade e pai; o `usb.txt` passa a registrar esses dados de forma explícita para todos os dispositivos.
2. `scan_hub` aplica backoff individual de 1.500 ms quando `GET_STATUS` falha em um par hub/porta. Resposta válida limpa o backoff e remoção do hub descarta seus registros.
3. A abertura MSC registra endpoints Bulk da interface: endereço, tamanho máximo de pacote e direção.
4. Foram adicionados três testes estáticos para o backoff, topologia e diagnóstico dos endpoints.
5. Mantida a proteção Live USB da C3.23.

### O que não foi alterado
- Não foram alterados os tempos de timeout do xHCI nem o algoritmo adaptativo de leitura.
- Não foi feita tentativa de reset do hub inteiro ou do controlador.
- Não foi afirmado que o erro 5 foi corrigido.
- Nenhuma mudança em touchscreen, áudio, bateria ou carregador.

### Limite e hipótese
O backoff impede que uma porta problemática seja consultada a cada 250 ms, mas não corrige a causa física/protocolar do timeout. A próxima evidência deve correlacionar route string, pai/porta, endpoint Bulk e slot do dispositivo FAT32. Isso evita atribuir a falha ao dispositivo errado ou resetar o Live USB.

### Teste no Surface Go
1. Compilar e iniciar C3.24 usando o mesmo hub e a mesma disposição dos dois pendrives.
2. Confirmar que o Live USB continua protegido.
3. Copiar um arquivo pequeno do FAT32 para `/downloads`.
4. Se falhar, copiar o novo `/downloads/usb.txt`.
5. No log, localizar a linha do VID:PID `0781:5567` e observar route/pai/porta; localizar `endpoint bulk` e as falhas `GET_STATUS`.
6. Não formatar nem remover o Live USB durante o teste.

### Validação desta etapa
Testes estáticos de contrato, sintaxe do script e integridade de ZIP/patch. Sem compilação Rust nem execução física nesta etapa; validação de hardware será feita no Surface Go pelo usuário.
