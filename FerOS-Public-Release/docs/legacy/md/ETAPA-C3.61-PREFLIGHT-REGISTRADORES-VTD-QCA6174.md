# C3.61 — preflight seguro dos registradores VT-d / QCA6174

## Implementado
- Novo cartão em **Configurações → Rede**: `Wi-Fi · preflight dos registradores VT-d (C3.61)`.
- Releitura da tabela ACPI DMAR e identificação da primeira DRHD `include_all` do segmento 0.
- Validação de base não nula, alinhamento de 4 KiB e overflow da janela de 4 KiB.
- Registro do mapa de offsets VT-d a inspecionar: VER, CAP, ECAP, GCMD, GSTS, RTADDR, CCMD, FSTS e Fault Event.

## Limitação deliberada
A C3.61 **não lê MMIO**. O kernel atual só disponibiliza mapeamento de BAR PCI via `sys::mmio_map`; isso não é um mecanismo válido para mapear uma base DRHD obtida de ACPI. Criar um alias ou converter o endereço em ponteiro no Ring 3 seria inseguro.

Próxima etapa de engenharia: implementar no kernel uma API de mapeamento/leitura MMIO estritamente RO, autorizada apenas para bases DRHD validadas, com janela limitada, alinhamento, whitelist de offsets e ausência de qualquer caminho de escrita. Só então ler CAP/ECAP/GCMD/GSTS/RTADDR/FSTS.

## Segurança
Nenhuma escrita PCI/MMIO, reset, ativação IOMMU, bus-master, publicação CE, firmware ou DMA.
