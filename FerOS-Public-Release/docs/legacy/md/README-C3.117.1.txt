Fer v0.24.2 — C3.117.1 Flexbox Layout Engine

Agora há uma etapa de layout no navegador: filhos de um contêiner flex recebem grupo e item, e a renderização organiza os blocos horizontalmente/verticalmente com direção, gap, wrap, justify-content e alinhamento inicial/central/final.

Limitações: parser ainda emite blocos achatados; largura intrínseca estimada; flex-grow/shrink/basis e align-content ausentes; column usa aproximação; inline-flex ausente.

Validação: não compilado nesta preparação (toolchain Rust ausente). Executar testes e build no ambiente Rust do projeto.
