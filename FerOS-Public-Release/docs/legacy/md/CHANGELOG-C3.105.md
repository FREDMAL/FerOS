# C3.105 — Wi-Fi que não cai sozinho e página Rede e internet só com o Wi-Fi

## Por que o Wi-Fi caía sozinho (três causas no driver)
1. **Uma perda de beacons derrubava a conexão na hora.**
   - **Antes:** o firmware avisa quando deixa de ouvir os beacons do roteador por um instante (sinal fraco, interferência,
     o roteador ocupado) e o driver desconectava no mesmo momento.
   - **Agora:** o driver pergunta ao roteador (probe request dirigido, até 4 vezes, uma a cada 1,2 s). Qualquer sinal de
     vida mantém a conexão: resposta, confirmação (ACK) de um envio ou dados chegando. É o que o Linux faz, com o
     monitor de conexão do mac80211.
   - O "kickout" do firmware (muitos envios sem confirmação) segue o mesmo caminho.
2. **Renovação da chave de par (PTK) quebrava a conexão.**
   - **Antes:** quando o roteador renovava a chave com a conexão no ar, o driver respondia, mas continuava com a chave
     velha, então o tráfego parava até o roteador derrubar. Além disso, as mensagens da renovação saíam sem cifra.
   - **Agora:** um ANonce novo é um handshake novo, e a chave nova é instalada. A proteção contra reinstalar a mesma
     chave (KRACK) continua. Com a chave já instalada, todo EAPOL sai cifrado.
3. **Sem reconexão.**
   - **Antes:** quando a conexão caía de verdade (roteador reiniciou, o roteador derrubou, saiu do alcance), o Wi-Fi
     ficava desconectado até o usuário entrar de novo.
   - **Agora:** o `net-svc` lembra a rede (nome e senha, só na memória) e reconecta sozinho. A cada tentativa ele
     procura a rede de novo e conecta, com esperas de 2, 5, 10, 20, 30 e depois 60 s.
   - Para quando conectar, quando o usuário desconectar ou desligar o Wi-Fi, ou quando a senha não for aceita.
   - A tela mostra "A conexão caiu (…); reconectando a <rede> em N s…" e depois "Reconectado a <rede>".

## Configurações → Rede e internet
- Ficou só o **Wi-Fi**: a chave e, com ele ligado, a rede conectada, "Procurar redes" e a lista de redes.
- Saíram da tela:
  - os ~40 cartões de diagnóstico do chip (C3.39–C3.94);
  - "Rede Móvel", "Modo Avião" e "Gerenciamento de Dados".
- As ações dos diagnósticos continuam no código, para os scripts de contrato das etapas antigas.

## Verificação
- **Simulador do chip (`athcore/src/sim.rs`), 4 testes novos:**
  - perda de beacons com o AP no ar mantém a conexão (3 vezes seguidas);
  - AP fora do ar desconecta só depois das perguntas, e o kickout segue o mesmo caminho;
  - renovação da PTK instala a chave nova, com 2/4 e 4/4 cifradas, e a conexão fica;
  - reconexão de ponta a ponta: o AP some, a 1ª tentativa não acha a rede, o AP volta e reconecta sozinho; desconectar
    a pedido não reconecta; senha errada desiste.
- `athcore` com 82 testes, `make test-c3-contracts` ok, snapshot da página Rede e internet atualizado, build bare-metal ok.
- **Não testado no Surface Go.** Se ainda cair, o motivo fica em `/downloads/wifi-conexao.txt`.
