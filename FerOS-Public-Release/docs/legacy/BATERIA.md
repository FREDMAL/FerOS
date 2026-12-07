# Driver de bateria (ACPI)

Código: `userland/amlcore/src/battery.rs` (lógica, testada no host) e `userland/fer-gui/src/bateria.rs` (ponte com o kernel).
Ícone: `Shell::draw_battery` (`fer-core/src/shell.rs`), inalterado: 4 segmentos, % ao lado, raio, pisca no vermelho fora da tomada.

## Por que um driver separado
Antes, a bateria era lida por dentro do motor dos botões físicos (`engine.rs`). Se aquele motor falhava, era desligado
(`sem-acpi.txt`) ou era pulado depois de um travamento, o ícone sumia ou mostrava "0%" falso (o EC mudo devolve zeros).
Agora a bateria liga sozinha ~2,5 s depois do desktop, **antes** dos botões, e não depende deles.

## O que o driver faz
- Carrega DSDT/SSDT, roda `_PIC(1)` e `_SB._INI`, acha o EC (`PNP0C09`) e roda `_REG(3,1)`.
- Acha baterias por `_HID`/`_CID` `PNP0C0A` ou `MSHW0146` (Surface Go 3) ou por ter `_BST` (até 4, somadas) e o adaptador por `ACPI0003`/`_PSR`.
- `_STA` (bit 4 = presente), `_BIX`→`_BIF` (capacidades, a cada 5 min), `_BST` (a cada 10 s), `_PSR` (a cada 2 s).
- Trocou a tomada: o estado muda na hora e o `_BST` é relido 1,5 s e 5 s depois (alguns firmwares demoram a atualizar).
- **Nunca mostra um valor inventado**: restante 0xFFFFFFFF, capacidade desconhecida, restante > 2× a capacidade e leitura toda zerada
  são descartados. Uma falha isolada mantém a última leitura; **3 falhas seguidas** escondem o ícone.
- Filtro de ruído: descarregando o % não sobe, carregando não desce, por menos de 3 pontos.
- Estados: carregando, descarregando, carregada (tomada + 100 %), na tomada (tomada, < 100 %, sem carregar). Raio no ícone = carregando ou na tomada.
- Só fala com o EC (portas 0x62/0x66) e lê memória ACPI; o `BatHw` recusa qualquer outra porta e qualquer escrita em memória.

## Diagnóstico no aparelho
- `/downloads/bateria.txt`: dispositivos achados com `_STA`, resultado do EC e `_REG`, valores crus de `_BIX/_BIF` e `_BST`, falhas, eventos recentes.
- Monitor do Sistema (tela de bloqueio): linha `bateria: 77% descarregando AC=nao 12000mV ~2h20`.
- Se o arquivo disser "(parcial…" ou "iniciando…", a partida travou nesse ponto; no boot seguinte o driver é pulado. Apague o arquivo para tentar de novo.

## Limites honestos
- **Não testado em hardware real.** A lógica foi testada com AML montado à mão e um EC simulado (13 testes novos, 6 mutações detectadas).
- Depende do interpretador AML mínimo: se o `_BST` do Surface usar um opcode não suportado, `bateria.txt` mostra `_BST erro: opcode …`.
- Sem interrupção/`Notify`: a tomada é percebida em até 2 s e o resto em até 10 s.

## Resultado do 1º teste no Surface Go e a revisão
- `bateria.txt`: AML 5649 nós, EC `PCI0.LPCB.EC0` respondeu (status 00), `_REG(3,1)` ok, adaptador `ACAD` (ACPI0003) e bateria `BAT1` (PNP0C0A) achados, **mas `_STA=0x0F`** (bit 4 = bateria ausente) → ícone escondido. Recusados: PCI_Config 0x60/0x48/0x0/0x2, porta 0x80 (escrita) e memória 0xFE708300/388/3A7.
- Hipótese (NÃO confirmada): o AML do `_STA` depende de algo que o sandbox não dá (PCI_Config do LPC, memória do PCH) ou de campos do EC.
- Revisão: se o `_STA` diz ausente, o driver lê `_BIX/_BIF/_BST` mesmo assim e usa a bateria se o `_BST` vier com dado válido (restante e tensão ≠ 0); `_PIC`/`_SB._INI` agora registram erro.
- Novos arquivos de diagnóstico: `bateria.txt` ganha "acessos do _STA0" (cada leitura de região feita pelo `_STA` e o valor); `bateria-aml.txt` (bytes do `_STA` e `_BST`); `bateria-ec.txt` (256 registradores do EC na partida e ~20 s depois, `*` = linha mudou).

## 2º teste no Surface Go: o que os arquivos mostraram
- `_STA` (decodificado dos bytes): `If (ECOK) { If (\_SB.PCI0.LPCB.EC0.MBTS) { Return (0x1F) } Else { Return (0x0F) } } Else { Return (0x0F) }`.
  Ou seja, só depende de `ECOK` e do campo `MBTS` do EC. O trace do `_STA` não tem nenhuma leitura do EC (só `r0 8cf67018=8d010100` e `r0 fe708388=DENY`), logo `ECOK` vale 0 no nosso ambiente.
- `_BIX` funciona: projeto 0xfa0 (4000), cheia 4000, tensão 0x2b5c (11100 mV). `_BST` devolve `[0, FFFFFFFF, FFFFFFFF, FFFFFFFF]` (o "sem dado" do ramo `ECOK`=0).
- O EC TEM a bateria: despejo mostra "SMP" (fabricante) e um número de série em ASCII (`AHA22135001`), 0x64 nos registros 1 e 2, e linhas que mudam entre os 2 despejos (tensões/corrente).
- Conclusão: o problema é `ECOK` (ou o que o `_REG` deveria gravar nele), não o EC. Diagnóstico novo: onde `ECOK`/`MBTS` moram, bytes e acessos de `_REG`, acessos do 1º `_BST`.

## 3º teste no Surface Go: achada a causa
- `ECOK` é um campo em memória do GNVS (`\OGNS` @ 0x8CF66018, byte em 0x8CF67019); o `_REG(3,1)` o grava e agora vale 1.
- **`MBTS` NÃO é um registrador de EC por porta**: é um campo da região `EC0.EMEM`, **SystemMemory em 0xFE708000** (`MBTS` em +0x388). O AML da bateria
  lê presença, tensão e carga por essa janela de memória do EC, e o kernel recusava (`mem fe708388 DENY`) → `_STA`=0x0F e `_BST` "sem dado".
- Correção (kernel + userland): janela **EMEM 0xFE708000..0xFE709000, SOMENTE LEITURA, 1/2/4 bytes alinhados** em `acpi_mmio` (largura em `a[1]>>8`), mapeada sem cache
  (`RO_PAGE`); `BatHw` a usa. Escritas, outras faixas e larguras estranhas continuam recusadas (testado). **Exige recompilar o kernel (ISO).**
- Ainda recusados (talvez irrelevantes): PCI_Config 0x60/0x48/0x0/0x2 (LPC) e escrita na porta 0x80 (código de POST).

## 4º teste no Surface Go: a leitura passou a funcionar
- Com a janela EMEM liberada: `_STA=0x1F` e `_BST=[0, 0, 0xBA6, 0x2222]` (restante 2982, 8738 mV). O trace do `_BST` mostra as leituras de `fe70837a`, `…7c`, `…78` etc.
- Faltava a capacidade: `_BIX`/`_BIF` falhavam com `opcode 5B 0x29` (**ToBCD**, junto com **FromBCD** 5B 0x28). Os dois foram implementados no interpretador (`amlcore`), com teste. Só userland: não precisa recompilar o kernel de novo.

## Raio de carregamento (teste no hardware 7)

O raio agora aparece sempre que o estado NAO e "descarregando": carregando, na tomada sem fluxo, ou carregada (100 %) com o carregador ligado.
Antes, em 100 % com a tomada ligada o estado era "carregada" e o icone ficava sem raio.

## Animacao de carga

Com o carregador ligado os segmentos do icone animam (ciclo de 1,6 s): abaixo de 100 % os segmentos acesos ficam fixos e o proximo vai enchendo;
com os 4 cheios uma onda de brilho passa da esquerda para a direita. O raio continua por cima. Fora da tomada nada anima.
