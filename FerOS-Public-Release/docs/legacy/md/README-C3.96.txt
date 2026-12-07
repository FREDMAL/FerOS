Fer 0.24.2 — Etapa C3.96
Endurecimento do planejador de reservas do pool físico (QCA6174 / Surface Go 1)

Base: C3.95, preservando a exclusão de EFI Runtime Services do pool automático.
Mudança: o planejador falha fechado para lista de reservas acima da capacidade,
intervalos vazios/invertidos e overflow de alinhamento; trata reservas sobrepostas
sem reabrir lacunas protegidas.

Teste novo: scripts/test-c396-pool-reservation-hardening.py (10/10).
Limite: testes estáticos não substituem cargo test, build ISO ou boot físico.
Nenhuma tabela Root/Context foi publicada; nenhum registrador PCI/VT-d foi escrito;
bus-master, DMA, CE, firmware e reset permanecem desligados.
