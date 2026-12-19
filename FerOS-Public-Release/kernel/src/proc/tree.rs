//! A "árvore genealógica" de processos: regras PURAS (sem hardware) de delegação e revogação.
//!
//! * Um filho só recebe capabilities que o pai TEM (atenuação monotônica: nunca há escalada).
//! * O filho só pode enviar IPC a destinos que o pai já podia (ou ao próprio pai, bit 0).
//! * Só um ANCESTRAL estrito revoga capabilities, e a revogação desce por todos os descendentes.
//! * A profundidade da árvore e o nº de processos são limitados.
//!
//! O kernel (`kernel.rs`) só executa o que estas funções decidem; os testes de host cobrem as regras.
use crate::syscall::{CAP_DMA, CAP_FB, CAP_FS, CAP_INPUT, CAP_IO, CAP_IPC, CAP_PCI, CAP_POWER, CAP_SPAWN, CAP_BOOTMAP, CAP_APP_SURFACE, CAP_BLOCK, CAP_SANDBOX};

/// Todas as capabilities conhecidas.
// C17: CAP_BLOCK (bit 11) entra na mascara: o Root Manager a delega a interface (Instalador)
// C22.8: CAP_SANDBOX (bit 13) também (sem ela na máscara o navegador em sandbox não nascia: EINVAL)
pub const CAP_MASK: u32 = CAP_FS | CAP_IPC | CAP_FB | CAP_INPUT | CAP_SPAWN | CAP_POWER | CAP_IO | CAP_PCI | CAP_DMA | CAP_BOOTMAP | CAP_APP_SURFACE | CAP_BLOCK | CAP_SANDBOX;
/// Profundidade máxima (a raiz do grupo tem profundidade 0).
pub const MAX_DEPTH: u8 = 4;
/// Bit 0 da máscara de destinos de `spawn`: "o filho pode enviar ao próprio pai".
pub const TO_PARENT: u32 = 1;

pub const EPERM: i64 = -1;
pub const ENOENT: i64 = -2;
pub const ESRCH: i64 = -3;
pub const EAGAIN: i64 = -11;
pub const ENOMEM: i64 = -12;
pub const EACCES: i64 = -13;
pub const EINVAL: i64 = -22;

/// Visão mínima de um processo para as regras da árvore.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub pid: u32,
    /// pid do pai (0 = processo inicial do grupo).
    pub parent: u32,
    pub depth: u8,
    pub caps: u32,
    pub send_mask: u32,
    pub ipc_id: u32,
}

/// Valida um `spawn`. Devolve a máscara de destinos que o FILHO terá.
/// Ordem das verificações: permissão de chamar → argumentos → escalada → destinos → profundidade.
pub fn check_spawn(parent: &Node, caps: u32, mask: u32) -> Result<u32, i64> {
    if parent.caps & CAP_SPAWN == 0 { return Err(EACCES); }
    if caps & !CAP_MASK != 0 { return Err(EINVAL); }
    if caps & !parent.caps != 0 { return Err(EPERM); } // não se delega o que não se tem
    if caps & CAP_IPC == 0 && mask != 0 { return Err(EINVAL); } // destinos sem IPC não fazem sentido
    let mut allowed = parent.send_mask & !TO_PARENT;
    if parent.ipc_id != 0 { allowed |= TO_PARENT; }
    if mask & !allowed != 0 { return Err(EPERM); }
    if parent.depth >= MAX_DEPTH { return Err(EAGAIN); }
    let mut child = mask & !TO_PARENT;
    if mask & TO_PARENT != 0 { child |= 1u32 << parent.ipc_id; }
    Ok(child)
}

/// `true` se `anc` é ancestral ESTRITO de `pid` (cadeia de pais dentro de `nodes`).
pub fn is_ancestor(nodes: &[Option<Node>], anc: u32, pid: u32) -> bool {
    let mut cur = pid;
    for _ in 0..=MAX_DEPTH as usize + 1 {
        let Some(n) = nodes.iter().flatten().find(|n| n.pid == cur) else { return false };
        if n.parent == 0 { return false; }
        if n.parent == anc { return true; }
        cur = n.parent;
    }
    false
}

/// Revoga `caps` de `target` e de TODOS os seus descendentes. Só vale se `caller` é ancestral estrito.
/// `CAP_FB` não é revogável (o mapeamento do framebuffer não pode ser retirado em execução).
/// Devolve quantos processos perderam algum bit. Mesmo erro para "não existe" e "não é seu".
pub fn revoke(nodes: &mut [Option<Node>], caller: u32, target: u32, caps: u32) -> Result<usize, i64> {
    if caps == 0 || caps & !CAP_MASK != 0 || caps & CAP_FB != 0 { return Err(EINVAL); }
    if !is_ancestor(nodes, caller, target) { return Err(ESRCH); }
    let mut changed = 0;
    // C3.191: a copia cobre a tabela inteira (32 entradas). Com 16, um processo numa entrada >= 16 (threads e apps
    // separados empurram os processos para la) ficava fora da cadeia e nao perdia a capability revogada.
    let snapshot: [Option<Node>; crate::sched::engine::MAX_PROCS] = {
        let mut s = [None; crate::sched::engine::MAX_PROCS];
        for (d, n) in s.iter_mut().zip(nodes.iter()) { *d = *n; }
        s
    };
    for n in nodes.iter_mut().flatten() {
        let hit = n.pid == target || is_ancestor(&snapshot, target, n.pid);
        if hit && n.caps & caps != 0 { n.caps &= !caps; changed += 1; }
    }
    Ok(changed)
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{borrow::ToOwned, boxed::Box, string::{String, ToString}, vec::Vec};
    use super::*;

    fn node(pid: u32, parent: u32, depth: u8, caps: u32, mask: u32, ep: u32) -> Node {
        Node { pid, parent, depth, caps, send_mask: mask, ipc_id: ep }
    }

    /// C3.185: a interface nasce do Root Manager (endpoint 1) com máscara 1 ("só o pai") e endpoint 3; depois de lançar
    /// a rede (endpoint 4) ela alcança 1 e 4. Pedir o endpoint fixo 2 para um app dá EPERM (o `Kernel(-1)` do Arquivos
    /// e do navegador separados); pedir "pode falar com o pai" liga o app ao endpoint 3, o dela.
    #[test]
    fn c3185_apps_reach_the_interface_through_the_parent_bit_not_a_fixed_endpoint() {
        let caps = CAP_FS | CAP_IPC | CAP_SPAWN | CAP_FB | CAP_APP_SURFACE;
        let gui = node(5, 1, 2, caps, (1 << 1) | (1 << 4), 3);
        let app = CAP_FS | CAP_IPC | CAP_APP_SURFACE;
        assert_eq!(check_spawn(&gui, app, 1 << 2), Err(EPERM), "o endpoint 2 não é da interface");
        assert_eq!(check_spawn(&gui, app, TO_PARENT), Ok(1 << 3), "o filho fala com o endpoint de verdade da interface");
        assert_eq!(check_spawn(&gui, app, TO_PARENT | (1 << 4)), Ok((1 << 3) | (1 << 4)), "navegador: a interface e a rede");
    }
    /// C22.8: o navegador em sandbox nasce com IPC + superfície + sandbox (a interface tem o bit para delegar).
    #[test]
    fn c228_navegador_em_sandbox_nasce() {
        let gui = node(5, 1, 2, CAP_FS | CAP_IPC | CAP_SPAWN | CAP_FB | CAP_APP_SURFACE | CAP_SANDBOX, (1 << 1) | (1 << 4), 3);
        assert_eq!(check_spawn(&gui, CAP_IPC | CAP_APP_SURFACE | CAP_SANDBOX, TO_PARENT | (1 << 4)), Ok((1 << 3) | (1 << 4)));
        let old = node(5, 1, 2, CAP_FS | CAP_IPC | CAP_SPAWN | CAP_APP_SURFACE, 1 << 4, 3);
        assert_eq!(check_spawn(&old, CAP_IPC | CAP_SANDBOX, TO_PARENT), Err(EPERM), "sem o bit no pai: não delega");
    }
    const ALL3: u32 = CAP_FS | CAP_IPC | CAP_SPAWN;

    #[test]
    fn spawn_requires_cap_spawn_and_never_escalates() {
        let p = node(1, 0, 0, CAP_FS | CAP_IPC, 0, 1);
        assert_eq!(check_spawn(&p, CAP_FS, 0), Err(EACCES), "sem CAP_SPAWN");
        let p = node(1, 0, 0, ALL3, 0, 1);
        assert_eq!(check_spawn(&p, CAP_FS, 0), Ok(0));
        assert_eq!(check_spawn(&p, CAP_FS | CAP_FB, 0), Err(EPERM), "FB que o pai nao tem");
        assert_eq!(check_spawn(&p, CAP_INPUT, 0), Err(EPERM));
        assert_eq!(check_spawn(&p, 1 << 12, 0), Err(EINVAL), "bit 12 reservado/desconhecido; bit 10 e CAP_APP_SURFACE, bit 11 CAP_BLOCK (C17)");
        assert_eq!(check_spawn(&p, CAP_BLOCK, 0), Err(EPERM), "CAP_BLOCK que o pai nao tem");
        assert_eq!(check_spawn(&p, CAP_POWER, 0), Err(EPERM), "power que o pai nao tem");
        assert_eq!(check_spawn(&p, ALL3, 0), Ok(0), "pode delegar tudo o que tem, inclusive CAP_SPAWN");
    }

    #[test]
    fn spawn_destinations_are_a_subset_of_the_parents() {
        let p = node(1, 0, 0, ALL3, (1 << 5) | (1 << 6), 2);
        assert_eq!(check_spawn(&p, CAP_IPC, 1 << 5), Ok(1 << 5));
        assert_eq!(check_spawn(&p, CAP_IPC, (1 << 5) | (1 << 6)), Ok((1 << 5) | (1 << 6)));
        assert_eq!(check_spawn(&p, CAP_IPC, 1 << 7), Err(EPERM), "destino que o pai nao alcanca");
        assert_eq!(check_spawn(&p, CAP_IPC, TO_PARENT), Ok(1 << 2), "bit 0 vira o endpoint do pai");
        assert_eq!(check_spawn(&p, CAP_FS, 1 << 5), Err(EINVAL), "destinos sem CAP_IPC");
        let orphan = node(1, 0, 0, ALL3, 0, 0); // sem endpoint
        assert_eq!(check_spawn(&orphan, CAP_IPC, TO_PARENT), Err(EPERM), "pai sem endpoint nao e destino");
    }

    #[test]
    fn spawn_depth_is_limited() {
        let deep = node(9, 8, MAX_DEPTH, ALL3, 0, 3);
        assert_eq!(check_spawn(&deep, CAP_IPC, 0), Err(EAGAIN));
        let ok = node(9, 8, MAX_DEPTH - 1, ALL3, 0, 3);
        assert_eq!(check_spawn(&ok, CAP_IPC, 0), Ok(0));
    }

    fn family() -> [Option<Node>; 8] {
        // 1 -> 2 -> 3 ; 1 -> 4 ; 5 (outra raiz)
        let mut v = [None; 8];
        v[0] = Some(node(1, 0, 0, ALL3, 0, 1));
        v[1] = Some(node(2, 1, 1, ALL3, 0, 3));
        v[2] = Some(node(3, 2, 2, CAP_FS | CAP_IPC, 0, 4));
        v[3] = Some(node(4, 1, 1, CAP_FS, 0, 0));
        v[4] = Some(node(5, 0, 0, ALL3, 0, 2));
        v
    }
    fn caps_of(v: &[Option<Node>], pid: u32) -> u32 { v.iter().flatten().find(|n| n.pid == pid).unwrap().caps }

    #[test]
    fn ancestry_is_strict_and_transitive() {
        let f = family();
        assert!(is_ancestor(&f, 1, 2) && is_ancestor(&f, 1, 3) && is_ancestor(&f, 2, 3));
        assert!(!is_ancestor(&f, 3, 1), "filho nao e ancestral do pai");
        assert!(!is_ancestor(&f, 1, 1), "ninguem e ancestral de si mesmo");
        assert!(!is_ancestor(&f, 4, 3), "irmaos/primos nao");
        assert!(!is_ancestor(&f, 5, 3), "outra arvore");
        assert!(!is_ancestor(&f, 1, 99), "inexistente");
    }

    #[test]
    fn revoke_cascades_down_the_subtree_only() {
        let mut f = family();
        assert_eq!(revoke(&mut f, 1, 2, CAP_FS), Ok(2), "2 e 3 perdem FS");
        assert_eq!(caps_of(&f, 2), CAP_IPC | CAP_SPAWN);
        assert_eq!(caps_of(&f, 3), CAP_IPC);
        assert_eq!(caps_of(&f, 1), ALL3, "o chamador nao perde nada");
        assert_eq!(caps_of(&f, 4), CAP_FS, "irmao intacto");
        assert_eq!(caps_of(&f, 5), ALL3, "outra arvore intacta");
        assert_eq!(revoke(&mut f, 1, 2, CAP_FS), Ok(0), "idempotente");
    }

    #[test]
    fn revoke_rejects_non_ancestors_with_the_same_error() {
        let mut f = family();
        let before = f;
        assert_eq!(revoke(&mut f, 3, 1, CAP_FS), Err(ESRCH), "filho nao revoga o pai");
        assert_eq!(revoke(&mut f, 2, 4, CAP_FS), Err(ESRCH), "irmao nao revoga irmao");
        assert_eq!(revoke(&mut f, 1, 1, CAP_FS), Err(ESRCH), "nem a si mesmo");
        assert_eq!(revoke(&mut f, 1, 5, CAP_FS), Err(ESRCH), "outra arvore");
        assert_eq!(revoke(&mut f, 1, 99, CAP_FS), Err(ESRCH), "inexistente: mesma resposta");
        assert_eq!(f, before, "nada mudou");
    }

    #[test]
    fn revoke_validates_the_mask() {
        let mut f = family();
        assert_eq!(revoke(&mut f, 1, 2, 0), Err(EINVAL));
        // C3.191: o bit 10 virou CAP_APP_SURFACE (C3.176); o teste usa um bit que nenhuma capability tem
        assert_eq!(revoke(&mut f, 1, 2, 1 << 30), Err(EINVAL));
        assert_eq!(revoke(&mut f, 1, 2, CAP_POWER), Ok(0), "CAP_POWER e revogavel (ninguem a tinha, 0 afetados)");
        assert_eq!(revoke(&mut f, 1, 2, CAP_FB), Err(EINVAL), "FB nao e revogavel em execucao");
    }

    #[test]
    fn a_revoked_capability_can_no_longer_be_delegated() {
        let mut f = family();
        revoke(&mut f, 1, 2, CAP_FS).unwrap();
        let two = *f.iter().flatten().find(|n| n.pid == 2).unwrap();
        assert_eq!(check_spawn(&two, CAP_FS, 0), Err(EPERM), "2 perdeu FS, nao pode passa-lo adiante");
    }
}
