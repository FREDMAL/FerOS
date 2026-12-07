# FerOS C13.3 — Kernel Synchronization Foundation

## Objetivo
Adicionar uma primitiva mínima de sincronização para proteger dados compartilhados
antes de introduzir timer, APIC e interrupções externas.

## Implementado
- `kernel/src/sync/spinlock.rs`: spinlock `no_std` baseado em `AtomicBool`.
- Aquisição com `Ordering::Acquire` e liberação com `Ordering::Release`.
- `SpinLockGuard` RAII libera o lock automaticamente em `Drop`.
- `try_lock()` retorna `Some(guard)` se adquirir o lock ou `None` sem bloquear.
- `get_mut()` e `into_inner()` para acesso quando há exclusividade estática.
- Testes unitários para mutação protegida, liberação do guard, `try_lock`,
  `get_mut` e `into_inner`.
- Teste de boot exercita aquisição, liberação RAII e leitura do valor protegido.

## Limites importantes
- Esta etapa fornece a primitiva, mas ainda não migra PMM/Buddy para estado global
  protegido por ela. Hoje as APIs dos alocadores exigem `&mut`, que já impede
  aliasing seguro no modelo Rust usado pelo boot.
- O spinlock não desabilita interrupções locais. Não o adquira em uma ISR que
  possa interromper código que já detenha o mesmo lock: isso causaria deadlock.
- Antes de usar locks compartilhados entre código normal e handlers de IRQ,
  será necessário implementar um guard IRQ-save que preserve/restaure RFLAGS
  (ou equivalente arquitetural), além de definir a política de locking.
- Não há garantia de justiça, detecção de recursão, nem teste SMP nesta etapa.
- Timer, APIC, PIC e interrupções externas permanecem desabilitados.

## Como testar no Fedora
```bash
./make-iso.sh
./make-run.sh
```

Procure:
```text
[OK] SpinLock Acquire/Release + RAII guard
[OK] PMM ownership invariants
[OK] PMM/Buddy invariants validadas
```

A confirmação de compilação e boot deve ser feita no ambiente Fedora/QEMU do projeto.


A C13.4 corrige o import quebrado encontrado no Fedora e adiciona `IrqSpinLock` com integração de teste PMM/Buddy.
