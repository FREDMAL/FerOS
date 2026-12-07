# C3.120 — Fast Boot (sequência de inicialização enxuta)

Regra desta etapa: **nada que o usuário ainda não abriu pode atrasar o primeiro quadro**, e **nenhuma espera fixa ou sonda
sem teto curto fica no caminho do boot**. O que é só diagnóstico ou serviço de fundo sobe depois que a interface aparece.

## Kernel

| Antes | Agora |
|---|---|
| Animação de boot desenhava quadros de "enchimento" (`progress(pct, 6..8)`), 2 quadros por autoteste e 30 + 24 quadros de espera/apagar no fim | `progress(pct)` desenha **no máximo 1 quadro**, só se a barra subiu; espera + apagar = 4 + 6 quadros; a barra alcança o alvo em poucos quadros |
| ≈135 quadros no boot rápido / ≈259 com autotestes | **≈24 / ≈61 quadros** (simulação com o próprio `Fx`) |
| Framebuffer alto mapeado no kernel **sem cache (UC)**, enquanto o Ring 3 usa WC no mesmo endereço físico | **Write-combining pela PAT** (bit 12 da página de 2 MiB) quando a CPU tem PAT; `SFENCE` depois de pintar. Sem PAT, continua UC. Também elimina o alias UC/WC |
| Sem controlador 8042 (Surface Go), a porta 0x64 lê 0xFF e `wait_write` girava 100 mil leituras (~100–200 ms) | `controller_absent(0xFF)` → retorna na hora; `poll` também para de injetar bytes 0xFF como se fossem do mouse |

## GUI (Fer) — caminho até o primeiro quadro

| Antes (toda partida) | Agora |
|---|---|
| `gpu::probe` **dormia 250 ms** para medir a taxa de quadros | Espera **um** quadro com teto de **40 ms** (≤ ~17 ms a 60 Hz) só para saber se o contador anda. A medição de 250 ms só roda com `medir_taxa=1` em `/downloads/video.cfg`; o relatório mostra a taxa nominal calculada pelo enlace eDP |
| `fb_write_bench`: 32 MiB escritos na memória de vídeo antes do primeiro quadro | Só na primeira partida (sem `/downloads/video-escrita.txt`) ou com `medir_escrita=1` em `video.cfg` |
| Papel de parede desenhado duas vezes (padrão, depois o salvo) | `Shell::with_wallpaper` desenha só o salvo |
| ACPI, Wi-Fi (ath/Marvell + etapas opt-in), audio HDA: sondas de diagnóstico antes do primeiro quadro | **Depois do primeiro quadro**, etapa 0 do "boot tardio" |
| Relatórios EFI/mapa de memória (texto + 2 arquivos) | **Depois do primeiro quadro**, etapa 1 (`boot_reports()`) |
| `net-svc` lançado (processo + imagem) antes do primeiro quadro | **Depois do primeiro quadro**, etapa 2; pedidos do navegador esperam na fila |

O boot tardio roda **uma etapa por volta do laço** (a interface responde entre elas). Se nenhum quadro for desenhado
(tela apagada), as etapas sobem mesmo assim depois de 2 s. A ordem relativa Wi-Fi → `net-svc` foi mantida.

Já eram sob demanda e continuam assim: decodificadores de vídeo (`VideoPlay` só cria decoder ao abrir um vídeo), motor de
JavaScript e navegador (`BrowserState` só guarda estado), USB (`usb_started`) e áudio por HDA (`som`).

## Como medir no Surface Go

Pela serial, compare com a C3.119.2:

- `[BOOTFX] animacao terminou: 100% em N quadros`
- `[fer] primeiro quadro em X ms (desde o inicio Y ms)` ← número principal
- `[fer] boot tardio: etapa K (...) em X ms; Y ms desde o inicio`
- `[video] escrita no framebuffer: ja medida ...; pulada no boot` (a partir da 2ª partida)

## SMP (INIT-SIPI-SIPI)

O kernel **ainda não sobe os outros núcleos**: é single-core (PIC + PIT, estado global "single-core"), então não há
sequência INIT-SIPI-SIPI para enxugar nesta etapa. Contrato para quando o SMP entrar:

1. Mandar INIT-SIPI-SIPI para **todos** os APs logo de saída e esperar todos contra **um único prazo** (não um timeout por AP em série).
2. Esperas curtas: o 10 ms depois do INIT é dispensável em CPUs modernas (o Linux, por exemplo, zera essa espera nelas); ~200 µs entre os SIPIs.
3. Prazo total curto (ex.: 50–100 ms) para o AP marcar "cheguei". **AP que falha ou atrasa é marcado offline e o boot segue** com quem respondeu.
4. Um AP que chega depois do prazo precisa ver uma flag de "cancelado" no trampolim e parar em `hlt`, sem tocar estado do kernel.
5. Precisa de base de tempo calibrada (TSC ou PIT) antes do envio — o kernel hoje não tem relógio com interrupções durante o boot.

## Não alterado (decisão sua)

- O GRUB continua com `timeout=1` e a entrada **padrão continua sendo a de autotestes** (`test-qemu.sh` e
  `test-disk-policies.sh` dependem dela). A entrada "boot rápido, sem autotestes" (`fer.selftest=0`) é a que pula
  autotestes + H1. Tornar essa a padrão é o maior ganho que sobra no kernel, mas exige ajustar os scripts de teste.

## Validação feita neste ambiente

- `cargo check -p fer-gui` (host): compila, mesmas 45 advertências da C3.119.2, nenhuma nova.
- `fer-core`: 261 testes passam, incluindo o novo `c3120_with_wallpaper_...`. **Já falhavam antes desta etapa** (iguais na
  C3.119.2 sem alterações): `music::background_music_survives_minimize...`, `win::window_management_api_...` e o snapshot
  `02_lock_dragging` — provavelmente ligados ao seletor de aplicativos da C3.119.2.
- `gpucore` (16) e `touchcore` (20): passam.
- `cargo test -p fer-kernel` (host) já não compilava antes desta etapa (`crate::arch` ausente nos testes; `Ipc::send` privado), por isso os testes do kernel tocados foram rodados isolados:
  `bootfx.rs` e `input.rs` testados isolados (10 e 7 testes, incluindo os novos `c3120_*`).
- Todos os 30 scripts `test-c3*` + H1 passam; novo `scripts/test-c3120-fast-boot.py` (14 contratos, ligado em `make test-c3-contracts`).
- **Não validado aqui**: build bare-metal do kernel e da imagem Ring 3 (sem `rust-src`/alvo `x86_64-unknown-none` neste
  ambiente) e boot real. Rodar `make c3-build` e `make test-qemu` no Fedora e medir no Surface Go.
