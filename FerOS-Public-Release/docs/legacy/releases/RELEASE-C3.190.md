# FerOS C3.190 — apps minimizados ficam pausados de verdade

Base: C3.189.

## O que o relato apontou
A C3.189 não resolveu. O relato trouxe a pista que faltava: **um vídeo tocando minimizado** e, ao mesmo tempo, procurar
redes do Wi-Fi trava tudo. Examinei o caminho do vídeo com a janela minimizada e achei a causa principal do "Desenho"
de ~42 ms e do "Vídeo" de ~8 ms nas fotos do Monitor.

## Causas
1. **Vídeo minimizado redesenhava a tela inteira a cada volta.**
   - A área do player é gravada quando o vídeo abre e nunca é apagada. Minimizado, a interface continuava achando
     que o vídeo estava na tela.
   - Sem o vídeo na tela, o plano direto fica desligado. O código antigo dizia "sem plano, redesenha a interface
     inteira a cada volta". Era o caso de toda volta, com o vídeo tocando escondido.
   - Para cada quadro, a interface ainda convertia a imagem para RGB no tamanho do player (milhões de pixels) e o
     motor de vídeo continuava decodificando. Tudo isso para uma imagem que ninguém via.
   - Somado à busca do Wi-Fi, que também precisa da interface, a tela travava.
2. **Apps escondidos ainda acordavam.** Na C3.189 eles descansavam 50 ms por volta e respondiam ao pulso a cada
   segundo. Pouco, mas não zero: com vários apps abertos, ainda disputavam o processador.

## Correções
- **Vídeo fora da tela fica pausado.** A cada desenho, a interface marca se o quadro do vídeo apareceu de fato
  (janela, miniatura do seletor de abertos). Se nenhum desenho o mostrou (minimizado, outro app na frente):
  - a interface não pede, não converte e não apresenta quadros, e para de redesenhar a cada volta;
  - o motor de vídeo fica sem superfície livre e para de decodificar sozinho;
  - **o som continua tocando**;
  - ao voltar para a tela, a imagem pula para o instante do som (quadro-chave mais próximo).
  - O registro da interface mostra `video C3.190: fora da tela...` e `na tela de novo`.
- **Apps escondidos ficam pausados (era a sua sugestão).** Navegador, Arquivos, Imagens e Vídeos, escondidos e sem
  trabalho em andamento, ficam **parados no kernel esperando uma mensagem**: zero processador, sem acordar sozinhos.
  - A interface não manda mais o pulso a quem está escondido, e um app pausado nunca aparece como "não está
    respondendo".
  - Quando a janela volta para a frente (pelo seletor de abertos, pela barra, ao arrastar), a interface manda
    "visível". Essa mensagem acorda o processo **na hora**, e ele desenha o quadro atual imediatamente. O processo
    continua vivo na memória, então voltar é instantâneo, sem abrir de novo.
  - Trabalho em andamento termina antes de pausar: cópia ou leitura no pendrive, decodificação de foto, página
    carregando.
  - Os scripts e timers da página do navegador ficam parados enquanto ele está escondido (como no celular).
- Continua da C3.189: prioridade 5 visível e 1 escondido, no máximo 60 quadros por segundo, uma cópia de quadro por
  app por volta, e o Monitor separando "Desenho" de "Atualização".

## Como conferir no aparelho
1. Toque um vídeo, minimize e abra o Monitor: "Desenho" e "Vídeo" devem cair perto de zero, e o som continua.
2. Com o vídeo ainda minimizado, ligue o Wi-Fi e procure redes.
3. Abra dois ou três apps, alterne entre eles pelo seletor e confira se cada um volta na hora.
4. Se travar, mande fotos do Monitor e o registro da interface (as linhas `video C3.190` dizem se a pausa do vídeo
   aconteceu).

## Testes
- Interface (fer-core): 308 passam (2 testes novos: app escondido 30 s sem pulso e acordando na hora; vídeo fora da
  tela sem quadros e sem redesenho); as mesmas 12 falhas antigas.
- Kernel: sem mudança nesta versão.
- Contrato novo `scripts/test-c3190-pausa-apps.py`: 12/12. Contratos C3.121 e C3.189 ajustados para a pausa; as
  falhas antigas (c3169, c372 a c376, c381, c392) não mudaram.
- Compila com o Rust estável. O build do aparelho pede o nightly, que este ambiente não consegue baixar: **nada foi
  testado no Surface Go.**
