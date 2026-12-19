//! Política de exceções e interrupções (`exception_dispatch`): Ring 3 => mata o processo e segue;
//! kernel => pânico com dump; timer, IPIs, vigias e IRQs de dispositivos.

use super::*;

/// Politica de excecoes: Ring 3 => mata o processo e continua; kernel => panic com dump.
#[unsafe(no_mangle)]
pub extern "C" fn exception_dispatch(f: &mut TrapFrame) -> *mut TrapFrame {
    let v = f.vector as usize;
    // C27.4: NMI (a LINT1 do processador de boot fica em NMI, como no Linux). No aparelho ela pode vir do chipset sem
    // ser um defeito do kernel: conta e segue. So atomicos: pode chegar antes do SWAPGS da entrada de syscall.
    if v == 2 { NMIS.fetch_add(1, Ordering::Relaxed); return f as *mut TrapFrame; }
    // C3.129: o PIT (vetor 32) so chega no BSP e e o relogio do sistema; os APs tem o timer da APIC local (VEC_TIMER).
    if v == WATCHDOG_VECTOR as usize || v == crate::sched::smp::VEC_TIMER as usize {
        let tickless = crate::arch::x86_64::smp_hw::tickless();
        if v == WATCHDOG_VECTOR as usize {
            crate::diag::benchmark::record_irq0_entry();
            unsafe { arch::eoi_master(); }
            TICKS.fetch_add(1, Ordering::Relaxed);
        } else {
            crate::arch::x86_64::smp_hw::eoi();
            if tickless { crate::arch::x86_64::smp_hw::note_fire(); }
        }
        // C3.133: com o relogio sob demanda, o disparo de QUALQUER processador confere os despertares (o PIT esta desligado)
        if v == WATCHDOG_VECTOR as usize || tickless {
            // C3.130: um dorminhoco venceu: acorda um ocioso agora (com precisao de 1 ms), uma vez por vencimento.
            if GROUP_ACTIVE.load(Ordering::Relaxed) && now_ms() >= NEXT_WAKE_IA_MS.load(Ordering::Acquire) {
                // C3.131: a interface acordou: toma um processador agora (o proprio BSP, se ele roda processo de fundo)
                NEXT_WAKE_IA_MS.store(u64::MAX, Ordering::Release);
                make_room_for_interactive();
            }
            if GROUP_ACTIVE.load(Ordering::Relaxed) && now_ms() >= NEXT_WAKE_MS.load(Ordering::Acquire) {
                NEXT_WAKE_MS.store(u64::MAX, Ordering::Release);
                // C22.9: acorda um processador em que o dorminhoco pode rodar (o som só roda no dos drivers)
                crate::arch::x86_64::smp_hw::wake_for_mask(NEXT_WAKE_CPUS.load(Ordering::Acquire));
            }
        }
        let me = arch::cpu();
        unsafe {
            // Apenas atomicos: a IRQ nao acessa Sched nem PROCS mutaveis. Matar ou preemptar exige a trava global
            // (o laco do escalonador roda com ela); se outro processador a tem, fica para o proximo tick.
            // C3.133: sob demanda, o quantum e um instante (QUANTUM_END); com o PIT, conta ticks
            let quantum_expired = f.cs & 3 == 3 && if tickless { IRQ_STATE.current_slot().is_some() && ticks() >= QUANTUM_END[me].load(Ordering::Relaxed) } else { IRQ_STATE.tick_request().is_reschedule() };
            let slot = *CUR.get();
            let kill = if f.cs & 3 == 3 && slot < MAX_PROCS { KILL_REQ[slot].load(Ordering::Acquire) } else { 0 };
            if kill != 0 && BKL.try_acquire(me) { finish_current(RunResult::Faulted(kill)); }
            if f.cs & 3 == 3 && ticks() >= *DEADLINE.get() && BKL.try_acquire(me) {
                kprintln!("[WATCHDOG] Processo excedeu {} ticks de CPU (rip={:#x}) -> encerrado", WATCHDOG_TICKS, f.rip);
                finish_current(RunResult::Faulted(WATCHDOG_VECTOR));
            }
            // C3.123: preempcao. So um processo do grupo (o driver de disco limpa IRQ_STATE e usa DRV_SLOT), so vindo de
            // Ring 3, so com o quantum vencido. A IRQ guarda o quadro no banco do slot (memoria do kernel, sem PROCS/Sched)
            // e sai pelo mesmo caminho do watchdog; o laco do escalonador converte o quadro e escolhe o proximo.
            let group = IRQ_STATE.current_slot().filter(|&s| s == *CUR.get() && s < MAX_PROCS);
            if let Some(slot) = group {
                // C3.131: quantum vencido OU a interface pediu este processador
                let wanted = quantum_expired || PREEMPT_REQ[me].load(Ordering::Acquire);
                if should_preempt(PREEMPT_ENABLED.load(core::sync::atomic::Ordering::Relaxed), f.cs & 3 == 3, true, wanted) && BKL.try_acquire(me) {
                    if !quantum_expired { IA_PREEMPTS.fetch_add(1, Ordering::Relaxed); }
                    PREEMPT_REQ[me].store(false, Ordering::Release);
                    let _ = arch::save_user_trap_frame(slot, f as *const TrapFrame);
                    IRQ_STATE.note_preemption();
                    arch::resume_kernel(RAW_PREEMPT);
                }
            }
        }
        // C3.4: persiste o quadro completo por slot antes de sair da ISR.
        // O banco fica em memoria do kernel e nao depende da pilha temporaria
        // de entrada; ainda restauramos a propria tarefa (sem preempcao).
        if f.from_user() {
            if let Some(slot) = IRQ_STATE.current_slot() {
                let _saved = unsafe { arch::save_user_trap_frame(slot, f as *const TrapFrame) };
                // So devolve o snapshot depois de validar alinhamento e retorno Ring 3.
                if let Some(saved) = unsafe { arch::validated_user_trap_frame(slot) } {
                    arm_timer();
                    return saved;
                }
            }
        }
        arm_timer(); // C3.133: o proximo disparo deste processador
        return f as *mut TrapFrame;
    }
    if v == crate::sched::smp::VEC_KICK as usize {
        crate::arch::x86_64::smp_hw::eoi();
        // C3.131: "acorde" chegando com um processo de fundo em Ring 3 e pedido de preempcao: a interface quer este processador
        let me = arch::cpu();
        if f.cs & 3 == 3 && PREEMPT_REQ[me].load(Ordering::Acquire) && PREEMPT_ENABLED.load(Ordering::Relaxed) {
            let slot = unsafe { *CUR.get() };
            if IRQ_STATE.current_slot() == Some(slot) && slot < MAX_PROCS && BKL.try_acquire(me) {
                PREEMPT_REQ[me].store(false, Ordering::Release);
                IA_PREEMPTS.fetch_add(1, Ordering::Relaxed);
                unsafe {
                    let _ = arch::save_user_trap_frame(slot, f as *const TrapFrame);
                    IRQ_STATE.note_preemption();
                    arch::resume_kernel(RAW_PREEMPT);
                }
            }
        }
        return f as *mut TrapFrame;
    }
    if v == crate::io::ata_pio::IRQ_PRIMARY as usize {
        // C3.146: IRQ14 ATA primario. Somente atomicos no contexto de interrupcao;
        // a validacao BSY/DRQ/ERR e a transferencia PIO permanecem no driver Ring 3.
        unsafe { arch::eoi_ata_slave(); }
        if let Some(request_id) = crate::io::ata_pio::ATA_PIO.on_irq14() {
            let _ = crate::io::irq_completion::IRQ_COMPLETIONS.publish(crate::io::ata_pio::IRQ_PRIMARY, request_id, 0);
            // Nao reutiliza IRQ_WAKE: esse sinal pertence ao waiter MSI legado.
            // O consumidor ATA retira o mailbox em group_step; o timer acorda o BSP/AP.
            crate::arch::x86_64::smp_hw::wake_for_timer();
        }
        return f as *mut TrapFrame;
    }
    if v == crate::io::ata_pio::IRQ_SECONDARY as usize {
        // IRQ15 nao esta habilitada nesta etapa; EOI do slave e do master evita travar o PIC.
        unsafe { arch::eoi_ata_slave(); }
        return f as *mut TrapFrame;
    }
    if v == crate::arch::x86_64::msi::VEC_DEVICE as usize {
        // C3.130: MSI do dispositivo: so atomicos (sem trava). Quem dorme em irq_wait acorda pelo `group_step`.
        crate::arch::x86_64::smp_hw::eoi();
        let request_id = IRQ_COUNT.fetch_add(1, Ordering::Relaxed).wrapping_add(1) as u32;
        // Sem locks/alocacao no handler. Se ja houver um evento pendente,
        // IRQ_PENDING/IRQ_WAKE continuam coalescendo a condicao do dispositivo.
        let _published = crate::io::irq_completion::IRQ_COMPLETIONS.publish(crate::arch::x86_64::msi::VEC_DEVICE, request_id, 0);
        IRQ_PENDING.store(true, Ordering::Release);
        IRQ_WAKE.store(true, Ordering::Release);
        crate::arch::x86_64::smp_hw::wake_for_timer();
        return f as *mut TrapFrame;
    }
    if v == crate::sched::smp::VEC_SPURIOUS as usize { return f as *mut TrapFrame; } // espuria: sem EOI
    if v == crate::sched::smp::VEC_HALT as usize { arch::halt_forever(); }
    if v > WATCHDOG_VECTOR as usize { stray(v); return f as *mut TrapFrame; }
    // Falta de verdade: vinda do Ring 3 mata o processo (precisa da trava); no kernel, panico.
    BKL.acquire(arch::cpu());
    let name = arch::EXCEPTION_NAMES.get(v).copied().unwrap_or("?");
    if f.cs & 3 == 3 {
        kprint!("[FAULT] Ring 3: vetor {} ({}) rip={:#x} err={:#x}", v, name, f.rip, f.error);
        if v == 14 {
            let e = f.error;
            kprint!(" cr2={:#x} [{}{}{}{}]", unsafe { arch::read_cr2() },
                if e & 1 != 0 { "protecao" } else { "nao-presente" },
                if e & 2 != 0 { " escrita" } else { " leitura" },
                if e & 4 != 0 { " usuario" } else { "" },
                if e & 16 != 0 { " busca-instrucao" } else { "" });
            // C16: a decisao do modelo C5 (`mem::fault`) para esta falta, com a VMA tirada das tabelas do processo
            let slot = unsafe { *CUR.get() };
            if let Some(root) = (slot < MAX_PROCS).then(|| unsafe { PROCS.get()[slot].as_ref().map(|p| p.root) }).flatten() {
                kprint!(" modelo: {:?}", crate::proc::task::classify_user_fault(&KernelFrames, root, unsafe { arch::read_cr2() }, e));
            }
        }
        kprintln!(" -> processo encerrado");
        finish_current(RunResult::Faulted(v as u8));
    }
    crate::arch::x86_64::smp_hw::halt_others();
    kprintln!("\n[PANIC] Excecao no KERNEL (CPU {}): vetor {} ({}) err={:#x}", arch::cpu(), v, name, f.error);
    kprintln!("  rip={:#x} cs={:#x} rflags={:#x} rsp={:#x}", f.rip, f.cs, f.rflags, f.rsp);
    kprintln!("  rax={:#x} rbx={:#x} rcx={:#x} rdx={:#x}", f.rax, f.rbx, f.rcx, f.rdx);
    if v == 14 { kprintln!("  cr2={:#x}", unsafe { arch::read_cr2() }); }
    crate::platform::tela::fatal("EXCECAO NO KERNEL");
    arch::halt_forever()
}

/// C27.4: NMIs e interrupcoes sem dono recebidas (diagnostico).
pub(super) static NMIS: AtomicU64 = AtomicU64::new(0);
pub(super) static STRAYS: AtomicU64 = AtomicU64::new(0);
pub(super) static STRAY_LAST: AtomicU32 = AtomicU32::new(0);

/// C27.4: interrupcao num vetor sem dono: uma espuria do PIC (0x27/0x2F) ou uma que o firmware deixou ligada. Da o fim
/// de interrupcao certo a quem a entregou (senao ela bloqueia as de prioridade menor) e segue. Antes: panico calado.
fn stray(v: usize) {
    STRAYS.fetch_add(1, Ordering::Relaxed);
    STRAY_LAST.store(v as u32, Ordering::Relaxed);
    if crate::arch::x86_64::smp_hw::in_service(v as u32) { crate::arch::x86_64::smp_hw::eoi(); return; }
    if (0x20..0x30).contains(&v) { unsafe { arch::pic_eoi_if_in_service(v as u8 - 0x20); } }
}
