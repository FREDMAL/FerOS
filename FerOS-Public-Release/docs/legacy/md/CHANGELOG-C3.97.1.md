# C3.97.1 — correção da recepção de dados do Wi-Fi (handshake WPA2 com motivo 15)

## Resultado da C3.97 no Surface Go
- O chip SUBIU: reset, ROM, firmware pelo BMI, HTC/WMI/HTT funcionaram no aparelho.
- A varredura achou as redes reais ("Fernando", canal 36, -22 dBm; "Casa do Pao", canal 52, -62 dBm).
- Autenticação e associação passaram; o handshake WPA2 terminou com deauth do AP, motivo 15 (4-way handshake timeout).

## Causa
`htt::decode` lia o `RX_IND` com o bloco `ppdu` de 28 bytes; no `htt.h` ele tem **36** (hdr 7 + ppdu 36: prefixo no offset 44).
O `fw_rx_desc_bytes` era lido de dentro do `ppdu` (valor qualquer), a mensagem era descartada e NENHUM quadro de dados chegava:
a mensagem 1/4 do WPA2 nunca chegou ao suplicante e o AP desistiu. O simulador tinha o mesmo erro, por isso os testes passavam.
Tamanhos agora medidos compilando as structs (`htt_rx_indication_hdr` 7, `_ppdu` 36, prefixo em 44).

## Outras mudanças
- Cabeçalho "native wifi" recebido arredondado a 4 bytes (`ath10k_htt_rx_nwifi_hdrlen`; o firmware não tem
  `NO_NWIFI_DECAP_4ADDR_PADDING`).
- EAPOL enviado com TID 7 quando há QoS (como o mac80211 faz com a porta de controle).
- Log do handshake: cada EAPOL recebido/enviado, confirmação (ACK/sem ACK/descartado) do envio, modo de recepção
  (RX_IND ou RX_IN_ORD) e contadores no deauth. O fim do log vai para `/downloads/wifi-conexao.txt` ao ligar,
  conectar, falhar ou cair (abra no app Texto).
- Simulador gera o `RX_IND` com o layout real e um `usec_timestamp` não nulo (pegaria o erro antigo).

## Validação
athcore 78 testes, netcore 37, contrato C3.97 35/35, contratos C3 OK; net-svc e fer-gui compilados para o alvo Ring 3.
Não testado no Surface Go.
