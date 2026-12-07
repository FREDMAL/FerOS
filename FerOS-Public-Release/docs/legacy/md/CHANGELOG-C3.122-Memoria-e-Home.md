# C3.122 — Busca fixa, rolagem dos aplicativos abertos e memória

## Home

- **Busca presa ao painel do meio.** Antes, a barra era desenhada sem o deslocamento do painel. Ao deslizar para Widgets
  ou Aplicativos abertos, a grade saía e a barra ficava parada, flutuando sobre os outros painéis. Agora ela desliza
  junto com a grade e só aceita toque com o painel do meio parado. Na rolagem vertical continua fixa no topo: os ícones
  passam por baixo, recortados.
- **Aplicativos abertos com rolagem.** Arrastar a página para cima mostra as janelas de baixo, com arremesso e elástico
  nas bordas (a mesma física da grade). A lista passa por baixo do título e para acima do "Fechar todos", que ficam
  fixos. Uma barra fina à direita aparece quando há mais janelas do que cabem. Só a parte visível de um cartão responde
  ao toque, e o X só quando está inteiro à vista. Miniaturas fora da tela não são geradas até aparecerem. O gesto
  horizontal continua trocando de painel.
- Imagens geradas pelo próprio shell em `evidencias/C3.122/` (busca no meio do deslize, lista no topo, lista rolada).

## Memória

### Alocador de todos os processos Ring 3 (`nxrt::alloc_pool`)

O problema: classes por potência de 2 e **um bloco liberado só servia para a mesma classe, para sempre**. Nada se
juntava nem voltava para a arena. Ler um vídeo de 30 MB num `Vec` que dobra deixava ~31 MB presos nas classes de 1 a
16 MiB. Abrir vídeos de resoluções diferentes espalhava blocos por classes que depois não serviam para mais nada.

Agora, para blocos **acima de 32 KiB**:

- **Fusão:** o bloco liberado entra numa lista de extensões livres ordenada por endereço e se funde com as vizinhas.
- **Volta para a arena:** uma extensão que encosta no topo volta para o "bump" e serve a qualquer tamanho.
- **Best-fit:** um pedido grande usa a menor extensão que serve; o resto continua livre.
- **Tamanho real:** os grandes são arredondados para a **página**, não para a potência de 2. Um plano Y de 1080p
  (2,07 MB) ocupava 4 MiB; agora ocupa 2,07 MB.
- **Pequenos agrupados:** os blocos pequenos novos saem de pedaços de 64 KiB pedidos ao alocador de grandes. Eles ficam
  juntos e não viram ilhas entre as extensões livres.
- **`realloc` sem cópia** quando o tamanho novo cabe no mesmo bloco.
- **Heaps minúsculos** (o `disk-svc` tem 1 página) caem no caminho antigo automaticamente.
- Alinhamento continua em até 4096. Nada mudou para blocos ≤ 32 KiB: listas por classe, rápidas.

Simulação no host com o código real dos dois alocadores (6 sessões de vídeo de 480p a 1440p, com páginas e imagens no
meio, heap de 512 MiB):

| | Pico da arena |
|---|---|
| Alocador antigo, arquivo num `Vec` que dobra | 436 MiB |
| Alocador C3.122, mesmo padrão de leitura | 286 MiB |
| Alocador C3.122 + leitura com reserva exata | **232 MiB** |

### Vídeo e navegador

- **Arquivo de vídeo** lido com `stat` + **uma** reserva exata, direto no destino. Antes eram cópias repetidas e, no meio
  da abertura, o bloco novo e o antigo vivos juntos. O mesmo vale para as páginas do `net-svc`.
- **Teto fixo de quadros**: `FRAME_POOL_MAX = 3` no `VideoStream`, mais os dois que a GUI segura (o próximo e o último
  mostrado). O player nunca acumula quadros além dos de referência do codec.
- **Buffers RGB devolvidos** enquanto o plano de vídeo (C3.121) está ativo: até ~8 MB cada na tela cheia, que ficavam
  presos sem uso. Se algo cobrir o vídeo, a GUI converte o quadro atual de novo.
- **Imagem do navegador** decodificada vira a imagem da página direto. Antes alocava outro canvas igual, pintava e
  copiava, com dois buffers vivos no meio do carregamento.
- Linha nova na serial ao abrir um vídeo: `[fer] memoria C3.122: heap em uso / pico / intocado-devolvido`.

## SMP, TLB e memória compartilhada (o que existe hoje)

- **Um núcleo só.** O kernel não sobe os outros núcleos, então não há TLB shootdown nem paginação travando vários núcleos.
  Contrato para o SMP: mapeamentos de buffers de vídeo/gráficos são criados uma vez e **não** são desfeitos a cada quadro
  (nada de `invlpg`/IPI no caminho quente). Desmapear só ao fechar o vídeo, com shootdown em lote.
- **Não existe `video-svc`.** O vídeo é decodificado **dentro do processo da GUI**: os quadros nunca atravessam processos e
  não há cópia entre processos no caminho do vídeo. O único caminho entre processos com dados grandes é `net-svc` → GUI,
  por arquivo (cópia).
- **Contrato para quando o `video-svc` existir**: um anel fixo de N superfícies (ex.: 4 × NV12 na resolução máxima),
  alocado uma vez quando o serviço sobe e mapeado nos dois processos (precisa de uma syscall nova de concessão de páginas).
  A posse de cada superfície passa por mensagem IPC com o índice, sem alocar nem copiar por quadro. O plano de vídeo
  (C3.121) já consome NV12 por vista emprestada.

## Validação feita aqui

- `nxrt`: 15 testes do alocador, 6 novos. Cobrem:
  - o padrão do `Vec` que dobra não prende memória;
  - divisão e fusão de volta numa extensão só;
  - 8 MiB cabem num heap de 16 MiB depois de blocos pequenos;
  - grandes custam suas páginas;
  - heap de 1 página;
  - carga aleatória mista de 30 mil passos sem sobreposição, com tudo devolvido.
- `fer-core`: testes novos da busca (fixa na rolagem, sem toque fora do painel do meio) e da rolagem dos abertos
  (arrastar mostra o cartão de baixo inteiro, o toque abre a janela certa, o elástico volta ao topo).
- As 37 telas de referência dão os mesmos hashes da versão original.
- Falhas que já existiam antes desta série e continuam iguais: `music::background_music...`, `win::window_management...`,
  snapshot `02_lock_dragging` e `netcore html::css_box_model...` (esta é da C3.116).
- `fer-gui` compila sem aviso novo. `scripts/test-c3122-memoria-home.py` (19 contratos) ligado em
  `make test-c3-contracts`; todos os anteriores passam.
- **Não validado aqui**: build bare-metal e execução no Surface Go. O alocador roda em **todos** os processos Ring 3:
  vale bootar no QEMU (`make test-qemu`) antes do aparelho.
