# C3.109 — área de trabalho persistente para vídeo

## Objetivo
Eliminar alocações temporárias repetidas na conversão YUV→RGB de cada quadro do player.

## Alterações
- Introduz `RgbWorkspace`, que mantém os índices de escala e três linhas temporárias reutilizáveis.
- `VideoPlay::Cur` mantém essa área durante toda a reprodução.
- O player usa `to_rgb_with_workspace`; o caminho de compatibilidade `to_rgb` continua disponível para testes e outros chamadores.
- O buffer RGB de saída continua sendo reutilizado pelo shell.
- Não altera o formato do vídeo, a decodificação H.264/VP8/VP9/AV1 nem a sincronização de áudio.

## Validação
- `scripts/test-c3108-video-leve.py`: atualizado para verificar o workspace persistente.
- Compilação Rust, testes unitários, ISO, QEMU e teste físico não executados: `cargo` não está disponível neste ambiente.
- A melhora de FPS precisa ser medida no Surface Go com o mesmo arquivo 1080p e as mesmas condições da C3.108.
