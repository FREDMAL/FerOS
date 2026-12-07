# C3.97 — Driver Wi-Fi QCA6174 completo e opção de conexão

- `athcore`: novos `boot`, `fwload`, `htc`, `wmi_ids`, `wmi`, `htt`, `ieee80211`, `crypto`, `wpa` e `driver`; transporte BMI pelos CE0/CE1; override do CE5 do QCA6174 (HTT do alvo pelo CE1).
- WMI-TLV conferido byte a byte contra as structs do kernel (`tools/wmi-golden/`); WPA2 conferido contra um autenticador
  Python independente (`tools/wpa-vectors.py`); simulador de chip + firmware + AP para testes de ponta a ponta.
- `net-svc`: Wi-Fi como segunda placa da pilha smoltcp (DHCP recomeça a cada conexão), liga só por pedido da GUI,
  bus-master desligado ao desligar ou se a subida falhar. Protocolo IPC `netcore::proto::wifi`.
- GUI: Ajustes → Rede e Internet com chave real, lista de redes, senha com teclado na tela e cartão da rede conectada;
  painel rápido liga/desliga. Diagnósticos C3.x só com o Wi-Fi desligado.
- Testes do `fer-core` voltam a compilar (`vec!`, `layout`); teste visual ganhou 3 quadros do Wi-Fi.

## Segurança e limites
Sem IOMMU: com o Wi-Fi ligado o QCA6174 tem bus-master sobre a RAM. Só redes abertas e WPA2-Pessoal. Sem regdomain
explícito. **Nada foi testado no Surface Go**; a ROM do chip ainda não respondeu nas etapas 3b.

## Validação
`make test-wifi` (athcore 78 testes, netcore, contrato C3.97 35/35). `net-svc` e `fer-gui` compilados para o alvo
Ring 3. Build da ISO e boot não executados neste ambiente.
