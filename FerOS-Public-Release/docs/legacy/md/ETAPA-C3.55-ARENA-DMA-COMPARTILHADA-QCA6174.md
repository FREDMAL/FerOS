# C3.55 — correção da quota DMA e arena compartilhada QCA6174

## Diagnóstico da falha C3.51
A C3.48–C3.51 solicitavam, cada uma, uma arena contígua de aproximadamente 1092 páginas. O kernel contabiliza as páginas DMA por processo e limita o total a 4096. Na bateria integrada, três alocações consumiam 3276 páginas; a quarta solicitação ultrapassava 4096 e retornava `EINVAL`. O problema não era a primitiva CLFLUSH nem a sincronização: era alocação duplicada sem liberação entre etapas.

## Correção
- Criada `qca6174_dma_arena(pages)` em `userland/fer-gui/src/ath.rs`.
- A primeira etapa aloca a arena e guarda `(VA, PA, páginas)` durante a vida do processo Fer.
- C3.48, C3.49, C3.50 e C3.51 reutilizam a mesma arena, verificando que o tamanho solicitado permanece igual.
- O relatório individual registra `arena compartilhada reutilizada=sim/não`.
- A bateria C3.54 continua usando as funções existentes e, portanto, se beneficia da mesma arena compartilhada.

## Segurança preservada
Nenhum reset, escrita PCI/MMIO, habilitação de bus-master, publicação de filas CE, DMA no dispositivo, ativação IOMMU ou transmissão BMI foi acrescentado. A arena permanece mapeada até o encerramento do processo, conforme o modelo atual do kernel.

## Teste no Surface Go
1. Compilar a C3.55 e iniciar o Fer.
2. Abrir Configurações → Rede.
3. Executar **Wi-Fi · diagnóstico completo seguro (C3.54)**.
4. Confirmar no arquivo `/downloads/wifi-qca6174-dma-sync-c351.txt` a linha `arena compartilhada reutilizada=sim` e o resultado final da C3.51.
5. Enviar também `/downloads/wifi-qca6174-suite-c354.txt`.

## Validação desta entrega
Os testes de contratos verificam que as quatro etapas usam o helper e não fazem alocações duplicadas. A compilação Rust, geração de ISO e teste físico devem ser executados no Fedora do projeto se `cargo`/`rustc` não estiverem disponíveis neste ambiente.
