# C3.84.2 — correção de compilação EFI

- Corrigido o segundo ponto da inconsistência: `EfiMmapAudit` agora declara `first_intersection_attributes: u64`, campo já preenchido pelo parser EFI e consumido pelo snapshot/syscall.
- Mantida a estrutura de 64 bytes da syscall 48 e a captura somente-leitura dos atributos EFI.
- Nenhuma região de memória foi liberada/reclassificada; DMA, bus-master, CE, reset e envio de firmware continuam desativados.

## Validação

- Inspeção estática confirma que `EfiMmapAudit` declara o campo e o parser o preenche.
- Inspeção estática confirma que `EfiAudit` também declara o campo e o snapshot/syscall o consomem.
- A compilação Rust/ISO não foi executada neste ambiente; precisa ser confirmada no host do projeto com `make iso`.
