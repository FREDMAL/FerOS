# FerOS C3.152 — Fer Desktop Session Persistence

## Objetivo
Persistir a estrutura da sessão do desktop entre reinicializações, sem serializar ponteiros, previews, canvases ou estado transitório.

## Persistido
- Lista de aplicativos com janela aberta.
- Aplicativo que estava em primeiro plano, inclusive quando o desktop é bloqueado.
- Aba do shell selecionada (Hoje, Aplicativos ou Aplicativos abertos).
- Formato versionado `FERDESK/1` em `/downloads/desktop-session.cfg`.

## Restauração segura
- A GUI carrega o snapshot no boot com limite de 4 KiB.
- A tela de bloqueio continua sendo a tela inicial.
- As janelas são recriadas minimizadas por trás da tela de bloqueio.
- O aplicativo em primeiro plano e a aba são retomados somente no desbloqueio.
- Arquivo ausente, truncado, com versão desconhecida ou índices inválidos não abrem apps indevidos.

## Gravação
- O snapshot é comparado com o último salvo.
- A gravação ocorre no máximo uma vez por segundo e somente quando o estado muda.
- O destino usa o VFS já utilizado pela GUI em `/downloads`.

## Limites desta etapa
O C3.152 restaura a estrutura de janelas e o foco. Não promete restaurar buffers de memória, páginas web em execução, reprodução de mídia, estado transitório de diálogos, conteúdo não salvo ou arquivos que residem em RAM volátil.

## Verificação
- Contrato C3.152: 14/14 verificações estáticas.
- Compatibilidade C3.151 shell/lock: 11/11.
- Correções C3.151.1: 6/6.
- VFS Worker C3.150: 21/21.
- Insumos de build: 15/15.
- A compilação Rust/ISO e o boot QEMU ainda precisam ser executados no Fedora com a toolchain do projeto.
