# FerOS C3.179 — imagem e som juntos

Base: C3.178. Relato do Surface Go: o som passa normal, a imagem fica para trás e para antes do fim quando o som acaba.

## Causas e correções
- **O decodificador nunca alcançava o som.** Ele decodificava todos os quadros e só descartava o atrasado depois: se a
  decodificação ou a leitura do pendrive ficasse um pouco mais lenta que o tempo real, o atraso só crescia. Agora a
  decisão vem antes de decodificar (`fermedia::sync`, o áudio é o relógio mestre):
  - mais de 60 ms atrás: quadros H.264 sem referência (os B comuns) não vão para a GPU;
  - mais de 0,5 s atrás: salta para o próximo quadro-chave depois do relógio (até 4 s à frente, no máximo um salto a
    cada 1,5 s).
- **Relógio velho.** O decodificador usava o último `K_CLOCK` (até 100 ms atrás); agora extrapola o relógio do som
  entre um aviso e outro (até 300 ms), e o descarte depois da decodificação e o decodificador por software usam o mesmo.
- **Pouca folga.** Superfícies de saída 8 → 10 (a reordenação, o quadro mostrado, o que o plano por hardware ainda varre
  e as filas deixavam só ~2 para o decodificador correr à frente).
- **O fim do som encerrava o vídeo.** Quando o som do arquivo acabava, o player marcava o vídeo como terminado na hora,
  mesmo com quadros por mostrar. Agora a imagem segue no relógio próprio a partir de onde o som parou, até o último
  quadro (e voltar para trás religa o som).

## Diagnóstico
- `/downloads/video-diag.txt`: "imagem em relação ao som: +N ms" (positivo = imagem atrasada).
- `/downloads/fermedia-diag.txt`: atraso do decodificador, quadros pulados antes de decodificar, saltos ao quadro-chave,
  atrasados descartados depois.

## Validação
- Testes de host: fermedia 32 (sincronia nova), gpucore 51, mediakit 12; fer-core com as 12 falhas que já existiam e o
  teste novo do fim do som passando.
- `cargo check` dos binários; contratos C3.179 e anteriores.
- Não validado no Surface Go.
