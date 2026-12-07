# FerOS C3.197 — Watchdog assíncrono de GPU

Esta versão continua a linha C3.196 de confiabilidade do pipeline de vídeo.

## O que mudou
- O `media-svc` registra quando cada quadro foi submetido ao VDBox.
- A conclusão da fence passa a ser consultada sem bloquear o loop principal por 500 ms.
- Se uma fence permanecer pendente por 500 ms, o watchdog registra o evento e aciona a recuperação já existente: reset conservador do domínio de mídia e continuidade pelo decodificador por software.
- A verificação continua ativa mesmo quando o pool de superfícies de saída está sem buffers livres.

## Validação
- Contratos estáticos C3.196: 8/8 aprovados.
- Contratos estáticos C3.197: 6/6 aprovados.
- `cargo check`/compilação Rust e reprodução no Surface Go ainda precisam ser executados no ambiente de build e no hardware.

## Limites conhecidos
- A reutilização de slots internos do anel ainda pode usar `Vcs::wait` durante a submissão.
- Seek/flush ainda espera as fences antes de devolver superfícies, para evitar liberar memória enquanto a GPU pode estar escrevendo nela.
- A etapa não declara que os travamentos foram definitivamente eliminados; ela reduz o bloqueio do serviço e melhora a detecção/recuperação.
