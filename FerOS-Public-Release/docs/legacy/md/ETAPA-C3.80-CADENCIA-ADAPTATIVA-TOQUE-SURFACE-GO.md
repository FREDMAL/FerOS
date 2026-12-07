# Fer C3.80 — Cadência adaptativa do painel ELAN (Surface Go 1)

## Evidência de hardware recebida

Duas fotografias do Monitor do Sistema no Surface Go mostram: painel ELAN 04F3:261A ativo em I2C1@0x10; 1.792 leituras vazias em aproximadamente 21 s (cerca de 85,3 consultas/s); zero erros I2C; leitura média de 1,7 ms; painel eDP em aproximadamente 60,05 Hz; heap do Fer em 24%; mapa Multiboot2 com 8.076 MiB de RAM, 377 MiB reservados, 6 MiB NVS e 2 MiB desconhecidos.

A observação mais importante é o polling ocioso: o laço fazia uma transação I2C em toda volta, embora o painel não tivesse relatório. A taxa de 2 quadros/s no cartão do monitor mede quadros efetivamente redesenhados; o código só desenha quando `shell.needs_redraw()` é verdadeiro, portanto esse valor isolado não prova limite de atualização do painel eDP.

## Implementado

- Primeira consulta ao painel continua imediata.
- Em repouso, intervalo passa a 20 ms (alvo de 50 consultas/s).
- Durante contato detectado, intervalo passa a 8 ms, limitado pela resolução do timer/laço principal.
- Contadores do monitor continuam contando somente transações realmente executadas.
- Recuperação automática do painel, timeout de soltura e driver I2C-HID permanecem preservados.
- Adicionado teste unitário para a política de cadência.

## Expectativa, não resultado medido

Se o laço principal mantiver frequência suficiente, a taxa ociosa deverá cair de aproximadamente 85 para até 50 consultas/s (redução teórica de cerca de 41%). Isso pode reduzir atividade do controlador e consumo sem tocar na configuração de clock I2C. A latência inicial de detecção passa a ter limite de agendamento de aproximadamente 20 ms, além do tempo da transação e do atraso do laço.

## Limites e segurança

- Não foi habilitada interrupção do painel. A rota ACPI/SCI/GPIO/IRQ ainda precisa de descoberta e validação específicas no Surface Go.
- Não foram alterados PIC/APIC, ACPI SCI, firmware, MMIO, DMA, VT-d, PCI ou drivers já funcionais.
- O mapa de memória desconhecido de 2 MiB permanece intocado.
- O modo rápido I2C já existente continua sob o controle do probe; esta etapa não muda velocidade do barramento.

## Validação nesta sessão

- Teste estrutural C3.80: verificar cadência, primeira consulta imediata, atualização dos contadores e preservação do caminho de recuperação.
- Testes de contrato existentes executados separadamente.
- Compilação Rust/ISO/QEMU e medição de hardware após a alteração permanecem pendentes por falta da toolchain Rust/GRUB nesta sessão.
