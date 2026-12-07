# Botões físicos (energia, volume) — etapa 1: descoberta ACPI (só leitura)

O Fer ainda não tem ACPI. Os botões do Surface Go não são lidos por nenhum driver. Antes de escrever um, preciso saber **como** eles estão ligados neste aparelho:
- botão de energia **fixo** (bit na FADT, lido por portas de E/S do PM1) ou **por método/GPIO** (descrito no DSDT);
- botões de volume (no Linux: `soc_button_array`, dispositivo ACPI `INT33D3`/`MSHW0040`, com pinos de GPIO e interrupção).

## O que foi feito (v0.24.0)
- Kernel (`kernel/src/acpi.rs`, `mbinfo::acpi_rsdp`, `mm::map_kernel_ro_2m`): acha a RSDP pela cópia que o GRUB deixa no Multiboot2, percorre RSDT/XSDT, FADT → DSDT, e mapeia (somente leitura, sem cache) só as regiões ACPI acima de 1 GiB. Só lê dentro das regiões ACPI (tipos 2/3/4 do mapa, ≤ 16 MiB); ponteiro fora delas é ignorado. Testado no QEMU com 256 MB e 3 GB (tabelas em 0xbffe0000, acima de 1 GiB).
- Syscalls `acpi_list(i)` e `acpi_read(i, off, buf, len)` (CAP_PCI, só leitura).
- Userland (`userland/acpicore`): decodifica FADT (flags do botão de energia, blocos PM1) e procura `PNP0C0C`, `PNP0C0E`, `INT33D3`, `MSHW0040`, `MSHW0028`, `INT344B`, `INT3452`, `INT34BB`, `INT3453` no DSDT/SSDT. Depois de cada `_HID` varre os bytes atrás de descritores GPIO (0x8C) e Memory32Fixed (0x86). **Não é um interpretador AML**: se o `_CRS` for montado por um método, o relatório diz "sem recursos decodificados".
- A GUI grava tudo em `/downloads/acpi-diagnostico.txt` a cada boot (limite de 2 KiB do ramfs).

## Honestidade
- No QEMU só foi possível validar o caminho (tabelas lidas, FADT decodificada); os dispositivos de botão não existem lá. A decodificação de GPIO foi testada com descritores que **eu** montei seguindo o layout da especificação ACPI — não com um DSDT real de Surface Go.
- Nenhum botão funciona ainda.

## Próximas etapas (dependem do arquivo do aparelho)
2. Se o botão de energia for fixo: ler `PM1a_STS` (porta `PM1a_EVT_BLK`, bit 8) — exige liberar essa porta na lista de E/S do kernel.
3. Botões por GPIO: mapear o controlador de GPIO (Memory32Fixed do `INT344B`; exige permitir esse intervalo físico no kernel) e fazer polling do estado do pino (`GPIORXSTATE`).
4. Ligar os eventos à GUI (energia → menu de energia/tela, volume → volume).

## Resultados no Surface Go real (etapa 1)

- FADT flags 0x20c4b5; PM1a_EVT 0x1800. O botao de energia **nao** e "fixed feature": e controlado por metodo (AML).
- No DSDT existem PNP0C0C (botao), PNP0C0E (sleep), INT33D3 (soc_button_array: botoes de volume/windows) e INT344B (controlador GPIO).
- Os 3 Mem32 do controlador GPIO tem base 0 no DSDT estatico: sao preenchidos em tempo de execucao pela BIOS. Nao da para ler so da tabela.
- O decode estatico nao achou os pinos de INT33D3/PNP0C0C (provavelmente dentro de metodo _CRS em AML).
- Etapa 1b: `/downloads/acpi-gpio.txt` (todos os descritores GPIO do DSDT com o dispositivo anterior) e `/downloads/acpi-hex.txt` (bytes crus ao redor dos dispositivos) para decodificar a mao.
- Nenhum botao funciona ainda.

## Resultados da etapa 1b e plano da 1c

- `acpi-gpio.txt`: quase todos os descritores com pino 0x0 (um com 0xffff): o decodificador estatico NAO e confiavel; nenhum pertence a INT33D3/PNP0C0C.
- `acpi-hex.txt`: o INT33D3 achado no DSDT (+0x11472) e um esqueleto (_HID/_CID/_STA, sem _CRS) numa fileira de dispositivos iguais. O _STA de PNP0C0C depende de `ECOK` (controlador embarcado): hipotese, nao confirmada, de que o botao de energia passa pelo EC/GPE e nao por GPIO.
- INT344B: 3 Mem32 de 0x1000 bytes (COM0, COM1, COM3) + IRQ 14; as bases sao SBRG + 0xAF0000 / 0xAE0000 / 0xAC0000 (SBRG = base do P2SB, ainda nao confirmada; chute: 0xFD000000).
- Etapa 1c: `acpi-busca.txt` (onde cada id aparece em todas as tabelas + definicao de SBRG/SBRB/SPBA/P2SB/ECOK) e `acpi-outras.txt` (outras ocorrencias de INT33D3/PNP0C0E).

## Etapa 2: interpretador de AML (crate `amlcore`)

- Resultado da 1c: INT33D3/PNP0C0C/PNP0C0E/INT33D5/INT344B existem uma vez, so no DSDT; MSHW0040/INT33D6 nao existem; SBRG/SBRB/SPBA/P2SB nao sao nomes definidos. Leitura estatica nao basta.
- `amlcore`: carrega o namespace (Scope/Device/Name/Method/OperationRegion/Field/IndexField/CreateXField/Alias) e executa metodos (If/Else/While/Store/aritmetica/Buffer/Package/Index/Notify/_OSI...). Opcode nao suportado -> erro com offset, nunca panico; limite de passos e de profundidade.
- Nesta versao roda em SANDBOX: todo acesso a OperationRegion e registrado e devolve 0 (ou o ultimo valor escrito); NADA toca em hardware. Os valores dependem de estado que o sandbox nao tem (EC, memoria da BIOS), entao `_CRS` montados por esse estado podem sair incompletos.
- Saida: `/downloads/aml-1.txt` (alvos: _STA, filhos, _CRS decodificado, _GPE, acessos a regioes), `aml-2.txt` (continuacao), `aml-dev1..4.txt` (todos os dispositivos: caminho HID sta).
- Validado: 8 testes com AML montado a mao + DSDT real do QEMU (351 nos, 0 erros de carga). NAO validado no Surface real.
- Proximo: ler os acessos a regioes que os metodos dos botoes tentam fazer (endereco do P2SB, pinos, EC) e so entao decidir leitura real de GPIO / tratamento de GPE.

## Resultado da etapa 2 no Surface real e etapa 3

- 3843 nos em 14 tabelas. A carga do DSDT PAROU em +0xe28f (um Method definido dentro de `If` no nivel da tabela: meu carregador nao tratava `If`), entao tudo depois disso no DSDT (INT33D3, INT33D5, PNP0C0C, PNP0C0E...) NAO entrou na analise. So SSDTs e o comeco do DSDT foram vistos.
- INT344B (PCI0.GPI0): `_STA` 0 no sandbox (estado da BIOS = 0); `_CRS`: 3 Mem32Fixed len 0x10000 em 0xAF0000/0xAE0000/0xAC0000 (= SBREG_BAR + esses; SBREG ainda 0 no sandbox). IRQ 0 no sandbox (o AML a preenche).
- Os metodos leem SystemMemory em 0x8CF6xxxx..0x8CF7xxxx (provavel GNVS) e PCI_Config 0x48/0x60 do LPC (GPIOBASE e roteamento de PIRQ).
- `_GPE`: so `_L6D`. Dispositivos vistos nas SSDTs: UBTC (USBC000, USB Type-C), TPM MSFT0101, sensores INT3403, CIO2 INT343E, SHAD INT33D0, PTID INT340E etc.
- Etapa 3 (esta): (a) `If`/`Else` na carga definem os DOIS ramos (diagnostico) e erros em escopo aninhado nao abortam o resto; (b) syscall `acpi_mem` (39, CAP_PCI, so leitura) le memoria fisica SO dentro das regioes ACPI ja mapeadas; o interpretador usa isso para SystemMemory (GNVS real). Escritas continuam so no sandbox; SystemIO/PCI_Config/EC ainda devolvem 0.

## Achados reais da etapa 3 (fotos do Surface Go 1)

- 5649 nos, 0 erros de carga. INT344B = `\_SB.PCI0.GPI0` (GPIO estilo Sunrise Point-LP), comunidades em SBREG(0xFD000000)+0xAF0000/0xAE0000/0xAC0000 (0x10000 cada), IRQ 14. O GNVS (0x8CF6xxxx..) confirma SBREG = 0xFD000000.
- EC em `PCI0.LPCB.EC0` (portas 0x62/0x66) com metodos `_Qxx`. INT33D3 = `EC0.CIND` (casca, sem pinos). INT33D5 (HIDD, estilo intel-hid: HDEM/HDSM/BTNL/BTNE/BTNS/HEBC). PWRB/SLPB tem `_STA`=0 no sandbox (provavelmente dependem de ECOK, ligado pelo `_REG(3,1)` do EC). `_GPE`: _E30 _L61 _L62 _L66 _L69 _L6D _L6F.
- Conclusao: os botoes sao orientados a EC/GPE/Notify, nao a pinos simples de GPIO.

## Etapa 4: motor ACPI completo (v0.24.0 "Botoes-Motor-ACPI") — NAO testado em hardware real

Ligar: Ajustes -> Som -> "Botoes fisicos (experimental)" (desligado por padrao: o motor MEXE no EC e nos GPIO).

O que o motor faz (`amlcore::engine`, ponte em `fer-gui/src/botoes.rs`):
1. Carrega DSDT+SSDTs, chama `\_PIC(1)` e `\_SB._INI` se existirem; acha o EC (PNP0C09), chama `_REG(3,1)`, descarrega eventos pendentes do EC (QR_EC 0x84 -> `_Qxx`).
2. Reavalia `_STA` de PWRB/SLPB/INT33D3 e habilita o HIDD: `HEBC`, `HDSM(1)`, `BTNL`, `BTNE(1)`, `BTNE(0xFFFF)` (argumentos de memoria do driver intel-hid; incerto).
3. Limpa status pendentes de PM1/GPE0 (como um SO), e a cada ~25 ms: le PM1_STS (botao fixo), GPE0_STS (roda `\_GPE._Lxx/_Exx`, limpa o bit; >40 disparos em 2 s = "tempestade", silenciado), SCI_EVT do EC (consulta e roda `_Qxx`), e captura todo `Notify`.
4. Notify do HIDD com 0xC0 -> chama `HDEM`. Mapeamento (DE MEMORIA, ~80%): 0xCE energia, 0xC4 volume+, 0xC6 volume-. Notify 0x80 de PWRB/SLPB = energia.
5. Detector PASSIVO de GPIO (nao depende do AML): a cada 100 ms le o nivel (DW0 bit 1) de ate 160 pinos por comunidade (F/E/C) e registra mudancas (pino ruidoso = mais de 6 mudancas, silenciado). Se os botoes forem GPIO, aparece aqui qual pino.
6. Botao de energia: acorda a tela apagada; com a tela acesa abre/fecha o menu de energia. Volume +/-: muda o volume da interface em 10% (continua sem som).

Seguranca no kernel (so `CAP_PCI`): `SYS_ACPI_IO` (40) so aceita EC 0x62/0x66 (byte) e os blocos PM1/GPE0/GPE1 da FADT, com escrita so na metade STATUS (nunca ENABLE/CNT/SMI). `SYS_ACPI_MMIO` (41) so a janela 0xFDAC0000..0xFDB00000, 32 bits alinhados, escrita so nos offsets 0x100..0x1FF de cada janela de 64 KiB (IS/IE/GPE) — nunca configuracao de pino nem travas. Acessos recusados do AML aparecem no log ("recusado: ...").

Logs: `/downloads/botoes-1.txt` (inicializacao: nos, EC, `_REG`, HIDD, status iniciais, pinos lidos, acessos recusados) e `/downloads/botoes-2.txt` (eventos mais recentes: GPE, EC Q, notify, HDEM, pinos). Tirar foto dos dois depois de apertar cada botao.

Lacunas: OperationRegion dentro de metodo (5B 80), PCI_Config (devolve 0), `Match` etc. nao suportados; GPE0_EN nao e escrito (o firmware ja deixa o que precisa); sem interrupcao SCI (so polling).

## Resultado do teste real do motor e a revisao (mesma v0.24.0, "Botoes-AEI")

- Fotos do Surface: motor subiu; EC respondeu (status 00); `_REG(3,1)` ok; PWRB passou a `sta=f` (antes 0); SLPB `sta=0`; **HIDD `sta=0`** (o firmware o esconde: o caminho intel-hid provavelmente nao se aplica); PM1/GPE0 zerados; 480 pinos lidos (PADBAR das comunidades: 0x400, 0x200, 0x400). Apertar os botoes nao gerou nenhum evento nos 3 caminhos. Recusados: PCI_Config (0x00, 0x02, 0x48, 0x60), porta 0x80 (escrita), memoria 0xFE708300.
- Referencia Linux (`soc_button_array`/MSHW0040): botoes = pinos GpioInt descritos no `_CRS` do dispositivo ou no `_AEI` do controlador GPIO, eventos por `_Exx/_Lxx/_EVT`. Ainda nao tinhamos lido o `_AEI`.
- Esta revisao: le o `_AEI` do GPI0 (INT344B) e o `_CRS` de MSHW0040/PNP0C40/ACPI0011/INT33D6/INT33D3/PWRB, decodifica GpioInt, vigia cada pino (a cada rodada), registra nivel/transicao (`botoes-2.txt`: "AEI p<pino> 1->0 dw0=...") e, na transicao ativa, roda `_E<pino>`/`_L<pino>`/`_EVT(pino)` do GPI0. Numeracao global -> comunidade (palpite do Sunrise Point-LP, NAO verificado): 0..47=F(0xAF), 48..119=E(0xAE), 152..163=C(0xAC). O `dw0` cru sai no log para conferir.
- Janela MMIO somente leitura 0xFE700000..0xFE710000 (o AML le 0xFE708300).
- `botoes-2.txt` agora e regravado a cada 2 s com o numero de rodadas (para provar que o laco roda).

## Descoberta: o firmware JA entrega volume como tecla do 8042

- O Monitor do Sistema (Surface Go 1, tela de bloqueio) mostrou `tecla 0x130` tres vezes ao apertar volume+: 0x130 = E0 30 = "Volume Up" do conjunto de scancodes 1. Ou seja, o EC/firmware emula um teclado 8042 e o kernel ja recebe o evento; so a interface ignorava. Nao era preciso o motor ACPI para isso.
- Agora `Shell::raw_key` trata 0x130 (volume+), 0x12E (volume-, E0 2E) e 0x15E (energia ACPI, E0 5E). Volume- e energia sao os codigos padrao, NAO confirmados no aparelho (mande a foto do Monitor depois de apertar cada botao).
- Revisao do motor: removida a janela 0xFE70xxxx (ler la pode travar); `botoes-1.txt` e gravado ja no inicio ("iniciando...") e a cada passo da inicializacao, para mostrar onde para se travar.

## Achado decisivo: SCI_EN=0 (modo ACPI desligado)

- `botoes-1.txt` no Surface: `PM1_EN=0100` (PWRBTN_EN), `PM1_CNT=0000 (SCI_EN=0)`, GPE0_EN com varios bits. Sem `_AEI` no GPI0. Com SCI_EN=0 o firmware trata o botao de energia por SMI (nao aparece em PM1_STS/GPE/EC para nos); o volume chega como tecla do 8042 (emulado pelo firmware).
- Adicionado um cartao "Modo ACPI (SCI_EN)" (Ajustes -> Som): faz o handoff padrao escrevendo ACPI_ENABLE (ou ACPI_DISABLE para voltar) da FADT em SMI_CMD, e espera SCI_EN. O kernel so aceita esses dois valores, 1 byte, nessa porta. Depois disso o botao de energia deve aparecer em PM1_STS (o motor ja trata). EFEITO COLATERAL possivel: o firmware pode parar de emular o teclado (volume); se isso acontecer, tocar no cartao de novo desliga o modo. Nao testado no aparelho. O PIC do kernel mascara tudo menos o timer (IRQ9/SCI nao e entregue).
