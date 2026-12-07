# FerOS C3.180 — a GPU volta a decodificar o vídeo

Base: C3.179. Análise dos registros do Surface Go (Monitor, travadas, fermedia-diag, gpu-diagnostico).

## O que os registros mostraram
- `GPU: Failed("a janela da GGTT reservada para vídeo está em uso")` e `motor: CPU (software)`: o vídeo 1080p nunca foi
  pela GPU. 1704 quadros em ~280 s = ~6 qps no processador, por isso a imagem ficava para trás do som e o plano por
  hardware (que só serve para vídeo da GPU) nunca ligou.
- No `gpu-diagnostico.txt`, as entradas altas da GGTT têm lixo da RAM (`7191af6612896957`, `09c61100208c4394`): o
  firmware só preenche o pedaço que usa. A checagem exigia a janela inteira igual e recusava.
- Picos de 55–59 ms em "video: decodificar": a GUI lendo de uma vez o bloco de 1 MiB do pendrive para o motor.
- "Desenho 5,6 ms" no Monitor é o desenho da interface (o vídeo aparece como 0,0 ms); travadas de 137–170 ms em
  `shell.render` sem dizer em que tela.

## Correções
- **Janela da GGTT**: "em uso" agora é o que um mapeamento de verdade tem e lixo não — 16 entradas válidas seguidas
  apontando para páginas físicas contíguas. Lixo aleatório é aceito (testado com 32 mil entradas aleatórias) e um buffer
  mapeado continua recusado. Com isso o H.264 vai para o VDBox (com o autoteste do anel e a conferência do 1º quadro, e
  volta ao software se falhar), e o `overlay=1` passa a ter o que mostrar.
- **Leitura do pendrive em fatias**: o bloco que o motor pede é lido 256 KiB por volta do laço, sem parar a interface.
- **Software atrás do som**: se o vídeo cair no decodificador por software e ficar mais de 1 s atrás, salta para o
  último quadro-chave antes do relógio (antes, o atraso só crescia).
- **Travadas com nome**: `shell.render (Music)`, `shell.render (Videos)`... no registro de travadas.

## Para conferir
- `fermedia-diag.txt` deve dizer `motor: GPU (VDBox)` e "1o quadro da GPU conferido". Se disser outra coisa, o motivo
  aparece nos eventos.
- `gpu=0` em `/downloads/fermedia.txt` volta ao software.

## Validação
- Testes de host do fermedia (32, com o teste novo da janela), gpucore, mediakit; `cargo check` dos binários; contratos.
- Não validado no Surface Go: é a primeira vez que o VDBox vai rodar neste aparelho.
