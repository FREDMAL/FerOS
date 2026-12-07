# Contrato IPC — C2

Mensagens inline usam `MessageHeader` com campos de largura fixa e payload
opaco em bytes. O limite inicial do payload inline é 4096 bytes.

- `message_id`: identificador definido pelo protocolo do serviço.
- `flags`: flags específicas do protocolo; bits desconhecidos devem ser
  ignorados ou rejeitados conforme a versão do protocolo.
- `payload_len`: quantidade de bytes após o cabeçalho.
- `sequence`: sequência definida pelo endpoint/protocolo.

O cabeçalho não transporta ponteiros. Compartilhamento de memória e transferência
de capabilities serão definidos em contratos adicionais, não inferidos deste
cabeçalho.
