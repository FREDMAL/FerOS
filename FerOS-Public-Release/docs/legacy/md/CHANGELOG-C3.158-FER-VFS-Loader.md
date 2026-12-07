# FerOS C3.158 — FER VFS Loader e Compile Fix

## Correções de compilação reportadas
- Removida a declaração duplicada de `MusicTrack.artist`.
- Adicionado `ExternalPlayback.artist`, usado pelo player do navegador e pela leitura de tags.
- Corrigido o binding não utilizado em `video_close` (`p` para `_p`).

## Carregador dinâmico `.fer`
- `AppManager::launch_file` abre o arquivo `.fer` pelo VFS (`open/read/close`) e valida a assinatura `FERAPP1`; o diretório `/apps` é criado na montagem do VFS.
- `SYS_SPAWN_IMAGE` (58) transfere o buffer validado ao kernel sem exigir um alocador global no kernel.
- O kernel valida a região de memória do processo-pai, lê apenas cabeçalho/tabela para validar os metadados e copia cada segmento diretamente para frames do novo processo.
- O carregador aplica limites de tamanho, valida entrada, segmentos, sobreposição, alinhamento e W^X, e reaproveita a política existente de capabilities, PID, CR3, endpoint IPC e escalonador.
- O caminho de imagens embutidas no catálogo continua compatível.

## ABI e ciclo de vida
- Adicionada `nxrt::sys::spawn_image` e `AppManager::launch_file`.
- `AppManager::send_to` utiliza o IPC existente para enviar mensagens ao endpoint de outro aplicativo; o kernel continua carimbando o remetente e aplicando a máscara de destinos.
- Adicionada `SYS_TERMINATE` (59) e `AppManager::terminate`; somente um ancestral estrito pode encerrar um descendente.
- O kernel usa o fluxo existente de morte de processos, interrompe threads do filho e libera descritores, IPC, DMA e espaço de endereços pelo `reap`.

## Limites conhecidos
- O pacote `.fer` deve estar previamente copiado para um caminho do VFS, por exemplo `/apps/video.fer`; a criação/instalação automática de pacotes na imagem ISO ainda não foi adicionada.
- `AppManager` fornece o runtime para processos `.fer`; migrar cada app integrado da GUI para binários independentes continua sendo uma etapa de portabilidade separada.
- A leitura do buffer do pai é síncrona durante o syscall; o processo chamador não deve modificar o mesmo buffer em outra thread até `launch_file` retornar.
- Não foi possível confirmar compilação Rust, ISO ou boot/QEMU neste ambiente.
