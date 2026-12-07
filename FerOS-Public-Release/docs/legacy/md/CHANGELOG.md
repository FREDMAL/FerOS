# Fer — changelog

## C3.108 — vídeo 1080p mais leve

Quadros H.264 que ninguém usa de referência e que o relógio já passou não são decodificados; muito atrasado, salta ao
quadro-chave. Cores com SSE2 (2,4× mais rápidas, idênticas à fórmula) e sem três cópias de 7 MB por quadro. O
Monitor mostra o vídeo numa linha própria, e o vídeo não deixa mais o sistema "pesado". Ver `CHANGELOG-C3.108.md`.

## C3.107.2 — Root Manager não lançava a GUI (Exited(1))

O kernel ainda limitava as páginas carregadas da imagem a 24 MiB, e a GUI tem 24,6 MiB: teto agora de 96 MiB. O heap
(até 512 MiB) mudou para +2 GiB, longe do framebuffer, das BARs e da pilha, com a separação conferida em tempo de
compilação. O registro diz por que um `spawn` falhou. QEMU com 1 GiB por padrão. Ver `CHANGELOG-C3.107.2.md`.

## C3.107.1 — interface gráfica voltou a abrir

A imagem da GUI passou de 24 MiB e o kernel a ignorava ("modulo 'gui' ausente"): teto agora de 96 MiB, com mensagem
clara se passar. Boot por BIOS (QEMU) não cai mais no pool de reserva de 48 MiB. Ver `CHANGELOG-C3.107.1.md`.

## C3.107 — Fer: gestos no navegador, fetch/XHR, vídeo sem limites e app Vídeos

O sistema passou a se chamar Fer. Navegador rola arrastando (com arremesso e barra lateral) e recarrega abas com erro.
`net-svc` atende vários pedidos ao mesmo tempo; `fetch`/`XMLHttpRequest` funcionam. Vídeo sem teto de resolução nem de
arquivo (pendrive lido aos pedaços; heap da GUI ajustado pelo kernel). App Vídeos com grade de capas. Ver
`CHANGELOG-C3.107.md`.

## C3.106 — JavaScript e CSS no navegador

Motor JavaScript proprio (`jscore`): scripts da pagina (inclusive externos), eventos, timers, `alert`, `localStorage`,
Proxy/Reflect; jQuery, Vue 3, Alpine, Preact, lodash e moment rodam. CSS com seletores de descendente/filho/atributo e
`@media`. Codigo de pagina roda numa pilha propria de 4 MiB e com teto de passos por fase. Ver `CHANGELOG-C3.106.md` e
`docs/JAVASCRIPT.md`.

## C3.105 — Wi-Fi que nao cai sozinho e Rede e internet so com o Wi-Fi

Perda de beacons/kickout pergunta ao roteador antes de desconectar; renovacao da chave (PTK) instala a chave nova;
reconexao automatica com esperas crescentes. A pagina Rede e internet ficou so com o Wi-Fi. Ver `CHANGELOG-C3.105.md`.

## C3.104 — paginas sem corte, WebM (VP8/VP9) e AV1

Paginas grandes abrem inteiras: o `net-svc` enxuga o HTML (scripts, SVG, comentarios) enquanto baixa e o navegador le
tudo; o parser ficou mais leve e com tetos altos. Video WebM/MKV com VP8, VP9 e AV1 (som Opus/Vorbis) e AV1 em MP4, com
os quadros identicos ao ffmpeg/libdav1d; o som do video usa os mesmos bytes na RAM. Ver `CHANGELOG-C3.104.md`.

## C3.103 — monitor fora do bloqueio, apps pela carga, papeis de parede e video H.264

Tela de bloqueio sem o monitor. Abrir apps depende da memoria/processador medidos (sem teto fixo de 6). Papeis de
parede so predefinidos + "Escolher uma foto". Video H.264 em MP4 no navegador e pelo Arquivos, com som sincronizado
(quadros identicos ao ffmpeg). Ver `CHANGELOG-C3.103.md`.

## C3.102 — navegador mais rapido, teclado automatico, icone de Wi-Fi e AAC

A janela TCP estava limitada a UM segmento (`max_burst_size = Some(1)`): paginas levavam segundos. Agora cabe no anel
da placa, com cache de DNS e corpo de pagina limitado ao que e mostrado. Teclado abre sozinho nas barras de pesquisa.
Icone de Wi-Fi ao lado da bateria. AAC-LC proprio (M4A/MP4, fragmentado, ADTS). Ver `CHANGELOG-C3.102.md`.

## C3.101 — teclado, tela de bloqueio e Opus

Teclado na tela comeca oculto em cada janela e recolhe no Enter. Configuracoes ganham Privacidade e seguranca → Tela de
bloqueio (apagar, bloqueio automatico, atraso, notificacoes na tela de bloqueio). Opus toca na Musica e no navegador
(codec `opus1`, traducao da libopus; conteiner Ogg Opus do Fer). Ver `CHANGELOG-C3.101.md`.

## C3.100 — Ogg Vorbis e audio no navegador

Decodificador Vorbis proprio (igual ao ffmpeg a 2 LSB, seek exato, 5.1 mixado). Links de audio (.ogg/.flac/.mp3/.wav)
abrem um player na aba que ja toca; `<audio>`/`<video>`/`<source>` viram links para ele. Ver `CHANGELOG-C3.100.md`.

## C3.99.1 — teclado na tela surgindo da barra de baixo

Teclado flutuante, com cantos arredondados e quase encostando nas laterais. Ao tocar no icone ele surge da barra de
baixo (mesmas curvas do prototipo em HTML) e recolhe para dentro dela ao fechar. Ver `CHANGELOG-C3.99.1.md`.

## C3.99 — FLAC no app Musica e leitor Ogg

Decodificador FLAC proprio, bit a bit igual ao ffmpeg em 16 bits, com 24 bits, 96 kHz, 5.1 mixado para estereo, seek e
forma de onda; leitor Ogg pronto para Vorbis/Opus. Musica e Arquivos aceitam `.flac`. Ver `CHANGELOG-C3.99.md`.

## C3.98 — teclado na tela pela barra da janela

Icone de teclado ao lado do X abre um teclado acoplado embaixo (mesmo layout do teclado da senha do Wi-Fi). Wi-Fi
confirmado conectado no Surface Go. Ver `CHANGELOG-C3.98.md`.

## C3.97.2 — Wi-Fi: chaves instaladas logo apos a 4/4

No Surface Go a 2/4 foi confirmada e o AP mandou a 3/4 (senha certa), mas a 4/4 nunca saiu: o driver esperava a
confirmacao dela para instalar a PTK. Agora segue a ordem do wpa_supplicant. Ver `CHANGELOG-C3.97.2.md`.

## C3.97.1 — Wi-Fi: recepcao de dados corrigida

No Surface Go o chip subiu e varreu as redes; o handshake WPA2 falhava (motivo 15) porque o `RX_IND` do HTT era lido com o
layout errado. Ver `CHANGELOG-C3.97.1.md`.

## C3.97 — driver Wi-Fi QCA6174 completo e opcao de conexao

Driver inteiro do QCA6174 no `athcore` (BMI, HTC, WMI-TLV, HTT, 802.11, WPA2-Pessoal) com simulador de ponta a ponta,
integrado ao `net-svc` e a chave Wi-Fi de Ajustes/painel rapido. Testado so no host. Ver `CHANGELOG-C3.97.md`.

## C3.86 — auditoria global de isolamento PCI/DMAR
- Inventário de funções PCI via `SYS_PCI_ENUM`, mantendo as leituras COMMAND submetidas à whitelist existente.
- Separa endpoints com bus-master ativo das pontes PCI com bit de encaminhamento ativo.
- Lê números de barramento de bridges pela rota read-only já autorizada e correlaciona pontes que cobrem o QCA6174.
- Cruza scopes DRHD/RMRR com identidades enumeradas e registra caminhos incompletos sem inferir cobertura.
- Não amplia whitelist, não escreve PCI/MMIO, não publica Root/Context e não ativa VT-d, bus-master, CE, DMA ou firmware.
- Relatório: `/downloads/wifi-qca6174-pci-isolation-c386.txt`.

## C3.84.1
- Correção de compilação: adiciona `first_intersection_attributes` à estrutura `EfiAudit`, alinhando snapshot, parser EFI, log de boot e syscall 48.
- ABI da syscall permanece com 64 bytes. Política de preservação de memória inalterada.

## C3.83 — exportacao da auditoria EFI para o Fer

- Novo snapshot somente-leitura da tag EFI mmap (Multiboot2 17), capturado no boot sem reter ponteiros para o buffer original.
- Nova syscall 48 protegida por `CAP_BOOTMAP`; o Fer grava `/downloads/efi-mmap-audit.txt`.
- O relatorio mostra presenca da tag, tamanho/versao dos descritores, quantidade, integridade e interseccao com a faixa de 2 MiB.
- Nenhuma regiao e reclassificada, mapeada ou alocada; DMA, bus-master, CE e firmware continuam bloqueados.
- Testes estaticos C3.83 adicionados; build Rust/ISO e teste fisico continuam pendentes.

## Etapa C3.80 — cadência adaptativa do toque (Surface Go 1)

- Evidência do aparelho: painel ELAN 04F3:261A ativo em I2C1@0x10, 1.792 leituras vazias, zero erros I2C e média de 1,7 ms por leitura; taxa aproximada de 85 consultas/s na janela observada.
- O laço do Fer deixa de consultar o painel em toda volta: 20 ms em repouso e 8 ms durante contato. Primeira leitura e recuperação continuam imediatas.
- Adicionado teste unitário da política e teste estrutural C3.80.
- Nenhuma ativação de SCI/GPIO/IRQ, DMA, VT-d ou alteração de drivers.
- Validação de Rust/ISO/QEMU e medição pós-alteração no Surface permanecem pendentes.

## C3.73

- Auditoria estrutural do mapa Multiboot2 integrada ao relatório do Monitor; detecta intervalos inválidos, tipos desconhecidos, ordem e sobreposições. Somente leitura.

## C3.57 — topologia PCI do QCA6174 e cruzamento futuro com DMAR

- Adiciona auditoria somente leitura das funções PCI e pontes PCI-to-PCI, registrando primary/secondary/subordinate bus.
- Identifica pontes que abrangem o barramento do QCA6174 (0000:01:00.0), para reconstruir os pares device.function esperados nos scopes DMAR.
- Não escreve PCI/MMIO, não ativa IOMMU/bus-master, não publica filas CE e não inicia DMA.
- Relatório: `/downloads/wifi-qca6174-pci-topology-c357.txt`.

## C3.56 — auditoria dos escopos ACPI DMAR do QCA6174
- Adiciona leitura/validação estrutural dos device-scopes em DRHD e RMRR, incluindo comprimento e pares device/function.
- Procura correspondência direta do BDF conhecido 0000:01:00.0 e registra caminhos não correspondentes sem presumir cobertura por pontes PCI.
- Novo cartão em Configurações → Rede; relatório em `/downloads/wifi-qca6174-dmar-scopes-c356.txt`.
- Somente leitura ACPI: não escreve PCI/MMIO, não ativa VT-d/IOMMU, bus-master, filas CE, DMA ou firmware.
- Não prova cobertura completa por topologia nem inicializa o IOMMU; esses passos continuam bloqueados.

## C3.55 — reutilização da arena DMA QCA6174
- Corrige o esgotamento da quota DMA causado por C3.48, C3.49, C3.50 e C3.51 alocarem repetidamente a arena completa de 1092 páginas.
- Introduz uma arena contígua compartilhada, alocada uma vez por processo Fer e reutilizada pelas quatro etapas.
- A bateria C3.54 passa a executar C3.48–C3.51 sem consumir quatro vezes a quota; o relatório informa se a arena foi criada ou reutilizada.
- Não adiciona free/realloc, não altera limites do kernel e não habilita IOMMU, bus-master, filas CE, DMA no dispositivo ou BMI.

## C3.54 — bateria integrada segura QCA6174 (um toque)
- Adiciona um único cartão em Configurações → Rede que executa a sequência de diagnósticos C3.44–C3.53 já disponíveis.
- Consolida as saídas em `/downloads/wifi-qca6174-suite-c354.txt`; os diagnósticos individuais continuam salvando seus próprios arquivos.
- Exclui explicitamente cold/warm reset, escrita PCI/MMIO, publicação de filas CE, bus-master, DMA no dispositivo e transmissão BMI/firmware.
- Não é ainda o driver Wi-Fi: a ROM permanece sem `FW_IND_INITIALIZED` e a proteção DMA do QCA6174 ainda precisa ser demonstrada no Surface Go.

## C3.52 — Preflight da primeira transação BMI QCA6174 (CPU-only)
- Adiciona contrato puro para BMI_GET_TARGET_INFO (opcode 8), resposta de 12 bytes e orçamento de polling limitado a 250 ms.
- Adiciona gate explícito que exige ROM pronta, CE0 TX, CE1 RX, isolamento de endereços DMA e coerência DMA comprovada antes da transferência; bus-master é condição separada e nunca é ligado nesta etapa.
- Novo cartão Configurações → Rede gera `/downloads/wifi-qca6174-bmi-preflight-c352.txt`.
- O resultado atual deve permanecer BLOQUEADO: FW_INDICATOR ainda não confirmou ROM inicializada e o kernel não fornece isolamento IOMMU para este dispositivo.
- Nenhuma escrita PCI/MMIO, reset, publicação CE, bus-master, DMA ou transmissão BMI é executada.
- Testes estáticos adicionados; compilação Rust/ISO e teste físico dependem do ambiente de build do usuário.

## C3.51 — Sincronização de propriedade DMA CE7 (CPU-only)
- Introduz `sync_for_device` e `sync_for_cpu` com barreiras de compilador/CPU e manutenção CLFLUSH.
- Novo cartão em Configurações → Rede testa descritores e buffers CE7 completos e grava `/downloads/wifi-qca6174-dma-sync-c351.txt`.
- Mantém PCI command, bus-master e filas CE inalterados; não inicia DMA no Qualcomm.
- O teste confirma somente as primitivas de sincronização da CPU, não a coerência do root-complex PCIe.

## C3.46 — Perfil CE/BMI correto do QCA6174 (somente planejamento)
- Adiciona tabela host/target dos oito Copy Engines baseada no ath10k/pci.c.
- Inclui override QCA6174 do CE5 e mapeamento de serviços WMI/HTT/controle.
- Calcula o piso conservador de memória; identifica que a arena C3.40 de 256 KiB não comporta o perfil completo.
- Novo cartão Configurações → Rede gera `/downloads/wifi-qca6174-ce-profile-c346.txt`.
- Não executa PCI/MMIO, reset, bus-master, DMA, publicação de filas ou firmware.

## C3.45 — Auditoria PCIe/BMI do Qualcomm QCA6174
- Novo cartão em Configurações → Rede para auditar capacidades PCI, link PCIe, MSI e registradores CE0–CE7.
- Registra estado PCI antes/depois, BARs, estado do SoC, chip ID e FW_INDICATOR.
- Somente leitura de PCI/MMIO, exceto wake/sleep documentado do SoC; não executa reset, não habilita bus-master, não publica filas CE, não ativa DMA e não carrega firmware.
- Saída: `/downloads/wifi-pcie-bmi-c345.txt`.

## C3.42 — Reset controlado da ROM QCA6174
- Adiciona cartão experimental nas Configurações para executar cold reset e aguardar `FW_IND_INITIALIZED`; só executa CPU warm reset se o cold reset confirmar inicialização.
- Registra progresso em `/downloads/wifi-rom-reset-diagnostico.txt`, salvando antes das escritas críticas.
- Mantém bus-master, DMA, programação CE, firmware e BMI desativados nesta etapa.

## Etapa C3.41 — staging CPU-only dos aneis CE0/CE1 do QCA6174
- O botao de preflight prepara em RAM os 16 descritores TX do CE0 e 32 descritores RX do CE1.
- Cada endereco de buffer e validado contra a arena e o limite de 32 bits; os descritores sao lidos de volta e conferidos.
- Fence de memoria apos a montagem.
- Nenhuma escrita MMIO, configuracao de CE, reset, firmware ou bus-master foi habilitada.
- 46 contratos estaticos aprovados; compilacao Rust/ISO/QEMU nao executados neste ambiente.

## Etapa C3.40.1 — acionamento do preflight CE/DMA pela interface
- Adicionado cartão em Configurações → Rede para solicitar o preflight CE/DMA do QCA6174.
- Ao tocar, o Fer cria automaticamente `/downloads/wifi-ce-preflight.cfg`, confirma a existência do arquivo e executa o diagnóstico.
- O resultado continua em `/downloads/wifi-ce-preflight-diagnostico.txt`; nenhuma ativação de bus-master, escrita MMIO ou reset foi adicionada.
- Mantida a execução opt-in na inicialização quando o marcador existir.
- Incluídos contratos estáticos para o evento da interface e criação do arquivo.
- Não houve compilação Rust nem teste físico nesta sessão.

## Etapa C3.26 — regressão de cópia e reprodução de áudio
- Registrado o teste funcional informado pelo usuário: cópia de arquivos concluída e MP3 reproduzido corretamente no equipamento.
- Acrescentados contratos estáticos para proteger a integração do motor de cópia (origem preservada, cópia recursiva, falha sem arquivo parcial e integração com a GUI).
- Acrescentados contratos estáticos para proteger a abertura de MP3, leitura em blocos do pendrive, bombeamento do decodificador e entrega do fluxo ao driver de som.
- Nenhuma alteração no comportamento de cópia, decodificação, USB ou driver de áudio; etapa focada em registrar a validação funcional e evitar regressões.
- Os contratos estáticos não substituem novos testes físicos; a aprovação manual registrada refere-se ao teste realizado pelo usuário.

# Changelog

- C3.47: planejamento CPU-only da arena DMA completa QCA6174, incluindo buffers TX/RX, descritores, alinhamento de 4 KiB e margem de 25%; sem alocação física, MMIO, reset, bus-master ou publicação de filas.

## Etapa C3.17 — preparação guiada do host de desenvolvimento
- Adicionado `scripts/setup-c3-host.sh` com receitas para Debian/Ubuntu, Fedora e Arch/Manjaro.
- O modo padrão apenas exibe ajuda; `--print-commands` mostra os comandos sem executá-los.
- Instalação de pacotes do sistema e Rust exige opções explícitas (`--install-system-deps`, `--install-rust` ou `--all`).
- O instalador Rust baixa `rustup-init` por HTTPS e prepara nightly, `rust-src` e `x86_64-unknown-none`.
- Adicionado `make c3-setup-help`; incluídos testes estáticos para os modos seguros e a integração.
- Nenhuma alteração no kernel/Assembly; não houve instalação de pacotes nem build/boot nesta etapa.

## Etapa C3.16 — pré-validação automatizada do ambiente
- Adicionado `scripts/check-c3-environment.py` para verificar ferramentas, toolchain Rust, componentes/target, QEMU, dependências Python e arquivos essenciais.
- Criado `make c3-preflight` e integrado como primeira etapa de `make check`, para detectar dependências ausentes antes de iniciar compilação e boot.
- O diagnóstico oferece saída humana e JSON; não compila, não gera ISO e não inicia QEMU.
- Nenhuma alteração no comportamento do kernel/Assembly; preempção e `RunSaved` permanecem desabilitados.

## Etapa C3.11 — integração controlada com o escalonador
- `run_group` passa a usar `Sched::pick_with_context` e explicita a entrada `RunFresh`; `RunSaved` permanece bloqueado por uma guarda `unreachable!` até existir protocolo completo de retomada.
- `SchedulerIrqState::take_reschedule_pending()` consome atomicamente o pedido de quantum somente depois que `enter_ctx` retorna ao kernel por uma fronteira cooperativa.
- O pedido de quantum não provoca troca no IRQ: o timer continua apenas atualizando atomics; a próxima decisão ocorre no loop normal após bloqueio, sono, árvore, saída ou falha.
- Testes adicionados para consumo único do pedido e seleção exclusiva do caminho cooperativo `RunFresh`.
- Sem troca de contexto preemptiva, sem restauração de TrapFrame salvo pelo escalonador e sem mudança no fluxo Assembly.


## Etapa C3.10 — pilha Rust privada por tarefa
- Criada uma terceira pilha guardada por slot (`TASK_RUN_STACKS`), separada da pilha de entrada IRQ/syscall e da pilha de continuação Assembly.
- `call_on_stack` troca temporariamente para a pilha privada, chama o callback pela ABI C e restaura a pilha do scheduler ao retornar.
- `enter_ctx_on_task_stack` executa FXRSTOR/enter_ctx/FXSAVE no callback privado; `SAVED_CALLER_RSP_BY_TASK` passa a apontar para o frame Rust dessa pilha, não para a pilha compartilhada do scheduler.
- Atualizada a lista de páginas de guarda e a auditoria C3.9 para verificar o chamador dentro da pilha Rust privada.
- O callback ainda retorna cooperativamente ao scheduler. A troca direta em IRQ e a preempção permanecem desabilitadas; locks, referências e estado completo do dispatcher ainda exigem integração e testes.


## Etapa C3.9 — auditoria de retomada Ring0
- Adicionado `KernelResumeAudit` e `audit_kernel_resume_slot()` para inspecionar limites da pilha privada de continuação, alinhamento de `SAVED_KERNEL_RSP_BY_TASK`, publicação do topo e presença/localização de `SAVED_CALLER_RSP_BY_TASK`.
- Comentários ABI em `trap.S` documentam as pré-condições de `enter_ctx`/`resume_kernel` e o risco de alterar `CURRENT_TASK_SLOT` antes da retomada.
- Auditoria identificou bloqueador arquitetural: `SAVED_CALLER_RSP_BY_TASK` aponta para a pilha compartilhada do chamador/scheduler, não para uma pilha Rust independente por tarefa. Logo, a retomada atual só é válida no fluxo cooperativo; trocar tarefa diretamente por IRQ ainda pode invalidar frames Rust/borrow/locks.
- Adicionado teste unitário da função de intervalo de pilha. Nenhuma instrução executável do Assembly foi alterada e preempção continua desabilitada.


## Etapa C3.8 — ciclo de vida explícito da continuação
- `KernelContinuation` agora possui fases `Empty`/`Captured` e geração monotônica para distinguir snapshots sucessivos.
- `is_captured()` revalida coerência entre fase, validade, geração, RSP Ring0 e frame Ring3 antes de qualquer consumidor usar os metadados.
- Captura recusada invalida o snapshot anterior; `Process::capture_user_irq_context` também reseta FX state nessa falha para evitar associação com contexto antigo.
- Incluídos testes para invalidação de snapshot obsoleto e avanço da geração. A fase `Captured` é apenas validação estrutural: não atesta que a continuação Rust/locks/borrow state possa ser retomada.
- Sem integração no dispatcher/loop, sem troca de contexto preemptiva e sem alteração do caminho Assembly de retorno.


## Etapa C3.7 — contrato de contexto por processo e FPU/SSE
- `KernelContinuation` passou a validar CS/SS Ring 3, RFLAGS reservado e canonicalidade do RSP de usuario antes de capturar o frame.
- `Process::capture_user_irq_context` associa a continuacao ao estado x87/SSE de 512 bytes do proprio processo; `clear_irq_context` limpa ambos no descarte.
- Reap de processo invalida o contexto salvo; adicionados asserts de ABI/alinhamento e testes de captura conjunta e rejeicao de frames malformados.
- O caminho cooperativo existente continua fazendo FXRSTOR antes de Ring 3 e FXSAVE ao retornar; nao foi habilitada preempcao.

## Etapa C3.6 — primitiva de restauracao de TrapFrame
- Adicionado stub Assembly `resume_saved_user_frame`, que carrega CR3 e restaura registradores/iretq a partir de TrapFrame persistido.
- Adicionado `prepare_saved_user_context`, que valida o quadro e prepara slot ativo, TSS.RSP0, SYSCALL_KERNEL_RSP e topo da pilha de continuacao sem invalidar o snapshot.
- Adicionada API unsafe `resume_saved_user_context`; exige que o chamador restaure previamente FPU/SSE e garanta a vida util do espaco de enderecos.
- A primitiva ainda nao e chamada pelo loop do escalonador; preempcao permanece desabilitada ate integrar continuacao Rust e estado FPU/SSE.

## 0.24.0 — auditoria e correções (ver `CORRECOES.md`)
- **Kernel: bus-master de TODOS os dispositivos é desligado quando o processo morre** (antes só o último; os outros seguiam fazendo DMA em memória já liberada).
- **Kernel/VFS: apagar arquivo ou pasta ABERTO devolve `EBUSY`** (antes o inode era reaproveitado debaixo do descritor antigo: vazamento/corrupção entre arquivos e processos).
- **Kernel: o tempo do driver de disco não conta no watchdog** do processo que pediu a operação de arquivo.
- **Kernel: `split_huge_2m` preserva os atributos de cache** (PWT/PCD/Global/PAT).
- **GUI: músicas > 16 MiB e fotos grandes não abortam mais** (alocador até 64 MiB e alocações falíveis com volta para "ler do pendrive").
- **Navegador: página com CSS sem `}` e caractere multibyte não derruba mais a GUI** (achado por fuzzing).
- **xHCI: buffer de controle zerado** antes de cada leitura (respostas curtas não herdam bytes de outro dispositivo).
- Testes: os 2 testes de WAV do `mp3core` voltaram a rodar; `corocore` deixou de falhar em paralelo; `test-gui.py` atualizado (99/99).

## 0.24.0
- **Pendrive que fica mudo: reset completo da porta e nova enumeração** (`xhcicore/src/driver.rs` `Xhci::reset_device`, `fer-gui/src/usb.rs`): o `mp3-diagnostico.txt` do usb14 mostrou que, mesmo esperando 15 s por transferência, o `VendorCo_ProductCode` não responde (cópia parada aos 3%, 32 s e 15 s por pedaço, erro 5) e o slot some e reaparece com outro número. Agora, quando uma leitura/escrita de pendrive falha depois de ≥ 1,5 s **dentro de uma tarefa de USB**, o driver derruba o slot (e o que estiver pendurado), faz **reset da porta** (raiz: PORTSC reset; atrás de hub: o reset da porta do hub no caminho de enumeração) e deixa o `poll` enumerar de novo (endereço, configuração e slot novos); o volume volta com o mesmo nome e a cópia do MP3 retoma da posição em que parou na tentativa seguinte (espera de 16 s). No máximo um reset a cada 20 s; o visor mostra `resets completos de porta por travamento: N`. O simulador ganhou `on_port_reset` (o dispositivo esquece endereço/estado e sai do travamento). +2 testes (xhcicore 30 → 32: pendrive morto na porta raiz e atrás de hub voltam a ler dados corretos). **Não testado no aparelho**: se o pendrive estiver com defeito de verdade, o reset não adianta; o teste com outro pendrive continua valendo.
- **Pendrive lento: a cópia em segundo plano espera até 15 s por transferência em vez de cancelar e resetar a cada 2,5 s** (`xhcicore/src/msc.rs`, `hw.rs`, `usb.rs`): o `mp3-diagnostico.txt` do usb13 mostrou o pendrive `VendorCo_ProductCode` ficando mudo depois de ~1 MiB (3 estouros de 2,5 s em LBA 32760, uma leitura de 64 KiB boa e de novo mudo); cada estouro cancelava o pedido e fazia *reset recovery*, o que pode piorar um pendrive que só está lento. Novo `Hw::patient()` (verdadeiro dentro de uma tarefa de USB, onde a tela continua viva): o tempo limite passa a 15 s; o laço da tela mantém 2,5 s. O simulador agora reprocessa transferências com NAK a cada passo do relógio. +1 teste (xhcicore 29 → 30). **Não testado no aparelho**: é hipótese; se o pendrive continuar mudo, o próximo passo é reset completo da porta.
- **MP3 do pendrive: a consulta do tamanho também roda em tarefa de USB, com tentativas e erro registrado** (`media.rs`): o `mp3-diagnostico.txt` do usb12 mostrou `FALHOU: não consegui abrir o arquivo` aos 22 s de funcionamento, sem motivo: o `u_stat` do arquivo ainda rodava no laço da tela, sem nova tentativa e sem registrar o erro. Agora a primeira tarefa de USB consulta o tamanho (mesmas 3 tentativas, espera de 16 s, log com o número do erro) e só depois copia; arquivos acima de 64 MB continuam lidos direto do pendrive. **Não testado no aparelho.**
- **Ejetar pendrive com segurança; MP3 do pendrive carregado em segundo plano; relógio da música não anda sem som** (`xhcicore/src/msc.rs`, `usb.rs`, `media.rs`, `jobs.rs`, `files.rs`, `music.rs`): foto do aparelho: o MP3 (14,5 MB, duração 6:12 lida do começo/fim do arquivo) **falhava com "erro ao ler o pendrive" depois de ~10 s copiando para a RAM**, e o relógio do app seguia andando (0:53) sem som. (1) **Botão ⏏** na barra de ferramentas do gerenciador de arquivos (aparece dentro de um pendrive ou, na lista de Unidades, com um escolhido): grava o que faltava no sistema de arquivos (marca de volume limpa), `SYNCHRONIZE CACHE`, `PREVENT ALLOW MEDIUM REMOVAL` e `START STOP UNIT` (LoEj), esquece o pendrive (não monta de novo até desconectar/conectar), para a música/leituras dele e avisa "já pode remover" (ou "NÃO remova ainda" se o sincronismo falhou). Recusa se há cópia em andamento. Comandos "não suportados" são aceitos. (2) **A cópia do MP3 para a RAM virou tarefa de USB** (pedaços de 256 KiB em leituras de 64 KiB; a tela não congela) **com 3 tentativas** (espera de 16 s entre elas, a banner mostra "O pendrive não respondeu… nova tentativa") e o `mp3-diagnostico.txt` registra erro, posição, ms e o estado do driver USB (tamanho de leitura, tempo limite, últimas linhas). (3) **Leitura inicial de 32 KiB** (antes 64 KiB: as leituras pequenas do começo/fim do arquivo funcionavam e a sequência de 64 KiB estourava o tempo; hipótese) e **volta a crescer** depois de 48 leituras boas seguidas. (4) **O relógio do app fica parado** enquanto a faixa não está saindo pelo som (carregando, esperando o driver, falhou); faixa que falhou não fica "tocando" calada: o play volta a pausar e a banner mostra o erro. +5 testes (fer-core 224 → 225, xhcicore 26 → 29). **Não testado no aparelho.** A causa real da falha de leitura de 14 MB ainda é hipótese: o novo `mp3-diagnostico.txt` mostra onde parou.
- **Visor da música `/downloads/mp3-diagnostico.txt` + conserto de MP3 com preenchimento** (`mp3core/src/diag.rs`, `media.rs`, `som.rs`): o arquivo mostra, para o **último MP3 e o último WAV** tocados (para comparar), um **VEREDITO** (a causa mais provável, por regras) e os passos: faixa pedida, esperando o driver de som, arquivo aberto/carregado na RAM (ms e KB/s), **o que há no começo do arquivo** (primeiros 16 bytes, ID3v2, quadros achados por camada, 1º quadro com Hz/canais/kbps/Xing, `open` aceitou ou não), contadores do decodificador (quadros ok/mudos/reservatório/sem-quadro/corrompidos, 1º erro e posição), **velocidade da decodificação** (× tempo real), fim do arquivo, e medidas do som com 1 s, 3 s e 8 s **tocando** (segundos à frente no anel × posição que o som alcançou: mostra se o driver consome). Vereditos: não reconhecido como MP3, camada I/II, decodificador sem nenhum quadro, parou cedo, lento demais, driver de som não consome, esperando o driver de som, sem falha. Antes, um erro de decodificação virava "fim da música" calado. **Falha real achada e corrigida na hora**: MP3 com mais de 32 KB de zeros/lixo antes do 1º quadro **não abria**; agora a busca varre janelas de 32 KiB até 4 MiB (`find_first`). Testados no PC 13 MP3 gerados com ffmpeg/lame (CBR 128/320, VBR, mono 22/11 kHz, 32/44,1/48 kHz, capa ID3v2.3/2.4, ID3v1, sem Xing, lixo no começo): todos decodificam a ~1000× o tempo real. +6 testes (mp3core 10 → 15 + visor). **Não testado no aparelho**: toque um MP3 (e um WAV), espere 8 s e fotografe o `mp3-diagnostico.txt`.
- **Toque "mudo": o painel para de mandar relatórios sem dar erro** (`touchcore/src/watch.rs`, `fer-gui`): foto do Monitor mostrou quadros subindo (99/s), leituras quase todas vazias e nenhum relatório novo desde os 559 s (668 relatórios iguais nas duas fotos), então a recuperação por erro de barramento nunca disparou. Silêncio sozinho não prova nada, mas **outra entrada (botão/teclado) depois do último toque** prova: se o último relatório do painel é mais de 10 s mais antigo que a última entrada de qualquer tipo, o painel é **reaberto** (SET_POWER + RESET I2C-HID + descritor, o mesmo caminho da partida), com espera crescente 15 s → 30 s → … → 10 min (volta a 15 s quando chega um toque). Também reabre **ao acordar a tela por botão** se o painel estava calado há mais de 30 s (no máximo a cada 10 s). O Monitor ganhou a linha `vigia: sem relatorios ha N s | reaberturas por silencio | ao acordar | por erro`, e os motivos vão para `/downloads/toque-recuperacao.txt`. +5 testes (touchcore 15 → 20). **Não testado no aparelho**; se o painel travar por um motivo que o reset não resolve, o vigia só tenta de novo com espera crescente.
- **Minimizar/fechar o player pausa a música; esforço extra no MP3** (`shell/win.rs`, `mp3core`, `media.rs`, `main.rs`): (1) **minimizar (setinha), fechar (X), fechar todas, ou abrir outro app que esconda o player pausam a música** (a posição é mantida; bloquear a tela não pausa). +1 teste (fer-core 222 → 223). (2) MP3: relato "abre a música mas fica procurando e não toca". Causas **ainda não provadas**; o que foi mudado: o decodificador do `mp3core` (23 KB) passou para o **heap** (`Audio` caiu de 22 992 para ~16 bytes; antes era movido por valor várias vezes numa pilha de 256 KiB, risco de estouro de pilha); a banner agora mostra **"Esperando o driver de som…"** (antes, sem driver de som a faixa ficava parada em silêncio e a banner dizia "Procurando músicas…"); a **varredura espera** enquanto a faixa escolhida ainda não começou a tocar (o pendrive fica livre para ela); `musica.txt` ganhou, por pasta, **quantas pastas/áudios e as extensões dos outros arquivos** (a varredura anterior achou 0 faixas: isso mostra o que há no pendrive). **Não testado no aparelho. Se ainda não tocar, preciso da foto de `/downloads/musica.txt` depois de tentar tocar o MP3** (ele agora diz em que passo parou).
- **Toque se recupera sozinho (sem reiniciar)** (`touchcore::probe::reopen`, `fer-gui/src/touch.rs`, `main.rs`): relato: "às vezes o driver do toque falha e é preciso reiniciar". Causa: quando o barramento I2C falhava 200 leituras seguidas, o laço fazia `touch = None` e **nunca mais tentava**; o mesmo valia se o painel não fosse achado na partida (a procura só rodava uma vez). Agora o toque é tratado como driver **essencial e permanente**: ao falhar, **reinicializa o controlador I2C e reabre o painel no mesmo endereço** (rápido, sem varrer o barramento; se não der, varre de novo), com **espera crescente** entre tentativas (0,3 s, 1 s, 2 s, 4 s, 8 s, no máximo 15 s, **sem desistir nunca**); se o painel nem foi achado ao ligar, repete a procura completa pelo mesmo ritmo. Ao voltar, solta qualquer dedo preso e continua (os contadores do Monitor seguem). O passo a passo vai para **`/downloads/toque-recuperacao.txt`** (tentativas, recuperações e o que cada uma viu) e o Monitor mostra "recuperando sozinho" enquanto isso. +1 teste (touchcore 14 → 15: barramento morre, recuperação falha sem travar enquanto o painel não volta, painel volta, `reopen` reabre e o dedo é entendido). **Não testado no aparelho.** Limites: se o painel travar **sem** dar erro de barramento (só para de mandar relatórios), isso não é detectável e a recuperação não dispara; e a tela fica ~0,1-1 s sem resposta a cada tentativa. Se acontecer de novo, a foto de `toque-recuperacao.txt` e do Monitor mostra se foi erro de barramento.
- **Duas filas de drivers: essenciais e experimentais, com quarentena** (`userland/drivercore` novo, `fer-gui/src/main.rs`): ideia do usuário: drivers já validados numa fila (essenciais ao sistema) e os ainda com bugs em outra. **Essenciais** (tela, toque, bateria, botões, som): nunca são desligados; travadas e falhas só são registradas. **Experimentais** (USB, Wi-Fi): o supervisor conta **falhas** (erro de leitura) e **travadas** (uma fatia que segurou a tela ≥ 1,5 s); **3 problemas em 60 s → quarentena** de 30 s, que **dobra a cada reincidência** (até 10 min); ao sair, o primeiro problema o devolve direto à quarentena (período de prova), e 10 execuções limpas seguidas perdoam o histórico. Em quarentena ninguém chama o driver: listar pasta de pendrive devolve erro na hora, abrir imagem/música mostra "o driver USB está em quarentena por N s", varredura/miniaturas/detecção pausam, e uma notificação avisa. Decodificar imagem (CPU) não conta contra o USB. O relatório vai para **`/downloads/drivers.txt`** (por fila: estado, execuções, falhas, travadas, pior tempo, último problema). 8 testes (drivercore). **Limites honestos**: é supervisão **dentro do processo da interface**, não isolamento de processo (isso exige kernel); hoje só **USB** é supervisionado de verdade (Wi-Fi está na fila mas ainda não reporta; tela e toque estão registrados como essenciais mas ainda não reportam execuções, então mostram 0); a classificação "essencial" é minha leitura do que já funcionou no aparelho, dá para mudar em `main.rs`. **Não testado no aparelho.**
- **Regra do sistema: X fecha uma aba por vez; a setinha só minimiza** (`shell/win.rs::win_close_step`): em apps com várias abas (**Texto**, até 6 arquivos; **Navegador**), o **X do cabeçalho** fecha só a aba atual e mostra a anterior; quando sobra **uma**, o X fecha a janela (e essa última aba junto). A **setinha** (voltar) continua só minimizando, sem fechar abas nem janelas. Apps sem abas: o X fecha a janela como antes. +1 teste (fer-core 221 → 222). **Não testado no aparelho.**
- **Regra do sistema: o app que abre minimiza os outros** (`shell/win.rs::win_open`): relato: abrir música ou foto pelo Arquivos e depois fechar deixava o Arquivos "congelado" atrás (continuava em tela cheia, mas sem ser o app em primeiro plano, então não respondia ao toque). Agora, ao abrir qualquer app, **todos os outros em tela cheia são minimizados** (continuam abertos como ícone no seletor). Ao fechar ou minimizar o filho volta-se à tela inicial, sem nenhuma janela fantasma atrás. +1 teste (fer-core 220 → 221). **Não testado no aparelho.**
- **USB em segundo plano: a tela não congela mais quando o pendrive demora** (`userland/corocore` novo, `fer-gui/src/jobs.rs`, `usb.rs`, `media.rs`, `main.rs`): pergunta do usuário: "o kernel híbrido não devia sofrer essas travadas; os apps é que deveriam falhar". Diagnóstico: o kernel não trava; quem trava é o processo da interface, porque o USB, o som, o decodificador etc. rodam **no mesmo laço de uma só thread** da tela, e cada espera do USB (até 2,5 s por transferência, antes 8 s) parava tudo. A separação "de verdade" (um processo `usb-svc`) exige **memória compartilhada e notificação entre processos no kernel**, que hoje não existem (mensagens de no máximo 64 bytes; escalonador cooperativo), e **neste ambiente não há como compilar nem iniciar o kernel** (sem QEMU, sem o alvo bare-metal), então não mexi no kernel às cegas. Em vez disso: **corrotinas com pilha própria** (`corocore`: troca de contexto de 6 registradores em asm x86_64, 7 testes no computador: pausas/retomadas, flutuantes, recursão profunda, várias ao mesmo tempo, retomada aninhada, canário de estouro de pilha). Toda operação que mexe no USB (iniciar o controlador, detectar/abrir pendrive a cada 200 ms, listar pasta de pendrive, miniatura, decodificar imagem, abrir música, varredura de músicas) agora roda como **tarefa numa corrotina de 384 KiB**; quando o driver chega num ponto de espera (`Hw::sleep_ms`, com fatia de 6 ms para as esperas de 0 ms), ele **devolve a vez ao laço da tela**, que desenha, lê o toque, toca o som e retoma a tarefa no quadro seguinte (o laço dorme só 1 ms enquanto há tarefa). Uma tarefa por vez; enquanto ela existe o laço não toca em `Usb`/`Scanner`; a reprodução de música continua com o que já está na RAM (`Playback::pump` recebe `Option<&mut Usb>`). `travadas.txt` passa a mostrar "usb: fatia" (quanto cada fatia segurou a tela). **Limites honestos**: (1) trabalho de CPU sem ponto de espera (decodificar JPEG/PNG grande, decodificar MP3) ainda segura a tela enquanto roda, como antes; (2) copiar arquivos de/para pendrive (`fs_work`) e carregar a música do pendrive para a RAM ainda rodam no laço principal (cada passo é curto e agora tem timeout de 2,5 s e disjuntor); (3) é isolamento de **tela**, não de **processo**: se o driver USB entrar em laço infinito sem pausar, a tela ainda para; (4) **não testado no aparelho**, e a troca de pilha só foi exercitada no computador (a GUI não roda no QEMU aqui): se a tela travar ou reiniciar ao espetar/abrir pendrive, é isto. Próximo passo de verdade (precisa de kernel testável): memória compartilhada + notificação, depois `usb-svc` como processo.
- **Arquivos/pendrive travando (leitura USB estourando o tempo)** (`xhcicore::msc`, `fer-gui/src/usb.rs`): os logs `travadas.txt` e `musica.txt` do aparelho mostraram que **quase toda travada tem exatamente 8010 ms**, o tempo limite de uma transferência USB: listar pasta, miniatura, abrir música e decodificar imagem **do pendrive** esperavam 8 s e voltavam com "erro 5" (pastas `roms`, `x86_64-efi`, `efi`, `System` do ISOIMAGE; o leitor `VendorCo_ProductCode`). Como tudo roda no laço da tela, ela congelava a cada toque no Arquivos. Correções: (1) tempo limite depois da abertura **8 s → 2,5 s** (leitura de 64 KiB leva milissegundos; a abertura mantém 8 s); (2) quando uma leitura estoura, depois do "reset recovery" ela é **refeita com 1/4 do tamanho** (64 → 16 → 4 KiB, no máximo 3 estouros) e o tamanho aprendido fica para as próximas (alguns pendrives travam com transferências grandes); (3) **disjuntor por unidade**: se um pedido falha depois de ≥1,5 s, a unidade **recusa pedidos por 15 s** (erro imediato) em vez de congelar a tela de novo a cada toque/miniatura/varredura. +1 teste (xhcicore 25 → 26: pendrive simulado que ignora leituras >8 KiB, dados conferidos). **Não testado no aparelho. A causa de fundo (por que esse pendrive/leitor ignora certas leituras) não foi provada**; se continuar, o `usb.txt` agora registra "passa a ler no máximo N KiB" e "recusando pedidos por 15 s".
- **Imagens 4K, MP3 que "ficava procurando" e player minimalista**:
  - **PNG 4K (e maiores) abre no app Imagens** (`netcore::image::decode_png_fit`, `media.rs`): o PNG era descompactado inteiro na RAM (3840×2160 RGBA ≈ 33 MB + cópias) e recusado acima de 8 megapixels. Agora é descompactado **linha a linha em fluxo**, já reduzido por média de área para caber na tela, então a memória gasta é só o arquivo + a imagem final; limite novo: **120 megapixels** (JPEG continua 60 MP, reduzido 1/2-1/8 na decodificação). +2 testes (PNG 3840×2160 em vários IDAT; PNG pequeno exato e limite de tamanho). Corrigido junto um bug do primeiro rascunho (o fluxo perdia as últimas linhas quando o buffer de saída enchia).
  - **MP3/WAV de pendrive: carregamento na RAM com status visível** (`media.rs::Playback`): em vez de decodificar lendo o pendrive aos pedacinhos (cada leitura USB é síncrona), o arquivo (até 64 MB) é **copiado inteiro para a memória, 256 KB por quadro (≤25 ms)** e só então decodificado. A faixa de aviso mostra **"Carregando música… N%"** e, se falhar, **o motivo** ("erro ao ler o pendrive", "formato de áudio não reconhecido") em vez de ficar "procurando" para sempre; a varredura fica em pausa durante o carregamento. O relógio do app **não pula mais a faixa** quando a duração é desconhecida (0 s). `musica.txt` registra o início do carregamento e a duração. **Não testado no aparelho; a causa real do "não toca" ainda não foi provada** (preciso do `/downloads/musica.txt`).
  - **Player minimalista escuro**: botão (cartãozinho) no canto da barra do player abre um cartão escuro: título, artista, **tempo grande (00:06)**, anterior/pausar/próxima, linha fina de progresso no topo (toque busca) e volume com alto-falantes; o mesmo botão volta para a lista. Os ícones de embaralhar/coração/repetir da imagem de referência **não foram feitos** (o app não tem essas funções). +2 testes (fer-core 218 → 220), novo quadro `27_musica_mini`. **Não testado no aparelho.**
- **Menos travadas: a varredura de músicas deixou de rodar sozinha** (`fer-gui/src/media.rs`): relato: "trava mais" depois das versões com música de pendrive. Causa provável: assim que um pendrive era montado, a GUI listava até 600 pastas e abria cada `.mp3`/`.wav` para ler tags, **tudo no laço da tela, com leituras de USB síncronas**: cada leitura congelava a tela e a varredura seguia a cada volta do laço. Agora: (1) **só varre com o app Música aberto** (o pendrive continua aparecendo no Arquivos e o MP3 abre pelo Arquivos); (2) **uma operação por vez** (listar uma pasta ou ler as tags de um arquivo) e depois **espera 3× o tempo que ela levou** antes da próxima, então a tela fica livre ~75% do tempo; (3) limite de **200 pastas** (era 600); (4) a **forma de onda** da faixa que toca é calculada **aos poucos** (2 pontos por quadro, lendo 8 KiB por ponto em vez de 24 KiB) em vez de tudo de uma vez (antes: ~3,8 MB lidos de uma vez ao tocar); (5) **miniaturas** só quando o dedo não está na tela (rolar a lista fica fluido) e com a mesma espera de 3× entre uma e outra. +1 teste (mp3core). **Não testado no aparelho.** A trava da **partida** (driver USB/ACPI) continua sendo investigada pelo `/downloads/travadas.txt`: se a trava ao ligar persistir, preciso dessa foto.
- **MP3/WAV: abrir pelo Arquivos e registro `/downloads/musica.txt`**: relato: "o mp3 do pendrive não abriu nem tocou no app de música". Causa provável: **tocar duas vezes num `.mp3` no Arquivos só mostrava um aviso** (só as fotos abriam); a música só entrava pela varredura automática. Agora abrir `.mp3`/`.wav` no Arquivos (sistema ou pendrive) abre o app Música, lê as tags e **toca** (se já está na biblioteca, toca na hora; se não, entra na biblioteca e toca; se não abre, o aviso diz o motivo). A busca no meio da faixa só reinicia o áudio quando o **relógio do app pula** (antes, um áudio atrasado por lentidão disparava um recomeço, que só pioraria). Novo registro **`/downloads/musica.txt`**: pastas varridas (itens e quantos de áudio), arquivos que **não abriram** com tamanho, início de reprodução, buscas e fim da varredura. Conferido no computador: MP3 gravados num pendrive FAT32 simulado (pasta com acento e espaços) abrem e decodificam **byte a byte iguais** à leitura na RAM (7 arquivos, com busca e picos), e MP3 de 3 minutos (320 kbps, VBR, ID3v2.3/2.4 com capa) abrem e decodificam ~650x mais rápido que o tempo real. +1 teste (fer-core 217 → 218, fatcore +1). **Não testado no aparelho; se ainda falhar, o `musica.txt` e o `travadas.txt` dizem onde.**
- **Som repetido 4-5 vezes e registro de travadas** (`hdacore::driver`, `fer-gui/src/stall.rs`): relato: "às vezes o sistema trava um tempo ao ligar" e "o barulho de abrir/fechar app/arrastar repete 4-5 vezes seguidas". **Causa do som repetido (reproduzida em teste)**: o áudio sai de um anel cíclico de 128 KiB (0,68 s) e a GUI só escreve ~80 ms à frente; quando o laço principal fica parado (USB, ACPI, decodificação), o hardware passa do que foi escrito e **relê o anel**, repetindo a cada volta o som que sobrou (um clique de 0,5 s tocou ~13 vezes num teste de travada de 1,7 s). Correção: (1) o que já foi tocado é **zerado atrás do ponteiro do hardware** a cada quadro, então depois do que foi escrito só sai silêncio; (2) `Driver::quiesce` zera o anel inteiro antes de uma travada longa: o gancho `som::stall_hook` é chamado pelas esperas do driver USB (`sleep_ms`/`now_ms`) e zera se o áudio ficou 350 ms sem ser alimentado, e a decodificação de foto e a forma de onda chamam `quiesce_now` antes de começar (custa no máximo ~80 ms de som já escrito). +2 testes (hdacore 25 → 27: travada longa e travada curta sem repetição). **O que NÃO foi corrigido: a própria travada** (a tela e o toque ficam parados durante a espera). O driver USB (reset do controlador, enumeração de hub com retentativas, `Msc::open`) e outros trabalhos do boot rodam no mesmo laço da interface, com esperas de 100 ms a 8 s. Para achar o culpado de verdade, a GUI agora grava **`/downloads/travadas.txt`**: cada etapa do laço que passa de 120 ms (bateria, botões/ACPI, driver de som, USB, varredura de músicas, decodificação, miniaturas, desenho) com hora e duração. **Não testado no aparelho.**
- **Música de arquivos (MP3/WAV, pendrive), app Imagens e miniaturas no Arquivos** (`userland/mp3core`, `userland/jpegcore`, `fer-gui/src/media.rs`, `shell/photos.rs`):
  - **Música**: o app agora toca **`.mp3` e `.wav`** de `/musicas` e de **qualquer pendrive** (`/usb/*`, até 6 níveis de pasta, 3000 faixas). A varredura é incremental (≤ 12 ms por volta do laço): título, artista, álbum (se não houver tag: nome do arquivo, "Desconhecido", nome da pasta) e duração vêm das tags ID3v2/ID3v1; a forma de onda só é calculada quando a faixa toca. As faixas entram na biblioteca aos poucos e **saem sozinhas quando o pendrive é removido** (se estava tocando, para; as 15 embutidas não são afetadas). `mp3core`: MP3 em fluxo (nanomp3, janela de 16 KiB; MPEG-1/2/2.5, CBR/VBR/Xing, mono/estéreo, busca por tempo) e WAV PCM 8/16/24/32 bits em fluxo; `hdacore::player` ganhou fonte em **fluxo** (anel compartilhado com 0,6 s de histórico, porque o driver "volta atrás" para encaixar sons de interface). O player decodifica ~2 s à frente. As listas de álbuns e de faixas **rolam por arrasto** e têm barra de rolagem; a faixa de aviso agora mostra "Procurando músicas…" ou "Sem driver de som" (antes mostrava sempre que o som era silencioso).
  - **Imagens** (antes "Galeria", vazio): abre `.jpg`/`.jpeg`/`.png` tocando duas vezes no Arquivos (também em pendrive); mostra a foto inteira na tela, **anterior/próxima** (botões, setas do teclado ou deslizar o dedo) pelas imagens da mesma pasta, **zoom 2×** (botão ou toque na foto; arraste para mover), e **"Papel de parede"** (recorta o centro para preencher a tela e refaz o recorte se a resolução/rotação mudar; não é salvo no disco porque a raiz é RAM). `jpegcore`: decodificador JPEG próprio (baseline e progressivo, 4:4:4/4:2:2/4:2:0/4:4:0/cinza, orientação EXIF, decodifica já **reduzido 1/2, 1/4 ou 1/8** para caber na memória: foto de 12 MP não precisa de 48 MB), conferido contra a libjpeg. PNG até 8 megapixels (o navegador continua com 1).
  - **Miniaturas no Arquivos** (sistema e pendrive): imagens ganham miniatura 96×96 (recorte central) no lugar do ícone, **uma por volta do laço e só das visíveis** (+1 fileira); JPEG com miniatura EXIF lê só os 128 KB iniciais; arquivos > 8 MB (PNG > 3 MB) ficam com o ícone. Cache de 240 miniaturas na RAM; falha também é lembrada (não tenta de novo).
  - Testes: mp3core 8 (tags v1/v2.3/v2.4/Latin-1/UTF-16, CBR/VBR, 22/24/44,1/48 kHz, busca, arquivos truncados e corrompidos, WAV em 5 formatos), jpegcore 11 (contra libjpeg), hdacore 25 (+4 de fluxo), fer-core 209 → 217 (biblioteca com pendrive, remoção, rolagem, abrir imagem, passar de imagem, papel de parede, miniaturas). **Precisa recompilar o userland (dependências novas: `nanomp3`, `libm`). Não testado no aparelho.** Limites: o pendrive lento pode "engasgar" a tela por alguns instantes durante a varredura/decodificação (tudo roda no laço da interface); a forma de onda de um MP3 em pendrive trava a tela ~0,2–1 s na primeira vez; busca em MP3 sem tabela Xing é aproximada; ID3 com imagem de capa é ignorado; sem GIF/BMP/WebP; PNG entrelaçado não abre; miniatura de foto sem miniatura EXIF precisa ler o arquivo inteiro.
- **USB: NTFS somente leitura (`fatcore::ntfs`)**: pendrives e HDs externos formatados no Windows agora abrem no Arquivos (`/usb/<rótulo>`, ícone de disco, "somente leitura"). Lê: MFT com **lista de atributos** (arquivos muito fragmentados), dados **residentes** e **não residentes**, arquivos **esparsos**, **comprimidos (LZNT1)**, pastas pequenas e grandes (`$INDEX_ROOT` + `$INDEX_ALLOCATION`, em várias camadas), nomes Unicode/longos, busca sem diferenciar maiúsculas, e confere os "fixups" de cada registro (rejeita registro gravado pela metade). Esconde os arquivos de sistema (`$MFT`, `$Extend`…) e os marcados oculto/sistema (como o exFAT). Avisa no `usb.txt` se o volume está **sujo** (Windows hibernou ou foi desligado sem ejetar: o conteúdo pode estar desatualizado). Setor de 512 B e 4 KiB. **Não lê**: arquivos criptografados (EFS, devolve erro claro), BitLocker, pontos de reanálise (atalhos/links) e fluxos alternativos; **não escreve** (copiar DO pendrive funciona, copiar PARA ele é recusado). Testado contra imagens NTFS reais criadas pelo `mkntfs`/`ntfs-3g` (`fatcore/tools/make_ntfs_fixture.py`): 1516 arquivos conferidos por CRC (pasta com 1500 arquivos, esparso, comprimido, Unicode) e um disco cheio e esburacado com arquivo de 18 MB em milhares de extensões. +4 testes (fatcore 20 → 24 com as imagens-oráculo; 16 → 18 sem elas). **Não testado no aparelho.**
- **Arquivos: aba "Unidades" e barras de rolagem**: a barra lateral ganhou uma entrada **"Unidades"** (ícone de disco, ao lado de "Disco do Fer"); tocar nela abre `/usb`, onde **cada pendrive aparece como uma pasta** (ícone de disco). Os pendrives deixaram de aparecer um a um na barra lateral, então muitos pendrives não a enchem. Sem pendrive, a tela diz "Nenhuma unidade conectada". Tirar o pendrive que está aberto volta para a raiz; quem está na lista de Unidades continua nela. **Barras de rolagem**: a grade ganhou uma barra à direita (arraste a faixa da borda direita ou arraste a própria grade) e a barra lateral rola por arrasto, com o botão de configurações fixo embaixo (o limite de 8 atalhos foi removido). **Proteções**: a lista de Unidades e a pasta-raiz de uma unidade não podem ser excluídas nem receber "nova pasta"/"novo arquivo", e não se cola nada direto em "Unidades" (é preciso abrir a unidade). fer-core 206 → 209 testes (o teste antigo das unidades na barra lateral foi reescrito). **Não testado no aparelho.**
- **USB: hub que falha ao configurar não é mais abandonado (5º teste: "porta raiz 1: enumeração falhou: tempo esgotado (Configure Endpoint (hub, atualizar slot))")**: com o pendrive direto na porta o sistema de arquivos aparece; atrás do hub não. O comando de configurar o hub não completou, e depois disso a porta ficava marcada como falha até desconectar. Agora (1) um comando sem resposta **aborta e reinicia o anel de comandos** (CRCR.CA, espera CRR=0, reaponta no próximo TRB livre) em vez de deixá-lo travado; (2) porta raiz ou porta de hub que falha na enumeração é **tentada de novo, até 3 vezes no total, a cada 1,5 s**, e só então desiste (sem laço infinito); o `usb.txt` diz "vai tentar de novo (tentativa N de 3)". +2 testes (xhcicore 23 → 25: recupera sozinho se o dispositivo acordar; desiste depois de 3 falhas). **Não testado no aparelho; se o hub continuar falhando a causa pode ser o hub barato (1a86:8095) ou a energia.**
- **USB: recuperação depois de tempo esgotado (4º teste no Surface Go: "não consegui abrir o pendrive: tempo esgotado" e timeouts em cadeia no hub)**: um pedido que expirava continuava na fila do endpoint, e o controlador o executava antes de qualquer pedido seguinte, então depois do primeiro timeout tudo o que vinha atrás também expirava (hipótese consistente com o log, **ainda não confirmada no aparelho**). Agora, ao expirar, o driver faz **Stop Endpoint + Set TR Dequeue** (`Xhci::recover_endpoint`), joga fora a fila pendente e esquece eventos atrasados; o armazenamento faz **reset recovery do Bulk-Only** (Mass Storage Reset + limpar halt dos dois endpoints) e `Msc::open` tenta 2 vezes; a GUI tenta abrir de novo o pendrive 2 vezes mais, a cada 2 s, em vez de desistir na primeira falha. Simulador: Stop Endpoint e Mass Storage Reset. +2 testes (xhcicore 21 → 23: a leitura seguinte a um timeout devolve os dados certos; o EP0 não fica emperrado). A tela pode ficar parada alguns segundos enquanto um pendrive problemático é tentado.
- **USB: FAT12 e ISO9660 (pendrives de instalação)**: o 3º teste no Surface Go mostrou que o SanDisk é um pendrive de instalação de Linux (disco ISO9660 + partição EFI **FAT12**, uma partição vazia e outra que deu timeout de leitura), e nada disso era FAT16/32. `fatcore` agora monta **FAT12** (leitura e escrita; FAT de 12 bits com entradas que cruzam setores; testado com disquete de 1,44 MB e validado nos dois sentidos com a `pyfatfs`) e **ISO9660 somente leitura** com nomes **Joliet**, **Rock Ridge** ou ISO simples (testado com ISOs gerados pela `pycdlib` nos 3 formatos). Uma ISO híbrida montada no início do disco não impede mais olhar as partições (aparecem o ISO e a partição EFI). +6 testes (fatcore 20). Corrigido o dublê de teste `MemBlock`, que apagava o buffer em vez de acrescentar (o adaptador real já acrescentava). **Não testado no aparelho.**
- **USB: leitura da GPT explica o que viu e usa o cabeçalho de reserva** (`fatcore::part::partitions_diag`): o log mostra se o cabeçalho GPT primário/de reserva tem a assinatura, onde estão as entradas, quantas estão em uso e por que alguma foi descartada; se o primário estiver ruim, usa o de reserva (último setor); entrada que passa do fim do dispositivo é ajustada em vez de ignorada. +1 teste (fatcore 14). Motivo: no 2º teste os dois pendrives passaram a dizer "nenhuma partição reconhecida" sem dizer por quê.
- **USB: o log de montagem agora diz o que há em cada partição** (`fatcore::part::identify`): assinatura (NTFS, ext2/3/4, ISO9660, exFAT, BitLocker, FAT) e o motivo da recusa do FAT. Motivo: no 1º teste do estágio 2 os dois pendrives (GPT com 4 e 2 partições, estilo "pendrive de instalação") não montaram nada e o log só dizia "não suportado".
- **USB, estágio 2: o pendrive aparece no Arquivos (`userland/fatcore`, `docs/USB.md`)**: os dois pendrives já eram detectados (capacidade, GPT) mas nada os montava. Novo crate `fatcore` (sem dependências, `no_std`): **partições GPT e MBR** (CRC conferido, protetor 0xEE, "superfloppy"), **FAT16/FAT32 com leitura e escrita** (nomes longos VFAT com checksum, nomes curtos `~N` sem colisão, acentos, pastas que crescem, criar/gravar/truncar/apagar/mkdir/rmdir, "sem espaço" tudo-ou-nada, FATs duplicadas, FSInfo invalidado e marca de volume sujo durante a escrita, limpa por `sync()`), e **exFAT somente leitura**. 16 testes, incluindo um verificador de consistência (cadeias, FATs iguais, vazamento de clusters, checksum LFN) e **validação cruzada com a `pyfatfs`** (imagem gravada por nós lida por ela e o inverso, FAT32 e FAT16). A GUI monta cada volume em **`/usb/<nome>`** (nome = rótulo; espaços viram `_`; repetidos ganham `-2`), mostra na barra lateral do Arquivos em **"Unidades"** (ícone de disco), roteia copiar/mover/excluir/nova pasta pelo motor existente (o `GuiVfs` manda `/usb/...` ao pendrive e o resto ao kernel), grava a data/hora do relógio e chama `sync()` ao fim de cada trabalho. Tirar o pendrive fecha os arquivos abertos e, se você estava nele, volta para a raiz (+1 teste de interface; fer-core 205 → 206). **Precisa recompilar o userland. Nada disso foi testado no aparelho**, e escrever em pendrive de verdade merece cuidado: teste primeiro com um pendrive sem nada importante. Limites: sem renomear; FAT12 e exFAT-escrita não suportados; só a primeira partição reconhecida de cada tipo é garantida em pendrives exóticos; copiar de/para `/usb` passa pela RAM de 32 MiB; "ejetar" ainda não existe (espere a cópia terminar antes de puxar o pendrive).
- **USB: 1º teste no Surface Go (visto em `/downloads/usb.txt`)**: o xHCI Intel 8086:9D2F foi achado (PCI 00:14.0), acordou, DMA ok, mas o driver parou porque o controlador pede **34 páginas de scratchpad** e o limite era 32. Limite subido para 120 (a região de DMA tem 256 páginas); +2 testes (34 páginas com hub e dois pendrives; excesso falha com mensagem clara) e correção do simulador (campos alto/baixo do scratchpad). **Ainda não visto o resto da inicialização no aparelho.**
- **USB, estágio 1: driver xHCI com hubs e pendrives (`docs/USB.md`, crate `userland/xhcicore`)**: controlador xHCI (Intel 8086:9D2F do Surface Go e `qemu-xhci`) liberado no kernel (`pci::ALLOWED` 15 → 17, +1 teste); driver completo em Ring 3: handoff da BIOS, reset, scratchpad, anéis de comando/evento/transferência, portas, endereçamento, descritores, **hubs USB 2 (com TT) e USB 3 (route string, SET_HUB_DEPTH) em cascata**, hot-plug/remoção em árvore sem vazar DMA, e **armazenamento em massa BOT/SCSI** (capacidade, leitura/escrita em pedaços de 64 KiB, blocos de 512 B a 4 KiB, STALL, proteção de escrita, tempo limite). Testado contra um xHC simulado que fiscaliza o driver (19 testes: raiz FS/HS/SS, contextos de 32/64 bytes, hubs em cascata, TT, remoção, dispositivo quebrado, dispositivo morto). A GUI sobe o driver ~5 s depois do desktop e grava `/downloads/usb.txt` (controlador, dispositivos, capacidade, setor 0/partições). **Precisa recompilar kernel e userland. Não testado no aparelho.** Ainda não monta o pendrive: FAT32 e `/usb/<nome>` no Arquivos são o estágio 2.

- **Raiz em RAM com 32 MiB e arquivos de qualquer tamanho (`kernel/src/vfs/ramfs.rs`, `PoolFs`)**: o `RootRamFs` (32 nós × 16 KiB fixos) foi trocado por um sistema de arquivos em blocos de 4 KiB, estilo FAT: **256 nós** e um pool de **8192 blocos (32 MiB)**. Um arquivo usa quantos blocos livres houver (fotos, músicas e vídeos curtos cabem), crescer é tudo-ou-nada (sem arquivo pela metade em `ENOSPC`), excluir/truncar devolve os blocos, lacunas leem como zero, acesso sequencial em O(1) por cursor. Todo o estado inicial é zero, então os 32 MiB ficam no `.bss` (conferido: `.data` ~2 KiB, `.bss` ~33 MiB; o arquivo do kernel não engorda). `/tmp` continua com `RamFs` de 2 KiB. Testes do kernel 165 → 172 (arquivos de 100 KB, fronteiras de bloco, lacunas/truncate, falta de espaço, intercalação de arquivos, 256 nós, tudo-zero). Continua **volátil**: some ao desligar até existir driver de disco interno. Usa +32 MiB de RAM do kernel (QEMU de 256 MiB segue servindo). **Precisa recompilar o kernel. Não testado no aparelho** (sem build bare-metal aqui). Nomes continuam só ASCII sem espaço.
- **Arquivos: segurar abre menu, arrastar e soltar, copiar/recortar/colar, excluir, nova pasta, seleção múltipla** (`fer-core::fsjobs` + `shell/files/ops.rs`). Segurar um item por 0,45 s o "pega" (som + destaque); soltar sem mexer abre o menu (Abrir, Copiar, Recortar, Colar aqui, Excluir com confirmação, Selecionar, Nova pasta); mexer depois de segurar vira arrastar e soltar sobre pastas da grade, breadcrumbs ou atalhos da barra lateral. Mesma unidade = mover; de/para `/usb/<nome>` = copiar (nunca apaga o pendrive); nunca sobrescreve (nomes `-2`, `-3`); mover = copiar e só então apagar a origem; falha apaga o arquivo parcial e mostra o motivo. O motor trabalha em fatias de 64 KiB por volta do laço, sem travar a tela. Atalhos de sistema (Imagens, Vídeos, Documentos, Música, Downloads) com ícones próprios, criados no boot (melhor esforço). `nxrt::sys::rmdir` novo. Testes: fer-core 164 → 205 (motor 18, interface 12, foco 2). **Não testado no aparelho.** Limites atuais: a raiz em RAM agora tem 256 nós e 32 MiB (veja a entrada acima), é volátil e os nomes são só ASCII; sem renomear; sem atalhos de teclado.
- **Foco no app aberto**: toques durante a animação de minimizar/fechar e teclas (exceto Esc) com um app em primeiro plano não chegam mais à home por trás.

- **Driver de vídeo, etapa 3: resolução nativa 1800x1200 sem o escalador (`docs/VIDEO.md`)**: cartão em Configurações → Tela troca o plano 1 do pipe A para um buffer novo (stride 7232 B, 4 MiB da GGTT), desliga o escalador e ajusta PLANE_STRIDE/SIZE/PIPESRC, tudo **dentro do vblank**, com conferência por releitura e **reversão automática em 10 s se você não tocar na tela**. `gpucore::NativePlan` (planejamento puro: precondições, lista de escrita, lista de reversão, verificação das 3143 PTEs da GGTT) com 3 testes (gpucore 12 → 15). **Kernel:** o framebuffer do Ring 3 (`CAP_FB`) ganha uma janela de 16 MiB da abertura gráfica, só quando o `fb.addr` do GRUB é a BAR2 da HD 615 (`pci::fb_aperture_window`, +1 teste; `FbDesc.flags` bits 52..63); a BAR2 continua fora do `mmio_map`. Núcleo: cartão fundido com "Resolução atual" (+1 teste, quadros de referência regravados). **Precisa recompilar kernel e userland. Não testado no aparelho.**
- **Cópia para a tela mais rápida**: `RowPresenter` (fer-core) escreve no framebuffer só as linhas que mudaram, guardando um hash de 64 bits por linha (~6 KiB) em vez da cópia de 4 MiB do quadro anterior que antes estourava o heap; escritas de 128 bits (`copy_u32`) em vez de 32 bits. A GUI deixou de usar `AutoPresenter::full_only()` (cópia completa de 14,2 ms por quadro no Monitor). Testes: fer-core 164 → 168 (idêntico à cópia completa quadro a quadro, hash detecta qualquer pixel, `copy_u32`). **Novo teste de escrita no boot**: `/downloads/video-escrita.txt` com MiB/s de escrita no framebuffer (32 bits e 128 bits) e um veredito (write-combining efetivo ou sem cache). O kernel já mapeia o framebuffer como WC pelo PAT; se o teste mostrar UC, a causa provável é o MTRR. **Não medido no aparelho.**
- **Driver de vídeo, etapas 0 e 1 (`docs/VIDEO.md`)**: o diagnóstico agora lê o **transcoder EDP** (o anterior olhava o transcoder A, que no painel interno do Gen9 é zero): temporização, pistas/bpc/modo, taxa do enlace, taxa de atualização medida, sequenciador do painel e **registradores da luz de fundo**. Novo `gpucore::Backlight` + `MmioW`; **brilho por hardware opt-in** (`/downloads/video.cfg` com `brilho=1`; só o ciclo de trabalho do PWM do PCH, piso 8 %, leitura de volta, restaura ao sair, marcador contra travamento). Kernel: arquivos da raiz do RamFs de 2 → 16 KiB (os diagnósticos eram cortados em 2048 bytes). Testes: gpucore 5 → 10, kernel +1. **Precisa recompilar kernel e userland. Não testado no aparelho.** **Botão em Configurações → Tela: "Brilho e vsync por hardware"** liga/desliga **na hora** (sem reiniciar): aplica o brilho do slider no PWM da luz de fundo e liga o vsync; desligar restaura o ciclo do firmware. Motivo: no Surface Go não há disco ATA, a raiz é um RamFs volátil e `/downloads/video.cfg` se perde a cada boot (o arquivo continua sendo gravado e lido no boot, mas só persiste com disco). **Vsync opt-in** (`video.cfg` com `vsync=1`: espera o contador de quadros antes de copiar a imagem; só leitura). Revisão após o 1º e o 2º teste (o contador e a varredura estão no pipe A 0x70040/0x70000, não no transcoder EDP; PSR/DC desligados; 60,05 Hz): taxa de atualização por M/N do enlace, PSR/DC_STATE e amostras da GGTT no diagnóstico; pipe A marcado como alimentado pelo transcoder EDP.
- **CORREÇÃO: o estilo SNES é só das músicas.** Os sons do sistema voltam a ser exatamente os do Fer original (sem tema, sem seletor; pasta `assets/sons/snes` e `charger_off` removidas). As 5 melodias SNES viraram **músicas do app Música** (álbum "Aventuras em 16 bits": Campos Verdes, Vila ao Entardecer, Caverna de Cristal, Castelo nas Nuvens, Luar no Lago), geradas por `scripts/gen-musicas-snes.py`; biblioteca 10 → 15 faixas (~+6 MB; imagem ~20 MB de 24 MiB). "Tirou o carregador" usa o som de dispositivo removido do original.
- **Som de tirar o carregador** (`carregador_removido`, novo em SNES; no tema Clássico usa o "dispositivo removido" do original) e gancho `Shell::device_plugged(bool)` para os sons de periférico USB conectado/removido. O Fer ainda não tem driver USB, então os periféricos só tocam quando esse driver existir; carregador (inclusive USB-C) já funciona pela leitura da bateria.
- **Sons do sistema + sons SNES (`docs/SONS-E-ANIMACOES.md`)**: os 21 sons do Fer original (clique, chaves, deslizar, bloquear/desbloquear, erro, volume…) foram copiados e há **21 sons novos em estilo SNES** (melodias curtas sintetizadas por `scripts/gen-sons-snes.py`, estilo SPC700, determinísticos). Tocam nos mesmos eventos do original: desbloquear/bloquear, abrir/fechar app, fechar todos, painel e menu de energia (deslizar), tique de volume, tile sem driver (erro), cliques em Configurações, carregador (carregando), bateria ≤ 25 % (bateria fraca) e inicialização quando o driver sobe. Botão "Testar som" em Configurações → Som (o tema SNES de sons do sistema foi removido, veja a correção acima). Mixer novo em `hdacore::mix` (música + 8 vozes, mesmo ganho e `soft_clip` do original) com 80 ms de fila e "voltar atrás" por pontos de controle: o clique sai em ~10–35 ms. O driver de som sobe em ~3,5 s (antes ~6 s e dependia dos botões); o laço principal espera ≤ 8 ms enquanto há áudio. Testes: hdacore 21 + `tests/sons.rs` (2), núcleo +19 (`shell/feel.rs`). **Precisa recompilar o userland. Não testado no aparelho** (o driver HDA em si funcionou: ALC298).
- **Papel de parede padrão: Preto** (quem já escolheu outro mantém). Os quadros de referência usam o papel colorido.
- **Animações iguais às do Fer original** (tabela em `docs/SONS-E-ANIMACOES.md`): molas do bloqueio/abas/painel/menu de energia (150·22, 230·26, 260·27, 230·24); desbloquear com Fluent 333 ms e regras de soltura do original (30 % ou 800 u/s; toque dá empurrãozinho); bloquear agora **anima** (a tela de bloqueio desce sobre a home; apps e painel recolhem); a home aparece por baixo do bloqueio e os ícones entram em cascata com ele subindo; rolagem da grade com arremesso, atrito exponencial, elástico e mola crítica; painel de ajustes acompanha o dedo e solta com Fluent (30 %/500 u/s, fecha < 65 %); troca de abas com a regra e a velocidade do original; deslizar o app pela borda de baixo (minimiza < 80 % ou 700 u/s). Continuam diferentes: animação de boot (mantida), notificações/Feed/PIN (não existem no Fer), paralaxe do fundo.
- **Driver de som (Intel HD Audio, `docs/SOM.md`)**: o app Música toca pelo alto-falante/fone. `hdacore` ganha reset do link, CORB/RIRB, enumeração do codec, caminho pino→DAC, EAPD/amplificadores, fluxo DMA cíclico (BDL) e player de WAV (16 kHz→48 kHz, volume por software); `fer-gui/som.rs` liga ao hardware (sobe ~6 s, trava-segura em `/downloads/som.txt`, `som.cfg` com `gpio=XX`). Kernel: DMA e `pci_wake` liberados para o HD Audio 9D71 e DMA para os do QEMU (o DSP SST 9D70 continua só leitura). Testes: hdacore 3→17 (simulador), kernel +1. **Precisa recompilar o kernel e o userland. Não testado no aparelho.**
- Icone de bateria: animacao de carga (segmento enchendo / onda de brilho) enquanto o carregador esta ligado.
- Bateria: o raio de carregamento aparece sempre que a tomada esta ligada (inclusive 100 % carregada).

- Bateria: `ToBCD`/`FromBCD` (5B 29/28) no interpretador AML — o `_BIX`/`_BIF` do Surface usam; sem eles a capacidade ficava desconhecida e o ícone não aparecia (4º teste).
- Bateria: causa achada no 3º teste: `MBTS`/dados da bateria ficam na janela de memória do EC `EMEM` (0xFE708000, SystemMemory) e o kernel a recusava. Kernel: `acpi_mmio` ganha largura (1/2/4) e a janela EMEM 0xFE708000..0xFE709000 SOMENTE LEITURA; testes do kernel atualizados. Precisa recompilar o kernel.
- Bateria (revisão após o 1º teste no Surface Go): `_STA=0x0F` escondia o ícone; agora o `_BST` válido vale mesmo com `_STA` ausente, e há diagnóstico novo (`bateria-aml.txt`, `bateria-ec.txt`, acessos do `_STA`).
- **Driver de bateria separado (`amlcore::battery`, `docs/BATERIA.md`)**: sai de dentro do motor dos botões e liga sozinho antes dele (~2,5 s). Valida cada leitura (EC mudo/zeros, 0xFFFFFFFF, restante absurdo → nunca um "0%" falso), segura a última leitura por 2 falhas e some com o ícone na 3ª, reconhece a tomada a cada 2 s (estado muda na hora, `_BST` relido 1,5 s e 5 s depois), filtra o ruído do %, aceita `PNP0C0A`/`MSHW0146`/`_CID`/qualquer `_BST` e soma até 4 baterias. Só fala com o EC. Diagnóstico em `/downloads/bateria.txt` e linha no Monitor; proteção própria contra travamento no AML. Testes: amlcore 18→35 (13 de bateria). **Não testado em hardware real.**
- **Botões físicos e modo ACPI (SCI_EN) ligam sozinhos no boot** (~4 s depois do desktop); os cartões "Botões físicos" e "Modo ACPI" saíram do Ajustes. Proteção: se o boot anterior travou carregando o AML (`botoes-1.txt` ainda diz "iniciando"), pula o automático e avisa no Monitor.
- **Driver de bateria (ACPI)**: `PNP0C0A` (`_STA`, `_BIX`/`_BIF`, `_BST`, lido na partida e a cada 10 s) e adaptador `ACPI0003` (`_PSR`). Ícone na barra de status em todas as telas: 4 segmentos (verde, laranja, laranja-avermelhado, vermelho), % ao lado, **pisca no vermelho (≤25%) fora da tomada**, **raio** quando carregando. Sem bateria/sem leitura: o ícone some. Monitor mostra a linha `bateria:`. Não testado em hardware real (o AML da Surface pode não executar; erros vão para `botoes-1.txt`).

- **Gestos e volume (portados do Fer original)**: com a tela apagada, UM toque nao acorda e DOIS toques seguidos (ate 0,6 s, perto um do outro) acordam na tela de bloqueio (o toque nao desbloqueia); as teclas de volume mostram a pilula de volume no alto da tela (alto-falante, barra, porcentagem; desce da barra de status e some em ~1,6 s). Nao testado no aparelho.
- **Botao de energia**: com o modo ACPI ligado (Ajustes -> Som), um toque bloqueia e apaga a tela (ou acorda); TRES toques seguidos abrem o menu de energia (o firmware so avisa o inicio do aperto, entao nao da para medir "segurar"). Nao testado no aparelho.
- **Botoes de volume/energia como teclas**: o Surface Go ja entrega volume+ como tecla do 8042 (0x130); a interface agora reage a 0x130 (volume+), 0x12E (volume-) e 0x15E (energia). Volume- e energia nao confirmados no aparelho.
- **Botoes fisicos — motor ACPI (experimental, NAO testado em hardware real)**: `amlcore::engine` roda o AML do Surface sobre o hardware (EC `_REG`/`_Qxx`, GPE0 `_Lxx/_Exx`, PM1, Notify, HIDD/intel-hid) e liga energia (menu de energia/acordar tela) e volume (+/-10%) a interface; detector passivo de GPIO; logs `/downloads/botoes-1.txt` e `botoes-2.txt`. Chave em Ajustes -> Som (desligado por padrao). Kernel: syscalls `acpi_io` (40) e `acpi_mmio` (41) filtrados (EC, PM1/GPE da FADT, janela GPIO; escrita so em STATUS/IS-IE). Testes: amlcore 18, kernel 162, shell +1. Detalhes em `docs/BOTOES-ACPI.md`.
- **Texto**: app de leitura de arquivos de texto (.txt, .md, .log…) em tema escuro, no estilo do Bloco de Notas; abre pelo Explorador de arquivos (somente leitura, até 256 KiB).
- Texto: abas em bolinhas (até 6 arquivos), como no navegador: nome à esquerda, "+" abre o Arquivos, "×" fecha a aba.
- **Música**: biblioteca com 10 faixas sintetizadas embutidas (16 kHz mono), álbuns, lista, barra do player, forma de onda real e volume. **Não toca som**: ainda não há driver de áudio (o app avisa isso).
- **Relógio**: relógio analógico e digital, data e cartão de alarme (o alarme **não toca**).
- **Volume**: controle no painel rápido e em Ajustes → Som.
- **Suspensão por inatividade**: bloqueia a tela, depois apaga (preto por software; a luz de fundo continua acesa) e acorda por toque/tecla. Tempo configurável em Ajustes → Tela. Causa real do congelamento **não diagnosticada**.
- **hdacore** + sonda somente leitura do Intel HD Audio (`/downloads/audio-diagnostico.txt`); o kernel libera o BAR0 do HDA (sem DMA).
- Kernel: módulo da GUI até 24 MiB, imagem carregada até 24 MiB, janela de 32 MiB (antes 4 MiB: a GUI não subia com as músicas).
- Explorador: o botão "+" da barra de ferramentas cria `novo-arquivo.txt` (e -2, -3…) na pasta aberta (o kernel não aceita espaço no nome). Ajustes → Rede: cartão "Wi-Fi · etapa 2" roda a etapa 2 com um toque.
- Wi-Fi Qualcomm etapa 2 (opt-in por `/downloads/wifi-etapa2.cfg`): acorda o SoC do QCA6174 (1 escrita), lê o ID do chip e o indicador do firmware, grava `wifi-etapa2-diagnostico.txt`. Não testada no aparelho.
- Wi-Fi Qualcomm: firmware 4.4.1-00309, board-2.bin (90 placas, com a do subsistema 168c:3370 do aparelho) e board.bin embutidos.
- Wi-Fi Qualcomm (`athcore`, `docs/WIFI-QCA6174.md`): etapa 1 somente leitura (PCI + conferência de firmware-6.bin/board-2.bin); kernel permite ler a configuração PCI do 168C:003E. Não testado no aparelho.
- ACHADO NO APARELHO REAL: o Wi-Fi do Surface Go é Qualcomm QCA6174 (168c:003e), não Marvell; o trabalho do 88W8897 (etapas 2-5a) não serve a este aparelho.
- Diagnóstico do Wi-Fi: quando o 88W8897 não é encontrado, lista todos os dispositivos PCI visíveis (no Surface Go real o chip NÃO foi encontrado, errno 19).
- Wi-Fi etapa 2: kernel permite DMA/bus-master para o 88W8897 (`dma: true`); etapa 5a (opt-in por `/downloads/wifi-dma.cfg`): liga o bus-master por instantes e grava `wifi-dma-diagnostico.txt`, sem escrever no chip nem enviar firmware. Correção: a GUI já tem CAP_DMA.
- Wi-Fi (etapas 3 e 4 de `docs/WIFI-ETAPAS.md`): firmware guardado e verificado por SHA-256, anéis de descritores e SHA-256 testados no host; **não ligados ao chip**; o Wi-Fi continua sem conectar.
- Não feito: driver de som real, drivers de botões (energia/volume) e USB-C, instalador, hibernação/luz de fundo reais.

## 0.23.0 — Gestos do Fer original, botão de bloqueio, papéis de parede e Wi-Fi (estágio 1)
- **Gestos portados do shell original** (testes de `tests/gestures.rs` adaptados): o toque agora mede a velocidade (últimos ~120 ms) e reconhece **flick** — um deslize curto e rápido troca de aba ou abre o painel de ajustes, um curto e lento não; **de baixo para cima, partindo da borda inferior**, volta à aba do meio; **`pointer_cancel`** desfaz o gesto (como o ACTION_CANCEL do Android) sem acionar nada; a **borda esquerda deixou de minimizar** o app (só a borda de baixo, como no original). As molas e curvas do Fluent Motion (`anim.rs`) já eram idênticas ao original.
- **Botão redondo de bloquear** (cadeado) ao lado do de energia no painel de ajustes rápidos, como no original. O tile "Bloquear" continua.
- **Papéis de parede:** os 10 predefinidos gerados por código (como no original) **mais as 30 fotos do shell Fer** (reduzidas para 540×960; miniaturas 96×60; ~2 MB na imagem). Nova página **Configurações → Papel de parede** com a grade de miniaturas; a escolha vale na tela de bloqueio e na inicial e é gravada em `/downloads/wallpaper.cfg` (só persiste se o sistema de arquivos persistir). Fotos em pé numa tela deitada aparecem inteiras sobre uma versão desfocada delas mesmas, como no original. As fotos têm 540×960: em 1800×1200 são ampliadas (ficam suaves, não nítidas).
- **Novo crate `wificore` + diagnóstico do Wi-Fi (Marvell 88W8897, ESTÁGIO 1, SOMENTE LEITURA).** Acha o chip (11AB:2B38), mostra o comando PCI e as BARs, mapeia a BAR0 e lê os registradores do `mwifiex_pcie` (offsets do `pcie.h` do Linux) para dizer se o chip está desligado, esperando firmware ou com firmware rodando. Procura `pcie8897_uapsta.bin` em `/downloads`. Grava `/downloads/wifi-diagnostico.txt` e mostra o estado e o roteiro em Configurações → Rede e Internet.
- **O Wi-Fi AINDA NÃO CONECTA.** Faltam, nesta ordem: o firmware proprietário da Marvell (não redistribuível, não incluído), DMA/bus-master para o chip (o kernel ainda tem `dma:false`), filas de descritores, comandos do firmware (scan/associar) e WPA2. Não dá para testar no QEMU. O shell original usava `iw`/`wpa_supplicant` do Linux, que o Fer não tem.
- **Não portado:** bloqueio por PIN/padrão/senha (só "deslizar" existe); o botão físico de energia depende de ACPI.

## 0.22.0 — Memória automática pelo mapa do GRUB + leitura dos registradores da GPU Intel
- **Pool de memória do kernel automático.** Antes: um array fixo no .bss (48 → 112 MiB) e o kernel ignorava a RAM real. Agora lê o **mapa de memória do Multiboot2**, separa o que é vital (imagem do kernel, módulos do GRUB, a própria estrutura Multiboot, firmware/ACPI/dispositivos) e usa a **maior faixa de RAM livre abaixo de 1 GiB** (limite da identidade do kernel) como pool de frames, até 1 GiB. QEMU: 128 MiB → pool 75 MiB, 256 MiB → 203 MiB, 2 GiB → 971 MiB. Sem mapa ou com RAM de menos, cai num pool de reserva de 48 MiB. Testes do planejador (`plan_pool`, `ram_regions`, `module_ranges`).
- **Ainda fixo:** o heap da GUI (96 MiB, gravado na imagem) e o limite de 1 GiB. Crescer sob demanda (brk/mmap) e mapear a RAM acima de 1 GiB são os próximos passos; com menos de ~140 MiB de RAM a GUI não sobe.
- **Novo crate `gpucore` + diagnóstico de vídeo (Intel HD 615, SOMENTE LEITURA).** Lê o que o firmware deixou: temporização do pipe A/B/C, plano de imagem (formato, tiling, stride, superfície), escalador do pipe, painel eDP, DDI, energia, linha de varredura (confirma que o pipe exibe) e a tabela GGTT; confere se o plano varre exatamente o framebuffer entregue pelo GRUB (BAR2 + superfície = endereço do GRUB). Grava `/downloads/gpu-diagnostico.txt`, mostra uma linha no monitor da tela de bloqueio e um cartão em Configurações → Tela. O kernel agora também informa à GUI o endereço físico do framebuffer (bits 12..51 de `FbDesc.flags`).
- Nada é escrito na GPU. Os endereços de registradores vêm do mapa Gen9 e foram só testados com um arquivo de registradores simulado: **o aparelho é quem confirma**.

## 0.21.0 — Resolução: escolha automática, lista HD…8K, proporção e escalonamento
- **Resolução interna separada da tela física.** A interface é desenhada numa resolução própria e **escalonada** ao copiar para o framebuffer (`present_scaled`: vizinho ou bilinear, com brilho, formato de cor e rotação; barras pretas quando a proporção difere). O toque e o mouse seguem o mapeamento (barras grudam na borda).
- **Configurações → Resolução (página nova):** Automática + XGA, HD 720p, Full HD, QHD 1440p, UW-QHD, 4K, DCI 4K, 5K, 8K; **Proporção** (da resolução, da tela, 16:9, 16:10, 3:2, 4:3, 21:9; mantém a contagem de pixels do predefinido); **Escalonamento** (automático/suave/rápido). Troca ao vivo, sem reiniciar. O que não cabe no heap fica **marcado "sem memória"** e é recusado com aviso; acima de ~2,3 Mpx marca "pesado".
- **Automática:** ~1 Mpx na proporção da tela (no Surface Go 3:2 = ~1224×816; no QEMU 1024×768), nunca maior que a própria tela. Escolha salva em `/downloads/display.cfg` (só persiste se o sistema de arquivos persistir).
- **Modo de vídeo do GRUB:** agora pede 1800×1200 (Surface Go 1), 1920×1280 (Go 2/3) e cai em 1024×768 se o firmware não oferecer. Há também uma ISO `-video1024` com o comportamento antigo.
- **Memória:** heap da GUI 32 → 96 MiB e pool de frames do kernel 48 → 112 MiB.
- **Não** muda o modo da placa de vídeo: isso exige o driver Intel (próxima etapa: primeiro só leitura dos registradores, mostrada no Monitor).
- Testes: módulo `display` (8), página de Configurações (2), mapeamento do toque (2), e no QEMU `test-gui` troca para HD 720p (confere barras pretas) e volta à Automática.

## 0.20.2 — Arrastar mais leve: escurecer a tela deixou de ser o gargalo
- Fotos no aparelho (0.20.1): toque já em 1,7 ms e laço de 4 ms com o dedo na tela, mas o **desenho custava ~9 ms/quadro**. Perfil no PC (callgrind): **54–70% do tempo era `darken`**, o escurecimento da tela inteira feito pixel a pixel em todo quadro ao arrastar bloqueio/home/janelas.
- `darken` reescrito com **SSE2 (4 pixels por instrução)** e novo `copy_darkened_from`: o papel de parede é **copiado já escurecido numa só passada** (antes: copiar e depois escurecer = duas passadas pela tela). Resultado idêntico pixel a pixel (golden dos snapshots não mudou; teste novo compara SSE2 x escalar em todos os níveis).
- Medido no PC (só relativo; o Surface é bem mais lento): arrastar o bloqueio 818 → 346 µs/quadro; arrastar abas da home 1024 → 468 µs; home animando 2244 → 1276 µs; janela cheia 1641 → 900 µs.
- Ainda caro (próximos candidatos): sombras (`shadow`), cantos arredondados (`rrect`) e ícones na home; painel de ajustes (4 ms no PC).
- Não testado no Surface Go; só QEMU e testes.

## 0.20.1 — Mais liso: I2C rápido e laço sem dormir (a partir das fotos do Monitor)
- Fotos do Monitor no aparelho (versão 0.20.0): leitura do toque 5,5 ms (I2C a 100 kHz), espera/sleep 14,4 ms (71% da volta, arredondada ao tique de 10 ms → ~49 amostras/s), desenho 10,3 ms/quadro, heap 62%, e **4 erros de barramento I2C** desde o boot.
- **I2C em modo rápido (~400 kHz)**: contagens de SCL derivadas das do modo padrão que já funcionam; testa 3 leituras e, se der erro, **volta a 100 kHz** (o log do diagnóstico diz qual ficou). Deve cortar a leitura para ~1,5 ms.
- **Laço sem dormir** com dedo na tela ou animando; com toque ativo e parado dorme 1 ms (antes 8–12 ms arredondados a 10–20).
- Painel ocioso que responde 0xFFFF agora conta como "vazio", não como relatório estranho.
- Não testado no Surface Go; só em QEMU e nos testes do `touchcore` (simulador de controlador/painel).

## 0.20.0 — App Monitor (onde o sistema pesa) e toque sem dormir
- Novo app **Monitor** (o antigo "Tarefas", que era só um ícone, agora é de verdade). Mede no laço principal, por volta, com o contador de ciclos da CPU (TSC; o relógio do kernel só tem 10 ms de resolução): desenho, cópia para a tela, atualização (rede + animação), leitura do toque (I2C), entrada, espera; quadros/s, ms por volta (média/máx), gráfico das últimas voltas, memória (heap) e uma lista **"Onde melhorar"** gerada a partir dos números (`advise`, 5 testes). Atualiza a cada 0,5 s; só redesenha com o Monitor na frente.
- O monitor da tela de bloqueio continua; agora usa as mesmas medições.
- Toque mais rápido: **com o dedo na tela o laço não dorme** (antes dormia 8–12 ms arredondados ao tique de 10 ms, limitando a ~50 amostras/s).
- O que o Monitor **não** faz: não lista processos/CPU por processo (o kernel não expõe isso ao Ring 3) e não mede a GPU (não há). Só mostra e sugere; não otimiza sozinho.
- `test-gui` abre o Monitor no QEMU (confere que `rdtsc` funciona no Ring 3 e que a página aparece); golden dos snapshots refeito (o rótulo do ícone mudou).

## 0.19.6 — Toque: o painel não manda "levantou" (causa achada pelo monitor)
- Fotos do monitor no aparelho: **toques 1, movimentos 198, soltos 0**, botão preso em 1 e o arrasto chegou a `lock 0.84`. Ou seja, o arrastar funcionava, mas **o evento de soltar nunca chegava**, então o desbloqueio (decidido ao soltar) nunca acontecia. Também: 93% das leituras vêm vazias (comprimento 0), o painel (I2C1 @0x10, ELAN 04F3:261A) foi achado sem erros de barramento, e os eixos estão corretos (Y diminui ao arrastar para cima).
- Correção: **sem nenhum relatório por 120 ms com o dedo "encostado", o shell solta o toque** na última posição (contador "soltou-por-tempo" no monitor). Contrapartida: segurar o dedo perfeitamente parado por mais de 120 ms, se o painel não reenviar relatórios parados, também solta.
- Por que o "levantou" não chega ainda é desconhecido: o monitor agora mostra relatórios de tamanho inválido (contagem, tamanho, bytes) e os bytes do último relatório válido, para investigar.

## 0.19.5 — Monitor do sistema na tela de bloqueio
- A tela de bloqueio agora é um **monitor do sistema** que inicia junto com o Fer: versão e tempo ligado, tela/rotação/brilho, quadros por segundo e ms de desenho/cópia, memória (heap), caps, rede (estado/IP/TLS), estado do toque (leituras, vazias, erros I2C, relatórios, toques/movimentos/soltos, Y do painel), estado interno do arrastar e a decisão ao soltar, e os 9 eventos recentes (toque, tecla, mouse, troca de tela, erros). Linhas de erro/inativo em vermelho. Some ao desbloquear.
- Mostra só o que o Fer sabe de si; **não lista processos** (o kernel não expõe isso ao Ring 3). O defeito do desbloqueio por arrastar segue sem causa confirmada.
- `test-gui` ajustado: a borda de baixo continua escura e o monitor precisa aparecer.

## 0.19.4 — Diagnóstico NA tela de bloqueio
- Sem acesso aos arquivos no aparelho, a tela de bloqueio agora mostra (canto superior, amarelo) o estado do toque: se o painel está ativo, leituras/vazias/erros I2C/relatórios, contagem de toques/movimentos/soltos, Y do painel (início/mín/máx), o último evento (painel e tela) e o estado interno do shell (botão, arrasto, posição, progresso do bloqueio e a **decisão ao soltar**: desbloqueia ou volta). Some ao desbloquear. Ainda é diagnóstico: o defeito do arrastar continua sem correção.

## 0.19.3 — Diagnóstico do arrastar no toque (sem correção ainda)
- Relato: depois do write-combining a fluidez melhorou bastante, mas **arrastar para cima na tela de bloqueio não desbloqueia**. A lógica do shell (arrastar >25% de 60% da altura e soltar) está correta nos testes; falta saber se os movimentos chegam, em que direção o eixo Y do painel anda e se o "soltou" chega. **Causa ainda desconhecida** (hipóteses: Y invertido, relatórios parados após o primeiro, ou "soltou" que não chega).
- Novo `/downloads/toque-eventos.txt`: últimos 300 eventos (toca/solta, posição do painel e da tela, rotação) + contadores de leituras/vazias/erros; regravado a cada "dedo levantado" e a cada 40 eventos. O diagnóstico do toque agora inclui o descritor de relatório HID em hexadecimal (`desc[...]`).

## 0.19.2 — Tela: framebuffer write-combining (atraso e "fantasmas" no Surface)
- Pelo vídeo do teste real (texto do relógio dobrado, UI atrás do dedo) e pelo código: o framebuffer do Ring 3 era mapeado como memória **comum com cache (write-back)**. Em hardware real as escritas ficam no cache da CPU e o controlador de vídeo, que não enxerga esse cache, só mostra o quadro quando as linhas são expulsas — atraso, imagem parcial e rasgos. (No QEMU isso não aparece.)
- Agora a PAT é programada (índice 4 = write-combining) e o framebuffer usa esse índice; sem PAT na CPU, fica sem cache (PCD|PWT). O Fer dá `sfence` depois de cada quadro. Teste de host para os bits da folha.
- **Não confirmado no aparelho.** Se o atraso persistir, `/downloads/desempenho.txt` (desenho vs. cópia por quadro) diz onde está o resto. O toque em si continua por polling a cada quadro.

## 0.19.1 — Toque: soltar na posição certa e medição de desempenho
- Teste real no Surface Go 1: o toque funciona na tela de bloqueio, mas **deslizar para cima não desbloqueava** e o movimento ficava atrasado. Causa provável: o laço da GUI lê o toque **uma vez por quadro**, e o desenho de um quadro é lento no aparelho, então poucas amostras chegam e a última posição conhecida ficava bem antes de onde o dedo saiu (o desbloqueio exige arrastar >25% do caminho antes de soltar).
- Correção: o relatório de "dedo levantado" (que costuma trazer a última posição) agora define a posição de soltura (1 teste novo). **Não confirmado no aparelho.**
- O atraso visual em si **não foi corrigido**: depende do tempo de desenho/cópia por quadro. Novo `/downloads/desempenho.txt` (gravado após 300 quadros) mostra ms por quadro de desenho e de cópia para a tela, para eu atacar o gargalo certo.

## 0.19.0 — Toque do Surface Go 1 (primeira versão para teste em hardware real; NÃO validada no aparelho)
- **Correção de rumo**: eu tinha planejado IPTS/Intel ME (HECI). Pesquisa em relatos públicos do Linux indica que o Surface Go 1 usa um painel **ELAN (04F3:261A) por I²C-HID** em um controlador I²C do chipset (o Type Cover é **USB**, 045E:096F). O driver segue isso. Isto vem de logs de terceiros, **não de uma medição neste aparelho**.
- Novo crate `userland/touchcore` (`no_std`, 10 testes de host): controlador **I²C DesignWare/LPSS** (polling, 100 kHz, 7 bits, varredura 0x08–0x77), protocolo **I²C-HID** (descritor em 0x0001/0x0020/0x0000/0x0100, power-on, reset, descritor de relatório), parser de descritor HID e extração do **dedo primário** (agrupa por repetição de uso, trata quadros em vários pacotes, ignora relatórios de caneta).
- Kernel: os controladores I²C do chipset **8086:9D60..9D65** entram na lista de PCI (BAR0 de 4 KiB, sem DMA); nova syscall `pci_wake` (sai de D3 e liga a memória, só para esses) e `pci_enum` (lista vendor:device:classe de todos os dispositivos, **só para diagnóstico**; não dá acesso a nada). Testes de host para as duas.
- Fer: no início procura o painel, e o toque vira ponteiro absoluto (dedo encostado = botão esquerdo; respeita a rotação da tela). **Diagnóstico** em `/downloads/touch-diagnostico.txt`, na porta serial e em Configurações → Bluetooth/Dispositivos (linhas "toque · …").
- **Honestidade**: os testes usam um controlador e um painel **simulados por mim**; provam que a lógica é coerente, não que o chip real responde assim. Endereço I²C, registrador do descritor, relógio do I²C (assumido 120 MHz se o firmware não deixou contagens), energia/GPIO do painel e se o firmware mantém o controlador ligado são **suposições**. Sem ACPI nem interrupção (só polling). Se não funcionar, o arquivo de diagnóstico diz até onde chegou.
- **Continua sem**: teclado Type Cover (USB/xHCI inexistente), touchpad, caneta, multitoque (só um dedo), gestos de dois dedos.

## 0.18.1 — Correções: páginas/imagens grandes, desligar/reiniciar e velocidade no QEMU
- **Bug grave corrigido**: a rede gravava a página e as imagens em `/tmp`, que é um ramfs de **2 KiB por arquivo**. Qualquer página real (ex.: `google.com`, que respondeu com erro 106 = falha ao gravar) ou imagem maior que 2 KiB falhava; os testes anteriores só passavam porque usavam conteúdo minúsculo. Agora o `net-svc` usa `/cache/pagina.html` e `/cache/img.bin` no NextFS (até 4 MiB). `test-net` ganhou uma página de ~60 KiB e um PNG de ruído de ~24 KB.
- **Desligar/Reiniciar "não funcionavam" no QEMU**: o kernel estava certo (os testes automáticos já mostravam que a máquina desliga/reinicia), mas `scripts/run-qemu.sh` usava `-no-shutdown -no-reboot`, que **seguram a VM parada** com o último quadro na tela. Agora o script não usa essas flags (desligar fecha a janela, reiniciar reinicia na mesma janela); `FER_DEBUG=1` as devolve.
- **Lentidão**: o script agora liga **KVM** automaticamente quando `/dev/kvm` está acessível (`-cpu host`); sem KVM avisa que é emulação pura (muito mais lenta). `FER_ACCEL=tcg|kvm` força.
- Observação do log do usuário: o HTTPS **real** funcionou até o redirecionamento do Google (TLS com certificado verdadeiro validado); a falha seguinte era o bug do `/tmp` acima. Ainda não reconfirmado em site real (o ambiente de desenvolvimento não tem internet).
- **Hardware real**: desligar por ACPI só existe para emuladores (portas do QEMU/Bochs/VirtualBox); em PC/tablet real o kernel apenas para a CPU. Reiniciar usa o controlador 8042 e, se falhar, triple fault (costuma funcionar). Interpretar as tabelas ACPI (FADT/DSDT `_S5`) para desligar de verdade em hardware real **não foi feito**.

## 0.18.0 — Imagens PNG e JPEG nas páginas
- `netcore::image` (`no_std`, 8 testes): **PNG** próprio + `miniz_oxide` (cinza/RGB/paleta/+alfa, 1–16 bits, `tRNS`, filtros 0–4; **sem Adam7**, CRC dos blocos não verificado) e **JPEG** via `zune-jpeg` (baseline e progressivo; CMYK/4 canais recusados). Alfa composto sobre branco; redução por média de área para caber em 900×900; recusa antes de decodificar acima de **1 Mpx** (o heap do app é de 32 MiB).
- `net-svc`: modo `MODE_IMAGE` grava em `/tmp/img.bin` (teto 1 MiB, nunca em /downloads); ponte do Fer lê e entrega ao navegador (`net_wants_image`).
- Navegador: `<img src>` vira referência (`Doc.images`, até 24; `data:` ignorado); as imagens da aba atual são pedidas **uma por vez** depois da página (até 16, resolvidas contra a URL; https só com TLS), reservam espaço (atributos `width`/`height`) e o layout é refeito quando chegam; falhas/formatos não suportados mostram o texto alternativo. Orçamento de 1,5 Mpx decodificados no total. Imagem dentro de `<a>` é clicável.
- Testes: netcore 33, userland 104+, snapshot 21 (PNG opaco, PNG com transparência, imagem quebrada) e `test-net` com PNG e JPEG de verdade servidos por HTTP real (cores conferidas na tela).
- **Não suportado**: GIF, WebP, AVIF, SVG, PNG entrelaçado, imagens > 1 Mpx ou > 1 MiB, `srcset`/`<picture>`, imagens de fundo CSS, cache (recarregar baixa de novo), animação. Uma imagem lenta atrasa a próxima página (a fila é de uma requisição). Sem teste em sites reais nem em hardware real.

## 0.17.0 — Ícones do Explorador e formulários GET no navegador
- **Ícones minimalistas** do app Arquivos (`fer-core/src/fileicons.rs`): traço fino de pontas arredondadas numa grade 24×24, um tom por categoria (pasta, arquivo genérico, texto, imagem, áudio, vídeo, compactado, código) mais início, disco, downloads, configurações, buscar, novo, mais e grade. **Uma só definição** desenha na tela (qualquer tamanho, sem imagens) e gera os SVGs de `assets/icons/files/` (16 arquivos); um teste garante que os `.svg` versionados são idênticos ao código. O tipo vem da extensão do arquivo; a barra lateral escolhe pelo nome da pasta.
- **Formulários `GET`** no navegador: campos de texto/busca (foco por toque, digitação, Backspace, Enter envia, Esc tira o foco), botões `submit`/`<button>`, campos `hidden`; o envio monta `ação?campo=valor` (codificação percentual em UTF-8, resolve ação relativa, nunca rebaixa https→http) e navega. **POST não é suportado** (o `net-svc` só faz GET): aparece um aviso.
- **Bug corrigido**: `looks_like_html` não reconhecia fragmentos que começam por `<form`, `<table`, `<img`… e os mostrava como texto puro.
- Testes: netcore 25 (3 novos), userland 102 (6 novos no navegador, 4 nos ícones + 1 de integração dos SVGs).
- **Continua sem**: JavaScript, imagens, `<select>`/`<textarea>`/checkbox/radio (ignorados), POST, vídeo. A busca de sites que dependem de JavaScript (como o Google moderno) pode não funcionar mesmo com formulário; **não testado contra sites reais**.

## 0.16.0 — Motor de páginas mínimo
- `netcore::html` reescrito: parser HTML tolerante + CSS básico (seletores simples, especificidade, herança) → blocos com trechos estilizados (cor, fundo, negrito, tamanho, alinhamento, sublinhado, link). Listas numeradas/aninhadas, `blockquote`, `pre`, `hr`, imagens como `[alt]`, linhas de tabela como blocos. Limites: 2000 blocos, 1024 links, 600 regras.
- Navegador: layout por palavra com larguras reais da fonte, página sobre "papel" claro (ou a cor do `body`), **links clicáveis** (resolve relativo, nunca rebaixa https→http, entra no histórico), rolagem por linhas como antes.
- Testes: 12 do parser (netcore agora 22), 3 de clique/rolagem no navegador (userland 95), `test-net` confere papel claro/texto escuro.
- **Corrigido um teste antigo**: o quadro 20 do snapshot (v0.14/0.15) mostrava "Carregando…" porque o pedido de `example.com` ficava na fila sem resposta; agora o teste responde e o quadro mostra a página de verdade (golden refeito).
- **Não existe**: JavaScript, imagens, formulários (a busca do Google não funciona), tabelas reais, float/flex/grid, `@media`, seletores com combinadores, itálico desenhado, vídeo. Sites modernos aparecem de forma pobre. Corpo da página lido até 96 KiB.

## 0.15.0 — HTTPS (TLS 1.2/1.3) e arquivos de até 4 MiB
- **NextFS**: limite de arquivo 512 KiB → **4 MiB** (constante; formato inalterado, discos antigos montam). Continua limitado pelo volume (16 MiB) e por espaço contíguo livre. Teste de host de 3 MiB em pedaços + teste QEMU (3 MiB inteiro, 5 MiB cortado e avisado).
- **HTTPS no `net-svc`**: rustls 0.23 (API unbuffered, no_std) + `rustls-rustcrypto` (ALPHA) + raízes `webpki-roots`. Valida cadeia, nome (inclusive IP) e validade (RTC). **Recusa** (não degrada) sem RDRAND/RTC (erro 110), certificado ruim (111), e redirecionamento https→http (107). Entropia só por RDRAND (`-cpu max` no QEMU; `run-qemu.sh` agora usa `max`).
- `netcore`: URLs `https://` (porta 443), `resolve` nunca rebaixa, novos códigos de erro 110–112; navegador mostra se o HTTPS está disponível em `fer://rede`.
- `scripts/test-tls.py` (20 checks): CA de teste + imagem de TESTE (`--features test-root`; a ISO normal não tem essa CA) com servidores HTTPS reais: TLS 1.3, TLS 1.2, download de 1 MiB, CA desconhecida/nome errado/expirado/rebaixamento recusados, sem RDRAND recusado.
- `net-svc`: heap 4 MiB e pilha 256 KiB (imagem 1,3 MiB por causa das raízes). `build-iso.sh` aceita `NET_IMG`/`ISO_OUT`.
- **NÃO testado**: HTTPS contra sites REAIS (sem internet no ambiente; o caminho com as raízes do Mozilla e certificados reais não foi exercitado), hardware real, o fim das respostas sem `close_notify`. Veja `docs/REDE.md` para as limitações de segurança (provedor alpha, sem revogação, raízes congeladas, RTC).

## 0.14.0 — Rede (e1000 + TCP/IP + HTTP) e downloads
- **Kernel**: `CAP_DMA` (bit 8) e syscalls `dma_alloc` (33: páginas fisicamente contíguas, até 256 por chamada e 4096 por processo, janela `USER_BASE+0x4000_0000`) e `pci_busmaster` (34: só para dispositivos que a lista marca com `dma`, hoje apenas a Intel 82540EM/e1000 8086:100E). `reap()` desliga o bus-master ANTES de devolver os frames. `PhysMem::alloc_contiguous`. 6 testes de host novos.
- **`net-svc`** (Ring 3, `userland/net-svc`): driver e1000 (anéis RX/TX por DMA, polling, sem IRQ) + smoltcp (DHCP, DNS, TCP) + cliente HTTP/1.0 (GET, até 4 redirecionamentos, só `http://`). Lançado pelo Fer (catálogo 17, módulo GRUB `net`), caps FS|IPC|PCI|DMA.
- **`netcore`** (lib testada no host, 15 testes): URL, cabeçalho HTTP, redirecionamento, nome seguro de arquivo, protocolo IPC, **HTML → texto** (título, h1-h3, listas, parágrafos; sem CSS/JS/imagens).
- **Navegador**: carrega `http://` de verdade e mostra o HTML como texto, com rolagem (↑/↓/espaço e setas na borda direita); arquivos que não são texto vão para **/downloads** (nome seguro, sem sobrescrever); menu "Baixar esta página"; `fer://rede` mostra o estado real (MAC/IP). `https://` falha com mensagem honesta (**sem TLS**).
- Root Manager passou a delegar 447 (= 47 + SPAWN|PCI|DMA) ao Fer para ele lançar o `net-svc`.
- **Testes**: kernel 145 (host); userland 92 + netcore 15 + 20 quadros de snapshot; `scripts/test-net.py` (QEMU + servidor HTTP real: DHCP, HTML, 302, 404, porta fechada, download binário com bytes conferidos no disco, download grande cortado e avisado).
- **Limites (honestos)**: sem HTTPS/TLS (quase todo site real exige); sem motor HTML/CSS/JS; sem imagens nem vídeo; sem IRQ (polling); NextFS limita arquivo a 512 KiB (downloads maiores são salvos CORTADOS, com aviso); sem IOMMU (a placa com bus-master alcança toda a RAM); só a e1000 (não há driver para o Wi-Fi Marvell 88W8897 do Surface Go); não testado em hardware real.

## 0.13.0
- Navegador igual ao do Fer original: barra única compacta (voltar/avançar/recarregar/início · endereço · "+" e abas em **bolinhas** · menu ⋮ com Nova aba/Página inicial/Fechar as outras/Fechar esta); página inicial **www.google.com.br** (sem rede ainda, mostra o aviso honesto); a aba nova mostra o campo de pesquisa e atalhos.
- Kernel: `CAP_PCI` + syscalls `pci_find`/`pci_cfg`/`mmio_map` (lista de permissão, BAR medida e mapeada sem cache, sem DMA). Autoteste Ring 3 no QEMU (VGA bochs) e 8 testes de host. O bit 7 de capability deixou de ser "desconhecido" (o teste de árvore usa o bit 8). `nxrt`: `pci_find`/`pci_cfg`/`mmio_map`/`MmioRegion`.

## 0.12.0
- App **Navegador** (casca visual escura: abas, voltar/avançar/recarregar, barra de endereço editável, páginas internas `fer://`); sem rede nem motor de páginas, e as páginas externas dizem isso. O ícone/atalho "Chrome" foi removido; ficou só o Navegador escuro.
- Drivers do Surface Go em três crates separados (`drivers/video_driver`, `keyboard_driver`, `wifi_driver`): lógica testada no host, **sem teste em hardware** e ainda não ligados ao boot. O Wi-Fi só identifica o chip. Ver `docs/SURFACE-GO.md`.

## 0.11.0
- Desempenho: cache de setores no kernel (-83 % de leituras ao driver), rotação em blocos (5,3 -> 2,9 ms), `Presenter` incremental (existe, testado, **desligado na GUI**: estourou o heap de 32 MiB ao girar a tela), margem de sombra reduzida, GRUB timeout 3 -> 1 s. Veja `docs/PERFORMANCE.md` (números honestos, incluindo o que não melhorou).

## 0.10.0 — Arquivos (Explorer) e animação de boot desenhada pelo kernel

* **App Arquivos** (`shell/files.rs`) no estilo da foto: abas reais (histórico próprio por aba), barra lateral, breadcrumb clicável, voltar/avançar/subir/atualizar,
  grade de pastas/arquivos, status e rolagem por arrasto. **Listagem REAL do NextFS** pelo kernel (`readdir`/`stat`), pedida pelo núcleo e atendida pelo laço da GUI.
* **Capability**: o Root Manager passa a delegar `CAP_FS` ao Fer (47 = FS|IPC|FB|INPUT|POWER). Só leitura no app; sem política por caminho no kernel (ver docs/GUI.md).
* **Boot do kernel** (`kernel/src/bootfx.rs`, `docs/BOOTFX.md`): a animação é desenhada pelo KERNEL no framebuffer antes de tudo, em ponto fixo (sem SSE), com progresso REAL
  por etapa e por autoteste. O kernel mapeia o framebuffer (2 MiB, sem cache). `FbDesc.flags` bit 0 avisa a GUI, que então não repete a dela.
* **HONESTO**: sem relógio no kernel nesta fase, a animação anda no ritmo do trabalho (~260 quadros no QEMU); não medido em hardware real.
* Syscall/ABI: `FbDesc` ganhou `flags` (antes reservado); `nxrt` ganhou `readdir`, `stat`, `caps`.
* Testes: kernel 130 host (+9 bootfx); userland 68 + 1 snapshot (17 quadros: `15_files_raiz`, `16_files_erro`); `test-gui.py` com passos Arquivos e kernel-boot; mutação files 8/8, bootfx 6/6 (3 sobreviventes iniciais → testes reforçados).

## 0.9.0 — Configurações (visual, parte 3)

* **App Configurações** (`fer-core/src/shell/settings.rs`) no estilo da foto: barra lateral com ícones coloridos (Rede e Internet, Bluetooth,
  Tela, Som, Notificações, Armazenamento, Privacidade, Atualização), busca no canto, título da página e cartões à direita. Toque na linha ou
  setas ↑/↓ trocam de página.
* **Real**: *Tela* — brilho (barra arrastável, piso 10%, por software) e rotação 0/90/180/270° (gira de verdade); *Privacidade* — as capacidades
  que o Root Manager concedeu ao processo da GUI (`sys::caps`, nova); *Atualização* — a versão do Fer.
* **HONESTO**: Wi-Fi, Rede Móvel, Modo Avião, Bluetooth, Som e Notificações não têm driver/app — as chaves ficam DESLIGADAS e travadas, o texto diz
  "sem driver", e tocar só explica. Nada de "Conectado – WiFi Casa" inventado. A busca é visual (avisa que não existe). Armazenamento é só texto.
* Correção: `set_brightness` ignorava passos < 1e-4 mesmo nas pontas (arrastar até o fim deixava 99,99999%); agora 100% e o piso sempre pegam.
* Testes: userland 60 + 1 snapshot (15 quadros: `12_settings_rede`, `13_settings_tela`, `14_settings_privacidade`); `test-gui.py` ganhou o passo "Configurações".

## 0.8.0 — Animação de boot

* **`fer-core/src/bootanim.rs`**: a animação enviada (núcleo pulsante com brilho, dois cometas elípticos com rastro de 35 pontos,
  barra de progresso 320x16 e "NN%" em fonte bitmap 5x7) portada para o `Canvas` do Fer, com a mesma geometria, cores e velocidades,
  escalada e centralizada na tela; apaga suavemente no fim. O `fer-gui` a mostra assim que a GUI inicia (antes da tela de bloqueio).
* **HONESTO**: a barra é um relógio (0→100% em ~6,7 s), não o progresso real do boot — igual ao exemplo. Qualquer tecla ou clique pula.
* Logs: `[fer] boot: animacao iniciada / 25% / 50% / 75% / 100% / terminou (N quadros)`.
* Testes: userland 54 + 1 snapshot (12 quadros; `00_boot`); `test-gui.py` confere imagem, fim e 100%; mutação 6/6 (1 sobrevivente inicial -> teste reforçado).
* Limite: a animação roda quando a GUI sobe (depois do kernel, dos autotestes e do disco); antes disso a tela mostra só o texto do kernel.

## 0.7.0 — Janelas dos apps, abas laterais e apps abertos (visual, parte 1)

* **Janelas**: tocar num ícone (ou Enter na busca) abre o app numa janela que cresce do ícone até a tela cheia (curva `APP_LAUNCH` do shell
  original); minimizar/fechar faz o caminho inverso. Um app não abre duas janelas; no máximo 6 (a mais antiga sai).
* **No app**: cabeçalho com voltar (minimiza) e X (fecha); **arrinha** embaixo (puxar para cima minimiza com a janela seguindo o dedo; puxão curto volta);
  borda esquerda puxada para a direita volta; Esc minimiza.
* **Abas da tela inicial** (deslizar para os lados, com bolinhas): esquerda **Hoje** (hora/data; ainda sem notificações), meio apps, direita
  **Aplicativos abertos** (cartões com X, toque no cartão reabre, "Fechar todos"). Bloquear mantém os apps abertos, sem primeiro plano.
* **Honesto**: o conteúdo dos apps ainda NÃO foi portado — só o Relógio mostra algo (hora/data); os demais mostram um aviso. Cartões sem miniatura (ícone).
* Testes: userland 50 + 1 snapshot (11 quadros); `test-gui.py` ganhou "Enter abre a janela / Esc minimiza"; mutação 5/5.
* Falta (próximas entregas): app Configurações como na foto e as demais animações do shell original.

## 0.6.0 — Disco como serviço em Ring 3 (etapa 3 de 4)

* **`userland/disk-svc`**: o driver ATA PIO virou um processo Ring 3 com só `CAP_IO`; o kernel não tem mais ATA (`storage::ata` removido).
* **Syscalls 25–29** (`io_in`, `io_out`, `io_ins`, `io_outs`, `drv_wait`) e **`CAP_IO = 64`**; lista fixa de portas (0x1F0–0x1F7, 0x3F6).
* Kernel: `RemoteDisk` (BlockDevice do NextFS) chama o driver; o driver é persistente (fora de `PROCS`); syscalls de arquivo passam a rodar no
  laço do escalonador (`RAW_FS`); módulo `disk` no GRUB; sem ele, raiz em RamFs.
* Testes: kernel 121 no host; QEMU 68/69/69; sonda Ring 3 de portas negadas; mutação 6/6. **Limite**: o NextFS segue no kernel e o cliente do
  driver é o kernel, não o Root Manager por IPC (ver `docs/DISK.md`).

## 0.5.0 — GUI pede ao Root Manager (etapa 2) + menu de ajustes rápidos

**Etapa 2 — o Fer deixa de receber capabilities do kernel**
* O kernel agora lança só o **Root Manager** (FS|IPC|SPAWN|FB|INPUT|POWER). O RM faz `spawn(16, IPC|FB|INPUT|POWER = 46, mask 1)`:
  o Fer é **filho** do RM (profundidade 1, endpoint ≥ 3) e recebe `CAP_FB`/`CAP_INPUT` do pai, nunca do kernel.
* Catálogo: programa 16 = Fer (imagem NXIMG1), com o framebuffer mapeado se o filho tem `CAP_FB`.
* **Syscall 24 `power(op)`** (1 = desligar, 2 = reiniciar) e **`CAP_POWER = 32`**; sem a capability → `EACCES`, op inválida → `EINVAL`.
  O desligamento usa as portas de QEMU/Bochs/VirtualBox; em hardware real **só para a CPU** (falta ACPI). NextFS é write-through, sem sync.

**Menu de configurações rápidas (arrastar a barra de status para baixo, ou Tab)**
* Botões: **Wi-Fi, Bluetooth, Rotação, Bloquear, Reiniciar, Desligar** e controle de **Brilho**; Esc/Tab fecha.
* Reais: Desligar/Reiniciar (syscall, com confirmação de 0,7 s e cancelar), Brilho (escurecimento **por software** no quadro,
  não mexe no backlight), Rotação (**por software**: gira o quadro e o mouse; a tela física segue 1024x768), Bloquear.
* **Wi-Fi e Bluetooth não têm driver**: o botão só mostra um aviso honesto, não liga nada.
* Testes: kernel 118 no host (eram 117); userland 42 + 1 snapshot (eram 27+1; novos quadros 06/07); `test-gui.py` cobre painel,
  brilho, 4 rotações, cancelar, REINICIAR e DESLIGAR (2º boot); 63/64/64 no QEMU.
* Limites: Root Manager ainda concentra todas as capabilities; drivers continuam no kernel; `CAP_FB` não é revogável; sem teste em hardware real/KVM.

## 0.4.0 — Árvore de processos (etapa 1 de 4 rumo ao microkernel)

* **Syscalls 21–23**: `spawn(prog, caps, dest_mask)`, `cap_revoke(pid, caps)`, `caps()`; capability `CAP_SPAWN=16`.
* **`tree.rs`** (regras puras): filho só recebe subconjunto das capabilities do pai; destinos de IPC ⊆ destinos do pai (+ pai, bit 0);
  profundidade ≤ 4; só ancestral estrito revoga, com cascata; `CAP_FB` não revogável.
* **Kernel**: spawn dinâmico no laço do escalonador (`RAW_TREE`), `MAX_PROCS` 4 → 8, descendentes encerrados quando o pai
  termina (`Faulted(0xFC)`), catálogo de programas por número.
* **Correção**: `Ipc::register` é idempotente e permitia DOIS processos no mesmo endpoint; o `spawn` usa o novo `Ipc::claim`
  (exclusivo). Pego pelo teste da árvore no QEMU.
* **Build**: `FER_TOOLCHAIN=stable` instala o `rust-src` se faltar.
* Testes: kernel 117 no host (eram 107), 63/64/64 autotestes no boot (eram 54/53/54); mutação 9/9 no host e 3/3 no QEMU.
* Limites: ver `docs/TREE.md` (a GUI e os drivers ainda não passam pela árvore).

## 0.3.0 — Interface gráfica Fer (fase 1)

* **Vídeo**: tag de framebuffer no Multiboot2 e GRUB em 1024x768x32; mapeamento como página *device* (RW, NX, nunca liberada) em `FB_BASE`.
* **Entrada e tempo**: teclado/mouse PS/2 (`input.rs`, fila de 64 eventos com fusão de movimentos), RTC (`rtc.rs`), PIT como relógio.
* **Syscalls 16–20**: `fb_info`, `input_poll`, `time_ms`, `sleep_ms`, `wall_time`; capabilities `CAP_FB=4`, `CAP_INPUT=8`.
* **Imagens NXIMG1** (`image.rs`, `scripts/pack-image.py`): parser validado (limites, sobreposição, W^X, entrada) + fuzz; heap de até 32 MiB; pool de 12288 frames.
* **SSE para Ring 3**: CR0/CR4 configurados, FXSAVE/FXRSTOR por processo; kernel segue soft-float.
* **Escalonador**: estado `Sleep`, `Idle` (`sti; hlt`), contador de trocas zerado ao acordar dormentes, watchdog de GUI de 30 s.
* **`userland/`**: `nxrt`, `fer-core`, `fer-gui` — tela de bloqueio e tela inicial do Fer. Fontes reduzidas a subconjuntos.
* **Limites**: faltam apps/janelas/Terminal/Wi-Fi/áudio; layout US; hora sem fuso; sem teste em hardware real/KVM.
* **0.3.0 (correção de build):** `build-userland.sh`/`build-iso.sh` com `FER_TOOLCHAIN=stable` agora instalam o `rust-src` via rustup se faltar (erro "Cargo.lock does not exist").
* Testes: kernel 107 no host, userland 35, QEMU 53/54/54 + E2E da GUI; mutação 16/16 (kernel) e 10/10 (userland).

## 0.2.9 — IPC, escalonador cooperativo, capabilities, Root Manager e Shell em Ring 3

* **IPC** (`ipc.rs`, agora também no bare-metal): mensagem de 72 bytes (ABI), filas de 8 posições por endpoint,
  remetente carimbado pelo kernel, máscara de destinos por processo. Syscalls novas: `send` (14) e `recv` (15).
* **Escalonador cooperativo** (`sched.rs` + `trap.S::enter_ctx`): `recv` bloqueia, o kernel salva o contexto
  (`UserCtx`) e roda outro processo; ao chegar mensagem a instrução `syscall` é reexecutada. Detecta deadlock e
  limita trocas de contexto (10 000). `run_group` executa até 4 processos.
* **Capabilities**: `CAP_FS` (open/stat/readdir/mkdir/unlink/rmdir) e `CAP_IPC`. Processo novo = só `CAP_FS`.
* **Root Manager e Shell em Ring 3** (`user.S`): a Shell não tem arquivos e só fala com o Root Manager; este aplica
  a política (`/public/` sim, resto não) e lê o arquivo. Política de referência em Rust (`ipc::proto::rm_allows`)
  comparada por teste com a tabela de casos do assembly.
* **Correção — estouro da pilha de boot**: o pico era 83 848 bytes numa pilha de 64 KiB colada na IDT (visto como
  triple fault ao primeiro timer em Ring 3 depois de uma mudança de layout). Agora: pilha de 256 KiB, páginas de
  guarda desmapeadas (boot, syscall, IST1) e autotestes do pico de uso.
* `SyscallFrame` movido para `process.rs` (testável no host); `enter_user` substituído por `enter_ctx`.
* Testes: 71 de kernel no host (eram 48) e 54 autotestes no boot (eram 40); mutação host e QEMU (ver
  `VALIDACAO-LOCAL.txt`).
* Limites: sem driver de disco isolado em Ring 3; sem timeout em `recv`; sem preempção entre processos.

## 0.2.8 — Ring 3 seguro, VFS central, NextFS v2

**Correções em relação à v0.2.5 (que não bootava):** o stub de boot substituía a página de 2 MiB que
continha `.bss` e a pilha por uma tabela de 4 KiB com uma única página (triple fault imediato), e os
testes de host não compilavam (erro de empréstimo em `vfs.rs`). Ambos corrigidos; os testes agora existem
para impedir regressão.

* **Fase 1 — Segurança Ring 3**: tabelas de páginas de 4 níveis em Rust (`paging.rs`) com W^X por página,
  NX, página 0 desmapeada, SMEP quando o CPU tem; GDT+TSS e IDT completas (exceções 0..31, IST1 para
  #DF/NMI/#MC); `uaccess.rs` valida cada ponteiro de usuário por varredura de tabelas; ABI documentada
  (`docs/ABI.md`); PIT + watchdog (loop infinito em Ring 3 não trava mais o kernel).
* **Fase 2 — VFS central**: `FileSystem` (trait), `VNode`, tabela de montagem (`/`, `/tmp`), resolução de
  caminhos com `.`/`..`, erros como `errno`, `umount` com contagem de referências, `RamFs`.
* **Fase 3 — NextFS v2 + ATA**: inodes, diretórios aninhados reais, escrita parcial/append, CRC32,
  persistência provada entre boots, política que nunca formata disco com dados.
* **Fase 4 — Syscalls**: 13 syscalls (`open/read/write/close/lseek/stat/fstat/readdir/mkdir/unlink/rmdir/
  getpid/exit`) integradas ao Ring 3, todas exercitadas por programas reais em Ring 3.
* **Fase 5 — Processos**: um PML4 e uma tabela de descritores por processo; encerramento fecha
  descritores e devolve todos os frames.
* **Fase 6 — Validação**: 48 testes de kernel no host (+9 de outros crates), 40 autotestes no boot
  (QEMU), `scripts/test-qemu.sh`, testes de mutação das proteções (ver `VALIDACAO-LOCAL.txt`).

Removido: syscall `write_char` (nº 1) da v0.2.3; o novo nº 1 é `exit`. NextFS v1 não é mais lido.

### 0.24.0 — correção Wi-Fi Qualcomm etapa 2
- Kernel: `MMIO_SLOTS` 4 → 8 (slots de 16 MiB). Com 4, GPU + 2×I2C + áudio esgotavam os mapeamentos e `mmio_map` da BAR0 do Wi-Fi falhava com ENOMEM (errno 12). Nada foi escrito no chip nessa falha.
- Wi-Fi Qualcomm etapa 3a: o mesmo cartão de Ajustes agora também lê (sem escrever) os registradores dos copy engines CE0..CE7 e grava em `/downloads/wifi-etapa2-diagnostico.txt`.
- Wi-Fi Qualcomm etapa 3b-1: depois da etapa 2/3a, o cartão faz o reset a frio do QCA6174 e espera a ROM subir (sem DMA, sem firmware); log salvo antes do reset.
- Wi-Fi Qualcomm etapa 3b-2: depois do reset a frio, se a ROM não subir, faz o CPU warm reset (SOC_RESET_CONTROL bit 6) e espera de novo. Log da 3b em `/downloads/wifi-etapa3-diagnostico.txt` (arquivos do ramfs têm limite de 2 KiB).
- Wi-Fi Qualcomm etapa 3b-3: reset a frio com os tempos do Linux (20 ms + 20 ms) e dump de janelas de registradores.
- Wi-Fi Qualcomm etapa 3b-4: o cartão passa a só observar o indicador do firmware por 15 s (sem novo reset), anotando mudanças com o tempo.
- Botões físicos, etapa 1: kernel lê as tabelas ACPI (só leitura; RSDP pelo GRUB, regiões acima de 1 GiB mapeadas sem cache), syscalls acpi_list/acpi_read, crate acpicore e /downloads/acpi-diagnostico.txt a cada boot. Nenhum botão funciona ainda. Cartão Wi-Fi etapa 2 com texto atualizado (observa 15 s).

## 0.24.0 (Botoes - etapa 1b)
- ACPI: novos arquivos de diagnostico `acpi-gpio.txt` e `acpi-hex.txt` (descritores GPIO e bytes crus do DSDT). Somente leitura.
- ACPI etapa 1c: `acpi-busca.txt` e `acpi-outras.txt` (busca em todas as tabelas, definicao do base P2SB). Somente leitura.
- Novo crate `amlcore`: interpretador minimo de AML (sandbox, sem tocar em hardware). Gera `aml-1/2.txt` e `aml-dev1..4.txt` em /downloads.
- AML etapa 3: carga com If/Else (ambos os ramos) e sem abortar escopos; syscall `acpi_mem` (leitura de memoria dentro das regioes ACPI) usada como SystemMemory real pelo interpretador.

### 0.24.0 (correção pós-teste real)
- Bateria: o motor agora acha `PNP0C0A` também por `_CID` e por ter `_BST`, não filtra por `_STA` antes do EC abrir (causa provável de "sem bateria"), e registra `_STA` e os dispositivos de bateria/energia em botoes-1.txt.
- Volume com modo ACPI ligado: com SCI_EN=1 o firmware para de mandar as teclas pelo 8042 (o pino E64 mexia nos apertos). O motor lê os pinos GpioInt/GpioIo do `_CRS` do INT33D3 (ordem do Linux: 2 = vol+, 3 = vol−) e registra o `_CRS` em botoes-1.txt. Não confirmado em hardware.
- Chave de emergência: se existir `/downloads/sem-acpi.txt`, o modo ACPI não é ligado (volume volta pelo firmware; botão de energia não funciona).

## Etapa C1 — preparação de contexto (preempção ainda desabilitada)
- Adicionadas verificações do ABI de `TrapFrame` e captura segura de contexto Ring 3.
- Adicionado orçamento de quantum de cinco ticks com testes unitários.
- A troca de tarefas por IRQ permanece desabilitada até existir continuação de kernel por processo.


## v0.24.1 — Etapa C3.1
- Separadas pilhas Ring0 de entrada e continuação por slot.
- `enter_ctx` salva/restaura a continuação usando a pilha privada do slot.
- Ampliadas as páginas de guarda para ambas as pilhas.
- Preempção permanece desabilitada; build Rust/QEMU pendente.


## v0.24.1 — Etapa C3.2
- Adicionado estado atomico IRQ-safe do scheduler.
- IRQ0 contabiliza quantum e sinaliza reagendamento sem acessar PROCS/Sched.
- Preempcao continua desabilitada; build Rust/QEMU pendente.


## Fer v0.24.1 — Etapa C3.3 (retorno por quadro de trap)

- `isr_common` agora usa o ponteiro retornado por `exception_dispatch` como base do quadro restaurado antes dos `pop`/`iretq`.
- O dispatcher retorna explicitamente o quadro original nas IRQs que retornam; excecoes fatais continuam sem retorno.
- Adicionada verificacao defensiva para ponteiro nulo no caminho Assembly (`cli; ud2`).
- A troca de quadro alternativo fica preparada, mas nao e ativada: ainda falta coordenar scheduler global, CR3, TSS.RSP0, SYSCALL_KERNEL_RSP e estado FPU/SSE por tarefa.
- Preempcao permanece DESABILITADA.


## Fer v0.24.1 — Etapa C3.4 (banco de quadros por tarefa)

- Adicionado banco de `TrapFrame` completo, alinhado a 16 bytes e indexado por slot de tarefa.
- IRQ0 em Ring 3 copia o quadro interrompido para o banco persistente e devolve esse endereco ao `isr_common`, que restaura a partir dele.
- Adicionadas APIs para consultar e invalidar snapshots; snapshots antigos sao invalidados ao selecionar o slot para nova entrada em Ring 3.
- O caminho continua restaurando a mesma tarefa: nao ha troca preemptiva, nem mudanca de CR3/TSS/FPU no dispatcher.
- Build Rust, testes, ISO e QEMU continuam pendentes neste ambiente.

## Fer v0.24.1 — Etapa C3.12 (testes controlados de contexto)

- Adicionados testes de regressao para recarga/saturacao do quantum, consumo unico do pedido de reagendamento e alternancia round-robin de contextos.
- Adicionado auditor estrutural das tres pilhas por slot (entrada, continuacao e execucao Rust), com verificacao de limites, alinhamento e nao sobreposicao.
- Preempcao e restauracao de TrapFrame interrompido continuam desabilitadas.
- Compilacao Rust, testes executados e boot QEMU pendentes por ausencia das ferramentas neste ambiente.

## Fer v0.24.1 — Etapa C3.13 (validação da continuação Ring0)

- Ampliada a auditoria da continuação cooperativa: limites do frame callee-saved, endereço de retorno, alinhamento ABI e layout das pilhas.
- Adicionado predicado `is_coherent_for_cooperative_resume()` e testes para invariantes e casos inválidos.
- Sem alterações em Assembly, IRQ, CR3, TSS, FPU/SSE ou política de preempção.
- Compilação/testes Rust e boot QEMU permanecem pendentes por ausência da toolchain no ambiente.

## Fer v0.24.1 — Etapa C3.14 (validação Ring0/Ring3)

- Adicionados asserts de layout para `SyscallFrame`, alinhados à ordem dos pushes em `trap.S`.
- Adicionado `UserEntryAudit` para validar RIP/RSP canônicos e política de RFLAGS antes de `iretq`.
- Adicionados testes de conversão de TrapFrame e retorno de syscall, saneamento de flags e rejeição de endereços/flags inválidos.
- Sem ativação de preempção ou restauração de TrapFrame interrompido; compilação/testes Rust e QEMU pendentes.

## Fer v0.24.1 — Etapa C3.15 (testes de integração e QEMU)

- Adicionado `scripts/test-c3-contracts.py` para verificar sincronização de layouts TrapFrame, SyscallFrame e UserCtx entre Rust e Assembly, política de entrada Ring3 e bloqueio de preempção.
- Adicionado `make test-c3-contracts` e incluído no fluxo `make check`.
- Testes estáticos Python e montagem GNU são executáveis neste ambiente; build Rust, ISO e QEMU permanecem pendentes por ausência das ferramentas.


## Fer v0.24.1 — Etapa C3.18 (validação dos insumos de build e ISO)

- Adicionado `scripts/validate-c3-build-inputs.py` para conferir os manifests dos workspaces do kernel e userland, os pacotes Ring 3, o target JSON, os scripts e os módulos Multiboot2 declarados no GRUB.
- Adicionado `make c3-build-inputs`; o alvo `make check` executa essa validação depois do preflight e antes dos testes/compilação.
- Corrigidos os títulos legados `v0.15.0` do menu GRUB para `v0.24.0`, acompanhando a versão declarada nos workspaces.
- Ampliada a suíte estática C3 para 13 testes.
- Validação estrutural: 15/15; contratos estáticos: 13/13; `bash -n`, `make -n check` e montagem de `kernel/src/trap.S` com GNU as aprovados.
- Compilação Cargo/Rust, geração da ISO e boot/testes QEMU permanecem pendentes: ferramentas obrigatórias não estão disponíveis neste ambiente. O relatório `ETAPA-C3.18-VALIDACAO-BUILD-ISO.md` documenta o bloqueio.

## C3.19 — Pipeline sequencial de build e ISO
- Separados os perfis de pré-validação `build` e `full`, evitando exigir QEMU para apenas compilar e gerar a ISO.
- Adicionados `make c3-preflight-build` e `make c3-build`; o pipeline de build é sequencial e interrompe na primeira falha.
- O perfil completo continua exigindo QEMU e dependências das suítes de integração.
- 16 testes estáticos e 15 verificações estruturais aprovados; compilação/ISO/QEMU continuam bloqueados pela ausência das ferramentas no host.

## C3.21 — Captura da primeira tentativa real de build

- Adicionado `scripts/run-c3-build-capture.py` e `make c3-build-capture` para executar `make c3-build`, preservar o log integral e registrar código de saída, host e disponibilidade das ferramentas em JSON.
- A captura não instala dependências nem mascara falhas; o código de saída do pipeline é propagado.


## C3.22 — Recuperação coerente de I/O USB

- `with_fs` agora diferencia falhas de armazenamento (`FsError::Io`) de erros lógicos FAT e só considera reset após falha de I/O lenta (>= 1.500 ms).
- Após solicitar `x.reset_device`, remove imediatamente a montagem antiga do slot e invalida os handles abertos, evitando que a unidade permaneça acessível por uma referência obsoleta durante a reenumeração.
- Diagnóstico identifica o slot real e a duração da operação.
- Adicionado roteiro de teste no Surface Go para leitura, cópia e reprodução de WAV/MP3 em pendrive FAT32.
- Contratos estáticos: 23/23 aprovados. Não houve compilação Rust nem teste físico nesta etapa.


## C3.23 — Proteção do Live USB atrás de hub

- Unidades com volume ISO9660/ISOIMAGE são marcadas como `boot_protected`.
- A recuperação automática por `reset_device` é bloqueada para essas unidades; a montagem e seus handles não são descartados automaticamente após I/O lento.
- Diagnóstico exibe `LIVE USB PROTEGIDO` e registra explicitamente quando o reset foi bloqueado.
- Adicionados três contratos estáticos para identificação, bloqueio de reset e diagnóstico.
- A proteção é conservadora e não substitui a correção dos timeouts/STALL observados no hub/xHCI.


## C3.24 — Diagnóstico da topologia do hub

- `usb.txt` agora registra rota xHCI, profundidade e relação pai/porta para cada slot.
- `GET_STATUS` com falha em porta de hub recebe backoff individual de 1.500 ms, evitando consultas repetidas a cada 250 ms.
- Abertura MSC registra endpoints Bulk (endereço, max packet e direção).
- Mantida a proteção Live USB da C3.23.
- Contratos estáticos: 29/29 aprovados. O erro 5 ainda depende de nova validação no Surface Go.


## C3.25 — Endurecimento do núcleo xHCI

- Corrigido o aborto do Command Ring: CRCR 64-bit com dequeue pointer/cycle válidos, espera de 5 s e estado fatal em caso de falha.
- `wait_xfer` agora associa eventos somente aos TRBs pertencentes à TD atual, evitando aceitar erros antigos do mesmo slot/DCI.
- Recuperação de endpoint Halted agora executa Reset Endpoint -> CLEAR_FEATURE(ENDPOINT_HALT) -> Set TR Dequeue.
- `msc.rs` usa a rotina unificada de recuperação.
- Adicionadas barreiras DMA de publicação/consumo.
- Contratos estáticos: 33/33 aprovados. Sem compilação Rust ou validação física nesta etapa.


## C3.25.1 — Correção de compilação xhcicore

- Corrigida a construção da mensagem fatal do Command Ring Abort: substituído `.to_string()` por `String::from(...)`, compatível com o conjunto de traits importados pelo crate `no_std`/`alloc`.
- Nenhuma lógica de execução USB foi alterada nesta correção.


## C3.27 — Multitarefa de desktop: áudio em segundo plano
- Minimizar a janela Música não pausa mais a faixa.
- Abrir outro aplicativo não interrompe a reprodução que já estava em andamento.
- Fechar o player e Fechar todos continuam encerrando a reprodução.
- Teste de regressão atualizado para verificar posição avançando em segundo plano e interrupção somente no fechamento.

## C3.28 — Gerenciamento de janelas mantendo o shell original
- Adicionadas APIs para listar, ativar, minimizar e fechar janelas existentes.
- Seletor original reutiliza a rotina de ativação; reabrir app existente não duplica janela.
- Mantido integralmente o layout Fer, sem barra de tarefas/dock copiados de outros sistemas.
- Adicionados testes de regressão para ciclo de vida das janelas.

## C3.29 — Histórico de foco e restauração de janelas
- Adicionada ordem de foco por janela, independente da ordem física de criação.
- `open_windows` agora lista por uso mais recente.
- Adicionadas APIs `cycle_window` e `restore_last_window` para alternância e restauração previsíveis.
- Mantido integralmente o shell Fer: sem barra de tarefas, dock, menu iniciar ou alterações visuais.
- Adicionados testes de contrato e teste unitário do histórico de foco.


## C3.34.1 — Recuperação da base estável e diagnóstico de boot
- Retorna à base funcional C3.29, removendo temporariamente as alterações IPC introduzidas nas C3.31/C3.32 e a classificação de falhas C3.34, até identificar a regressão de inicialização.
- Mantém os recursos já validados até C3.29, incluindo shell Fer, cópia/áudio e gerenciamento de foco/janelas.
- Adiciona marcadores seriais antes/depois da execução do grupo gráfico e na entrada/retorno de cada processo Ring 3.
- Não altera layout, animações, gestos ou identidade visual do Fer.
- Esta é uma versão de diagnóstico/estabilização; não afirma corrigir a causa raiz sem novo teste no Surface Go.


## C3.35 — Limite seguro de janelas no Fer
- Retoma somente a alteração de gerenciamento de janelas da C3.30, sobre a base estável C3.34.1.
- Expõe a capacidade restante e o estado de limite atingido sem modificar o shell.
- Ao atingir seis janelas, impede abrir uma sétima sem descartar silenciosamente um aplicativo já aberto.
- Reabrir um aplicativo que já possui janela continua permitido e mantém o limite.
- Inclui teste de regressão para preservar todas as janelas existentes.
- Mantém as mudanças IPC das C3.31/C3.32 e a classificação de falhas C3.34 fora desta etapa.
- Mantém os marcadores seriais de diagnóstico da C3.34.1.


## C3.36 — Revalidação de autorização IPC no broker
- Reintroduz isoladamente a proteção de envio IPC da antiga C3.31, mantendo a base funcional C3.35.
- A syscall continua validando a máscara antes de validar os demais argumentos.
- O broker agora revalida a autorização do destino antes de enfileirar a mensagem.
- O envio interno sem autorização deixa de ser público; a syscall usa `send_authorized`.
- Adiciona teste para garantir que destino não autorizado não receba mensagens.
- Não reintroduz a limpeza global de filas da antiga C3.32 nem a classificação de falhas da C3.34.
- Mantém os marcadores seriais de diagnóstico e o limite seguro de seis janelas do Fer.


## C3.38 — Base do protocolo BMI do Qualcomm QCA6174
- Adiciona codificadores puros para GET_TARGET_INFO, READ/WRITE_MEMORY, EXECUTE e leitura/escrita de registradores SOC.
- Adiciona parser validado da resposta GET_TARGET_INFO e limites explícitos de payload BMI (256 bytes).
- Inclui testes unitários para IDs, endianess, limites e respostas truncadas.
- **Não transmite comandos, não habilita bus-master, não configura Copy Engines e não carrega firmware.** A ROM ainda não sinalizou inicialização no Surface Go; ativar DMA antes dessa confirmação seria inseguro.
- Mantém a C3.36 como base estável; Wi-Fi continua experimental e sem conexão.

## C3.39 — Preflight da ROM QCA6174
- Adiciona snapshot somente leitura dos registradores de estado relevantes para a inicializacao da ROM: chip ID, RTC, reset control, LF timer, core control, interrupcoes PCIe, global reset e FW indicator.
- Classifica o FW_INDICATOR sem assumir que zero significa ROM defeituosa: a comunicacao BMI depende dos Copy Engines ainda nao inicializados.
- Nao executa reset, nao habilita bus-master, nao configura DMA e nao carrega firmware.

## C3.40 — Preflight seguro de DMA e Copy Engines do QCA6174
- Adiciona validacao da arena DMA contigua, alinhada a pagina e inteiramente enderecavel em 32 bits.
- Valida o layout completo dos oito Copy Engines em 64 paginas (256 KiB) e registra offsets/tamanhos de cada anel/buffer.
- Testa leitura/escrita CPU nos extremos da arena DMA e limpa os bytes de teste.
- Opt-in por `/downloads/wifi-ce-preflight.cfg`; log em `/downloads/wifi-ce-preflight-diagnostico.txt`.
- Seguranca: nao habilita PCI bus-master, nao programa registradores CE, nao executa reset e nao envia firmware. E preflight de memoria, nao inicializacao da ROM.

## C3.43 — Observação pós-reset da ROM QCA6174
- Adicionado cartão de diagnóstico somente observacional para registrar PCI/BAR, estado do SoC e amostras temporizadas do FW_INDICATOR após wake.
- Não repete reset, não ativa DMA/bus-master, não programa CEs e não carrega firmware.


## C3.44 — Auditoria somente leitura dos pré-requisitos ROM/CE QCA6174

- Evolui o diagnóstico C3.43 para auditar CE0–CE7 (bases, tamanhos, controle, IRQs e índices) sem programar registradores.
- Mantém somente wake/sleep do SoC; não executa cold/warm reset, não habilita bus-master, não ativa DMA e não carrega firmware.
- Explicita que descritores preparados em RAM na C3.41 não equivalem a Copy Engines inicializados no hardware.
- Saída: `/downloads/wifi-rom-preflight-c344.txt`.

## C3.48 — Alocação física da arena DMA QCA6174
- Aumentado o limite por chamada do alocador DMA para 2048 páginas (teto cumulativo de 4096 mantido).
- Novo cartão Fer para reservar a arena recomendada pela C3.47, validar alinhamento/endereço de 32 bits e testar primeiro/último qword por CPU.
- Nenhuma escrita PCI/MMIO, reset, publicação CE, bus-master ou DMA no dispositivo.
- Relatório: `ETAPA-C3.48-ALOCACAO-ARENA-DMA-QCA6174.md`.

## C3.49 — Preparação CPU-only de descritores CE7/BMI QCA6174
- Validação de regiões CE7, codificação little-endian dos descritores, `sfence` e readback CPU.
- Cartão adicionado em Configurações → Rede. Nenhum acesso MMIO, publicação de filas ou DMA no dispositivo.

## C3.57 — topologia PCI do QCA6174 e cruzamento futuro com DMAR

- Adiciona auditoria somente leitura das funções PCI e pontes PCI-to-PCI, registrando primary/secondary/subordinate bus.
- Identifica pontes que abrangem o barramento do QCA6174 (0000:01:00.0), para reconstruir os pares device.function esperados nos scopes DMAR.
- Não escreve PCI/MMIO, não ativa IOMMU/bus-master, não publica filas CE e não inicia DMA.
- Relatório: `/downloads/wifi-qca6174-pci-topology-c357.txt`.


## C3.57.1 — correção de leitura de pontes PCI
- Corrige a enumeração C3.57: SYS_PCI_CFG agora permite leitura de configuração somente para dispositivos já autorizados ou bridges PCI-to-PCI classe 06/04.
- Escrita PCI, BAR/MMIO, reset, IOMMU, bus-master, CE e DMA continuam fora desta ação.
- A correção explica o resultado vazio da C3.58: a política anterior bloqueava a leitura das próprias pontes necessárias para reconstruir o caminho do QCA6174.

## C3.59 — correlação PCI/DMAR do QCA6174
- Adiciona diagnóstico somente leitura para cruzar o caminho PCI candidato (ponte + endpoint) com scopes DRHD/RMRR e DRHD include_all.
- Mantém DMA, bus-master, firmware, reset e IOMMU desativados.


## C3.60 — auditoria de unidades DRHD e fallback include_all
- Adiciona ação em Configurações > Rede para listar unidades DRHD em ordem, segmento, flags, reg_base, quantidade de scopes e correspondência explícita do caminho PCI do QCA6174.
- Distingue scope explícito de DRHD include_all (fallback) sem selecionar ou ativar unidade automaticamente.
- Somente leitura: sem PCI config write, MMIO, reset, IOMMU, bus-master, filas CE, firmware ou DMA.


## C3.61 — preflight seguro dos registradores VT-d

Adiciona cartão em Configurações → Rede para validar a base DRHD candidata, alinhamento, faixa e mapa de offsets VT-d. Não lê MMIO: o kernel ainda não possui mapeamento físico arbitrário RO restrito a bases DMAR. Não escreve PCI/MMIO, não ativa IOMMU, bus-master ou DMA.


## C3.62 — leitura RO dos registradores VT-d
- Adiciona syscall kernel `SYS_VTD_READ` com whitelist fixa de registradores e `CAP_PCI`.
- Kernel valida checksum/estrutura DMAR e seleciona somente uma DRHD include_all do segmento 0; mapeia a janela de 2 MiB como supervisor, NX, PCD/PWT e somente leitura.
- Adiciona relatório C3.62 em Configurações → Rede.
- Nenhuma escrita PCI/MMIO, ativação de tradução, bus-master ou DMA.


## C3.63 — preparação preliminar das tabelas VT-d
- Constrói Root/Context e tabelas second-level de 4 níveis em páginas DMA contíguas, com uma única IOVA de prova.
- Verifica SAGAW=48, estado inativo da unidade e readback CPU das entradas.
- Não publica RTADDR, não escreve GCMD, não ativa bus-master, CE ou DMA.
- Exige validação posterior de Device Scopes/RMRR e política completa antes de ativar.


## C3.64 — auditoria RMRR e device-scopes
- Correlaciona scopes DRHD/RMRR com a cadeia PCI completa do QCA6174.
- Valida checksum DMAR, estrutura, segmentos, ranges RMRR e sobreposição com a alocação de sete páginas da C3.63 na mesma inicialização.
- Novo cartão em Configurações → Rede e relatório `/downloads/wifi-qca6174-iommu-audit-c364.txt`.
- Somente leitura: não publica RTADDR, não escreve GCMD, não ativa IOMMU, bus-master, CE ou DMA.


## C3.65 — diagnóstico detalhado RMRR / QCA6174
- Adiciona ação em Configurações → Rede para registrar BASE, LIMIT, tamanho, alinhamento, HOST_ADDRESS_WIDTH e motivos de faixa inválida de cada RMRR.
- Registra cada device-scope bruto (tipo, comprimento, enum_id, start_bus e caminho device/function) para permitir correlação posterior com o caminho PCI real.
- Não altera a regra de segurança da C3.64: nenhuma publicação RTADDR, escrita GCMD, bus-master, firmware, CE ou DMA.
- O relatório não libera o gate; RMRR ainda precisa ser interpretada e correlacionada à topologia e às regiões reservadas da plataforma.


## C3.66 — correção de LIMIT inclusivo RMRR
- Corrige falso negativo da C3.65: RMRR LIMIT é tratado como último byte inclusivo; final `0xfff` é o alinhamento correto de fim de página.
- Valida também tamanho não nulo e múltiplo de 4 KiB, ordem BASE/LIMIT e HOST_ADDRESS_WIDTH.
- Novo relatório `wifi-qca6174-iommu-rmrr-detail-c366.txt`.
- Mantém somente leitura; nenhuma publicação de tabelas ou ativação IOMMU/DMA.


## C3.67 — correlação PCI dos device-scopes RMRR
- Adiciona auditoria somente leitura dos caminhos device/function de cada scope RMRR contra PCI config real.
- Identifica endpoint/ponte, vendor/device, classe, barramentos e correspondência/abrangência do QCA6174.
- Não publica tabelas nem ativa IOMMU, bus-master ou DMA.


## Fer v0.24.1 — C3.71
- Inventário PCI global detalhado por syscall somente leitura e classificação de EACCES/ENODEV/outros erros.
- Auditoria do mapa de memória Multiboot2 no boot, com contagem de tipos, entradas malformadas e sobreposições.
- Nenhuma escrita PCI/VT-d, publicação de tabelas ou ativação DMA.

- C3.75: adicionada auditoria somente leitura da estrutura da tag Multiboot2 mmap e telemetria `[MMAP-C375]`; tipos desconhecidos permanecem isolados.


## v0.24.2 — H1 baseline de desempenho (C3.78)

- Adicionado benchmark do broker IPC ping-pong em dois sentidos, em ciclos TSC.
- Adicionado benchmark da politica `Sched::pick`, identificado explicitamente como decisao do scheduler, nao troca de contexto.
- Instrumentado o custo do despacho Rust de syscalls observado durante os autotestes.
- Adicionada medicao dos intervalos entre entradas IRQ0; nao e apresentada como latencia de entrega da interrupcao.
- Adicionado snapshot somente leitura do pool de frames: capacidade, livres, alocados, maior sequencia livre e fragmentacao estimada.
- Adicionado comparador automatico de logs H1 antes/depois.
- Syscall round-trip Ring 3, troca real de contexto e latencia IRQ permanecem `NOT_MEASURED`; exigem workloads e referencias dedicadas.
- Nenhuma alteracao de DMA/VT-d, MMAP desconhecido, drivers ou modo cooperativo do scheduler.

## v0.24.2 — Etapa C3.79: relatório comparativo H1
- Comparador H1 reforçado com validação de captura, duplicatas, compatibilidade de unidades e direção de melhora por campo.
- Relatório Markdown e JSON opcional; ausências/NOT_MEASURED permanecem sem valor numérico.
- Testes isolados do comparador integrados ao alvo `make h1-contracts`.
- Nenhuma alteração no caminho de execução do kernel ou nos drivers.

## C3.84 — classificação Runtime Services EFI
- Corrigida a classificação do tipo EFI 5 como `EfiRuntimeServicesCode` (BootServicesData é tipo 4).
- Capturados atributos EFI e bit `EFI_MEMORY_RUNTIME`; syscall 48 passa a wire format de 64 bytes.
- Relatório EFI detalha tipo/atributos/cobertura e mantém a região protegida, sem liberar memória ou ativar DMA.


## C3.84.2

Correção da declaração de `first_intersection_attributes` em `EfiMmapAudit`. Ver `CHANGELOG-C3.84.2.md`.


## C3.90 — auditoria de cobertura PCI e preservação DMA
- Relatório de cobertura separa COMMAND permitido, EACCES da whitelist e outros erros.
- Lista individualmente os BDFs sem leitura COMMAND autorizada e os dispositivos observados com bus-master ativo.
- Reutiliza o cartão de diagnóstico de Root/Context para executar a auditoria C3.90.
- Mantém o gate bloqueado enquanto a cobertura PCI estiver incompleta; não amplia whitelist.
- Nenhuma escrita PCI/MMIO/VT-d, alocação Root/Context, alteração de bus-master, firmware, CE ou DMA.

## C3.116 — CSS Display e posicionamento básico

Implementa overrides `display:block/inline/inline-block` e `position:static/relative` com deslocamentos `left/top`, mantendo o fluxo original para posicionamento relativo. Ver `CHANGELOG-C3.116.md` para limitações e validação.

## C3.117 — Flexbox parser e metadados

Adiciona `display:flex`, propriedades principais de direção/alinhamento/distribuição, `flex-wrap` e `gap`, propagando `FlexStyle` para caixas filhas. O renderer ainda não distribui os itens visualmente; ver `CHANGELOG-C3.117.md` e concluir algoritmo de layout na C3.117.1.


## C3.117.1 — Flexbox Layout Engine inicial

Layout Flexbox integrado ao renderer: agrupamento de itens, distribuição em linhas, gap, wrap, justify-content e alinhamento transversal básico. Ver `CHANGELOG-C3.117.1.md` para limites e validação.


## C3.117.1 — Flexbox Layout Engine inicial

O navegador agora agrupa os blocos filhos por contêiner flex e calcula linhas horizontais/colunas com espaçamento e alinhamento básicos. Limitações e validação estão documentadas em `CHANGELOG-C3.117.1.md`.
