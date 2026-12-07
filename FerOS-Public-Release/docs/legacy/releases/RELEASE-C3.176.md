# FerOS C3.176 — App Server dono da tela, thread por janela, vídeo 1080p

Base: C3.175.

## Alterações
- **Vídeo**: corrigidas as regressões da C3.175 (decodificador acima da interface, inversão de prioridade no áudio de
  tempo real, relógio estimado com a hora de chegada, decodificador esperando 5 ms por superfície). Detile por tile
  (3x mais rápido no host), plano de vídeo 30 % mais rápido com o brilho dentro do SSE2, `clflushopt`, vsync que dorme.
- **App Server dono da tela**: com CAP_FB, ele compõe a tela inteira; a GUI vira a camada de baixo; o vídeo segue direto
  (overlay); mapa da tela compartilhado para rotear toque e teclado; retomada automática pela GUI.
- **Uma thread por janela** no App Server, pintando em paralelo regiões disjuntas.

## Validação desta sessão
- Testes de host passando (appserver 12, mediakit 12, mp3core 71, fermedia 30, gpucore 49, hdacore 31); fer-core com as
  falhas que já existiam.
- `cargo check` de fer-gui, media-svc, app-server, fer-demo; contratos C3.176 e anteriores.
- Sem ISO, QEMU ou Surface Go. Detalhes em `docs/ARCHITECTURE-APPSERVER-VIDEO-C3.176.md`.
