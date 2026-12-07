# FerOS C13.1 — Unified Physical Frame Ownership

## Objetivo

Eliminar a duplicidade de propriedade entre o alocador PMM por bitmap e a API
Buddy. Antes, cada um mantinha uma visão independente dos frames livres e podia
entregar o mesmo endereço físico.

## Arquitetura nova

- O `BitmapPmm` é a única fonte de verdade para disponibilidade e propriedade.
- Foi adicionado o bitmap `buddy_owned`, paralelo aos bitmaps `used` e `reserved`.
- A alocação normal (`BitmapPmm::allocate`) marca frames como usados e não
  pertencentes ao Buddy.
- A API Buddy delega a reserva e a liberação de blocos contíguos alinhados ao PMM.
- A API Buddy mantém apenas o metadado de ordem no frame-cabeça; não mantém uma
  lista ou mapa independente de frames livres.
- `BitmapPmm::free` recusa liberar um frame marcado como pertencente ao Buddy.
- `BuddyAllocator::free` libera o bloco completo pela API interna do PMM,
  validando todos os frames antes de alterar os bitmaps.

## Teste no boot

O kernel agora:
1. Aloca um frame pelo PMM e o mantém ocupado.
2. Aloca um frame pela API Buddy.
3. Confirma que os endereços são diferentes.
4. Tenta liberar o frame Buddy pelo PMM e exige `BuddyOwnedFrame`.
5. Libera o frame pelo Buddy.
6. Libera o frame original pelo PMM.

A saída esperada inclui:

```text
[OK] PMM bloqueou liberacao de frame pertencente ao Buddy
[OK] PMM + Buddy ownership unificado
```

## Limites

- O Buddy desta etapa é uma API de alocação por ordem que usa o PMM como
  autoridade. Não mantém ainda listas livres por ordem nem coalescência em
  listas próprias. Isso evita duas fontes de verdade e deixa a otimização
  de desempenho para uma etapa posterior.
- O mapa físico continua limitado a 1 GiB pelo identity map de bootstrap.
- Ainda não há SMP locks; a inicialização ocorre com interrupções desabilitadas
  em um único núcleo.
- A confirmação final exige recompilar e executar a ISO no QEMU.

## Correções adicionais

- Corrigida a impressão dos separadores de linha dos relatórios DMA16/DMA32.
- Banner de inicialização e mensagem final atualizados para C13.1.


Próxima etapa: C13.2 — Physical Frame Ownership Hardening (reservas transacionais e validação de invariantes).
