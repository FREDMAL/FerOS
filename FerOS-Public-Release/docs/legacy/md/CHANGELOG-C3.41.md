## Etapa C3.41 — staging CPU-only dos anéis CE0/CE1 do QCA6174
- O botão de preflight prepara em RAM os 16 descritores TX do CE0 e 32 descritores RX do CE1.
- Cada endereço de buffer é validado contra a arena e o limite de 32 bits; os descritores são lidos de volta e conferidos.
- Fence de memória após a montagem.
- Nenhuma escrita MMIO, configuração de CE, reset, firmware ou bus-master foi habilitada.
- 46 contratos estáticos aprovados; compilação Rust/ISO/QEMU não executados neste ambiente.
