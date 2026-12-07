# ADR C9 — Interrupts & Timer Architecture

## Decisão

O kernel comum mantém os contratos e tabelas limitadas. Cada arquitetura
implementa entrada/saída de exceção, controlador e fonte de tempo concretos.

## Princípios

1. Handler genérico recebe contexto explícito; não presume layout de registradores.
2. O timer expõe tempo monotônico em nanossegundos e deadlines.
3. O driver deve reconhecer/acknowledge a interrupção e emitir EOI quando
   exigido pelo controlador.
4. O IRQ sinaliza necessidade de reescalonamento; a troca só ocorre no ponto
   seguro definido pelo backend.
5. Frames de interrupção são específicos de arquitetura e não são ABI portátil.

## Estratégia

Validar primeiro uma plataforma de referência em emulador antes de afirmar
suporte funcional multiarch.
