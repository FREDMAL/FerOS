# Formato `.fer` e ABI de aplicativos — C3.158

## Pacote executável

O `.fer` é uma imagem binária pré-empacotada para Ring 3. O kernel não interpreta ELF em tempo de execução. O empacotador `scripts/pack-image.py --fer` converte os segmentos `PT_LOAD` do ELF para o formato Fer.

- Assinatura: `FERAPP1\0` (8 bytes).
- Cabeçalho little-endian de 32 bytes: entrada virtual, páginas de heap, páginas de pilha, número de segmentos e campo reservado.
- Cada segmento ocupa 24 bytes: endereço virtual, offset no arquivo, tamanho no arquivo, tamanho em memória e permissões.
- Permissões R/W/X; W+X é rejeitado. Segmentos sobrepostos, entradas inválidas, endereços fora da janela e offsets além do arquivo são rejeitados.
- NXIMG1 continua aceito para compatibilidade com os módulos existentes.

## Carregamento pelo VFS

`nxrt::app::AppManager::launch_file(path, caps, send_mask)` abre e lê o arquivo pelo VFS (`open/read/close`). O caminho deve ser absoluto e terminar em `.fer`; por padrão, o diretório `/apps` é criado na montagem do VFS.

O runtime chama `SYS_SPAWN_IMAGE` (58), passando o buffer do pacote. O kernel verifica a região de memória do processo-pai, lê somente o cabeçalho/tabela para validar os metadados e copia os bytes dos segmentos diretamente para frames do novo processo. Não há cópia integral do pacote para um buffer de heap do kernel.

## Processos, threads e capabilities

Cada imagem lançada recebe PID, CR3, descritores VFS e endpoint IPC próprios. As capabilities solicitadas são limitadas pelas capabilities do pai; o kernel também valida a árvore e a máscara de destinos. Threads criadas pelo processo compartilham o espaço de endereços do processo, usando as syscalls 54–56 já existentes.

## Comunicação entre aplicativos

O runtime usa o IPC do kernel já existente: `SYS_SEND` (14) e `SYS_RECV` (15). `AppManager::send_to(pid, kind, payload)` resolve o PID para o endpoint atribuído pelo kernel. O kernel carimba o remetente e valida a máscara de destinos; payload segue limitado pelo ABI IPC existente.

## Encerramento

`SYS_TERMINATE` (59) aceita PID e código de saída. Apenas um ancestral estrito pode encerrar o processo. O kernel sinaliza a morte, interrompe as threads do processo e de seus descendentes e libera recursos no fluxo normal de reap: descritores, IPC, DMA e espaço de endereços. `AppManager::terminate` expõe essa operação ao runtime.

## Limitações desta etapa

- Os pacotes `.fer` devem ser copiados previamente para o VFS, por exemplo `/apps/video.fer`; a ISO ainda não instala os pacotes automaticamente no NextFS.
- O runtime e o carregador já suportam processos independentes, mas a migração dos módulos Música, Vídeo, Monitor e demais apps internos da GUI para binários `.fer` individuais ainda é trabalho separado.
- O buffer passado a `spawn_image` deve permanecer imutável até o syscall retornar.
