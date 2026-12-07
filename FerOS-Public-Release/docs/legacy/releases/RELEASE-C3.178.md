# FerOS C3.178 — plano de vídeo por hardware (overlay)

Base: C3.177.

- Plano 2 do pipe A em NV12 + escalador: o vídeo vai da superfície do FerMedia direto para a tela; a CPU não toca nos
  pixels (um quadro novo = uma escrita de registrador). Opt-in com `overlay=1` em `/downloads/video.cfg`.
- Confere underrun ao ligar e a cada ~2 s; desfaz tudo e volta ao software se houver. Marca de travada em
  `/downloads/video-overlay.txt`.
- `video-diag.txt` mostra o estado do plano.

Validação: testes de host (gpucore 51, fermedia 30), `cargo check` dos binários, contratos C3.178 e anteriores. Não
validado no Surface Go. Detalhes em `docs/ARCHITECTURE-OVERLAY-C3.178.md`.
