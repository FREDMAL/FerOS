# C23 — Navegador próprio, etapa N1: fundação da rede e da busca

Pedido: seguir o caminho do navegador completo (o YouTube rodando como no Chrome), com motor próprio, no tempo que levar.
O mapa inteiro está em `docs/ROADMAP-NAVEGADOR.md`. Esta versão entrega a etapa N1 e a régua do JavaScript para a N3.

## 1. A pesquisa agora aparece

- **Barra de endereço** (`browser.rs`, `normalize`).
  - Palavras viram busca. Antes viravam `fer://palavras`, uma página interna inexistente, e nada saía para a rede.
  - Continuam endereço: o que tem `://`, uma palavra só com ponto (`site.com.br/caminho`) e `localhost`.
  - As páginas internas continuam pelo nome: `sobre`, `rede`, `inicio`.
- **Buscador.** `netcore::search_url` aponta para `https://html.duckduckgo.com/html/?q=...`, a versão sem JavaScript.
  O Google exige JavaScript completo desde jan/2025; volta a ser opção quando o `jscore` passar pela página de
  resultados dele (N3).

## 2. Rede (`netcore`, `net-svc`)

- **HTTP/1.1** com `Accept-Encoding: gzip, deflate` e `Accept-Language: pt-BR`. Ainda `Connection: close`; manter a
  conexão é a N2.
- **`netcore::http`.** `Dechunk` (`chunked`), `Inflate` (gzip com cabeçalho picado, zlib ou deflate cru) e `Body` (os
  dois em ordem), tudo aos pedaços.
  - O `Content-Length` conta bytes do fio; o teto do modo conta conteúdo já descomprimido. Uma bomba de compressão
    enche só até o teto.
  - Codificação desconhecida (`br`, `zstd`) é recusada, porque o navegador não a pediu.
- **Cookies (`netcore::cookie`, RFC 6265).**
  - `Domain` (recusa sufixo público), `Path` (padrão: o diretório do pedido), `Secure` (só criada e enviada por
    https), `HttpOnly` (fora do `for_script`), `Max-Age` vence `Expires`.
  - Datas HTTP nos três formatos, prefixos `__Host-`/`__Secure-`, 50 por domínio e 3000 no total.
  - O pote mora nos `Jobs` do `net-svc` (sobrevive à troca da pilha de rede no Wi-Fi). As `Set-Cookie` de um
    redirecionamento valem já no pedido seguinte.
  - Só na memória por enquanto; no disco é a N2.
- **Endereço** de até 8 KiB (antes 255 B: consentimento, login e vídeo passam disso). Atravessa o IPC em pedaços,
  como antes. Até 10 redirecionamentos (antes 4).
- **Endereço final.** Depois de um redirecionamento, o `net-svc` grava `/cache/u<id>.txt`. A interface e o navegador
  em processo próprio leem, a aba passa a mostrar o endereço final e os links relativos partem dele. Antes partiam do
  endereço pedido e quebravam.
- **Identificação:** `Mozilla/5.0 (X11; FerOS x86_64) Fer/0.23`.

## 3. Página

- **`<meta http-equiv=refresh>`** de até 10 s (`netcore::html::meta_refresh`). O que está dentro de `<noscript>` é
  ignorado: o Fer roda JavaScript, e é ali que páginas como a do Google põem o desvio "ative o JavaScript".
- **`fer://sobre`** atualizado (dizia "sem CSS nem JavaScript").

## 4. Linha de base do JavaScript (para a N3)

`cargo test --release -p jscore --test linha_de_base -- --ignored --nocapture` (host). Cada caso confere o valor; o
motor de bytecode terá de dar o mesmo valor mais rápido.

| Caso | ms |
|---|---|
| laço numérico (1e6 somas) | 395,7 |
| recursão fib(22) | 30,3 |
| texto (20 mil concatenações) | 21,6 |
| propriedades (200 mil leituras) | 136,8 |
| vetor (50 mil push + sort) | 180,1 |
| closures e métodos (100 mil) | 81,1 |
| JSON (ida e volta, 2 mil objetos) | 4,7 |
| regex (10 mil testes) | 10,8 |
| script minificado de 252 KiB / 2584 KiB (análise + execução) | 26,7 / 288,9 |

## 5. Testes

- **`netcore`: 97.** Novos:
  - `chunked` em qualquer picote;
  - gzip/zlib/deflate cru em qualquer picote;
  - bomba de compressão parando no teto;
  - `chunked` + gzip juntos;
  - cookies (domínio, caminho, `Secure`, `HttpOnly`, vencer/apagar/trocar, prefixos, tetos);
  - datas HTTP;
  - cabeçalho com várias `Set-Cookie`;
  - endereço longo pelo IPC;
  - pedido HTTP/1.1 sem injeção de cabeçalho pela cookie;
  - `meta refresh` fora do `noscript`.
- **`fer-core` (navegador):**
  - `c23_palavras_na_barra_viram_busca_e_o_resultado_aparece`;
  - `c23_redirecionamento_troca_o_endereco_da_aba_e_a_base_dos_links`;
  - `c23_meta_refresh_navega_e_o_do_noscript_nao`.
- **`jscore`:** `os_casos_dao_o_valor_certo` e a linha de base.
- **Workspace:** `cargo check` sem avisos.

## Não testado aqui

- QEMU e o Surface Go: este ambiente não tem QEMU nem o `rust-src` do build bare-metal.
- Falta conferir no aparelho:
  - digitar uma palavra na barra mostra os resultados do DuckDuckGo;
  - as linhas `[net]` do serial mostram o `gzip` e os redirecionamentos com o endereço final.
