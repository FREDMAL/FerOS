# FerOS C3.157 — fechamento sequencial de janelas e base do executável `.fer`

## Janelas e animações

- O botão **X** da janela em primeiro plano fecha somente aquela janela.
- Se houver outra janela aberta, a atual desliza horizontalmente para fora e a janela aberta mais recentemente entra pela lateral oposta.
- A janela seguinte assume o foco; apertar X novamente repete o processo, sem fechar as demais de uma vez.
- **Fechar todos** agora usa a mesma transição em sequência, uma janela por vez. A última janela encerra com a animação de fechamento já existente.
- A regra de abas do Navegador e do Notas continua: o X fecha uma aba por vez até restar a última.

## Executável `.fer`

- Novo identificador binário `FERAPP1\0`, com o mesmo layout de segmentos validado do NXIMG1: entry point, heap/stack, tabela PT_LOAD convertida, permissões R/W/X e dados BSS.
- O kernel aceita `.fer` e NXIMG1 pelo mesmo parser seguro, preservando compatibilidade dos módulos atuais.
- `scripts/pack-image.py --fer` gera executáveis `.fer`; o build gera pacotes em `build/apps/` para fer-gui, disk-svc, net-svc e media-svc.
- O runtime `nxrt::app::AppManager` oferece handles de processo (PID, endpoint IPC, programa e capabilities) e inicia programas já registrados no catálogo do kernel usando `CAP_SPAWN` e as regras anti-elevação de capabilities.
- ABI de threads existente (syscalls 54–56) permanece como base para threads por processo.

## Limite desta etapa

O formato `.fer`, o parser/validador e a API de gerenciamento de processos estão preparados. O `spawn` ainda seleciona programas do catálogo embutido do kernel; abrir e executar um `.fer` arbitrário instalado no disco ainda exige a próxima parte: syscall de spawn por caminho/arquivo, carregamento do blob vindo do VFS, política de assinatura/permissões e ciclo de vida de encerramento do processo. Os aplicativos da interface também ainda não foram todos separados em executáveis próprios.

## Validação

- `scripts/test-c3157-window-close-fer-runtime.py`
- `scripts/test-c3156-app-media-isolation.py`
- `scripts/test-c3155-display-activity-inhibit.py`
- `scripts/test-c3154-window-swipe.py`
- `scripts/test-c3153-1-lock-drag-live-app.py`

A compilação Rust, geração da ISO e boot em QEMU precisam ser executados no ambiente Fedora com a toolchain do projeto.
