# Fer — Etapa C3.22
## Recuperação coerente de I/O USB e invalidação de montagens obsoletas

### Base
`Fer-v0.24.1-Etapa-C3.21-Primeira-Tentativa-Build.zip`

### Sintoma reportado
No Surface Go, um pendrive FAT32 pode desaparecer durante o uso; em outras ocasiões permanece listado, mas leitura/cópia falha com erro 5. WAV toca, MP3 falha. O destino da cópia informado é `/downloads`.

### Achado no código
`userland/fer-gui/src/usb.rs::with_fs` convertia qualquer erro de operação que demorasse >= 1.500 ms em bloqueio temporário (`bad_until`) e, em contexto de tarefa, solicitava `x.reset_device`. Porém, a montagem antiga e os handles permaneciam em `self.drives`/`self.files` até o processamento posterior do evento `Removed`. Isso permitia que a unidade continuasse aparecendo, embora seu `Msc`/sistema de arquivos já não representasse o dispositivo ativo. Além disso, o reset era acionado para qualquer erro lento, inclusive erros lógicos de FAT, e a mensagem registrava o índice `di` como se fosse slot.

### Alterações
1. `with_fs` agora diferencia `FsError::Io` dos erros lógicos do sistema de arquivos.
2. O reset só é considerado para falha de I/O que levou pelo menos 1.500 ms.
3. Depois de solicitar `reset_device`, a montagem do slot é removida imediatamente e os handles daquele slot são invalidados, mesmo se o reset da porta retornar erro (o slot já foi removido pelo fluxo de reset).
4. Os logs identificam slot e duração real.
5. `docs/USB.md` documenta o comportamento e os limites.
6. Três verificações estáticas C3.22 foram adicionadas ao conjunto de contratos.

### O que esta etapa não afirma
- Não afirma que o xHCI/BOT/SCSI ou a mídia FAT32 estejam definitivamente corrigidos.
- Não afirma que MP3 foi corrigido: WAV funcionar não comprova que a leitura dos bytes MP3 esteja correta, nem que o decodificador esteja correto.
- Não houve compilação Rust nem teste no Surface Go nesta etapa.
- Não alterou touchscreen, áudio, bateria, carregador ou indicadores de bateria.
- Não habilitou preempção.

### Procedimento recomendado no Surface Go
1. Recompilar e iniciar o Fer com esta versão.
2. Conectar o pendrive FAT32 e aguardar aparecer em Arquivos.
3. Copiar um arquivo WAV pequeno do pendrive para `/downloads`.
4. Copiar um MP3 pequeno para `/downloads`.
5. Reproduzir WAV e MP3 diretamente do pendrive; depois repetir com arquivos maiores.
6. Se ocorrer erro, aguardar a recuperação/enumeração e observar se a unidade some e reaparece, sem continuar usando uma montagem antiga.
7. Salvar e enviar `/downloads/usb.txt` logo após a falha. Se possível, anotar nome/tamanho do arquivo, operação (abrir, tocar ou copiar) e se o pendrive desapareceu ou permaneceu listado.

### Resultado
Correção estrutural aplicada. Validação de hardware e compilação real ficam pendentes do ambiente Surface Go do usuário.
