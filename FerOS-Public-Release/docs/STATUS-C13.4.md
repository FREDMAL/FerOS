# FerOS C13.4 — IRQ-Safe Locking e integração PMM/Buddy

## Correção da C13.3
- Corrigido o import que continha `\n` literal na linha 13 de
  `boot/x86_64/src/main.rs`. Os imports agora são linhas Rust válidas.

## Implementado
- `kernel/src/arch/x86_64/irq_lock.rs`: `IrqSpinLock<T>` específico para x86_64.
- Salva RFLAGS e executa `cli` antes de adquirir o spinlock.
- Usa `Acquire/Release` por meio do `SpinLock` interno para serializar CPUs.
- O guard libera o lock antes de restaurar IF, e só executa `sti` se IF estava
  habilitado na entrada.
- `try_lock()` restaura IF no caminho em que não consegue adquirir o lock.
- O smoke test PMM/Buddy executa com o PMM e a metadata de ordem do Buddy sob
  o mesmo guard IRQ-safe.
- Banner e scripts identificam C13.4.

## Regras e limites
- Requer ring 0; não chamar em programas de usuário.
- Não é reentrante. Nunca adquirir o mesmo lock recursivamente.
- `cli` mascara interrupções maskable locais, não NMI nem exceções síncronas.
- A trava atômica é necessária para exclusão entre CPUs; `cli` sozinho não basta.
- A integração protege o caminho de teste de boot; ainda não há API global de
  alocador usada por todos os subsistemas.
- O boot ainda mantém interrupções desabilitadas. Portanto, o caminho de
  restauração com IF=1 ainda precisa de teste específico quando houver uma
  rotina de execução controlada com interrupções habilitadas.
- Timer, APIC, PIC, IRQ externa e teste SMP real continuam pendentes.

## Teste no Fedora
```bash
./make-iso.sh
./make-run.sh
```
Saídas esperadas:
```text
FerOS C13.4 - x86_64 kernel entry
[OK] PMM + Buddy sob IRQ-safe lock
[OK] PMM/Buddy invariants validadas
```
