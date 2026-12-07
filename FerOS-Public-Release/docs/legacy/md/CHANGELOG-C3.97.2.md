# C3.97.2 — Wi-Fi: ordem da mensagem 4/4 e das chaves (handshake WPA2)

## Resultado da C3.97.1 no Surface Go (log /downloads/wifi-conexao.txt)
- Recepção em ordem (RX_IN_ORD, full reorder); o anel de dados funciona.
- 1/4 recebida, 2/4 enviada e CONFIRMADA pelo AP; o AP respondeu com a 3/4 → a senha está certa (o AP validou o MIC da 2/4).
- 4/4 enviada três vezes (msdu 2, 3, 4) e o firmware NUNCA confirmou o envio; o AP repetiu a 3/4 (replay 3 e 4) e
  desconectou com motivo 15.

## Causa provável
O driver esperava a confirmação de envio da 4/4 para só então instalar a PTK; o firmware não liberava a 4/4. A cada 3/4
repetida a espera recomeçava, e as chaves nunca entravam. O wpa_supplicant do Linux faz o contrário: entrega a 4/4 (com
`NO_ENCRYPT` no `TX_FRM`) e instala as chaves imediatamente.

## Mudanças
- 4/4 entregue e chaves (PTK, GTK, autorização do par) instaladas logo em seguida, como no Linux.
- EAPOL do 4-way (bit Pairwise) sempre sem cifra; 3/4 repetida depois do fim só reenvia a 4/4, sem reinstalar chaves (KRACK).
- Log: chaves instaladas e eventos WMI desconhecidos durante a conexão.
- Simulador: firmware que segura a 4/4 até a PTK ser instalada (o comportamento visto no aparelho).

## Validação
athcore 78 testes, contrato C3.97 37/37, contratos C3 OK; net-svc e fer-gui compilados. Não testado no Surface Go.
