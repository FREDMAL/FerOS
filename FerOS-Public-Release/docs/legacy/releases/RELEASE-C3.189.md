# FerOS C3.189 — desempenho com apps separados

Base: C3.188.

## O que as fotos do Monitor mostraram
- 16 quadros por segundo, 61 a 66 ms por volta do laço da interface.
- "Desenho" em ~42 ms, "Vídeo" em ~8 ms **sem nenhum vídeo tocando**, "Espera" em ~13 ms.
- Memória em 17%: não é falta de memória.

No computador de testes, o desenho da interface leva 3 a 4 ms em 1800×1200, com ou sem janelas de apps separados.
No aparelho, **tudo** dentro do laço da interface ficou 3 a 4 vezes mais lento, inclusive o serviço de vídeo parado.
Quando tudo incha por igual, o problema não é o desenho: é a interface perdendo o processador para outros processos.

## Causas
1. **Apps disputando o processador.** Os apps separados (navegador, Arquivos, Imagens, Vídeos) rodavam na prioridade
   padrão 10 e nunca dormiam de verdade:
   - acordavam a cada 2 a 8 ms mesmo com a janela fechada (a C3.188 deixa o processo estacionado 10 min ao fechar);
   - o navegador escondido continuava rodando scripts e timers da página;
   - o Arquivos escondido continuava gerando miniaturas;
   - a thread que decodifica fotos rodava na mesma prioridade do app.
   Com dois apps abertos, eram dois ou mais processos inteiros brigando com a interface pelo mesmo núcleo.
2. **Enxurrada de quadros.** Cada app desenhava e avisava a interface **a cada volta do seu laço**, sem ritmo. Cada
   aviso fazia a interface copiar o corpo da janela (até 8 MB). Com a fila do kernel aumentada para 32 na C3.188,
   eram até 32 cópias inteiras numa volta só. Isso aparecia como "Desenho" alto.
3. **Monitor enganoso.** "Desenho" somava tudo o que o laço fazia antes de desenhar (mensagens, cópias dos quadros
   dos apps, tarefas de USB). Por isso estourava a 62 ms mesmo com o desenho em si barato.

## Correções
- **Prioridade:** cada app roda em 5 com a janela visível e em 1 escondido. A interface fica em 15. Pelos pesos do
  escalonador, ela ganha uns 9 vezes mais tempo que um app visível e uns 28 vezes mais que um escondido.
  - A thread de decodificar fotos do Imagens roda em 1.
- **Descanso escondido:** com a janela fechada ou atrás de outra, o laço do app dorme 50 ms por volta (antes 2 a 8 ms).
  - Navegador escondido: scripts e timers andam a cada 200 ms.
  - Arquivos escondido: sem miniaturas.
  - Vídeos já só lia a biblioteca com a janela visível.
  - Trabalho em andamento (pedido ao pendrive, decodificação) continua no ritmo normal até acabar.
- **Ritmo de quadros:** cada app desenha no máximo um quadro a cada 16 ms (60 por segundo), salvo quando a interface
  pede um quadro forçado (janela reaparecendo, mudança de tamanho).
- **Uma cópia por app por volta:** a interface junta os avisos de quadro de cada app durante a volta (une as linhas
  que mudaram) e copia uma vez só, depois de ler as mensagens.
- **Monitor honesto:** o trabalho do laço antes do desenho passa a contar como "Atualização". "Desenho" mede só o
  desenho.

## Como conferir no aparelho
1. Abra o Monitor e anote quadros/s e "Desenho" sem nenhum app aberto.
2. Abra o navegador e o Arquivos ao mesmo tempo e mexa nas janelas. Compare.
3. Feche os dois e confira se os números voltam aos do passo 1.
4. Se ainda travar: tire fotos do Monitor (as mesmas telas de antes). Agora "Atualização" alta aponta para
   mensagens/cópias, e "Desenho" alto aponta para o desenho em si.

## Testes
- Interface (fer-core): 306 passam; as mesmas 12 falhas antigas.
- Kernel: 342 passam; a mesma falha antiga (`revoke_validates_the_mask`).
- Contrato novo `scripts/test-c3189-desempenho-apps.py`: 11/11. C3.184 a C3.188 continuam passando; as falhas
  antigas (c3169, c372 a c376, c381, c392) não mudaram.
- Navegador, Arquivos, Imagens, Vídeos e interface compilam com o Rust estável. O build do aparelho pede o nightly,
  que este ambiente não consegue baixar: **nada foi testado no Surface Go.**
