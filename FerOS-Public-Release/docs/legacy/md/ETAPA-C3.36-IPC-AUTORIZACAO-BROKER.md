# Fer — C3.36: revalidação de autorização IPC no broker

## Objetivo
Reintroduzir isoladamente a proteção de envio IPC da antiga etapa C3.31, partindo da C3.35 que foi validada no Surface Go.

## Alterações
- `sys_send` mantém a verificação antecipada da máscara de destino.
- O broker expõe `send_authorized`, que revalida `may_send` antes de enfileirar a mensagem.
- O método interno `send` passa a ser privado; os chamadores de syscall usam a API autorizada.
- O teste `broker_rechecks_destination_authorization` comprova que um destino não autorizado não recebe mensagem e que o destino autorizado recebe normalmente.
- Mantidos o limite de seis janelas do Fer e os marcadores `[BOOT-GUI]` / `[BOOT-PROC]`.

## Isolamento da regressão
Esta etapa NÃO reintroduz a limpeza global de filas de IPC da C3.32, nem a classificação de falhas da C3.34. Assim, se houver regressão, o escopo fica restrito à revalidação de autorização do envio IPC.

## Verificações realizadas neste ambiente
- `python3 scripts/test-c3-contracts.py`: 42/42 testes estáticos aprovados.
- `make -n c3-build`: verificação do fluxo de build em modo dry-run.
- Integridade do ZIP e aplicação simulada do patch contra a base C3.35.

## Limitações
O ambiente de preparação não dispõe de `cargo`/`rustc` nem QEMU. Portanto, não foi executada compilação Rust, geração de ISO ou inicialização real. A validação final depende do teste no Surface Go.

## Roteiro de teste no Surface Go
1. Gerar a ISO usando o procedimento habitual do projeto.
2. Inicializar e confirmar que o Fer abre.
3. Abrir e alternar entre janelas, confirmando que o limite seguro da C3.35 continua funcionando.
4. Exercitar os fluxos IPC usados pelo Root Manager e pelo shell.
5. Se travar, retornar à C3.35 e registrar a última mensagem serial `[BOOT-PROC]` ou `[BOOT-GUI]`.
