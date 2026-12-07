# C3.107 — Fer: rolagem por gestos, fetch/XHR com rede em paralelo, vídeo sem limites e app Vídeos

## O sistema agora se chama Fer
- **Troca de nome:** o nome antigo do sistema virou "Fer" no código, nas telas (barra de status, páginas internas
  `fer://inicio`), nos documentos, nos nomes de arquivo (`x86_64-fer-user.json`, `fer-kernel`, `/boot/fer.elf`) e no
  User-Agent do navegador.
- **Arquivos de teste refeitos com o nome novo:**
  - os 4 áudios de teste que tinham o nome antigo como artista;
  - os vetores WPA, cujo SSID de teste mudou;
  - as capturas douradas das telas.
- **Instalação no Surface Go:** a ISO nova inicia `/boot/fer.elf`. Quem já instalou precisa gravar a ISO nova; não
  dá para só trocar arquivos.

## Navegador: rolagem por gestos
- **Arrastar:** a página acompanha o dedo, em pixels, não mais de linha em linha.
- **Arremesso:** um deslize rápido continua rolando e desacelera sozinho; tocar na página segura o movimento.
- **Barra lateral fininha:** fica à direita e engrossa enquanto é arrastada. Arrastar o polegar rola a página; tocar
  no trilho pula para aquele ponto. Ela substitui as setas.
- **Recarregar sozinho:**
  - ao abrir o navegador, a aba que mostrava erro (sem rede, DNS…) carrega de novo;
  - quando o Wi-Fi conecta, as abas que falharam por falta de rede recarregam;
  - página que já estava aberta não recarrega, para não perder a rolagem.

## Rede em paralelo e fetch/XHR
- **`net-svc` sem bloquear:**
  - cada pedido é uma máquina de estados (`Job`: DNS → conexão → TLS → envio → cabeçalho → corpo) que avança um pouco a
    cada volta;
  - até 6 pedidos andam juntos e o Wi-Fi continua atendido durante downloads;
  - cada resposta vai para o seu arquivo (`/cache/r<id>.bin`), que a GUI apaga depois de ler.
- **Navegador em paralelo:** página, imagens (agora várias ao mesmo tempo), scripts e fetch saem em paralelo, sem fila
  de um pedido por vez.
- **`fetch` e `XMLHttpRequest`:**
  - modo `MODE_FETCH` com método, Content-Type e corpo (`FetchSpec`), resposta até 4 MiB;
  - redirecionamentos seguem a regra dos navegadores (POST + 301/302/303 vira GET);
  - escritos em JavaScript (`jscore/src/prelude.js`) sobre um pedido nativo, junto com `URL`, `URLSearchParams`,
    `FormData` e `AbortController`;
  - testados com `$.getJSON`/`$.ajax`/`$.post` do jQuery e com `fetch` dentro de um app Vue.
- **Downloads sem teto:** param só no espaço livre do disco. O HTML lido para o desenho continua com 24 MiB.
- **Heap do `net-svc`:** 16 MiB, para várias conexões TLS ao mesmo tempo.

## Vídeo sem limites
- **Resolução:** sem teto (antes 1080p, e 720p no AV1). Vale o que couber na memória: estimativa antes de abrir e aviso
  claro se não couber, nunca travando a GUI.
- **Arquivo:** sem teto.
  - Pendrive é lido aos pedaços (cache de blocos de 1 MiB).
  - Disco do sistema é lido inteiro, porque o kernel só lê em sequência.
- **Memória:**
  - a GUI pede 512 MiB de heap e o kernel dá o que couber, deixando 96 MiB para o resto, nunca menos que os 96 MiB de
    antes;
  - o alocador lê o tamanho real no começo do heap.
- **Velocidade:** acima de 1080p o modo rápido liga sozinho.
  - Testado no host: 4K H.264 (50 q/s), 4K VP9 (14 q/s) e 8K H.264 (9 q/s) decodificam sem erro.
  - No Surface Go, 4K e 8K vão rodar lentos (decodificação só no processador).

## App Vídeos (no visual da foto)
- **Trilho à esquerda:** Início, Biblioteca e Pastas. Embaixo, um botão para procurar de novo.
- **Grade de capas:**
  - cada capa é um quadro do próprio vídeo, perto de 10% da duração;
  - mostra título, duração e resolução reais.
- **Barra de baixo:**
  - chips **Favoritos** e **Carregados recentemente**;
  - controles anterior, recomeçar, próximo, som (silencia e volta) e tela cheia.
- **Estrela:** na capa ou no player, marca favorito. A nota "4,5/5" da foto não existe nos arquivos, então não foi
  inventada.
- **Player dentro do app:** quadro reduzido para a tela, barra de tempo, anterior/próximo, play/pausa e favorito. Os
  controles somem enquanto o vídeo toca e voltam com um toque. Voltar retorna à biblioteca.
- **Varredura:**
  - procura em `/videos`, `/downloads` e nos pendrives, um passo por volta e nunca com vídeo tocando;
  - favoritos e vistos recentemente ficam em `/downloads/videos.cfg`.

## Testes
- **Novos:**
  - kernel: corte do heap;
  - netcore: `FetchSpec`/POST;
  - jscore: fetch/XHR, abort, `URL`;
  - navegador: rolagem por arraste/arremesso/barra, recarga automática, pedidos em paralelo com limite, fetch pela rede;
  - mp3core: sem teto e estimativa de memória;
  - app Vídeos: ordem, capas, favoritos, player, rolagem, som;
  - ponta a ponta `tests/vids_e2e.rs`, com capas de quadros reais (tela `app-videos.png`).
- **Contratos C3:** todos passam (novo: `scripts/test-c3107-rede-paralela-fetch.py`).
- **Falhas que já existiam antes:**
  - 2 testes do fer-core continuam falhando como antes (`music…background_music…` e
    `win…window_management_api…`);
  - os testes do kernel no host e o modo `host-demo` não compilam (`crate::arch`, `ipc.send` privado).

## Não testado
- No Surface Go: a rede em paralelo (o `net-svc` foi reescrito), o heap grande e a velocidade de 4K/8K.
- Em QEMU: não há QEMU neste ambiente, então os testes `test-net.py`/`test-tls.py` não rodaram nesta etapa.
