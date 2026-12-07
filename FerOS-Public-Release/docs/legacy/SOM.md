# Driver de som (Intel HD Audio) — v0.24.0 (funcionou no Surface Go 1: ALC298)

> Sons do sistema (cliques, abrir/fechar, avisos), temas e o mixer de baixa latência: veja `docs/SONS-E-ANIMACOES.md`.

O app Música agora toca pelo alto-falante/fone **se** o hardware for HD Audio puro. Código: `userland/hdacore` (lógica pura, testada no host
com um simulador de controlador + codec), `userland/fer-gui/src/som.rs` (liga ao hardware real) e o kernel (`pci.rs`: DMA e `pci_wake` para o 9D71).

## O que faz
1. Acha o controlador (`8086:9D71`; no QEMU `2668`/`293E`). O DSP "Smart Sound" `9D70` (classe 0401) é ignorado: o driver HDA não serve para ele.
2. `pci_wake` (sai de D3 se preciso), mapeia a BAR0, liga bus-master, aloca 33 páginas de DMA (anéis + BDL + buffer de 128 KiB).
3. Reseta o link (GCTL.CRST), lê STATESTS (quais codecs responderam) e liga CORB/RIRB (256 entradas, por polling).
4. Enumera o codec (raiz → grupo de áudio → widgets: tipo, conexões, amplificadores, configuração dos pinos) e acha o caminho **pino → mixer/seletor → DAC**
   dos pinos de saída que a BIOS configurou (alto-falante, fone, line-out; se nenhum, tenta todos os pinos com capacidade de saída).
5. Programa a saída: energia D0, seleção de conexão, amplificadores a 0 dB (só a conexão usada do mixer fica aberta), pino OUT (fone: OUT+HP), EAPD, fluxo 1 canal 0, formato 48 kHz/16 bits/estéreo.
6. Toca em DMA cíclico: BDL de 8 entradas × 16 KiB, ~80 ms de áudio à frente do ponteiro de leitura (LPIB), sem interrupções. O mixer (`hdacore::mix`) soma a música e até 8 sons de interface; um som novo "volta atrás" nesses ~80 ms (pontos de controle) para sair em ~10–35 ms. Converte o WAV da faixa para 48 kHz estéreo (interpolação linear) e aplica o **volume do sistema por software** (curva quadrática, suavizada).
   O fluxo liga ao tocar e desliga após 2 s de silêncio. Pausar/trocar de faixa/arrastar a barra de tempo ressincroniza.
7. Fone: se um pino de fone tem detecção de presença e está ocupado, o alto-falante é calado (reavalia a cada 1,5 s).

## Formatos (decodificação em `userland/mp3core`)
MP3, WAV, FLAC, Ogg Vorbis, Ogg Opus, AAC (M4A/MP4/ADTS) e, desde a C3.104, **Opus e Vorbis dentro de WebM/Matroska**
(`.webm`, `.weba`, `.mka`, `.mkv`; `mkv.rs` + `mka.rs`): mesmo PCM que o ffmpeg, começo (pre-skip) e fim (`DiscardPadding`)
exatos, seek pela posição exata de cada pacote.

## Arquivos de diagnóstico (em /downloads)
* `som.txt` — registro da partida: PCI, `pci_wake`, GCAP, STATESTS, árvore completa do codec, caminhos, leituras de volta (formato/fluxo do DAC), GPIO do codec, estado (reinícios do fluxo, "estouros" = hardware passou do que foi escrito).
  **Trava-segura:** durante a partida o arquivo começa com "(iniciando o driver de som"; se o aparelho travar nessa fase, a próxima partida pula o driver. Apague o arquivo para tentar de novo.
* `som.cfg` (opcional, você cria) — `gpio=XX` (hex): liga esses GPIO do codec (alguns aparelhos ligam o amplificador externo por GPIO). Experimento sem recompilar.
* O Monitor (tela de bloqueio) mostra uma linha `som:`.

## Limites honestos
* Se o áudio do Surface Go 1 passar só pelo DSP SST (sem codec no link HDA), `som.txt` dirá "STATESTS=0 ... SST" e não haverá som: isso exigiria firmware do DSP (fora do escopo).
* Sem som mesmo com o fluxo "tocando": provável amplificador externo/GPIO, pino sem EAPD, ou o codec precisa de uma configuração específica do aparelho (como os "fixups" do Linux). A árvore em `som.txt` mostra o necessário.
* Sem IOMMU, o DMA do controlador alcança a RAM toda (mesma política do Wi-Fi/e1000): só quem tem `CAP_DMA` (a GUI).
* Só reprodução (sem microfone). Volume só por software; os amplificadores do codec ficam fixos em 0 dB.

## Formatos (C3.99)
O app Música toca **MP3, AAC/M4A (C3.102), WAV, FLAC, Ogg Vorbis (C3.100) e Opus (C3.101)**, e o navegador toca os mesmos formatos num player na aba. `mp3core::open_audio` escolhe pelo conteúdo do arquivo, não pela extensão. FLAC:
de 4 a 32 bits, qualquer taxa, de 1 a 8 canais (acima de 2, mixado para estéreo como no ffmpeg), seek pela SEEKTABLE. Vorbis:
qualquer qualidade/taxa, 1 a 8 canais, seek por busca binária nas páginas Ogg. Opus: codec da crate `opus1` (libopus 1.6.1 em Rust), contêiner Ogg Opus do Fer com pre-skip, ganho, seek com 80 ms de pré-rolagem e 5.1 mixado. AAC-LC: decodificador próprio (`aac.rs`), MP4/M4A (inclusive fragmentado) e ADTS; HE-AAC toca só o núcleo. Os arquivos de teste são gerados
por `tools/audio-vectors.sh`.

