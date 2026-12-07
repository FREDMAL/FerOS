# FerOS C13.2 — Physical Frame Ownership Hardening

## Objetivo
Endurecer as transições de propriedade dos frames físicos antes de habilitar timer,
APIC ou interrupções externas. Esta etapa não ativa interrupções nem introduz
concorrência: o caminho de boot continua single-core e com interrupções desabilitadas.

## Alterações
- `reserve()` agora valida todo o intervalo antes de modificar bitmaps.
- Uma reserva não pode tomar frames que estejam alocados pelo PMM ou pelo Buddy.
- Reservas sobrepostas a outras reservas continuam válidas e idempotentes.
- O contador de frames livres não usa mais saturação nas rotinas de liberação;
  inconsistências são reportadas como `CounterInvariant`.
- `validate_invariants()` recalcula o estado a partir dos bitmaps e verifica:
  - reservado implica usado;
  - Buddy-owned implica usado e não reservado;
  - contador de frames livres corresponde ao mapa real.
- Testes unitários cobrem tentativa de revogar propriedade PMM/Buddy e validação
  do mapa antes/depois de alocar e liberar.
- O boot executa validação de invariantes depois da inicialização e após o teste
  integrado PMM/Buddy, quando os pontos de inserção existentes são encontrados.

## Limites explícitos
- Ainda não há lock para SMP nem proteção contra chamadas concorrentes.
- A segurança aqui é de integridade/transição de propriedade em execução single-core.
- O Buddy continua sendo um adaptador de blocos alinhados sobre o PMM, não uma
  implementação de free-lists com split/coalesce.
- O rastreamento físico permanece limitado a 1 GiB pelo identity map inicial.
- Não foi habilitado timer, APIC, PIC nem IRQ externa.

## Como testar no Fedora
Na pasta raiz do projeto:
```bash
./make-iso.sh
./make-run.sh
```

Procure os diagnósticos de invariantes PMM/Buddy. A confirmação definitiva exige
compilação Rust, criação da ISO e boot real no QEMU no ambiente do usuário.
