//! Catálogo único das syscalls do FerOS (ABI v1).
//!
//! C15: os números e as capabilities ficavam duplicados no kernel
//! (`kernel/src/syscall`), no runtime Ring 3 (`system/runtime/fer-rt/src/abi.rs`)
//! e nas constantes `.equ` de `kernel/src/syscall/user.S`. Agora este módulo é a
//! fonte: o kernel e o `fer-rt` reexportam daqui, e um teste do kernel confere o
//! `user.S` contra esta tabela.
//!
//! Convenção (instrução `SYSCALL`, estilo Linux x86_64): RAX = número;
//! argumentos em RDI, RSI, RDX, R10, R8, R9; retorno em RAX (`>= 0` sucesso,
//! `-errno` erro). Números nunca são reaproveitados.

pub use cap::*;
pub use nr::*;

/// Números das syscalls.
pub mod nr {
    // ───────────────────────────── números ─────────────────────────────

    /// exit(code)
    pub const SYS_EXIT: u64 = 1;
    /// write(fd, buf, len) -> bytes
    pub const SYS_WRITE: u64 = 2;
    /// read(fd, buf, len) -> bytes (0 = EOF)
    pub const SYS_READ: u64 = 3;
    /// open(path, path_len, flags) -> fd
    pub const SYS_OPEN: u64 = 4;
    /// close(fd)
    pub const SYS_CLOSE: u64 = 5;
    /// lseek(fd, offset: i64, whence) -> nova posicao
    pub const SYS_LSEEK: u64 = 6;
    /// stat(path, path_len, out: *mut Stat)
    pub const SYS_STAT: u64 = 7;
    /// fstat(fd, out: *mut Stat)
    pub const SYS_FSTAT: u64 = 8;
    /// readdir(path, path_len, out: *mut DirEntry, start, max) -> n
    pub const SYS_READDIR: u64 = 9;
    /// mkdir(path, path_len)
    pub const SYS_MKDIR: u64 = 10;
    /// unlink(path, path_len)
    pub const SYS_UNLINK: u64 = 11;
    /// rmdir(path, path_len)
    pub const SYS_RMDIR: u64 = 12;
    /// getpid() -> pid
    pub const SYS_GETPID: u64 = 13;
    /// send(dest, kind, buf, len<=64) -> 0   (nao bloqueia)
    pub const SYS_SEND: u64 = 14;
    /// recv(out: *mut [u8;72], flags) -> len do payload (bloqueia)
    pub const SYS_RECV: u64 = 15;
    /// fb_info(out: *mut FbDesc[32]) -> 0            (CAP_FB)
    pub const SYS_FB_INFO: u64 = 16;
    /// input_poll(out: *mut [u8;8], max<=32) -> n   (CAP_INPUT)
    pub const SYS_INPUT_POLL: u64 = 17;
    /// time_ms() -> ms desde o boot (resolucao de 1 ms desde a C3.130; antes 10 ms)
    pub const SYS_TIME_MS: u64 = 18;
    /// sleep_ms(ms<=60000) -> 0; 0 = ceder a CPU
    pub const SYS_SLEEP_MS: u64 = 19;
    /// wall_time() -> segundos Unix do RTC (tratado como UTC) ou -ENODEV
    pub const SYS_WALL_TIME: u64 = 20;
    /// spawn(prog, caps, dest_mask) -> (endpoint<<32)|pid  (CAP_SPAWN)
    pub const SYS_SPAWN: u64 = 21;
    /// cap_revoke(pid, caps) -> 0   (CAP_SPAWN; pid = descendente)
    pub const SYS_CAP_REVOKE: u64 = 22;
    /// caps() -> mascara de capabilities do proprio processo
    pub const SYS_CAPS: u64 = 23;
    /// power(op) op: 1=desligar 2=reiniciar; nao retorna em sucesso (CAP_POWER)
    pub const SYS_POWER: u64 = 24;
    /// io_in(port, width 1|2|4) -> valor            (CAP_IO, so portas da lista)
    pub const SYS_IO_IN: u64 = 25;
    /// io_out(port, width, valor) -> 0               (CAP_IO)
    pub const SYS_IO_OUT: u64 = 26;
    /// io_ins(port, buf, palavras<=256) -> 0  (insw)   (CAP_IO, so a porta de dados ATA)
    pub const SYS_IO_INS: u64 = 27;
    /// io_outs(port, buf, palavras<=256) -> 0 (outsw)  (CAP_IO)
    pub const SYS_IO_OUTS: u64 = 28;
    /// drv_wait(status, req_buf) -> 0: entrega o resultado e espera o proximo pedido (driver de disco)
    pub const SYS_DRV_WAIT: u64 = 29;
    /// pci_find(vendor, device, indice) -> bdf  (CAP_PCI, so dispositivos da lista `pci::ALLOWED`)
    pub const SYS_PCI_FIND: u64 = 30;
    /// pci_cfg(bdf, off) -> dword da configuracao PCI (so leitura)  (CAP_PCI)
    pub const SYS_PCI_CFG: u64 = 31;
    /// mmio_map(bdf, bar) -> endereco virtual da BAR (sem cache)       (CAP_PCI)
    pub const SYS_MMIO_MAP: u64 = 32;
    /// dma_alloc(paginas, ptr_fisico_out) -> vaddr   (CAP_DMA)
    pub const SYS_DMA_ALLOC: u64 = 33;
    /// pci_busmaster(bdf, ligar) -> 0  (CAP_DMA, so dispositivos com `dma`)
    pub const SYS_PCI_BUSMASTER: u64 = 34;
    /// pci_wake(bdf) -> estado de energia anterior (CAP_PCI, so controladores I2C e o HD Audio 9D71 da lista com `wake`)
    pub const SYS_PCI_WAKE: u64 = 35;
    /// pci_enum(indice) -> bdf<<48 | classe<<32 | device<<16 | vendor (so diagnostico; CAP_PCI)
    pub const SYS_PCI_ENUM: u64 = 36;
    /// acpi_list(indice) -> assinatura(32 bits) | tamanho<<32 da tabela ACPI, ou -ENODEV (so leitura; CAP_PCI)
    pub const SYS_ACPI_LIST: u64 = 37;
    /// acpi_read(indice, offset, buf, len<=4096) -> bytes copiados (so leitura; CAP_PCI)
    pub const SYS_ACPI_READ: u64 = 38;
    /// acpi_mem(endereco fisico, buf, len<=4096) -> bytes copiados, ou -EINVAL se a faixa NAO estiver inteira numa regiao ACPI mapeada (so leitura; CAP_PCI)
    pub const SYS_ACPI_MEM: u64 = 39;
    /// acpi_io(porta, largura|escrita<<8, valor) -> valor lido; so EC e blocos PM1/GPE da FADT, escrita so em STATUS (CAP_PCI)
    pub const SYS_ACPI_IO: u64 = 40;
    /// acpi_mmio(endereco, escrita | largura<<8, valor) -> valor; janelas ACPI restritas (CAP_PCI)
    pub const SYS_ACPI_MMIO: u64 = 41;
    /// pci_aspm_off(bdf) -> Link Control anterior; desliga L0s/L1 do enlace (CAP_PCI, so dispositivos da lista com `dma`)
    pub const SYS_PCI_ASPM_OFF: u64 = 42;
    /// vtd_read(seletor, out_u64) -> 0; lê registrador whitelist de DRHD include_all validada, somente leitura (CAP_PCI)
    pub const SYS_VTD_READ: u64 = 43;
    /// boot_mmap_count() -> quantidade de entradas Multiboot2 (CAP_BOOTMAP, somente leitura)
    pub const SYS_BOOT_MMAP_COUNT: u64 = 44;
    /// boot_mmap_entry(indice, out[24]) -> base,len,tipo (CAP_BOOTMAP, somente leitura)
    pub const SYS_BOOT_MMAP_ENTRY: u64 = 45;
    /// boot_mmap_audit(out[32]) -> metadados estruturais C3.75 (CAP_BOOTMAP, somente leitura)
    pub const SYS_BOOT_MMAP_AUDIT: u64 = 46;
    /// boot_mmap_unknown(indice, out[32]) -> campos brutos de tipo desconhecido (CAP_BOOTMAP, somente leitura)
    pub const SYS_BOOT_MMAP_UNKNOWN: u64 = 47;
    /// boot_efi_mmap_audit(out[64]) -> snapshot EFI mmap (CAP_BOOTMAP, somente leitura)
    pub const SYS_BOOT_EFI_MMAP_AUDIT: u64 = 48;
    /// pci_command_audit(bdf) -> COMMAND[15:0] de qualquer função presente; somente leitura fixa (CAP_PCI)
    pub const SYS_PCI_COMMAND_AUDIT: u64 = 49;
    /// vtd_unit_read(indice_DRHD_segment0, seletor, out_u64); leitura RO de qualquer DRHD validada (CAP_PCI)
    pub const SYS_VTD_UNIT_READ: u64 = 50;
    /// C3.126: shm_alloc(paginas, ptr_fisico_out) -> vaddr  (CAP_DMA): paginas contiguas mapeadas no chamador E no pai, no
    /// mesmo endereco (superficies de video do FerMedia). Ver `shm.rs`.
    pub const SYS_SHM_ALLOC: u64 = 51;
    /// C3.130: liga a interrupcao (MSI) de um dispositivo de video da lista para este processo: irq_attach(bdf) -> 0.
    /// So placa de video Intel (classe 03); CAP_PCI e CAP_DMA. Um dono por vez.
    pub const SYS_IRQ_ATTACH: u64 = 52;
    /// C3.130: irq_wait(ms<=1000) -> 1 se a interrupcao chegou (ja estava pendente ou acordou por ela), 0 se o prazo venceu.
    /// Dorme de verdade (o processador fica para outro processo ou no `hlt`) em vez de girar `sleep_ms(0)`.
    pub const SYS_IRQ_WAIT: u64 = 53;
    /// C3.134: threads. thread_spawn(rip, rsp, arg) -> tid: nova linha de execucao NO MESMO processo (mesma memoria,
    /// descritores e capabilities), comecando em `rip` com a pilha `rsp` (o chamador a reserva) e `rdi = arg`.
    pub const SYS_THREAD_SPAWN: u64 = 54;
    /// thread_exit(codigo): termina so a thread chamadora (na principal, termina o processo, como `exit`).
    pub const SYS_THREAD_EXIT: u64 = 55;
    /// thread_join(tid) -> codigo da thread que terminou; -EAGAIN (-11) se ainda roda; -ESRCH (-3) se nao existe.
    pub const SYS_THREAD_JOIN: u64 = 56;
    /// C3.148: suspende o contexto do disk-svc ate a conclusao IRQ14 da requisicao ATA ativa.
    pub const SYS_DRV_IRQ_WAIT: u64 = 57;
    /// C3.158: spawn_image(ptr, len, caps, dest_mask) cria processo a partir de bytes lidos do VFS.
    pub const SYS_SPAWN_IMAGE: u64 = 58;
    /// C3.158: terminate(pid, exit_code) encerra um descendente de forma controlada.
    pub const SYS_TERMINATE: u64 = 59;
    /// C3.163: cria buffer gráfico compartilhado com o processo-pai (sem endereço físico e sem CAP_DMA).
    pub const SYS_APP_SURFACE_ALLOC: u64 = 60;
    pub const SYS_APP_SURFACE_VALIDATE: u64 = 61;
    /// create_sem(count, nome, nome_len, flags) -> id do semaforo (flags: 0x1000 = mutex com heranca de prioridade).
    pub const SYS_CREATE_SEM: u64 = 62;
    /// delete_sem(id) -> 0. Quem esperava acorda com -1001 (B_BAD_SEM_ID).
    pub const SYS_DELETE_SEM: u64 = 63;
    /// acquire_sem_etc(id, unidades, flags, prazo_us) -> 0 | -11 (sem espera) | -110 (tempo esgotado) | -1001.
    pub const SYS_ACQUIRE_SEM: u64 = 64;
    /// release_sem_etc(id, unidades, flags) -> 0 (flags: 0x2 = B_DO_NOT_RESCHEDULE).
    pub const SYS_RELEASE_SEM: u64 = 65;
    /// get_sem_count(id) -> livres - pedidas por quem espera.
    pub const SYS_GET_SEM_COUNT: u64 = 66;
    /// create_port(capacidade, nome, nome_len) -> id da porta.
    pub const SYS_CREATE_PORT: u64 = 67;
    pub const SYS_DELETE_PORT: u64 = 68;
    pub const SYS_CLOSE_PORT: u64 = 69;
    /// write_port_etc(id, codigo, buf, len<=1024, flags, prazo_us) -> 0.
    pub const SYS_WRITE_PORT: u64 = 70;
    /// read_port_etc(id, *codigo, buf, tamanho, flags, prazo_us) -> tamanho da mensagem (copia o que couber).
    pub const SYS_READ_PORT: u64 = 71;
    /// port_info(id, qual, flags, prazo): qual 0 = mensagens na fila, 1 = capacidade, 2 = port_buffer_size_etc.
    pub const SYS_PORT_INFO: u64 = 72;
    pub const SYS_FIND_PORT: u64 = 73;
    /// create_area(nome, nome_len, paginas, protecao, *endereco) -> id da area.
    pub const SYS_CREATE_AREA: u64 = 74;
    /// clone_area(nome, nome_len, id_origem, protecao, *[endereco, paginas]) -> id do clone.
    pub const SYS_CLONE_AREA: u64 = 75;
    pub const SYS_DELETE_AREA: u64 = 76;
    pub const SYS_AREA_FOR: u64 = 77;
    /// system_time() -> microssegundos desde o boot.
    pub const SYS_SYSTEM_TIME: u64 = 78;
    /// snooze_until(instante_us, flags) -> 0 (instante absoluto em system_time).
    pub const SYS_SNOOZE_UNTIL: u64 = 79;
    /// set_thread_priority(tid ou 0, prioridade 0..=120 ou -1 = so consultar) -> prioridade anterior.
    pub const SYS_SET_THREAD_PRIORITY: u64 = 80;
    /// time_source(op, a, b, c, d): 0 criar(nome, len) | 1 publicar(id, perf, real, drift|ligado<<32) | 2 agora(id) |
    /// 3 instante real de um tempo de apresentacao(id, perf) | 4 apagar(id).
    pub const SYS_TIME_SOURCE: u64 = 81;
    /// C3.188: app_surface_release(va) -> 0. O pai (a interface, CAP_FB) larga a superficie de um filho que acabou: desmapeia
    /// dela e, se o filho ja morreu, devolve os frames. Antes a interface ficava dona para sempre: cada vez que um app
    /// separado era encerrado e aberto de novo, 14 MiB contiguos e uma das 64 vagas de memoria compartilhada se perdiam.
    pub const SYS_APP_SURFACE_RELEASE: u64 = 82;
    /// C17: blk_info(dev, buf, len) -> setores do disco `dev` (0 mestre, 1 escravo do ATA primario). Se `len >= 41`,
    /// `buf` recebe o modelo (40 bytes ASCII) e um byte de flags (bit 0: a raiz montada mora neste disco). Sem disco:
    /// -ENODEV. Exige `CAP_BLOCK`.
    pub const SYS_BLK_INFO: u64 = 83;
    /// C17: blk_io(op, dev, lba, buf, setores) -> 0. op 0 ler, 1 gravar (sem FLUSH CACHE), 2 FLUSH CACHE. Ate 128
    /// setores por chamada. Gravar na faixa da raiz montada devolve -EBUSY. Exige `CAP_BLOCK`.
    pub const SYS_BLK_IO: u64 = 84;
    /// C17: boot_info(buf, len) -> bytes. Texto `chave=valor` por linha: `live` (0/1), `slot` (A, B ou -), `trial`
    /// (0/1), `root` (nextfs-gpt, nextfs-disco ou ram), `cmdline`.
    pub const SYS_BOOT_INFO: u64 = 85;
    /// C17: module_info(indice, buf, len) -> tamanho do modulo `indice` que o GRUB carregou; `buf` recebe o nome
    /// (ultima palavra da linha `module2`). Depois do ultimo: -ENOENT. Exige `CAP_BLOCK` (o Instalador copia a midia).
    pub const SYS_MODULE_INFO: u64 = 86;
    /// C17: module_read(indice, deslocamento, buf, len) -> bytes copiados do modulo. Exige `CAP_BLOCK`.
    pub const SYS_MODULE_READ: u64 = 87;

    /// C18: lat_read(buf, len, desde) -> bytes. As ultimas latencias que passaram do limite (trabalhador de arquivos,
    /// trava global, semaforos, portas), uma por linha: `numero<TAB>texto`, so as de numero maior que `desde`.
    /// Diagnostico, sem capability.
    pub const SYS_LAT_READ: u64 = 88;

    /// C21: proc_status(pid) -> 0 se o processo é um descendente vivo do chamador; ESRCH se terminou (ou nunca foi
    /// dele). Os pids não se repetem, então ESRCH para um filho que o chamador criou = ele caiu ou saiu. Para os
    /// supervisores recriarem serviços que caíram. Precisa de CAP_SPAWN.
    pub const SYS_PROC_STATUS: u64 = 89;

    /// C22.9: cpu_stats(buf[128]) -> 0. Diagnóstico do processador para o Monitor, sem capability (só leitura):
    /// `flags u32 | base_mhz u32 | max_mhz u32 | cur_mhz u32 | therm u64 | pkg_therm u64 | tsc u64 | cpus u32 | modo u32 |
    /// ocioso[8] u64 (TSC no hlt, por processador) | pedido u64 | smp u32 (motivo, MADT, pedidos, APIC id) | 0 u32`.
    pub const SYS_CPU_STATS: u64 = 90;
    /// C22.9: proc_cpu(buf, len) -> n. Tempo de processador de cada processo vivo, sem capability (só leitura): `n`
    /// entradas de 32 bytes `pid u32 | 0 u32 | µs u64 | nome[16]`.
    pub const SYS_PROC_CPU: u64 = 91;
    /// C22.9: pci_hda_snoop(bdf) -> tcsel_antigo | devc_antigo << 8. Exige CAP_PCI; só controladores HD Audio Intel da
    /// lista com DMA. Zera os bits 2:0 do TCSEL (0x44) e o "no snoop" (bit 11 do DEVC, 0x78), como o Linux: som sem
    /// chiado nem estalos de memória lida fora do cache.
    pub const SYS_PCI_HDA_SNOOP: u64 = 92;

    /// C22.9: cpu_idle(buf: *mut [u8; 80]) -> 0. O repouso dos processadores: modo (hlt/MWAIT), dica, flags, tabela
    /// do CPUID.05H:EDX, TSC e a residência do pacote em C2/C3/C6/C7/C8/C9/C10 (ciclos do TSC; 0 = sem o contador).
    pub const SYS_CPU_IDLE: u64 = 93;

    /// C25: power_hint(h) -> dica anterior. Com `h = u64::MAX` só lê (qualquer processo; os serviços leem a cada volta
    /// para dormir mais com a tela apagada). Trocar exige CAP_POWER (a interface). Bits: 0 tela apagada, 1 na bateria,
    /// 5:4 modo (0 equilibrado, 1 desempenho, 2 economia). O kernel ajusta o EPP do HWP e a grade de acordadas.
    pub const SYS_POWER_HINT: u64 = 94;
    /// C25: energy(buf[64]) -> 0. Energia para o Monitor, sem capability (só leitura): `dica u32 | flags u32 (bit 0 RAPL,
    /// bit 1 PS/2) | acordadas u64 | tsc u64 | unidade u32 | EPP u32 | pacote u64 | núcleos u64 | gráficos u64 |
    /// trocas da dica u32 | 0 u32`. Os contadores de energia são os brutos de 32 bits do RAPL.
    pub const SYS_ENERGY: u64 = 95;
    /// C27: enviar(destino, tipo, dados, tamanho, pista) -> 0. Como `SYS_SEND`, mas escolhe a pista (`rodovia::*`):
    /// ida (comando), ida esperando resposta (reserva um lugar na volta de quem pede), volta (evento) ou volta-resposta
    /// (usa a reserva: nunca acha a fila cheia). Nunca bloqueia: sem lugar, `-EAGAIN` na hora.
    pub const SYS_RODOVIA_ENVIAR: u64 = 96;
    /// C27: receber(msg[72], pistas, prazo_us) -> tamanho. `pistas`: `rodovia::R_*` (sem ida nem volta = as duas, a volta
    /// primeiro). Esperar acorda com mensagem em QUALQUER pista (como um epoll) e só vale com as duas pistas; `prazo_us`
    /// 0 = sem prazo; vencido = `-ETIMEDOUT` (-110). O byte 7 da mensagem diz a pista em que ela veio.
    pub const SYS_RODOVIA_RECEBER: u64 = 97;

    /// Maior número de syscall definido (para tabelas de despacho e testes).
    pub const SYS_MAX: u64 = 97;

    /// Todos os números com o nome, em ordem crescente (diagnóstico e testes de consistência).
    pub const ALL: &[(&str, u64)] = &[
        ("SYS_EXIT", SYS_EXIT),
        ("SYS_WRITE", SYS_WRITE),
        ("SYS_READ", SYS_READ),
        ("SYS_OPEN", SYS_OPEN),
        ("SYS_CLOSE", SYS_CLOSE),
        ("SYS_LSEEK", SYS_LSEEK),
        ("SYS_STAT", SYS_STAT),
        ("SYS_FSTAT", SYS_FSTAT),
        ("SYS_READDIR", SYS_READDIR),
        ("SYS_MKDIR", SYS_MKDIR),
        ("SYS_UNLINK", SYS_UNLINK),
        ("SYS_RMDIR", SYS_RMDIR),
        ("SYS_GETPID", SYS_GETPID),
        ("SYS_SEND", SYS_SEND),
        ("SYS_RECV", SYS_RECV),
        ("SYS_FB_INFO", SYS_FB_INFO),
        ("SYS_INPUT_POLL", SYS_INPUT_POLL),
        ("SYS_TIME_MS", SYS_TIME_MS),
        ("SYS_SLEEP_MS", SYS_SLEEP_MS),
        ("SYS_WALL_TIME", SYS_WALL_TIME),
        ("SYS_SPAWN", SYS_SPAWN),
        ("SYS_CAP_REVOKE", SYS_CAP_REVOKE),
        ("SYS_CAPS", SYS_CAPS),
        ("SYS_POWER", SYS_POWER),
        ("SYS_IO_IN", SYS_IO_IN),
        ("SYS_IO_OUT", SYS_IO_OUT),
        ("SYS_IO_INS", SYS_IO_INS),
        ("SYS_IO_OUTS", SYS_IO_OUTS),
        ("SYS_DRV_WAIT", SYS_DRV_WAIT),
        ("SYS_PCI_FIND", SYS_PCI_FIND),
        ("SYS_PCI_CFG", SYS_PCI_CFG),
        ("SYS_MMIO_MAP", SYS_MMIO_MAP),
        ("SYS_DMA_ALLOC", SYS_DMA_ALLOC),
        ("SYS_PCI_BUSMASTER", SYS_PCI_BUSMASTER),
        ("SYS_PCI_WAKE", SYS_PCI_WAKE),
        ("SYS_PCI_ENUM", SYS_PCI_ENUM),
        ("SYS_ACPI_LIST", SYS_ACPI_LIST),
        ("SYS_ACPI_READ", SYS_ACPI_READ),
        ("SYS_ACPI_MEM", SYS_ACPI_MEM),
        ("SYS_ACPI_IO", SYS_ACPI_IO),
        ("SYS_ACPI_MMIO", SYS_ACPI_MMIO),
        ("SYS_PCI_ASPM_OFF", SYS_PCI_ASPM_OFF),
        ("SYS_VTD_READ", SYS_VTD_READ),
        ("SYS_BOOT_MMAP_COUNT", SYS_BOOT_MMAP_COUNT),
        ("SYS_BOOT_MMAP_ENTRY", SYS_BOOT_MMAP_ENTRY),
        ("SYS_BOOT_MMAP_AUDIT", SYS_BOOT_MMAP_AUDIT),
        ("SYS_BOOT_MMAP_UNKNOWN", SYS_BOOT_MMAP_UNKNOWN),
        ("SYS_BOOT_EFI_MMAP_AUDIT", SYS_BOOT_EFI_MMAP_AUDIT),
        ("SYS_PCI_COMMAND_AUDIT", SYS_PCI_COMMAND_AUDIT),
        ("SYS_VTD_UNIT_READ", SYS_VTD_UNIT_READ),
        ("SYS_SHM_ALLOC", SYS_SHM_ALLOC),
        ("SYS_IRQ_ATTACH", SYS_IRQ_ATTACH),
        ("SYS_IRQ_WAIT", SYS_IRQ_WAIT),
        ("SYS_THREAD_SPAWN", SYS_THREAD_SPAWN),
        ("SYS_THREAD_EXIT", SYS_THREAD_EXIT),
        ("SYS_THREAD_JOIN", SYS_THREAD_JOIN),
        ("SYS_DRV_IRQ_WAIT", SYS_DRV_IRQ_WAIT),
        ("SYS_SPAWN_IMAGE", SYS_SPAWN_IMAGE),
        ("SYS_TERMINATE", SYS_TERMINATE),
        ("SYS_APP_SURFACE_ALLOC", SYS_APP_SURFACE_ALLOC),
        ("SYS_APP_SURFACE_VALIDATE", SYS_APP_SURFACE_VALIDATE),
        ("SYS_CREATE_SEM", SYS_CREATE_SEM),
        ("SYS_DELETE_SEM", SYS_DELETE_SEM),
        ("SYS_ACQUIRE_SEM", SYS_ACQUIRE_SEM),
        ("SYS_RELEASE_SEM", SYS_RELEASE_SEM),
        ("SYS_GET_SEM_COUNT", SYS_GET_SEM_COUNT),
        ("SYS_CREATE_PORT", SYS_CREATE_PORT),
        ("SYS_DELETE_PORT", SYS_DELETE_PORT),
        ("SYS_CLOSE_PORT", SYS_CLOSE_PORT),
        ("SYS_WRITE_PORT", SYS_WRITE_PORT),
        ("SYS_READ_PORT", SYS_READ_PORT),
        ("SYS_PORT_INFO", SYS_PORT_INFO),
        ("SYS_FIND_PORT", SYS_FIND_PORT),
        ("SYS_CREATE_AREA", SYS_CREATE_AREA),
        ("SYS_CLONE_AREA", SYS_CLONE_AREA),
        ("SYS_DELETE_AREA", SYS_DELETE_AREA),
        ("SYS_AREA_FOR", SYS_AREA_FOR),
        ("SYS_SYSTEM_TIME", SYS_SYSTEM_TIME),
        ("SYS_SNOOZE_UNTIL", SYS_SNOOZE_UNTIL),
        ("SYS_SET_THREAD_PRIORITY", SYS_SET_THREAD_PRIORITY),
        ("SYS_TIME_SOURCE", SYS_TIME_SOURCE),
        ("SYS_APP_SURFACE_RELEASE", SYS_APP_SURFACE_RELEASE),
        ("SYS_BLK_INFO", SYS_BLK_INFO),
        ("SYS_BLK_IO", SYS_BLK_IO),
        ("SYS_BOOT_INFO", SYS_BOOT_INFO),
        ("SYS_MODULE_INFO", SYS_MODULE_INFO),
        ("SYS_MODULE_READ", SYS_MODULE_READ),
        ("SYS_LAT_READ", SYS_LAT_READ),
        ("SYS_PROC_STATUS", SYS_PROC_STATUS),
        ("SYS_CPU_STATS", SYS_CPU_STATS),
        ("SYS_PROC_CPU", SYS_PROC_CPU),
        ("SYS_PCI_HDA_SNOOP", SYS_PCI_HDA_SNOOP),
        ("SYS_CPU_IDLE", SYS_CPU_IDLE),
        ("SYS_POWER_HINT", SYS_POWER_HINT),
        ("SYS_ENERGY", SYS_ENERGY),
        ("SYS_RODOVIA_ENVIAR", SYS_RODOVIA_ENVIAR),
        ("SYS_RODOVIA_RECEBER", SYS_RODOVIA_RECEBER),
    ];
}

/// Bits de capability.
pub mod cap {
    // ─────────────────────────── capabilities ───────────────────────────
    // Máscara de 32 bits delegada no `spawn` e revogável com `cap_revoke`.

    /// Capabilities de processo. Sem `CAP_FS` o processo nao alcanca o sistema de arquivos
    /// (open/stat/readdir/mkdir/unlink/rmdir => -EACCES); sem `CAP_IPC`, send/recv => -EACCES.
    pub const CAP_FS: u32 = 1 << 0;
    pub const CAP_IPC: u32 = 1 << 1;
    /// `CAP_FB`: pode pedir o descritor do framebuffer (que o kernel mapeia no processo ao criar).
    /// `CAP_INPUT`: pode ler eventos de teclado e mouse.
    pub const CAP_FB: u32 = 1 << 2;
    pub const CAP_INPUT: u32 = 1 << 3;
    /// `CAP_SPAWN`: pode criar filhos (`spawn`) e revogar capabilities de descendentes (`cap_revoke`).
    pub const CAP_SPAWN: u32 = 1 << 4;
    /// `CAP_POWER`: pode desligar ou reiniciar a maquina (`power`).
    pub const CAP_POWER: u32 = 1 << 5;
    /// Acesso a portas de E/S, SO as da lista `io_port_allowed` (disco ATA primario). Delegavel como as demais.
    pub const CAP_IO: u32 = 1 << 6;
    /// Achar dispositivos PCI da lista e mapear BARs de memoria deles (`pci_find`, `pci_cfg`, `mmio_map`). Delegavel.
    pub const CAP_PCI: u32 = 1 << 7;
    /// DMA: buffers contiguos + bus-master do dispositivo permitido. SEM IOMMU, quem tem isto alcanca toda a RAM via o dispositivo: so p/ driver de rede de confianca.
    pub const CAP_DMA: u32 = 1 << 8;
    /// Snapshot Multiboot2 do boot, somente leitura; não concede acesso PCI/MMIO/DMA.
    pub const CAP_BOOTMAP: u32 = 1 << 9;
    /// C3.163: permite ao app pedir uma superfície de pixels compartilhada com a GUI-pai; não concede DMA/framebuffer.
    pub const CAP_APP_SURFACE: u32 = 1 << 10;
    /// C17: discos inteiros (`blk_info`/`blk_io`) e os modulos da midia de boot (`module_info`/`module_read`): so a
    /// interface (o Instalador). Nunca grava na faixa da raiz montada.
    pub const CAP_BLOCK: u32 = 1 << 11;
    /// C19: controladores de disco liberados pela CLASSE PCI (NVMe, SD Host): mapear a BAR, bus-master, acordar. So o
    /// driver de disco (o kernel o da no boot); fica fora de `CAP_MASK`, entao nenhum `spawn` o delega.
    pub const CAP_DISKHW: u32 = 1 << 12;
    /// C22.8: **sandbox** (navegador). Sem `CAP_FS`, os caminhos só valem dentro de `/cache/` (respostas da rede,
    /// corpo de pedidos, console do JS): nada de `/config` (senha do Wi-Fi), arquivos da pessoa ou do sistema. E os
    /// objetos do Kernel Kit (portas, semáforos, áreas) só os do próprio processo: não acha nem escreve nas portas de
    /// outro, não clona área de outro.
    pub const CAP_SANDBOX: u32 = 1 << 13;
    pub const CAP_ALL: u32 = CAP_FS | CAP_IPC;
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_are_unique_and_sorted() {
        for w in ALL.windows(2) {
            assert!(w[0].1 < w[1].1, "{} e {} fora de ordem ou repetidos", w[0].0, w[1].0);
        }
        assert_eq!(ALL.last().unwrap().1, SYS_MAX);
    }

    #[test]
    fn capability_bits_do_not_overlap() {
        let caps = [CAP_FS, CAP_IPC, CAP_FB, CAP_INPUT, CAP_SPAWN, CAP_POWER, CAP_IO, CAP_PCI, CAP_DMA, CAP_BOOTMAP, CAP_APP_SURFACE, CAP_BLOCK];
        let mut seen = 0u32;
        for c in caps {
            assert_eq!(c.count_ones(), 1);
            assert_eq!(seen & c, 0);
            seen |= c;
        }
        assert_eq!(CAP_ALL, CAP_FS | CAP_IPC);
    }
}
