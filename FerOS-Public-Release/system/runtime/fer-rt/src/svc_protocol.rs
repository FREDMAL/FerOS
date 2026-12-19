//! C22: protocolo comum dos **drivers em processo próprio** (`usb-svc`, `audio-svc`, `input-svc`).
//!
//! Controle por mensagens pequenas do kernel (o kernel carimba o remetente: ninguém se passa pelo serviço) e dados
//! grandes numa **área compartilhada** que a interface cria e o serviço clona (a interface nunca empresta a própria
//! memória). Um pedido por vez: a interface escreve os dados do pedido no começo da área, manda `K_REQ`; o serviço
//! responde `K_RSP` com os dados da resposta no começo da área.
//!
//! Se o serviço cair ou travar, a interface recebe "erro de E/S" (ou o prazo vence) em vez de travar junto, e o
//! supervisor dela o recria (`fer_core::supervisor`).

/// interface → serviço: id da área compartilhada (`i32` LE), logo depois do `KIND_PARENT`.
pub const K_AREA: u16 = 0xA200;
/// interface → serviço: um pedido (`Req`).
pub const K_REQ: u16 = 0xA201;
/// serviço → interface: a resposta (`Rsp`).
pub const K_RSP: u16 = 0xA202;
/// serviço → interface: subiu (texto curto de estado, UTF-8).
pub const K_HELLO: u16 = 0xA203;
/// serviço → interface: aconteceu algo sem pedido (código em `[0]`, resto livre).
pub const K_EVENT: u16 = 0xA204;
/// C27: serviço → interface, pela volta: campainha (acorde agora; o que houve vem pelo anel ou por evento). Substitui a
/// porta "gui-acorda": a interface espera na própria volta.
pub const K_ACORDA: u16 = 0xA205;
/// interface → serviço: SÓ no teste de auto-recuperação (`fer.test.crash=...`): caia de propósito.
pub const K_CRASH_TEST: u16 = 0xA2DF;

/// Páginas da área compartilhada: 256 KiB de dados + 4 KiB de folga.
pub const AREA_PAGES: u32 = 65;
pub const AREA_DATA: usize = 256 * 1024;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Req { pub seq: u32, pub op: u16, pub a: u64, pub b: u64, pub n: u32 }
#[derive(Clone, Copy, Debug, PartialEq, Eq, Default)]
pub struct Rsp { pub seq: u32, pub res: i64, pub n: u32, pub flags: u32 }

impl Req {
    pub const LEN: usize = 28;
    pub fn encode(&self) -> [u8; Self::LEN] {
        let mut b = [0u8; Self::LEN];
        b[0..4].copy_from_slice(&self.seq.to_le_bytes());
        b[4..6].copy_from_slice(&self.op.to_le_bytes());
        b[8..16].copy_from_slice(&self.a.to_le_bytes());
        b[16..24].copy_from_slice(&self.b.to_le_bytes());
        b[24..28].copy_from_slice(&self.n.to_le_bytes());
        b
    }
    pub fn decode(p: &[u8]) -> Option<Req> {
        if p.len() < Self::LEN { return None; }
        Some(Req {
            seq: u32::from_le_bytes(p[0..4].try_into().ok()?),
            op: u16::from_le_bytes(p[4..6].try_into().ok()?),
            a: u64::from_le_bytes(p[8..16].try_into().ok()?),
            b: u64::from_le_bytes(p[16..24].try_into().ok()?),
            n: u32::from_le_bytes(p[24..28].try_into().ok()?),
        })
    }
}

impl Rsp {
    pub const LEN: usize = 20;
    pub fn encode(&self) -> [u8; Self::LEN] {
        let mut b = [0u8; Self::LEN];
        b[0..4].copy_from_slice(&self.seq.to_le_bytes());
        b[4..12].copy_from_slice(&self.res.to_le_bytes());
        b[12..16].copy_from_slice(&self.n.to_le_bytes());
        b[16..20].copy_from_slice(&self.flags.to_le_bytes());
        b
    }
    pub fn decode(p: &[u8]) -> Option<Rsp> {
        if p.len() < Self::LEN { return None; }
        Some(Rsp {
            seq: u32::from_le_bytes(p[0..4].try_into().ok()?),
            res: i64::from_le_bytes(p[4..12].try_into().ok()?),
            n: u32::from_le_bytes(p[12..16].try_into().ok()?),
            flags: u32::from_le_bytes(p[16..20].try_into().ok()?),
        })
    }
}

/// Lista de entradas de diretório na área: `[dir u8][tamanho u64 LE][nome: u16 LE + bytes]`...
pub fn put_entry(out: &mut alloc::vec::Vec<u8>, name: &str, dir: bool, size: u64) {
    let nb = name.as_bytes();
    let n = nb.len().min(1024);
    out.push(dir as u8);
    out.extend_from_slice(&size.to_le_bytes());
    out.extend_from_slice(&(n as u16).to_le_bytes());
    out.extend_from_slice(&nb[..n]);
}
pub fn entries(mut p: &[u8]) -> alloc::vec::Vec<(alloc::string::String, bool, u64)> {
    let mut v = alloc::vec::Vec::new();
    while p.len() >= 11 {
        let dir = p[0] != 0;
        let size = u64::from_le_bytes(p[1..9].try_into().unwrap_or([0; 8]));
        let n = u16::from_le_bytes([p[9], p[10]]) as usize;
        if p.len() < 11 + n { break; }
        v.push((alloc::string::String::from_utf8_lossy(&p[11..11 + n]).into_owned(), dir, size));
        p = &p[11 + n..];
    }
    v
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn req_rsp_roundtrip_and_entries() {
        let r = Req { seq: 7, op: 3, a: u64::MAX - 1, b: 42, n: 9 };
        assert_eq!(Req::decode(&r.encode()), Some(r));
        let s = Rsp { seq: 7, res: -5, n: 100, flags: 1 };
        assert_eq!(Rsp::decode(&s.encode()), Some(s));
        assert_eq!(Req::decode(&[0; 10]), None);
        let mut b = alloc::vec::Vec::new();
        put_entry(&mut b, "MÚSICA", true, 0);
        put_entry(&mut b, "a.mp3", false, 1 << 40);
        let e = entries(&b);
        assert_eq!(e.len(), 2);
        assert_eq!(e[0], ("MÚSICA".into(), true, 0));
        assert_eq!(e[1], ("a.mp3".into(), false, 1 << 40));
        assert!(entries(&b[..5]).is_empty(), "lista cortada não inventa entradas");
    }
}

/// Pedidos do `usb-svc` (pendrives). Erros voltam como `-errno` em `Rsp::res`.
pub mod usb {
    /// entrada: caminho `/usb/...`; saída: `entries`.
    pub const OP_LIST: u16 = 1;
    /// entrada: caminho; saída: `[dir u8][tamanho u64 LE]`.
    pub const OP_STAT: u16 = 2;
    /// entrada: caminho; resultado: identificador do arquivo aberto.
    pub const OP_OPEN_R: u16 = 3;
    pub const OP_OPEN_W: u16 = 4;
    /// `a` = identificador, `b` = bytes; saída: os dados.
    pub const OP_READ: u16 = 5;
    /// `a` = posição, `b` = bytes, entrada: caminho; saída: os dados.
    pub const OP_READ_AT: u16 = 6;
    /// `a` = identificador, entrada: os dados; resultado: bytes gravados.
    pub const OP_WRITE: u16 = 7;
    pub const OP_CLOSE: u16 = 8;
    pub const OP_MKDIR: u16 = 9;
    pub const OP_UNLINK: u16 = 10;
    pub const OP_RMDIR: u16 = 11;
    pub const OP_SYNC: u16 = 12;
    /// entrada: nome do volume; resultado 0 + rótulo, ou -1 + o motivo (texto).
    pub const OP_EJECT: u16 = 13;
    /// resultado: 1 se as unidades mudaram desde o último; saída: o retrato (linhas `V\tnome`, `I\tslot\tblocos\tlive\trótulo`,
    /// `D\tlinha do diagnóstico`, `S\testado`).
    pub const OP_POLL: u16 = 14;
    /// `a` = LBA, `b` = slot << 32 | setores; saída: os setores (pendrive inteiro, para o Instalador).
    pub const OP_BLK_READ: u16 = 15;
    /// `a` = LBA, `b` = slot, entrada: os setores.
    pub const OP_BLK_WRITE: u16 = 16;
}

/// Pedidos do `audio-svc` (som). O fluxo de música vai por uma SEGUNDA área (`OP_PCM_AREA`), um anel de um produtor
/// (a interface) e um consumidor (o serviço), com o cabeçalho abaixo; os comandos vão nos campos `a`/`b` (sem área).
pub mod audio {
    /// `a` = id da área do fluxo (anel de PCM).
    pub const OP_PCM_AREA: u16 = 1;
    /// novo fluxo: `a` = taxa (Hz), `b` = início em segundos (bits de um `f32`). Zera o anel (`W` e `R` voltam a 0).
    pub const OP_STREAM: u16 = 2;
    /// para a música (sem fluxo).
    pub const OP_STOP: u16 = 3;
    /// `a` = volume (bits de um `f32`, 0..1; C27.5: até 2 com o reforço liberado), `b` bit 0 = tocando, bit 1 = som
    /// envolvente (C27.5).
    pub const OP_CTL: u16 = 4;
    /// `a` = índice do som em `SOUNDS`.
    pub const OP_SOUND: u16 = 5;
    /// o fluxo acabou (não vem mais nada depois do que já está no anel).
    pub const OP_EOF: u16 = 6;
    /// C30: banco de sons de um app: `a` = id da área (clonável, só leitura) com `G8BK`, a contagem e os WAVs.
    pub const OP_BANK: u16 = 7;
    /// C30: som do banco: `a` = número do som | operação << 8 (0 toca, 1 loop, 2 para o loop, 3 para todos),
    /// `b` = volume (bits de um `f32`, 0..1).
    pub const OP_BANK_SOUND: u16 = 8;
    /// Sons do sistema, na ordem dos índices de `OP_SOUND` (os arquivos de `assets/sons/classico`).
    pub const SOUNDS: [&str; 21] = ["click", "toggle_on", "toggle_off", "unlock", "lock", "whoosh", "notify", "volume", "error", "close_all",
        "connected", "test", "boot", "wifi_off", "device_on", "device_off", "battery_low", "charging", "reminder", "mail", "message"];
    /// Cabeçalho da área do fluxo (deslocamentos em bytes; inteiros LE, acessados como atômicos):
    /// quadros escritos pela interface desde o `OP_STREAM` (u64).
    pub const H_W: usize = 0;
    /// quadros que o serviço já tirou do anel (u64).
    pub const H_R: usize = 8;
    /// posição da música no serviço, em segundos (bits de `f32`, u32).
    pub const H_POS: usize = 16;
    /// relógio do áudio (o que já saiu pelo alto-falante), segundos (bits de `f32`; `u32::MAX` = sem relógio).
    pub const H_CLOCK: usize = 20;
    /// bit 0 driver pronto, bit 1 fluxo rodando, bit 2 com música.
    pub const H_FLAGS: usize = 24;
    pub const H_UNDERRUNS: usize = 28;
    /// segundos já no anel do serviço à frente da posição (bits de `f32`).
    pub const H_AHEAD: usize = 32;
    /// C22.9: instante (µs de `system_time`) em que o `H_CLOCK` valia o que diz (u64; 0 = serviço antigo). Com ele a
    /// interface extrapola o relógio entre as voltas de 5 ms do serviço, sem degraus.
    pub const H_CLOCK_AT: usize = 40;
    /// C22.9: contador de sequência (u32, ímpar = escrevendo) para ler `H_CLOCK` e `H_CLOCK_AT` como um par.
    pub const H_CLOCK_SEQ: usize = 48;
    /// O anel de PCM começa aqui; estéreo i16 intercalado.
    /// C22.9: ritmo do som desde o começo do fluxo (u32 cada): quadros de 48 kHz em que a música faltou no anel do
    /// serviço (silêncio no meio da faixa: o "CD riscado" vindo de cima), pior atraso de uma volta do serviço (µs) e a
    /// menor folga do DMA (µs; `u32::MAX` = ainda nada).
    pub const H_STARVE: usize = 52;
    pub const H_LATE_MAX: usize = 56;
    pub const H_LOW_AHEAD: usize = 60;
    pub const RING_OFF: usize = 4096;
    pub const RING_FRAMES: usize = 64 * 1024;
    pub const PCM_PAGES: u32 = 1 + (RING_FRAMES * 4 / 4096) as u32;
}

/// Pedidos e eventos do `input-svc` (toque e sensor de rotação).
pub mod input {
    /// procura o painel de novo (do zero); resultado 1 achou / 0 não; saída: o diagnóstico (linhas).
    pub const OP_RESCAN: u16 = 1;
    /// reabre o painel (mesmo endereço; se falhar, varre de novo); resultado 1 voltou / 0 não; saída: o passo a passo.
    pub const OP_RECOVER: u16 = 2;
    /// o painel não manda "levantou": a interface decidiu que soltou.
    pub const OP_FORCE_UP: u16 = 3;
    /// (C22, substituído pelo anel da C22.1) evento de relatório; não é mais enviado.
    pub const EV_POINTER: u8 = 1;
    /// C22.1: os relatórios do toque NÃO vão mais um por mensagem (com a interface num quadro lento eles se
    /// acumulavam: o dedo andava atrasado, e o "soltou por tempo" chegava antes de relatórios velhos, que
    /// reapertavam). Vão por um anel na página de folga da área (`Server::tail`): um produtor (o serviço), um consumidor
    /// (a interface), que lê tudo o que chegou e junta os movimentos, guardando cada toca/solta.
    /// Anel: `[W u32][R u32][leituras u32][vazias u32][erros u32][relatórios u32]` e, a partir de `RING_AT`,
    /// `RING_N` entradas de 8 bytes `[tocando u8, 0, x u16, y u16, 0, 0]`. W e R contam entradas desde o começo.
    pub const RING_AT: usize = 64;
    pub const RING_N: u32 = 256;
    /// evento `[EV_BUS_DEAD]`: o barramento I2C parou de responder (a interface pede `OP_RECOVER`).
    pub const EV_BUS_DEAD: u8 = 2;
    /// evento `[EV_SENSOR, tem_leituras]`: o sensor de rotação passou a ter (ou deixou de ter) leituras.
    pub const EV_SENSOR: u8 = 5;
    /// evento `[EV_ROTATION, rotação 0..3]`: a tela foi girada (quartos de volta).
    pub const EV_ROTATION: u8 = 6;
}
