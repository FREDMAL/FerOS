# FerOS C13.10 — Dedicated APIC Spurious Interrupt Handler

## Objetivo

Instalar um tratamento dedicado para o vetor espúrio xAPIC `0xFF` antes de qualquer habilitação de entrega de interrupções pelo SVR.

## Implementação

- A IDT recebe um stub dedicado para o vetor 255; os demais vetores não tratados continuam usando o caminho fail-safe.
- O stub `isr_spurious` empilha o vetor `0xFF` e utiliza o epílogo comum com `IRETQ`.
- O dispatcher reconhece somente o vetor 255 como espúrio, incrementa um contador atômico e retorna.
- O handler não escreve EOI, não faz logging, não aloca memória e não adquire locks.
- Vetores não tratados usam um marcador interno distinto e continuam levando o kernel ao halt seguro.
- O banner e os scripts foram atualizados para C13.10.

## Segurança e limites

- O SVR permanece com Software Enable = 0; o handler é instalado, mas não é exercitado por entrega real do APIC nesta etapa.
- Não executa `STI`, não habilita interrupções externas, não programa timer e não envia IPI/INIT/SIPI.
- O handler espúrio não envia EOI, conforme a semântica arquitetural do vetor espúrio APIC.
- O contador usa operação atômica `Relaxed`; não é usado como sincronização de dados.
- A rotina comum de exceções continua fatal para exceções e vetores inesperados.

## Verificação

Compilar, gerar ISO e iniciar no Fedora/QEMU. Confirmar a instalação da IDT, o vínculo dedicado do vetor `0xFF`, a continuidade da inicialização C13.9 e que o APIC permanece quiescente.
