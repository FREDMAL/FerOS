# C3.54 — bateria integrada segura QCA6174

## Objetivo
Permitir que o usuário execute, com um único toque, todos os testes seguros acumulados para o QCA6174 e envie um único relatório consolidado.

## Uso
1. Compile e inicialize o Fer.
2. Abra **Configurações → Rede**.
3. Toque em **Wi-Fi · diagnóstico completo seguro (C3.54)**.
4. Envie `/downloads/wifi-qca6174-suite-c354.txt`.

## O que executa
C3.44 observação ROM/CE; C3.45 auditoria PCIe/BMI; C3.46 perfil CE; C3.47 planejamento DMA; C3.48 alocação/teste CPU da arena; C3.49 preparação CPU-only dos descritores; C3.50/C3.51 cache e sincronização CPU-only; C3.52 gate BMI; C3.53 enumeração DMAR/IOMMU. Os relatórios individuais também são preservados.

## Limites de segurança
Não executa cold/warm reset, não escreve PCI/MMIO, não habilita bus-master, não publica filas CE, não inicia DMA no QCA6174 e não transmite BMI/firmware. A execução integrada não transforma automaticamente os pré-requisitos bloqueados em pré-requisitos aprovados.

## Critério para avançar
O relatório deve confirmar `FW_IND_INITIALIZED` e um mecanismo de isolamento DMA efetivamente configurado e validado para o BDF do QCA6174. A mera presença de DMAR não basta. Só então deve ser preparada uma etapa separada de inicialização IOMMU/CE e primeira transação BMI, com rollback e timeouts.

## Validação
Testes estáticos e integridade do pacote são executados nesta entrega. Compilação Rust, ISO e teste físico dependem do ambiente Fedora do projeto.
