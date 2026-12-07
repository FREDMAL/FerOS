# FerOS C3.175 — Media Kit e App Server

Base: C3.174.

## Alterações
- **Media Kit** (`userland/mediakit`): relógio de mídia com estimador de drift, grupos de buffers em áreas com geração,
  cabeçalhos com carimbo de tempo, fila de eventos, nó + laço de eventos com latência e descarte de atrasados, roster
  (formato, latência, ciclos, mestre do relógio), prioridades do BeOS e orçamento de tempo real, adaptadores do kernel.
- **media-svc no grafo**: decodificador em prioridade 20 → porta `fer:vout` → saída de vídeo em prioridade **100**, que
  entrega cada quadro no instante do relógio do áudio (fonte de tempo `fer:media:clock`) e devolve atrasados pela porta
  de reciclagem. `mediakit=0` volta ao caminho antigo.
- **Áudio em prioridade 120**: o `Som` da GUI atrás de um benaphore e alimentado por uma thread `B_REAL_TIME_PRIORITY`
  com `snooze_until`; relógio publicado em `fer:audio`. `rt=0` em `som.cfg` volta ao modo antigo.
- **App Server** (`userland/appserver`, `userland/app-server`): processo próprio, janelas em áreas clonadas só para
  leitura, protocolo assíncrono por portas, abas nas quatro bordas (deslizar, trocar de borda, empilhar), recorte por
  regiões e composição só do dano. `fer-demo` usa o App Server quando ele está no ar.

## Validação desta sessão
- Testes de host: mediakit 12, appserver 9, gpucore 49, fermedia 30, hdacore 31 — todos passando.
- `cargo check` de media-svc, fer-gui, app-server, fer-demo: sem erros.
- `scripts/test-c3175-mediakit-appserver.py` e os contratos do Makefile.
- Sem ISO, QEMU ou Surface Go neste ambiente. Detalhes em `docs/ARCHITECTURE-MEDIAKIT-APPSERVER-C3.175.md`.
