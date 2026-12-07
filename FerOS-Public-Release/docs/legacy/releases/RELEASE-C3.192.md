# FerOS C3.192 — a animação de boot com tempo próprio

Base: C3.191 (inclui as correções do kernel para os apps separados).

## O que estava acontecendo
- No aparelho quem desenhava a animação era o **kernel**, que não tem relógio nessa fase do boot. Por isso:
  - ele desenhava um quadro por etapa;
  - a barra pulava de 8% para 56% e depois para 100%;
  - no fim ele apagava a tela.
- A interface, vendo que o kernel já tinha mostrado a animação, não mostrava a dela. Ela carregava com a tela preta e
  depois aparecia de repente.
- O resultado parecia uma animação cortada no meio.

## Como ficou
A animação agora é uma coreografia com tempo dela (~7,5 s), tocada inteira como um vídeo:

1. **Órbita** (0 → 2,6 s): o núcleo pulsa e os dois cometas, com rastro, saem do repouso e dão **exatamente uma
   volta** nas órbitas inclinadas, em sentidos opostos.
2. **Choque** (2,6 → 3,6 s): os dois espiralam para o meio e **se chocam no núcleo** ao mesmo tempo.
3. **Fusão** (3,6 → 4,0 s): clarão, onda de choque e rastros sugados para o centro. O núcleo incha e vira o planeta de
   luz.
4. **Planeta alimentando a barra** (4,0 → 6,7 s):
   - o planeta pulsa 4 vezes, e a cada batida solta um anel;
   - uma gota de luz sai dele e cai na ponta da barra, que acende e avança 15% (40 → 55 → 70 → 85 → 100%);
   - o planeta **vai diminuindo a cada gota e se apaga exatamente quando a barra chega a 100%**.
5. **Fim**: segura um instante em 100% e apaga suavemente. A interface aparece.

Regras:
- **A interface carrega por trás.** A animação roda numa thread própria, desenhando direto na tela. Enquanto isso a
  thread principal monta tudo: resolução, papel de parede, apps, sessão, toque, vídeo Intel, sensor de rotação.
  Quando termina, a interface espera a animação acabar e só então toca na tela.
- **Tempo mínimo garantido.** Mesmo que a interface fique pronta em 1 s, a animação vai até o fim no tempo dela.
- **Se a interface demorar mais que a animação**, o planeta fica batendo em 85% até ela ficar pronta. Depois a última
  batida sai inteira e a barra chega a 100%. Nunca corta no meio de uma batida.
- **Um quadro atrasado não pula pedaços**: cada passo vale no máximo 1/15 s, então a cena desacelera em vez de saltar.
- **Não dá para pular.** Toques e teclas durante a animação são descartados e não viram cliques na interface.
- **Kernel → interface sem emenda.**
  - O kernel desenha só o **1º quadro** da animação: núcleo, cometas parados no ponto de partida, barra vazia e "0%".
  - Ele usa a mesma escala e a mesma posição da interface, e não apaga mais a tela no fim.
  - A interface começa exatamente desse quadro. Comparei os dois em 1800×1200: a diferença máxima é de 4 tons de cinza
    em 255, invisível.

## Arquivos
- `userland/fer-core/src/bootanim.rs`: a coreografia, que é uma função do tempo e fica igual em qualquer taxa de
  quadros.
- `userland/fer-gui/src/main.rs`:
  - `boot_anim_main` (a thread da animação);
  - `BOOT_READY` (o aviso de que a interface está pronta);
  - o `join` antes da troca de modo, da medida de escrita e do 1º quadro.
- `kernel/src/HAL/bootfx.rs`: o `Poster`, o 1º quadro em ponto fixo.
  - `progress()` não desenha mais nada; só guarda a etapa para o registro.
  - `finish()` deixa o quadro na tela.

## Registro (para conferir no aparelho)
- `[BOOTFX] 1o quadro da animacao de boot na tela (1800x1200); a interface continua dele`
- `[fer] boot: Dive em ... ms`, `Fusion`, `Pulses`, `Hold`, `Fade`: as fases com o tempo de cada uma.
- `[fer] boot: interface pronta em N ms; esperando a animacao terminar`: quanto a interface levou para carregar por trás.
- `[fer] boot: Waiting ...`: só aparece se a interface demorou mais que a animação.

## Testes
- `fer-core`: 9 testes da animação, todos passando. Eles conferem:
  - as fases em ordem e a duração;
  - uma volta exata;
  - o choque no centro;
  - 40% no choque e +15% por gota;
  - o planeta apagando em 100%;
  - o quadro lento;
  - a espera em 85% sem cortar a batida;
  - o primeiro quadro;
  - o clarão;
  - a tela preta no fim.
  
  `BOOTANIM_DUMP=/pasta` grava os quadros.
  - No total: 313 testes passam e as mesmas 12 falhas antigas continuam.
  - O quadro `00_boot` do `golden.txt` foi atualizado, de propósito. O teste de quadros continua parando no
    `02_lock_dragging`, como já parava na C3.190.
- Kernel: 344 testes passam, sem falhas. Os do `Poster` conferem a escala e o centro em 5 tamanhos de tela, as cabeças
  dos cometas iguais às órbitas da interface no instante 0 e o "0%". `BOOTFX_DUMP` grava o quadro.
- Kernel do aparelho e interface do aparelho compilados (alvos `x86_64-unknown-none` e `x86_64-fer-user`), sem avisos
  novos.
- Contrato novo `scripts/test-c3192-animacao-boot.py`: 16/16. C3.120 e C3.191 foram ajustados. As falhas antigas
  (c3169, c372 a c376, c381, c392) são as mesmas.
- Versão do userland: `0.24.0-C3.192`.
- **Não testado no Surface Go nem no QEMU.** Vale olhar no aparelho principalmente:
  - a fluidez da animação, já que a thread desenha a tela inteira a cada quadro enquanto a interface carrega;
  - a emenda entre o quadro do kernel e a animação.

## Custo
A interface aparece quando a animação termina, ~7,5 s depois de ela começar. Antes, no aparelho, a interface aparecia
logo depois de carregar e a animação era cortada. Esse é o tempo mínimo que foi pedido.
