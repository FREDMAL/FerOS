# Plano de teste — C13.5

1. Execute `./make-iso.sh` e confirme compilação sem erros.
2. Execute `./make-run.sh` e confirme o banner C13.5.
3. Confirme as linhas `[OK] SMP registry initialized (BSP only)` e
   `[OK] CPU registry invariants`.
4. Confirme `CPUs online: 1 / 64` e que o APIC ID aparece como desconhecido.
5. Confirme que a mensagem final informa que APIC/SIPI/APs continuam pendentes.

Este teste valida apenas o registro de software no BSP; não comprova SMP real.
