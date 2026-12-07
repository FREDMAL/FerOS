# C3.63 — preparação preliminar Root/Context e second-level VT-d

## O que faz
- Lê CAP, GCMD, GSTS e RTADDR pela syscall RO C3.62.
- Exige suporte SAGAW para 48 bits, unidade inativa (TES=0), GCMD.TE=0 e RTADDR=0.
- Aloca sete páginas contíguas: Root Table, Context Table, PML4, PDPT, PD, PT e uma página de prova.
- Preenche um único caminho de contexto para PCI 0000:01:00.0, DID=1, AW=48.
- Mapeia somente IOVA 0x1000 para a página de prova com permissões read/write.
- Faz readback CPU de todas as entradas e do canário.

## O que NÃO faz
- Não escreve RTADDR, GCMD, CCMD ou qualquer registrador VT-d.
- Não liga bus-master, CE, firmware ou DMA no QCA6174.
- Não publica as tabelas ao hardware.
- Não mapeia buffers CE/BMI.

## Bloqueios antes da ativação
A correlação completa dos Device Scopes e de qualquer RMRR aplicável ao QCA6174 ainda precisa ser validada. O mapeamento é uma página de prova isolada, não a política final dos buffers do driver. Também é necessário validar invalidation, fault handling, teardown e política de recuperação.

## Relatório
`/downloads/wifi-qca6174-iommu-tables-c363.txt`

Compilação Rust/ISO e teste físico devem ser executados no host Fedora do projeto; testes estáticos não comprovam funcionamento bare-metal.
