# FerOS C3.154 — Fer Desktop Swipe Window Navigation

## Objetivo

Permitir alternar entre aplicativos que já estão abertos por um gesto horizontal no meio da tela, sem retornar ao seletor central.

## Implementação

- Adicionado estado transitório `AppSwipe` ao reconhecimento de gestos do shell.
- O gesto começa após ultrapassar o slop de toque, dentro da faixa vertical central da janela.
- Arrastar para a direita puxa a janela anterior pela esquerda.
- Arrastar para a esquerda puxa a próxima janela pela direita.
- As duas janelas são renderizadas lado a lado e recortadas com base no deslocamento horizontal do dedo.
- O gesto confirma a troca ao ultrapassar 60 unidades de interface; abaixo disso, a janela retorna à posição original.
- A conclusão usa a animação Fluent de janela, com encaixe suave.
- Não há wrap nas extremidades: se não existir janela vizinha, o gesto não inicia a troca.
- Cancelamento do ponteiro retorna à janela atual.
- A ordem das janelas é baseada na ordem estável de abertura (ID), sem mudar após cada troca de foco e sem criar ou fechar aplicativos.

## Testes adicionados

- Troca para janela anterior e seguinte com prévia do deslocamento ao vivo.
- Retorno ao app atual quando o gesto não atinge o limiar.
- Ausência de troca quando não existe vizinha naquela direção.

## Limitação de validação

Os testes estáticos podem ser executados com Python. A compilação Rust e a geração da ISO precisam ser confirmadas em ambiente com Rust nightly instalado.
