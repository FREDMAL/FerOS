# FerOS C3.199

Base: FerOS C3.198 — VDBox State Machine.

Foco: correção do caminho de navegação de vídeo (seek) que aguardava fences GPU de forma bloqueante. Ver `md/CHANGELOG-C3.199-Async-Seek.md`.

Validação estática: contratos C3.196, C3.197, C3.198 e C3.199.
Não validado: compilação Rust, boot e reprodução real no Surface Go.
