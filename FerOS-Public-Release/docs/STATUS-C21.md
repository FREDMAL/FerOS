# FerOS C21 — isolamento e auto-recuperação (primeira etapa)

Base: C20. Pedido: analisar se o kernel segue a lógica do seL4 (drivers e sistemas de arquivos isolados em espaço
de usuário; driver que trava é morto e recriado sem ninguém perceber) e a multitarefa do BeOS (nunca travar), porque
nos testes várias etapas passavam de 200–300 ms e travavam a interface; e deixar a interface numa área que nada
derruba, com drivers e apps em processos separados.

A análise completa está em **`docs/ISOLAMENTO.md`** (o que roda onde, comparação com seL4 e BeOS, de onde vinham as
pausas, o que falta). Resumo: o FerOS é um híbrido — mais isolado que o BeOS, bem menos que o seL4. Até a C20 quase
nada se recuperava sozinho e a interface carregava drivers dentro dela.

## O que mudou

| | Antes (C20) | Agora (C21) |
|---|---|---|
| Driver de disco (`disk-svc`) cai | disco indisponível até reiniciar a máquina | o kernel o recria e repete o pedido (3 ms no teste); teto de 3 por minuto, 20 desde o boot |
| Bateria, botões, diagnóstico ACPI | motor AML dentro da interface (pausas de 200–240 ms + 466 ms do diagnóstico) | processo próprio `acpi-svc`; a interface só recebe mensagens |
| `acpi-svc` / `net-svc` / `media-svc` caem | rede desligada para sempre; mídia nunca mais; (bateria era a própria interface) | supervisor recria em ~130 ms (100 ms → 1 s → 3 s; esfria 2 min depois de 3 quedas num minuto; desiste em 12) |
| Saber se um filho caiu | só tentando mandar mensagem | `SYS_PROC_STATUS` (syscall 89) |
| Instalador | gravava 256 KiB por volta do laço da interface: 367 travadas de até 3,1 s por instalação | gravação e varredura dos discos numa thread de trabalho de prioridade baixa; a interface só lê o progresso: **0 travadas** durante a instalação no `make test-install` |

Arquivos novos: `system/services/acpi-svc/` (o serviço; `bateria.rs`, `botoes.rs` e `acpi.rs` vieram da interface),
`sdk/fer-core/src/supervisor.rs` (regra de recriação), `system/runtime/fer-rt/src/acpi_protocol.rs` (protocolo),
`apps/shell/src/servicos.rs` (cliente e vigia), `tools/qemu/test-selfheal.py` (`make test-selfheal`).

## Teste de auto-recuperação (`make test-selfheal`)

Gera uma ISO com `fer.test.disk_crash=400 fer.test.crash=acpi,net` e confere:

- o 400º pedido ao disco derruba o driver de propósito; o kernel o recria e **todos os 78 autotestes do kernel passam
  depois da queda**;
- o `acpi-svc` cai de propósito e volta em ~130 ms; o `net-svc` é derrubado e volta em ~135 ms e **pega IP de novo**;
- a interface responde a **todos** os pulsos (Scroll Lock) durante as quedas, **nenhuma travada** do laço depois do
  primeiro quadro, a interface nunca cai, sem PANIC.

Achado sobre o kernel (registrado em `docs/ISOLAMENTO.md`, próxima etapa 0): o disco ainda vai setor por setor e o VFS
está sob a trava global do kernel, então uma thread que grava muito faz as chamadas de sistema das outras esperarem.
A thread do Instalador em prioridade baixa resolve para a interface; o conserto de verdade é o pedido de disco
assíncrono, com o kernel soltando a trava.

Um defeito real apareceu na primeira rodada e foi corrigido: quando o driver de disco caía no meio de um pedido, o
kernel não liberava a máquina de estados do canal ATA e o driver recriado recebia "ocupado" para sempre.

## O que ainda NÃO está isolado (próximas etapas, em `docs/ISOLAMENTO.md`)

Dentro da interface ainda ficam **USB (xHCI + pendrive + FAT)**, **som (HD Audio + MP3)**, **toque (I2C)** e **GPU**.
Um travamento neles ainda para a tela (o kernel recria a interface se ela cair, até 3 vezes). O sistema de arquivos
continua no kernel e não há IOMMU (um driver com DMA alcança a RAM toda). Nada disto foi testado no Surface Go real:
no QEMU não há bateria, botões físicos, USB de verdade nem Wi-Fi do Surface.

## Testes

| Teste | Resultado |
|---|---|
| `make iso` | ok, 0 avisos |
| `make test` | 1565 testes, 0 falhas, 0 avisos (novos: regra do supervisor, teto de recriação do disco, protocolo da bateria) |
| contratos | ok (5 contratos apontados para os arquivos que foram para o `acpi-svc`) |
| `make validate` | 18/18 |
| `make test-qemu` | todos os boots ok |
| `make test-selfheal` | disco recriado em 4 ms (78/78 autotestes depois), `acpi-svc` em 154 ms, `net-svc` em 128 ms com DHCP de novo; 41/41 pulsos; 0 travadas |
| `make test-install` | tudo ok; **0 travadas da interface durante a instalação** (antes 367, até 3,1 s) |
| `make test-gui`, `make test-freeze` | ok (a interface respondeu a todos os pulsos) |

Saídas completas em `evidencias/C21/regressoes.txt`. Nada disto rodou no Surface Go real.
