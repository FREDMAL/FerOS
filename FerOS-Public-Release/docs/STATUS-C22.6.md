# FerOS C22.6 — o Wi-Fi lembra se estava ligado e a rede escolhida

Pedido: se o Wi-Fi ficar ligado, tem de continuar ligado para sempre, e a rede selecionada também, saindo só ao
apertar "esquecer" ou ao desligar o Wi-Fi; no boot o Wi-Fi começava desligado. E uma análise de por que, desde a
estrutura própria, apareceram esses problemas — está em **`docs/ANALISE-REGRESSOES-C14-C22.md`**.

## O que estava errado

Nada disso nunca foi gravado. A rede ficava "só na memória" do `net-svc` (desde a C3.105) e ligado/desligado não ia
para lugar nenhum: todo boot começava com o Wi-Fi desligado e sem rede. Antes de o FerOS ser instalado no disco não
havia mesmo onde guardar; depois de instalado, ninguém passou a guardar.

## O que mudou

- A interface grava em **`/config/wifi.cfg`** (com cópia `.bak`):
  - **ligado/desligado** — só muda quando você usa a chave do Wi-Fi (em Configurações ou no painel rápido);
  - **a rede (nome e senha)** — gravada quando a conexão **dá certo** (senha errada não fica guardada).
- **No boot**, se o Wi-Fi estava ligado, ele liga sozinho (carrega o firmware, procura as redes) e volta para a rede
  guardada. Se o chip falhar ao ligar, tenta mais duas vezes (a cada 30 s).
- **Rede fora do alcance**: tenta de novo com espera crescente (15 s, 30 s, 1 min, 2 min, depois a cada 5 min), sem
  ficar num laço.
- **Esquecer**: em Configurações → Rede e internet, o cartão da rede (conectada ou guardada) agora diz "toque para
  esquecer esta rede". Só isso apaga a rede guardada.
- **Desligar o Wi-Fi** desconecta, mas não esquece: ao ligar de novo, ele volta para a mesma rede (como em celular e
  notebook). Com o Wi-Fi desligado, o cartão mostra a rede guardada ("volta quando o Wi-Fi ligar").
- Escolher outra rede: se ela conectar, passa a ser a guardada; se não conectar, depois de 1 min o sistema volta para
  a guardada (ele não atropela você enquanto digita a senha).

A senha fica no arquivo sem criptografia, fora da pasta Downloads (o app Arquivos não mostra `/config` em Downloads).
O FerOS ainda não tem permissões por pasta: qualquer processo com permissão de arquivos poderia lê-la. Proteger isso
é uma etapa à parte.

## Achado durante a análise: a tela parava enquanto procurava o toque

Quando o toque some (no QEMU ele nunca existe; no Surface, quando o painel cai), a interface procurava o painel de
novo pelo `input-svc` e **esperava a resposta parada** — até 15 s; sem painel, 5,5 a 7,5 s por tentativa. Nesse tempo
a tela não respondia e o teclado digitado se perdia: era a causa do teste do Instalador que às vezes travava no começo
(C22.3–C22.5). Agora o pedido vai e a interface continua; a resposta é pega quando chega (`touch::retry_begin` /
`retry_poll`). O teste que reproduzia o problema (abrir o Instalador digitando na tela inicial) falhava 2 em 5 na C22.3
e 4 em 9 na C22.5; agora passou 8 em 8. Ainda há picos de ~0,6 s durante uma procura (o serviço segura a trava do
kernel lendo o PCI) — menos, mas não zero.

## Testes

- `fer_core::wifi_auto` (7 testes): o arquivo vai e volta com espaços e acentos; boot com Wi-Fi ligado liga o chip,
  espera a procura de redes e conecta à guardada; desligado fica desligado (e sem arquivo começa desligado, como antes);
  senha errada não é guardada; desligar não esquece, religar reconecta, esquecer apaga; espera crescente com a rede fora
  do alcance; não atropela a escolha de outra rede; chip que falha tenta ligar mais duas vezes.
- Configurações: com o Wi-Fi desligado e uma rede guardada, o cartão aparece e tocar nele esquece.
- A imagem de referência da tela Wi-Fi conectado mudou ("toque para esquecer esta rede").
- **Não testado com o chip de verdade**: o QEMU não tem o QCA6174, e o simulador do chip só roda nos testes de
  unidade do host.

## No Surface Go

Ligue o Wi-Fi, entre na sua rede, reinicie: o Wi-Fi deve ligar sozinho e reconectar (o firmware leva alguns segundos).
Desligue o Wi-Fi e reinicie: deve continuar desligado. Para tirar a rede: Configurações → Rede e internet → toque no
cartão da rede.
