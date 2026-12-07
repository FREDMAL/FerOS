# FerOS C3.199 — Seek assíncrono e recuperação de navegação

## Sintoma-alvo
Durante vários avanços/retrocessos rápidos, a reprodução podia travar. O handler `K_SEEK` aguardava fences GPU em um laço bloqueante e removia/liberava superfícies mesmo se `Vcs::wait` expirasse.

## Alterações
- O handler `K_SEEK` não espera mais a VDBox. Armazena o último destino solicitado; novos seeks durante o arraste substituem o destino anterior.
- O `step()` drena as fences em pequenos passos. Só chama `output_done()` depois de a fence correspondente estar concluída.
- Enquanto há seek pendente, não submete novas amostras ao decodificador.
- Se a fence continuar pendente por 500 ms durante o seek, o watchdog aciona o fallback para software.
- O salto automático por atraso de áudio também passou a usar o caminho de seek assíncrono, sem laço bloqueante.

## Validação
- Contratos estáticos C3.199 adicionados ao `make test-c3-contracts`.
- Não foi possível compilar nem executar testes Rust no ambiente de edição (Cargo/rustc ausentes).
- O teste real no Surface Go continua obrigatório.
