# ADR C8 — Frames de contexto por arquitetura

## Decisão

O frame de contexto não integra o ABI compartilhado do FerOS. Cada arquitetura
mantém sua própria representação, enquanto o kernel comum depende apenas do
trait `Context` e do contrato `ContextSwitch`.

## Motivos

- Os conjuntos de registradores e regras de retorno são diferentes.
- O salvamento de SIMD/FPU pode depender de configuração e política de uso.
- A troca de endereço virtual e o nível de privilégio são específicos da CPU.
- Um contrato comum evita expor detalhes de registradores ao scheduler.

## Regra de segurança

O backend placeholder falha explicitamente. Não deve ser substituído por um
retorno de sucesso até que assembly, pilhas, interrupções e estado de CPU estejam
integrados e testados.
