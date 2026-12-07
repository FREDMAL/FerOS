Fer 0.24.2 — Etapa C3.97
Driver Wi-Fi Qualcomm QCA6174 (Surface Go 1) completo + opção de conexão em Ajustes e no painel rápido.

Base: C3.96. O driver sobe o chip, carrega o firmware pelo BMI, liga HTC/WMI/HTT, varre redes, conecta (aberta ou
WPA2-Pessoal) e entrega quadros Ethernet à pilha smoltcp do net-svc, que faz o DHCP.
Liga só quando o usuário toca na chave Wi-Fi. Em erro, o chip volta ao reset e o bus-master é desligado.

Teste: make test-wifi  (athcore: 78 testes, incluindo o simulador de ponta a ponta; contrato C3.97 35/35).
Limite: testado só no computador. A ROM do chip nunca sinalizou "inicializado" no Surface Go nas etapas 3b; se continuar
assim, o Wi-Fi mostra "Não ligou" com o motivo. Traga o log [wifi] do net-svc.
Sem IOMMU: com o Wi-Fi ligado o chip tem bus-master sobre a RAM.
