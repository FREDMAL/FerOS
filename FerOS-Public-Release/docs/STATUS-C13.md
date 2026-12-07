# FerOS C13 — Buddy Allocator & Physical Memory Zones

## O que entrou

- `BuddyAllocator::new_with_ranges`: inicializa um pool a partir de intervalos físicos utilizáveis.
- Frames fora dos intervalos utilizáveis permanecem reservados.
- Intervalos de reserva têm precedência sobre intervalos utilizáveis.
- Blocos livres são divididos em ordens alinhadas ao endereço físico.
- Coalescência usa o endereço físico do frame para localizar o buddy.
- `zones.rs`: separa memória rastreável em DMA16 (abaixo de 16 MiB) e DMA32
  (16 MiB até 1 GiB, limite do mapa identidade atual).
- O boot imprime o resumo das zonas e executa um teste de alocação/liberação
  do buddy em uma janela limitada de 2048 frames, excluindo reservas.

## Limites conhecidos

- A zona chamada DMA32 é limitada intencionalmente a 1 GiB nesta etapa,
  porque o bootstrap atual só mapeia identidade os primeiros 1 GiB.
- Memória acima de 1 GiB é contabilizada como ignorada pelo mapa de bootstrap,
  não é entregue ao buddy.
- O teste de boot do buddy usa uma janela pequena e fixa; ainda não existe
  um gerenciador global com múltiplos pools por região física.
- O PMM bitmap continua sendo o inventário/bootstrap e o buddy é integrado
  como caminho experimental de blocos contíguos.
- Ainda não há heap de metadados; as estruturas são fornecidas estaticamente.
- Não há suporte a NUMA, HIGHMEM, DMA de dispositivos real, SMP locks ou
  alocação concorrente nesta etapa.

## Execução

Na pasta raiz:

```bash
chmod +x make-iso.sh make-run.sh
./make-iso.sh
./make-run.sh
```

Também é possível executar sem alterar permissões:

```bash
sh make-iso.sh
sh make-run.sh
```

Não use `sudo` para compilar a ISO. Instale as dependências do toolchain
com o gerenciador de pacotes apropriado e instale o target Rust necessário.


## Compatibilidade Fedora

O script `make-iso.sh` reconhece automaticamente as duas convenções:
- `grub-file` ou `grub2-file`
- `grub-mkrescue` ou `grub2-mkrescue`

Isso permite usar os nomes fornecidos pelo Fedora sem criar links simbólicos
ou renomear binários do sistema.


C13.1: a propriedade dos frames foi unificada no PMM. Consulte `STATUS-C13.1.md`.
