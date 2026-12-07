# Instalador e atualização do FerOS (C17)

Um app só, **Instalador**, com duas abas:

| Boot | Abas | Como o sistema sabe |
|---|---|---|
| Pela mídia (ISO / pendrive, "live") | **Instalar** e **Atualizar** | o GRUB da ISO passa `fer.live=1` |
| Do disco instalado | só **Atualizar** | o GRUB do disco passa `fer.slot=A` ou `B` (sem `fer.live`) |

O kernel lê a linha de comando (`runtime::bootinfo`) e entrega ao Fer pela syscall
`SYS_BOOT_INFO`; o app esconde a aba Instalar quando não é live. Configurações →
Sobre o Fer → "Atualização do sistema" abre o mesmo app direto na aba Atualizar.

## Telas (conforme as fotos de referência)

- **Instalar o FerOS**: lista de discos (nome · modelo, tamanho em azul, tipo,
  partições), com avisos em laranja ("Mídia de instalação…", "Pequeno demais
  (mínimo 1,0 GB)", "Em uso…"). C19: o disco interno do Surface aparece como
  `nvme0n1` (SSD NVMe, Surface Go de 128/256 GB) ou `mmcblk0` (eMMC, Surface Go
  de 64 GB) e é instalável de verdade; só um segundo controlador NVMe que o
  driver não usa continua "sem driver → modo de teste". Botão "Atualizar lista".
- **Confirmar instalação**: título vermelho, partições que serão perdidas,
  botão vermelho de **dois toques** ("Toque de novo para apagar e instalar (5)",
  com contagem de 5 s) e "Voltar".
- **Instalando o FerOS**: 8 passos com marcas verdes e barra de progresso, depois
  "Reiniciar agora" / "Concluir".
- **Atualizar o FerOS**: versão em uso (slot, versão, instalado), servidor,
  "Procurar atualizações" → "Versão X disponível: N MB para baixar" →
  "Atualizar agora" → 5 passos → "Reiniciar agora". No modo live a aba lista os
  FerOS instalados nos discos e oferece "Atualizar sem formatar" com a versão da mídia.
- Teclado: setas/Tab passam pelos botões (contorno azul), Enter aciona,
  Esquerda/Direita trocam de aba. A tecla Windows volta ao início.

## Disco instalado

```
GPT
├─ 1  EFI (FAT32, 300 MiB)          tipo C12A7328-F81F-11D2-BA4B-00A0C93EC93B
│   ├─ EFI/BOOT/BOOTX64.EFI         GRUB (grub-mkimage x86_64-efi, prefixo /boot/grub)
│   ├─ boot/grub/grub.cfg           cão de guarda A/B (abaixo)
│   ├─ boot/grub/grubenv            bloco de 1024 bytes: fer_slot, fer_try, fer_trying, fer_bad
│   ├─ feros/A/  kernel, gui.nximg, … , manifest.txt, boot.cfg
│   └─ feros/B/  (vazio até a 1ª atualização)
└─ 2  FerOS (NextFS v3, o resto do disco; C20 — antes v2 de 16 MiB)  tipo 4665726F-5300-4E58-8E46-534E45585446
    └─ /data, /documentos, /imagens … (dados do usuário: nenhuma atualização toca aqui)
```

## Como uma atualização acontece

1. **Manifesto assinado.** O servidor (ou a mídia) tem `manifest.txt`:
   `feros-manifest 1`, `build`, `version`, `chunk 1048576`, uma linha `file`
   por arquivo (tamanho + SHA-256), uma linha `part` por pedaço de 1 MiB e a
   `signature` Ed25519 de tudo acima. A chave pública vai embutida no Fer no
   build (`FER_UPDATE_PUBKEY`); a privada fica fora do repositório
   (`~/.config/feros/update-ed25519.key`, criada por `tools/build/feros_update.py`).
   Assinatura errada ou build mais velho → recusado.
2. **Só o que mudou.** Arquivo com o mesmo SHA-256 do slot ativo: **copiado
   localmente**. Arquivo que mudou: pedaço a pedaço (1 MiB) — se o SHA-256 do
   pedaço é igual ao do mesmo pedaço da versão em uso, ele é lido do disco (e
   conferido); só os pedaços diferentes são baixados, por endereço de conteúdo
   (`blocks/<sha256>`), cada um conferido antes de gravar. Resultado do teste no
   QEMU: ver `docs/STATUS-C17.md` ("Resultados").
3. **Slot livre, nunca o que está rodando.** A gravação vai para o slot que não
   está em uso (A↔B). No fim, cada arquivo do slot novo é relido e conferido
   contra o manifesto.
4. **Boot de teste.** O instalador arma `fer_try=B` no `grubenv`. No próximo
   boot o GRUB marca `fer_trying=B`, apaga `fer_try` e sobe B com `fer.trial=1`.
5. **Confirmação.** Depois de 15 s de interface funcionando, o Fer grava
   `fer_slot=B` e limpa `fer_trying` ("boot no slot B confirmado").
6. **Volta automática.** Se B travar, entrar em pânico (no boot de teste o
   kernel reinicia sozinho em ~3 s) ou for desligado antes de confirmar, o
   próximo boot encontra `fer_trying=B` sem confirmação: o GRUB marca
   `fer_bad=B` (quarentena) e sobe o slot bom. O menu do GRUB também tem
   "versão anterior" e "com autotestes".

## Publicar uma versão nova: `make atualizacao` (C18)

No computador com o código-fonte:

```
make atualizacao                 # compila, assina, monta o repositório e fica servindo (Ctrl+C para parar)
FER_SERVIR=0 make atualizacao    # só compila e publica; sirva depois com make serve-update
make proteger-chave              # uma vez: cifra a chave de assinatura com senha
```

O que acontece:

1. **Número da versão**: data e hora (`AAAAMMDD.HHMM`), sempre maior que o da
   última publicada (dois `make atualizacao` no mesmo minuto não empatam).
2. **Servidores gravados na versão**: os IPv4 deste computador na rede local
   (sem docker/libvirt/loopback) e, no fim, o do QEMU (`10.0.2.2`). Todo
   `make iso` também grava essa lista, então um aparelho instalado com uma ISO
   feita aqui já sabe onde procurar. O aparelho tenta um por um; mais
   servidores (ou outro): `servidor=http://…/` em `/data/atualizacao.cfg`
   (pode repetir; vêm antes dos do build).
3. **Assinatura**: o manifesto é assinado com Ed25519. Se a chave estiver
   protegida, a senha é pedida uma vez (ou vem de `FER_UPDATE_PASS`) e
   conferida antes do build. O script confere a assinatura do manifesto pronto
   com a chave pública antes de servir.
4. **Repositório**: `build/update/feros/stable/manifest.txt` e
   `blocks/<sha256>` (cada pedaço de 1 MiB guardado uma vez para todas as
   versões); servido por HTTP na porta 8090.

No aparelho instalado, **sem tocar em nada**:

- 90 s depois do boot (com o boot confirmado e a rede no ar) e depois a cada
  6 h, o app procura no servidor. Versão nova e assinatura válida: **baixa em
  segundo plano**, só os pedaços que mudaram, com pouca E/S por volta e só
  quando ninguém está mexendo no aparelho (1,5 s sem toque/tecla).
- Baixou e conferiu: aparece a notificação **"Atualização pronta para
  instalar"** e o app mostra **"Instalar agora e reiniciar"**. O boot de teste
  **não** é armado: nada muda até a pessoa mandar. A versão baixada fica no
  slot livre; num boot seguinte o app a encontra e continua oferecendo.
- "Instalar agora e reiniciar": relê todos os arquivos do slot contra o
  SHA-256 do manifesto (o disco pode ter mudado desde o download), confere a
  assinatura de novo, arma o boot de teste e reinicia. Daí em diante é o cão
  de guarda de sempre (confirma em 15 s ou volta sozinho).
- Uma versão que já falhou ao subir (quarentena) não é baixada de novo
  sozinha.
- `automatico=0` em `/data/atualizacao.cfg` desliga a procura automática;
  `intervalo_min=60` muda o intervalo. "Procurar atualizações" → "Atualizar
  agora" continua existindo (baixa e arma na hora, como na C17).

### Por que um hacker não consegue empurrar uma versão falsa

- O aparelho só aceita um manifesto assinado pela chave privada de quem faz o
  build; a chave pública vai dentro do sistema. Sem a chave privada não dá
  para gerar uma assinatura que confira (Ed25519, 128 bits de segurança).
- Cada pedaço baixado é conferido pelo SHA-256 que está **dentro** do
  manifesto assinado; um bit trocado no caminho (servidor invadido, rede
  falsa, cabo) é recusado antes de gravar. Na hora de instalar tudo é relido e
  conferido de novo.
- Versão mais velha ou igual à em uso é recusada (não dá para "atualizar"
  para uma versão antiga com falhas conhecidas).
- A chave privada fica fora do repositório (`~/.config/feros/`, permissão
  0600) e, com `make proteger-chave`, cifrada com senha (PKCS#8, AES-256):
  quem copiar o arquivo sem a senha não assina nada. Guarde uma cópia: sem
  ela, os aparelhos não aceitam mais atualizações (só reinstalando).
- O que **não** é cifrado: o conteúdo dos pedaços na rede. Ele não é segredo
  (é o mesmo sistema da ISO) e cifrar com uma chave que todo aparelho carrega
  não protegeria nada: quem quisesse a chave a tiraria de qualquer aparelho. O
  que impede a fraude é a assinatura, que só quem tem a chave privada produz.

## Wi-Fi

A atualização usa a pilha de rede do Fer (`net-svc`, HTTP), a mesma do
navegador: funciona por qualquer placa que o Fer dirija (a e1000 do QEMU; no
Surface Go, o driver do Qualcomm QCA6174 com WPA, em `athcore`). Nada disto
foi testado no aparelho real aqui. Sem rede, a atualização vai pela mídia (aba
Atualizar no modo live).

C19: o disco interno (NVMe ou eMMC) tem driver; instalar nele é o caminho
normal (testado no QEMU com NVMe e com cartão SD no SDHCI; **não testado no
Surface Go real**). Sistema instalado num pendrive (continua funcionando):
o app acha o disco que tem o FerOS deste
build no slot em que o GRUB subiu e atualiza nele. A raiz do kernel, nesse
caso, fica na memória (os dados de `/data` não persistem entre boots).

## Comparação com a arquitetura ideal proposta

| Ideia | C17 |
|---|---|
| Núcleo imutável em slots A/B com imagem assinada | **Feito** (A/B no ESP, manifesto Ed25519, SHA-256 por arquivo e por pedaço) |
| Baixar só o que mudou (Merkle/diff) | **Feito por pedaço**: arquivos iguais e pedaços de 1 MiB iguais vêm do disco; só os pedaços diferentes vêm da rede (endereçados pelo SHA-256). Diff binário dentro do pedaço: não |
| Cão de guarda de boot com volta e quarentena | **Feito** (`fer_try/fer_trying/fer_bad`, pânico no boot de teste reinicia) |
| Dados do usuário separados do sistema | **Feito** (partição FerOS separada; a atualização só escreve no ESP) |
| Preservar a sessão | Já existia (o Fer guarda e restaura os apps abertos); a atualização pede reinício |
| Serviços de userland trocados a quente | **Não** (exige reinício) |
| Pacotes isolados com atualização própria | **Não** nesta etapa (os `.fer` de `/apps` continuam como antes) |

## Testes

- `cargo test -p fer-install` — GPT, FAT32, NextFS compatível com o kernel,
  manifesto (assinatura, adulteração), grubenv, instalação completa num disco
  em memória, atualização com cópia local, cão de guarda.
- `cargo test -p fer-core installer` — telas, dois toques com expiração,
  instalação só pelo teclado, atualização + confirmação, quadros de referência.
- C19: `make test-install-nvme` e `make test-install-sd` (`--alvo nvme|sd`): o
  mesmo roteiro com o disco alvo num SSD NVMe (instala, sobe só pelo NVMe via
  UEFI com a raiz no disco 2, volta automática) ou num cartão SD no SDHCI
  (instala e confere no host e num segundo boot live; o OVMF não inicia por SD).
- `make test-install` (`tools/qemu/test-install.py`, opção `--update`): no QEMU,
  instala pela ISO num disco de 2 GiB, confere o disco pelo host (GPT, mtools,
  SHA do slot A contra o manifesto da ISO), sobe o disco **sozinho por UEFI**
  (OVMF), atualiza pela rede para um build mais novo, sobe B em teste, confirma,
  e por fim força um teste que nunca confirma e verifica a volta automática.
