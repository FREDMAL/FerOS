# Fer C3.62 — leitura somente leitura dos registradores VT-d

## Objetivo
Avançar a partir do preflight C3.61, permitindo que o kernel leia os registradores da DRHD `include_all` do segmento 0 sem expor MMIO físico arbitrário ao Ring 3.

## Implementação
- Nova syscall `SYS_VTD_READ` (43), protegida por `CAP_PCI`.
- O kernel exige uma única tabela ACPI DMAR, tamanho limitado a 4 KiB nesta etapa, checksum válido e exatamente uma DRHD `include_all` do segmento 0.
- Exige base não nula, alinhada a 4 KiB e dentro da janela física atualmente suportada pelo mapeador de MMIO do kernel (1–4 GiB).
- Mapeia a janela de 2 MiB no espaço supervisor do kernel como NX, PCD/PWT e somente leitura; não mapeia no Ring 3.
- Whitelist de seletores: VER, CAP, ECAP, GCMD, GSTS, RTADDR, CCMD e FSTS.
- Novo cartão em Configurações → Rede; relatório `/downloads/wifi-qca6174-iommu-registers-c362.txt`.

## Limites e segurança
Nenhuma escrita PCI/MMIO; nenhum GCMD/TE; nenhuma alteração em RTADDR/CCMD/FSTS; não ativa IOMMU, bus-master, Copy Engine, firmware ou DMA. Se a tabela for ambígua, malformada, grande demais, se o mapeamento conflitar ou a plataforma estiver fora da janela suportada, a syscall falha fechada.

## Validação
Testes de contrato estáticos adicionados. Compilação Rust/ISO e execução física dependem do toolchain/host Fedora do projeto e não são declaradas como executadas nesta sessão.
