# C26 — Sono profundo com a tela bloqueada

**Pedido:** a tela ficou bloqueada e apagada a noite toda e a bateria amanheceu em zero; com a tela bloqueada, o sistema
deve ficar no mínimo.

## Por que gastava

A C25 já fazia os serviços dormirem mais com a tela apagada, mas várias coisas ficavam ligadas a noite inteira:
- **O painel e a varredura da imagem:** só a luz de fundo apagava. Com a varredura ligada, o processador não entra nos
  repousos mais fundos do pacote.
- **O rádio Wi-Fi:** ligado e conectado, mesmo em economia.
- **O processador:** sem teto de frequência, com qualquer tarefa de fundo subindo o relógio.
- **O ritmo de cada parte:** a interface acordava a cada 250 ms, a rede a cada 200 ms, o toque a cada 60 ms, o som e o
  USB a cada 100 ms, e o processador 0 a cada 100 ms.

## O sono profundo

Começa 30 s depois de a tela estar **bloqueada e apagada**, ou 2 min depois de só apagada.

**O que segura o sono:** música, vídeo, trabalho de fundo, uma atualização baixando ou uma página carregando. O trabalho
de fundo segura no máximo 1 h seguida, para um pedido travado não deixar o aparelho acordado a noite toda.

**O que acorda:** o botão liga/desliga, que fica marcado no `PM1_STS` até ser lido e por isso não se perde, além do
teclado. Ao acordar, tudo volta.

| O quê | Tela apagada (C25) | Sono profundo (C26) |
|---|---|---|
| Painel e varredura | ligados (só a luz de fundo apagava) | **desligados**; religa com treinamento do enlace |
| Rádio Wi-Fi | ligado e conectado | **desligado**; religa e reconecta sozinho ao acordar |
| Frequência do processador | livre (EPP 0xFF) | **teto no ponto mais eficiente** do HWP |
| Grade de acordadas do kernel | 32 ms | **256 ms** |
| Processador 0 (sem PS/2) | 100 ms | **1 s** |
| Interface | 250 ms | **1 s** |
| Rede / som / USB / navegador | 200 / 100 / 100 / 250 ms | **1 s / 1 s / 500 ms / 1 s** |
| Toque / sensor de rotação | 60 ms / parado | **500 ms** / parado |
| Botões (`acpi-svc`) | 50 ms | 100 ms |

**Proteções:**
- **Wi-Fi:** quem desliga o rádio é o sistema. A sua escolha "Wi-Fi ligado" não muda no disco, e a reconexão
  automática fica pausada durante o sono (`wifi_auto::sleep`/`wake`).
- **Painel:** se ele religar mal (não religou, ou só na configuração do firmware), o sono passa a só apagar a luz de
  fundo e avisa.
- **Bateria no fim:** dormindo com **3% ou menos**, o aparelho grava o que falta e **desliga do jeito certo**, em vez de
  morrer no meio.

**Resumo ao acordar** (sonos de 10 min ou mais): um aviso como "Dormiu 8 h 00 min · 64% → 59% · média 0,2 W · uma carga
cheia duraria ~168 h dormindo". O mesmo vai para `/downloads/sono.txt` e para o cartão **Último sono** da página Bateria.

## Configurações → Bateria → Com a tela bloqueada

- **Sono profundo** (ligado por padrão).
- **Desligar o Wi-Fi no sono** (ligado).
- **Desligar o painel no sono** (ligado; desliga sozinho se o painel religar mal).
- **Último sono:** quanto durou e gastou.

As escolhas ficam em `/config/energia.cfg` (`sono=1 sono_wifi=1 sono_painel=1`). Um arquivo antigo, sem esses campos,
vale com tudo ligado.

## Kernel

- **Dica de energia:** bit novo `H_DEEP_SLEEP` (`fer_abi::energia`), que só vale com a tela apagada. Os serviços leem
  com `sys::pace(acesa, apagada, sono)`, uma chamada por volta.
- **Frequência:** o HWP prende o máximo no desempenho mais eficiente (`HWP_CAPABILITIES[23:16]`). Cada processador
  aplica na próxima acordada.
- **Grade e processador 0:** a grade das acordadas alinhadas vai a 256 ms, e o processador 0 confere a cada 1 s.

## Testes

- `c26_sono_profundo_prende_a_frequencia_e_alarga_a_grade` (kernel).
- `c26_sono_profundo_entra_depois_de_30_s_bloqueado_sai_ao_acordar_e_mede_o_gasto` (máquina do sono).
- `c26_sono_desliga_o_radio_sem_mudar_a_escolha_e_acordar_reconecta_na_hora` (Wi-Fi).
- `c26_bloqueado_e_apagado_dorme_fundo_e_o_botao_acorda_com_o_resumo` (interface inteira: música segura, dica ao
  kernel, botão acorda, aviso com o gasto, desligar com 3%, sono desligado nunca dorme).
- Total das suítes: **1225 passam, 0 falham**; `cargo check` da área de trabalho sem avisos.

## Não testado aqui, e o que falta

- **Nada foi medido no aparelho.** O aviso "Dormiu…" ao acordar é a medida: ele diz quanto o sono gastou de verdade.
- **Pontos a conferir no aparelho:**
  - se o painel religa bem depois de uma noite (o desligamento de verdade era opcional até aqui);
  - se o Wi-Fi volta para a rede sozinho ao acordar.
- **O próximo passo para gastar quase nada é o Modern Standby de verdade (S0ix).** É o que o Windows faz no Surface Go:
  - pôr os controladores em D3 (USB, áudio HDA, ISH, armazenamento);
  - informar a tolerância de latência (LTR);
  - deixar o PCH desligar as próprias partes.
  - Sem isso, o pacote não chega aos estados mais fundos mesmo com tudo parado. O resultado medido do sono diz o
    tamanho da diferença.
