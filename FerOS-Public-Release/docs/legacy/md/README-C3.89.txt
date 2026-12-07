Fer v0.24.2 — C3.89
Planejamento global de capacidade Root/Context VT-d para QCA6174.

Build: make iso (no ambiente Rust nightly configurado para o projeto).
Executar em Configurações > Rede > Wi-Fi · plano global Root/Context (C3.89).
Relatório: /downloads/wifi-qca6174-root-context-plan-c389.txt

DRY-RUN estritamente somente leitura. Enumera PCI, lê COMMAND e registradores VT-d,
calcula capacidade teórica da Root Table e das Context Tables por barramento.
Não aloca memória, não cria entradas de tradução, não publica RTADDR, não escreve
GCMD/CCMD/PCI/MMIO, não altera bus-master, não inicia CE e não envia firmware.
A etapa não autoriza ativação DMA; todos os agentes e mapeamentos second-level
precisam ser validados antes de qualquer mudança de estado.
