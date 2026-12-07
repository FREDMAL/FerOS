# Fer — Árvore de processos, capabilities delegáveis e revogação (etapa 1; v0.5.0 acrescenta a etapa 2)

Até a v0.3.0 os processos eram lançados de forma fixa pelo kernel e as capabilities eram bits fixos. Agora um processo com
`CAP_SPAWN` pode **criar filhos** e **delegar um subconjunto** do que tem, e pode **revogar** o que delegou.

```text
tree_root  (FS|IPC|SPAWN, endpoint 1)
  └─ tree_mid  (FS|IPC|SPAWN, criado pela raiz; pode escrever ao pai)
        └─ tree_leaf  (FS|IPC, criada pelo meio; só escreve ao meio)

raiz revoga CAP_FS do meio  ──▶  o meio E a folha perdem FS (cascata)
raiz sai                    ──▶  meio e folha são encerrados (órfãos)
```

## Regras (todas em `kernel/src/tree.rs`, testadas no host)

| Regra | Efeito |
|---|---|
| Sem `CAP_SPAWN` não se cria filho nem se revoga | `EACCES` |
| Filho só recebe capabilities que o pai **tem** | `EPERM` se pedir mais |
| Filho só envia a destinos que o pai já alcançava (+ o próprio pai, bit 0) | `EPERM` |
| O kernel escolhe o endpoint do filho (exclusivo) | pai não ocupa os serviços 1 e 2 |
| Profundidade ≤ 4 e ≤ 8 processos por grupo | `EAGAIN` |
| Só ancestral estrito revoga; cascata nos descendentes | não-ancestral/inexistente → `ESRCH` igual |
| `CAP_FB` não é revogável | `EINVAL` |
| Pai morre ⇒ descendentes morrem | `Faulted(0xFC)` |
| Uma capability revogada não pode mais ser repassada | `EPERM` no `spawn` seguinte |

## Como foi testado

* Host: 8 testes em `tree.rs`, 1 em `syscall.rs` (despacho de `spawn`/`cap_revoke`/`caps`), 1 em `ipc.rs` (`claim` exclusivo).
* QEMU (Ring 3, `user.S`): `uprog_tree_root/mid/leaf` exercitam delegação, escalada negada, destino negado, revogação em
  cascata, órfãos; `uprog_tree_bomb` (profundidade) e `uprog_tree_flat` (largura). Nenhum frame ou endpoint vaza.
* Mutação: 9 mutantes no host e 3 no QEMU, todos detectados.

## O que isto NÃO é (ainda)

* O **catálogo** é fixo no kernel (1–3 testes, 16 = Fer). **Etapa 2 (v0.5.0)**: o kernel só lança o Root Manager, que faz
  `spawn(16, FS|IPC|FB|INPUT|POWER = 47, mask 1)`; o Fer é filho do RM e recebe `CAP_FB`/`CAP_INPUT` do pai.
  O RM ainda concentra tudo (FS|IPC|SPAWN|FB|INPUT|POWER) — não há ainda um driver separado que o limite.
* Capabilities são **bits por tipo**, não objetos com nome (como no seL4): não há "chave para o arquivo X".
* Revogar `CAP_FB` não é possível. `CAP_FB` só é aceita no `spawn` se o pai a tem (o RM a tem) e o programa é a GUI.
* Os drivers (ATA, teclado, mouse, vídeo) continuam **dentro do kernel** (etapas 3 e 4).
