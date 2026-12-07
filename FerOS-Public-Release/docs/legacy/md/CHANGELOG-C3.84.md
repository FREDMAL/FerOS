# C3.84 — classificação Runtime Services EFI

- Corrigida a interpretação: EFI Memory Type 5 = `EfiRuntimeServicesCode`; `EfiBootServicesData` = tipo 4.
- Parser passa a capturar `EFI_MEMORY_DESCRIPTOR.Attributes` no offset 32.
- Snapshot e syscall 48 ampliados para 64 bytes, mantendo `CAP_BOOTMAP`.
- Relatório do Fer mostra nome do tipo, atributos, `EFI_MEMORY_RUNTIME` e cobertura exata do alvo.
- Regiões Runtime Services permanecem protegidas; nenhuma recuperação de memória ou ativação DMA foi feita.
