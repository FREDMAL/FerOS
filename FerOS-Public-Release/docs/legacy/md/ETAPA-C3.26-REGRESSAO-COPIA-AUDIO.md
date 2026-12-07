# Fer C3.26 — Regressão de cópia e reprodução de áudio

## Resultado funcional informado
O usuário confirmou que a cópia de arquivos funcionou e que o MP3 tocou perfeitamente no equipamento. Esse resultado foi registrado como validação funcional manual.

## Proteções adicionadas
- Teste estático verifica os contratos centrais do motor de cópia: não sobrescrever, preservar a origem, copiar pastas recursivamente, limpar arquivo parcial em falha e manter integração com a GUI.
- Teste estático verifica a integração de áudio: reconhecimento de `.mp3`, abertura pelo `mp3core`, leitura em blocos do USB, bombeamento do playback e envio do fluxo ao driver de som.
- Nenhuma lógica de execução foi modificada nesta etapa.

## Validação
- `python3 scripts/test-c3-contracts.py`: executar no ambiente de preparação.
- `zipfile.testzip()`: executar no pacote final.
- Patch dry-run contra o ZIP C3.25.1 original: executar.
- Compilação Rust/ISO/QEMU: não executada neste ambiente por ausência de `cargo`/`rustc`/QEMU.

## Observação
O teste manual de cópia e MP3 é um resultado reportado pelo usuário. Os novos testes estáticos protegem a presença dos contratos e caminhos de integração, mas não simulam o hardware nem substituem a repetição do teste físico após mudanças futuras.
