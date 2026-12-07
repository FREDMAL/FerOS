# Rede do Fer (v0.18.1)

O que existe, como funciona e — principalmente — **o que NÃO existe**.

## O que funciona (testado no QEMU: `scripts/test-net.py`, `scripts/test-tls.py`)
- Driver **Intel e1000 (82540EM)** em Ring 3, por **polling** (sem interrupções) e **DMA**.
- DHCP, DNS e TCP pela biblioteca **smoltcp 0.14** (no_std).
- **Desempenho (C3.102):** janela TCP do tamanho do anel de recepção da placa (Wi-Fi até 40 segmentos, e1000 até 20; antes era 1 segmento por causa de `max_burst_size = Some(1)`), buffer de 64 KiB por conexão, cache de DNS de 5 minutos e e (C3.104) a página vem **inteira**: o `net-svc` passa o HTML pelo enxugador `netcore::slim` enquanto baixa (tira `<svg>`, comentários, CSS acima de 512 KiB e — desde a C3.106 — só o JavaScript que não é clássico ou passa de 1 MiB; o resto fica para o motor de scripts) e o navegador lê tudo — sem o antigo corte de 96 KiB.
- **HTTP/1.0 e HTTPS** (`GET`, `Connection: close`): até 4 redirecionamentos.
- **TLS 1.3 e 1.2** com **rustls 0.23** (API "unbuffered", sem `std`) + provedor **RustCrypto** (`rustls-rustcrypto`, ALPHA).
  Validação real: cadeia até as raízes do Mozilla (`webpki-roots`, congeladas na compilação), nome do host (inclusive IP) e validade (RTC).
- Navegador: carrega a página, **desenha o HTML com um motor mínimo** (CSS básico, links clicáveis, listas; ver abaixo), rola, e salva conteúdo que não é texto em `/downloads` (**até 4 MiB** por arquivo).

## O que NÃO existe
| Pedido | Estado |
|---|---|
| Motor de páginas **completo** | **Não existe.** Há um motor próprio (`netcore::html` + `browser.rs`) com **JavaScript** desde a C3.106 (`jscore`, ver `docs/JAVASCRIPT.md`: jQuery, Vue 3, Alpine, Preact rodam; `fetch`/XHR e módulos ES não) e CSS com seletores de descendente/filho/atributo e `@media`. Não tem: imagens **GIF/WebP/SVG/AVIF** (PNG e JPEG sim, ver abaixo), formulários **POST**, `select`/checkbox/radio, tabelas de verdade (cada linha vira um bloco), `float`/`position`/flexbox/grid, seletores de irmão e `:hover`, itálico (sem fonte itálica), fontes web e SVG. Sites modernos (Google, YouTube…) dependem de JS e de layout complexo: **mesmo agora aparecem de forma pobre ou quebrada**. Páginas simples/estáticas (documentação, blogs antigos, páginas de texto) funcionam melhor. |
| **Vídeo** | **Arquivos de vídeo sim** (C3.103/C3.104): link ou `<video>` com MP4 (H.264, AV1) ou WebM/MKV (VP8, VP9, AV1) abre um player na aba, com som. Ver `docs/VIDEO.md`. Players que dependem de JavaScript (YouTube, streaming em pedaços/MSE) **não** funcionam. |
| HTTPS contra sites reais | **NÃO foi testado.** O ambiente de desenvolvimento não alcança a internet pelo convidado. Testado só contra servidores locais com uma CA de teste (ver abaixo). O caminho das raízes do Mozilla com certificados reais (RSA, cadeias longas, etc.) **não foi exercitado**. |
| Wi-Fi do Surface Go (**Qualcomm QCA6174**, não Marvell) | **Driver completo desde a C3.97** (`athcore::driver` no `net-svc`: firmware pelo BMI, WMI/HTT, varredura, redes abertas e WPA2-Pessoal, DHCP). Liga só pela chave Wi-Fi em Ajustes/painel rápido. **Testado só no simulador do host; nunca no Surface Go.** Ver `ETAPA-C3.97-DRIVER-WIFI-QCA6174-COMPLETO.md`. |
| Hardware real | **Nada disso foi testado em hardware real.** |
| Arquivos > 4 MiB | O NextFS aceita até **4 MiB** por arquivo (era 512 KiB), limitado também pelo volume (máx. 16 MiB) e por haver espaço **contíguo** livre (crescer = realocar: precisa de espaço para o extent antigo + o novo). Acima disso o download é salvo **cortado** e o navegador avisa. |

## HTTPS — como é protegido e onde NÃO é
**Recusa em vez de degradar.** Sem **RDRAND** (entropia de hardware) ou sem **relógio (RTC)** o HTTPS é RECUSADO (erro 110, "HTTPS indisponível"); nunca cai para um TLS fraco nem para HTTP. O `qemu64` padrão não tem RDRAND: use `-cpu max` (o `run-qemu.sh` já usa). O Pentium Gold 4415Y do Surface Go tem.
Também recusa: certificado de CA desconhecida, nome diferente do host, expirado (erro 111); e redirecionamento de `https://` para `http://` (erro 107).

Limitações de segurança (leia):
- **`rustls-rustcrypto` é alpha e não foi auditado.** Usa RustCrypto (p256, rsa 0.9 — este tem um advisory de timing conhecido, relevante só para assinar, que o cliente não faz — sha2, aes-gcm, chacha20poly1305, x25519).
- **Raízes congeladas** na compilação (Mozilla, `webpki-roots` 1.x): sem atualização, **sem revogação** (CRL/OCSP), sem Certificate Transparency, sem HSTS.
- **Relógio**: a validade depende do RTC. Um RTC errado aceita certificados vencidos/recusa válidos. Não há NTP.
- **Entropia**: só `RDRAND`, passando pelo condicionamento do próprio rustls/RustCrypto; sem pool do kernel. Confia-se no hardware.
- Servidor que fecha o TCP **sem `close_notify`**: o fim do corpo é aceito (como muitos navegadores). Em respostas sem `Content-Length`, quem controla a rede poderia truncar.
- Sem *session resumption*/0-RTT; sem verificação de ALPN (HTTP/1.0 apenas).
- Segredos TLS ficam no heap do `net-svc`, sem zerar garantido ao liberar.

### Como o teste valida sem a internet
`scripts/test-tls.py` gera uma CA, compila uma **imagem de TESTE** do `net-svc` (`--features test-root`, que confia também nessa CA — a imagem normal **não** contém essa CA) e sobe servidores HTTPS reais (Python `ssl`): TLS 1.3, TLS 1.2, download de 1 MiB, e os casos que DEVEM falhar (CA desconhecida, nome errado, expirado, rebaixamento, sem RDRAND).

## Arquitetura
```
Fer (GUI, Ring 3) ──IPC──▶ net-svc (Ring 3) ──DMA/MMIO──▶ e1000
   navegador (puro)               smoltcp + rustls + HTTP         (QEMU: slirp → host)
        │                              │
        └── lê /cache/pagina.html        └── grava /cache/pagina.html ou /downloads/<nome>
```
- O corpo **não** passa pelo IPC (payload de 64 bytes): `net-svc` grava em arquivo (página já enxugada) e o navegador lê o arquivo inteiro.
- IPC (`netcore::proto`): `K_REQ` (URL em pedaços de 58 bytes), `K_DONE` (id, status HTTP, erro, tamanho, nome), `K_HELLO`/`K_STATE` (inclui "HTTPS disponível").
- Uma requisição por vez (o serviço é de uma tarefa só). Timeouts: conexão 10 s, handshake TLS 30 s, ociosidade 15 s. O `net-svc` tem heap de 4 MiB e pilha de 256 KiB.

## Segurança do kernel — leia
- Capabilities: `CAP_DMA` (bit 8) além de `CAP_PCI`. O kernel só libera bus-master/DMA para dispositivos da lista (`pci::ALLOWED`, flag `dma`): hoje só a e1000.
- **Não há IOMMU.** Um dispositivo com bus-master lê/escreve QUALQUER endereço físico. O `net-svc` é, portanto, **confiável pelo que a placa faz**, não isolado pelo kernel.
- O Root Manager delega **SPAWN|PCI|DMA ao Fer** (para ele lançar o `net-svc`). Isso aumenta o poder da GUI. A melhoria correta (o Root Manager lançar o `net-svc` como irmão) fica para depois.
- A janela de DMA é limitada (256 páginas por chamada, 4096 por processo); no `reap()` o bus-master é desligado antes de liberar os frames (verificado por revisão e teste de host da função, **não** observado no QEMU).
- URLs com espaço/controle ou credenciais (`user:senha@`) são recusadas. Nomes de download são sanitizados (sem `/`, sem `..` no início, ≤ 40 bytes) e nunca sobrescrevem.
- Sem fuzzing do parser HTTP/HTML além dos testes unitários.

## Como testar
```
make iso && make test-net      # HTTP: QEMU + servidor HTTP real na máquina hospedeira
make test-tls                  # HTTPS: gera CA, compila imagem de teste, sobe servidores TLS (precisa de `cryptography` do Python)
qemu-system-x86_64 ... -cpu max -nic user,model=e1000   # o convidado alcança o hospedeiro em 10.0.2.2
```

## Motor de páginas mínimo (v0.16.0)
**Suportado** (testado no host, com 12 testes do parser e 3 de clique, mais 20 quadros de snapshot e o QEMU):
- HTML tolerante: tags mal fechadas/aninhadas, atributos sem aspas ou com `>` dentro das aspas, comentários, entidades; `<script>`, `<style>`, `<svg>`, `<iframe>`, `<noscript>` nunca vazam como texto.
- CSS: `<style>` e `style=""` com seletores simples (`tag`, `.classe`, `#id`, `tag.classe`, lista com vírgula; especificidade e ordem), herança de cor/negrito/tamanho/alinhamento; propriedades `color`, `background[-color]`, `font-weight`, `font-style` (lido, **não desenhado**), `font-size`, `text-align`, `text-decoration`, `display:none`, `visibility:hidden`; atributos legados `bgcolor`, `color` (font), `align`, `<center>`.
- Blocos: parágrafos, h1–h6, listas `ul`/`ol` (numeradas, aninhadas, `start`), `blockquote` (barra lateral), `pre` (linhas preservadas, fonte proporcional), `hr`, linhas de tabela como blocos.
- **Links clicáveis**: o toque resolve o endereço contra a página atual e navega (entra no histórico). `#âncora`, `javascript:`, `mailto:`, `tel:`, `data:` são ignorados; **https→http é recusado**.
- A página é desenhada sobre um "papel" (branco ou a cor do `body`); texto sem cor usa tinta escura (ou clara se o fundo for escuro).

**Limites do motor** (C3.104): a página inteira é lida (só para no teto de download de 24 MiB ou no espaço livre do disco, com aviso); tetos contra páginas hostis de 60.000 blocos, 30.000 links, 8.000 regras CSS (indexadas por id/classe/tag) e 40.000 letras por bloco — um artigo longo real fica bem abaixo; sem cache de recursos, sem cookies. JavaScript: ver `docs/JAVASCRIPT.md`.

**Formulários (v0.17.0)**: campos de texto/busca e botões de formulários `GET` funcionam (digitar, Enter ou botão envia `ação?campo=valor`). Formulários `POST` mostram um aviso e não enviam. Em páginas com script, o envio dispara `submit` antes (o script pode cancelar). Sites que buscam dados por `fetch`/XHR (Google moderno) não funcionam; **não foi testado contra sites reais**.

## Imagens (v0.18.0)
PNG e JPEG de `<img src>` são baixados pelo `net-svc` (modo imagem, arquivo temporário `/cache/img.bin`), decodificados no navegador e desenhados no lugar certo, com o espaço reservado antes de chegarem. **Limites**: só PNG (sem entrelaçamento) e JPEG; no máximo 1 Mpx e 1 MiB por imagem, 24 por página (16 baixadas) e 1,5 Mpx decodificados no total; uma imagem por vez, depois da página; sem cache; `srcset`/`<picture>`/CSS `background-image` ignorados; alfa composto sobre branco. Quando falha ou não é suportada aparece o texto alternativo. **Não testado em sites reais.**

## Arquivos temporários da rede (v0.18.1)
Página e imagem em andamento ficam em `/cache/pagina.html` e `/cache/img.bin` (NextFS, até 4 MiB), **não** em `/tmp`: o `/tmp` é um ramfs do kernel com **2 KiB por arquivo**, pequeno demais para qualquer página real.

## C3.107 — vários pedidos ao mesmo tempo, fetch/XHR e rolagem por gestos
- **`net-svc`:**
  - cada pedido é um `Job` (DNS → TCP → TLS → envio → cabeçalho → corpo) que avança sem bloquear;
  - até `MAX_PARALLEL` (6) pedidos andam juntos e o resto espera na fila;
  - a resposta de cada um vai para `/cache/r<id>.bin`, que a GUI lê e apaga;
  - a pergunta de estado (`K_HELLO`) funciona mesmo com pedidos em andamento.
- **`MODE_FETCH`:** o campo de URL leva `MÉTODO␟Content-Type␟URL` (`netcore::FetchSpec`), e o corpo vai por
  `/cache/q<id>.bin`. A resposta (até 4 MiB) volta com o Content-Type em `Done::name`.
- **Navegador:**
  - página, scripts, fetch e imagens saem em paralelo (fetch deixa sempre uma vaga para páginas e scripts);
  - a rolagem é por pixel: arrastar com o dedo, arremesso com atrito e barra lateral arrastável;
  - abas com erro de rede recarregam sozinhas quando o navegador abre ou quando a rede fica pronta.
- **Downloads:** sem o teto de 24 MiB (`MAX_BODY`); o HTML lido para desenhar continua até 24 MiB (`MAX_HTML`).
