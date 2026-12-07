# Fer — Etapa C3.29: histórico de foco e restauração

## Objetivo

Aprimorar o gerenciamento interno de foco das janelas sem modificar a identidade visual, o layout ou os gestos do shell Fer.

## Implementação

- Cada janela mantém uma sequência monotônica de último foco (`focus_order`).
- `open_windows` lista janelas por uso mais recente, e não apenas por ordem de criação.
- `cycle_window(direction)` alterna entre janelas existentes, nos dois sentidos, sem criar UI nova.
- `restore_last_window()` restaura a janela minimizada usada mais recentemente quando não há janela em primeiro plano.
- Abrir ou ativar uma janela atualiza seu histórico de foco.
- A API mantém o comportamento existente de minimizar as demais janelas quando uma é ativada.

## Identidade visual preservada

Nenhum componente visual foi adicionado ou removido. Não há barra de tarefas, dock, menu iniciar ou imitação de layout de outros sistemas. O seletor original e as três áreas do shell permanecem intactos.

## Validação

- Testes de contrato C3 executados localmente.
- `make -n c3-build` executado apenas em modo de simulação.
- Integridade do ZIP e aplicação simulada do patch verificadas.
- A compilação Rust, ISO e teste de hardware não foram executados neste ambiente; devem ser validados no Fedora e no Surface Go.
