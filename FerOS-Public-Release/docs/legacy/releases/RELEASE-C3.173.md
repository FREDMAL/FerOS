# FerOS C3.173 — driver de exibição Intel HD 615

Base: C3.172.

## Alterações
- **Driver de exibição completo em `gpucore`** (lógica pura, testada no host): AUX nativo e I2C-over-AUX, DPCD, EDID físico com extensões, identificação do painel, treinamento do enlace eDP (CR/EQ com ajustes), M/N, CDCLK pelo PCU, DPLL0 e clock do DDI A, transcoder EDP, pipe A, plano 1, escalador, DDB/watermarks, sequenciador do painel e luz de fundo (PWM do PCH, BKLT_EN e DPCD 0x720).
- **Modeset completo** na ordem do i915, com volta automática à configuração do firmware e restauração crua como último recurso.
- **Troca de resolução sem modeset** pelo escalador do pipe (panel fitting), com proporção mantida, confirmação por toque em 10 s e volta exata ao buffer do GRUB.
- **Simulador do motor de exibição + painel** com tempo virtual que acusa qualquer escrita fora da ordem do i915; 10 testes de ponta a ponta.
- **fer-gui:** descoberta real na partida, relógio em µs pelo TSC, API de resolução, `modo=` salvo e restaurado, `modeset=1` e `painel_desligar=1` opcionais com marcadores de travamento, relatório `/downloads/display-driver.txt`.
- **Configurações → Tela:** grade de modos do driver, informações reais do painel (EDID + enlace), relatório no Arquivos e "Reinicializar a saída eDP" (dois toques).
- **Kernel:** validação das BARs da HD 615 no boot (somente leitura).
- Correções: o teste de EDID da C3.170 esperava 60–70 Hz para um painel de 59,985 Hz (nunca tinha sido compilado); a suíte do `fer-core` voltou a compilar; o cartão de brilho não apaga mais as outras chaves do `video.cfg`.

## Segurança
- A partida só lê (AUX inclusive); VDD só é forçado se o painel estiver desligado e é devolvido.
- Troca de resolução: só plano/PIPESRC/escalador; releitura após 2 quadros; sem toque em 10 s volta.
- Modeset: recusado sem estado do firmware reconhecível ou com PSR ligado; volta ao firmware se falhar; opt-in (cartão com dois toques ou `modeset=1`).

## Validação desta sessão
- `cargo test -p gpucore`: 49/49.
- `cargo test -p fer-core`: 281 aprovados, as mesmas 12 falhas já existentes na C3.172, nenhuma nova.
- `cargo test -p fer-kernel`: 316 aprovados, 1 falha já existente (`tree::tests::revoke_validates_the_mask`).
- `cargo check -p fer-gui` (alvo do host): sem erros.
- `scripts/test-c3173-intel-display-driver.py`: 33/33; contratos anteriores do `make test-c3-contracts` continuam passando.
- Sem compilação bare-metal, ISO, QEMU ou Surface Go neste ambiente. Detalhes e roteiro de teste em `docs/C3.173-DRIVER-INTEL-HD615.md`.
