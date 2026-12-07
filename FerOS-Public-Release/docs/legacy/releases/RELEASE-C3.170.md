# FerOS C3.170 — Boot gráfico seguro + descoberta EDID Intel HD 615

Base: C3.168 estável, com o layout C3.168 preservado.

## Correção da tela escura

A C3.169 mudou simultaneamente o `gfxmode` do GRUB para `auto` e zerou largura/altura do pedido Multiboot2. No Surface isso não entregou um framebuffer válido ao caminho atual do FerOS. A C3.170 restaura os dois arquivos de boot exatamente para a estratégia conhecida da C3.168: modos explícitos 1800x1200, 1920x1280 e fallback 1024x768, `gfxpayload=keep`, pedido Multiboot2 1024x768x32.

## Intel HD Graphics 615

O Fer já tinha a identificação PCI 8086:591E, mapeamento BAR0 e leitura dos registradores Gen9/eDP deixados pelo firmware. Esta etapa acrescenta leitura EDID base do painel via DDC/I2C sobre DisplayPort AUX:

- leitura de 128 bytes em oito blocos de 16 bytes;
- validação do cabeçalho e checksum EDID;
- extração do fabricante, produto, dimensões físicas e primeiro Detailed Timing Descriptor;
- cálculo de resolução preferida, pixel clock e taxa de atualização;
- relatório em `/downloads/display-edid.txt` e log `[video]`.

## Segurança / limite desta etapa

A inicialização Intel continua preservando o pipe, transcoder, PLL e backlight configurados pelo firmware. A leitura EDID é somente leitura. Não há modeset, retreinamento eDP, alteração de PLL, nem troca de framebuffer de scanout nesta versão. Isso é intencional: primeiro precisamos confirmar o EDID real no Surface e só depois implementar modeset com plano validado, vblank e rollback.

## Teste

`python3 scripts/test-c3170-intel-edid-safe-boot.py`

O ambiente de geração não possui `cargo`/`rustc`; portanto, compilação ISO e boot físico precisam ser confirmados no Fedora/Surface.
