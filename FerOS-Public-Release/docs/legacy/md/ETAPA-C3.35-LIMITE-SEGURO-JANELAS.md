# Fer C3.35 — Limite seguro de janelas no Fer

## Base e escopo
Esta etapa parte da C3.34.1, que foi testada pelo usuário e voltou a abrir o shell Fer. A C3.35 reintroduz isoladamente apenas a mudança de gerenciamento de janelas originalmente introduzida na C3.30.

## Mudanças
- Capacidade restante consultável por `window_capacity_remaining()`.
- Estado de limite consultável por `window_limit_reached()`.
- O limite continua em seis janelas. Uma sétima janela não substitui nem remove um app existente.
- Reabrir um app já aberto continua permitido.
- Teste de regressão `window_capacity_never_discards_existing_app_state`.
- Mantidos os marcadores seriais `[BOOT-GUI]` e `[BOOT-PROC]` da C3.34.1.

## Isolamento da regressão
Não foram reintroduzidas as mudanças IPC das C3.31/C3.32 nem a classificação de falhas da C3.34. Assim, se a C3.35 apresentar regressão, a investigação fica restrita à mudança de limite de janelas; se funcionar, o próximo passo será reintroduzir somente a mudança IPC da C3.31, em uma etapa separada.

## Verificações executadas nesta preparação
- Testes estáticos de contrato: 41/41 passaram (`python3 scripts/test-c3-contracts.py`).
- Integridade do ZIP e ausência de diretório `.git`: verificadas após empacotamento.
- `make -n c3-build`: verificação de comandos, não compilação.
- Este ambiente não dispõe de `cargo`, `rustc` nem QEMU; portanto, não é possível declarar compilação Rust, geração de ISO ou teste de boot aqui. O teste final deve ser feito no ambiente Fedora/Surface Go do usuário.

## Critério de aceite
Inicializar até o shell Fer, confirmar que a interface abre normalmente e testar o limite: abrir seis apps, tentar abrir um sétimo e confirmar que os seis anteriores continuam disponíveis. Reabrir um app já aberto também deve continuar funcionando.
