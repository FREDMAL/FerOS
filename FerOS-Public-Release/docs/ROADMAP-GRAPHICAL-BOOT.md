# Roadmap — Boot gráfico FerOS

- C13.12 — Teste controlado de interrupção via IDT (validado pelo usuário).
- C13.13 — Descoberta e validação do framebuffer Multiboot2.
- C13.14 — Preflight do intervalo de framebuffer, alinhamento e política UC.
- C13.15 — Mapeamento real por PTEs de 4 KiB, verificação de páginas extremas.
- C13.16 — Primitivas gráficas iniciais e primeiro fundo/logo.
- C13.17 — Boot animation com progresso visual.
- Etapas posteriores — shell gráfico e aplicativos, incluindo FerMedia.
- C14 — Estrutura própria com todo o sistema da C3.201: o preflight C13 roda e
  entrega ao kernel completo, que já tem animação de boot (`platform::bootfx`),
  shell gráfico (`apps/shell`) e os aplicativos, inclusive FerMedia
  (`system/services/media-svc`).
