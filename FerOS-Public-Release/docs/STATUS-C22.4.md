# FerOS C22.4 — as configurações ficam gravadas depois de reiniciar

Pedido: no sistema instalado, ao reiniciar, as configurações e o papel de parede voltavam ao padrão. O que for
trocado (papel de parede etc.) tem de ficar para sempre, não zerar a cada boot.

## O que estava errado

1. **A foto usada como papel de parede nunca ia para o disco.** Só o número de um papel de parede predefinido era
   gravado (`/downloads/wallpaper.cfg`); escolher uma foto no Imagens ("Usar como papel de parede") trocava a tela, mas
   o laço da interface pulava a gravação com o comentário "não é salva: o disco do sistema é RAM", de quando o FerOS
   ainda não era instalado. No boot seguinte voltava o padrão.
2. **Brilho e volume não eram gravados em lugar nenhum**: todo boot começava em 100 % de brilho e 60 % de volume.
3. **Um arquivo de configuração gravado pela metade virava "sem configuração"**: gravar é truncar e escrever; se a
   energia acabasse (ou o tablet fosse desligado no botão) entre as duas coisas, o arquivo ficava vazio e o boot
   seguinte usava o padrão.
4. **O kernel desligava/reiniciava sem descarregar o disco.** O NextFS grava direto no disco, mas um eMMC ou SSD pode
   segurar as últimas escritas no cache dele; cortar a energia logo depois pode perdê-las.
5. **Se a raiz não fosse o disco, ninguém ficava sabendo.** Quando o kernel não acha a partição do FerOS, a raiz fica
   na memória e nada persiste — em silêncio (só no serial, que no Surface não se vê).

## O que mudou

- **Foto do papel de parede gravada** em `/downloads/wallpaper-a.qoi` ou `wallpaper-b.qoi` (formato QOI, sem perdas;
  uma foto da tela inteira do Surface fica com alguns MB). A gravação alterna entre os dois arquivos e só depois de a
  foto estar inteira no disco o `wallpaper.cfg` passa a apontar para ela: se a energia cair no meio, continua a foto
  anterior. A foto vai em pedaços de 64 KiB por volta da interface e nunca com o dedo na tela (o toque não espera o
  disco). Uma foto maior que a tela é reduzida antes (o papel de parede nunca mostra mais que isso).
- **Brilho e volume** em `/downloads/preferencias.cfg`, gravados 1,5 s depois de pararem de mudar (arrastar o controle
  não grava a cada passo) e também na hora de desligar/reiniciar.
- **Cópia de segurança** de cada configuração (`.bak`, gravada depois do principal): `wallpaper.cfg`, `display.cfg`
  (resolução e qualidade), `sleep.cfg` (apagar a tela e bloqueio) e `preferencias.cfg`. Se o principal sumir, vier
  vazio ou ilegível, vale a cópia.
- **O cache dos discos é descarregado** (`OP_FLUSH`: FLUSH CACHE do ATA, Flush do NVMe) antes de desligar ou reiniciar,
  pela interface (`SYS_BLK_IO`, no trabalhador de E/S do kernel, como qualquer gravação);
  o serial mostra `[prefs] discos descarregados antes de reiniciar em N ms: 0=ok`. (Fazer isso dentro do
  `SYS_POWER` falhava às vezes com "Io": dali o driver de disco não roda, e havia outro pedido em andamento — o
  teste novo pegou isso.)
- **Onde as configurações ficam aparece na tela**: Configurações → Dispositivos → Disco diz "Configurações e arquivos
  gravados no disco…" ou "NA MEMÓRIA: configurações e arquivos se perdem ao reiniciar — motivo". O motivo vem do kernel
  (`rootnote` no `SYS_BOOT_INFO`): modo live, a partição do FerOS que não montou (com o erro) ou nenhum disco com a
  partição (com a lista dos discos que o driver achou). Num boot instalado com a raiz na memória, a Central de avisos
  mostra "As configurações não ficam gravadas" logo no início.

Já eram gravados e continuam: resolução/qualidade da tela, apagar a tela/bloqueio, rotação automática
(`rotacao.cfg`), sessão das janelas, biblioteca de vídeos.

## Teste novo: `make test-persist` (e `test-persist-nvme`)

Usa o disco instalado pelo `make test-install` (IDE) ou `test-install-nvme` (o SSD NVMe do Surface Go de 128 GB) e liga
`fer.test.persist=1` no boot.cfg. São três boots do sistema instalado, cada um reiniciado pelo próprio sistema
(`SYS_POWER`, o mesmo caminho do menu Energia):

| boot | o que voltou do disco | o que muda |
|---|---|---|
| 0 | papel 9 (padrão), brilho 100, volume 60, apagar 1 | papel predefinido 3, brilho 42, volume 27, apagar "Nunca" |
| 1 | papel 3, brilho 42, volume 27, apagar 9 ✔ | foto 640×400 como papel de parede, brilho 77 |
| 2 | foto 640×400 com os mesmos pixels (hash) ✔, brilho 77, volume 27, apagar 9 ✔ | — |

Passou nos dois discos (IDE e NVMe). O cartão SD/eMMC não dá para testar assim: o firmware UEFI do QEMU não inicia
por SDHCI.

## Testes de unidade novos

`fer_core::qoi` (ida e volta sem perdas, arquivo estragado recusado, degradê pequeno), `fer_core::prefs` (texto e a
regra de gravar só quando para de mudar), `Shell::{wallpaper_image, restore_wallpaper_image}` e
`BootInfo::storage_text`. A imagem de referência de Configurações → Dispositivos mudou (texto do cartão Disco).

## Achado à parte (não corrigido)

O `test-install` às vezes para no começo: as teclas digitadas na tela inicial não chegam à interface (QEMU, teclado
PS/2, 4 processadores). Reproduzido também com a C22.3 compilada do pacote entregue (2 de 5 vezes), então já existia;
no Surface o teclado (Type Cover) é USB, outro caminho. Fica para uma próxima etapa.

## No Surface Go (não testado aqui)

Depois de atualizar: troque o papel de parede (predefinido ou foto), o brilho e o volume, reinicie pelo menu Energia e
confira. Se algo ainda voltar ao padrão, abra Configurações → Dispositivos → Disco: se disser **NA MEMÓRIA**, o motivo
escrito ali é o que falta corrigir (mande uma foto dessa tela).
