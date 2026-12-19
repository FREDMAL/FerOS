//! C22.8: cache de setores com **write-back** e **journal** (registro de transações) embaixo do NextFS.
//!
//! Até a C22.7 o cache era write-through: cada `write_inode` do NextFS custava dois FLUSH CACHE e cada setor de
//! metadado ia ao disco na hora. Agora os metadados (bitmap, inodes, diretórios, extents indiretos, arquivos pequenos)
//! ficam sujos na memória e vão ao disco juntos, numa **transação**:
//!
//! ```text
//!   1. (se houve gravação direta de dados desde a última) FLUSH   — os dados chegam antes de qualquer metadado
//!   2. journal: cabeçalho (CRC) | lista de LBAs | setores          — gravação sequencial, em lotes grandes
//!   3. FLUSH                                                       — ponto de commit
//!   4. setores nos lugares de verdade (corridas contíguas em lote) + cabeçalho do journal apagado
//!   5. FLUSH
//! ```
//! Uma queda antes de 3 deixa o journal com CRC inválido: o disco continua no estado da transação anterior. Uma queda
//! entre 3 e 5 é refeita na montagem ([`JDisk::enable`] reaplica o journal). O estado gravado é sempre um instantâneo
//! inteiro do cache, e qualquer instantâneo é consistente para o NextFS (ele foi feito para aguentar qualquer subconjunto
//! das gravações entre dois flushes), então nenhuma queda mostra lixo.
//!
//! Dados grandes (gravações de mais de [`SMALL_WRITE`] setores) vão direto ao lugar, sem passar duas vezes pelo disco.
//! A única ordem que isso poderia quebrar é reaproveitar um bloco liberado numa transação ainda não gravada (o inode
//! antigo no disco ainda apontaria para ele): o NextFS avisa as liberações (`note_free`) e, nesse caso, a transação
//! pendente é gravada antes da gravação direta.
//!
//! Quando a transação vai ao disco: [`JDisk::tick`] (a cada [`WRITEBACK_MS`] com algo sujo), `durable()` (sync,
//! `SYS_BLK_IO` flush antes de desligar/reiniciar), cache cheio. Sem journal configurado (volume pequeno, NextFS v2,
//! `fer.disk.journal=0`) o disco funciona como antes: cache de leitura e escrita direta.
use super::storage::{BlockDevice, StorageError, MAX_BATCH, SECTOR_SIZE};

pub const WAYS: usize = 4;
pub const SETS: usize = 256;
pub const SLOTS: usize = WAYS * SETS;
/// Gravações até este tamanho (setores) entram no cache; maiores vão direto ao disco.
pub const SMALL_WRITE: usize = 16;
/// Prazo máximo de um metadado sujo na memória.
pub const WRITEBACK_MS: u64 = 1000;
/// Blocos de 4 KiB reservados para o journal (1 MiB).
pub const JOURNAL_BLOCKS: u32 = 256;
const LBAS_PER_SECTOR: usize = SECTOR_SIZE / 4;
const LIST_SECTORS: usize = SLOTS.div_ceil(LBAS_PER_SECTOR);
/// Menor região que cabe uma transação do cache inteiro.
pub const MIN_REGION: u32 = (1 + LIST_SECTORS + SLOTS) as u32;
pub const MAGIC: &[u8; 8] = b"FERJRNL1";
const EMPTY: u32 = u32::MAX;

/// CRC-32 (IEEE) incremental com tabela (o journal passa centenas de KiB por ela).
const CRC_TABLE: [u32; 256] = {
    let mut t = [0u32; 256];
    let mut i = 0;
    while i < 256 {
        let mut c = i as u32;
        let mut k = 0;
        while k < 8 { c = if c & 1 != 0 { 0xEDB8_8320 ^ (c >> 1) } else { c >> 1 }; k += 1; }
        t[i] = c;
        i += 1;
    }
    t
};
pub fn crc_update(mut crc: u32, data: &[u8]) -> u32 {
    crc = !crc;
    for &b in data { crc = CRC_TABLE[((crc ^ b as u32) & 0xFF) as usize] ^ (crc >> 8); }
    !crc
}

/// Memória do cache, estática (fora do `JDisk`, que é movido por valor na montagem).
pub struct JStore {
    tag: [u32; SLOTS],
    stamp: [u32; SLOTS],
    dirty: [u64; SLOTS / 64],
    data: [[u8; SECTOR_SIZE]; SLOTS],
    order: [u16; SLOTS],
    lbas: [u32; SLOTS],
    scratch: [u8; SECTOR_SIZE * MAX_BATCH],
}
impl JStore {
    pub const fn new() -> Self {
        Self { tag: [EMPTY; SLOTS], stamp: [0; SLOTS], dirty: [0; SLOTS / 64], data: [[0; SECTOR_SIZE]; SLOTS], order: [0; SLOTS], lbas: [0; SLOTS], scratch: [0; SECTOR_SIZE * MAX_BATCH] }
    }
    /// Zera no lugar (um `JStore::new()` temporário teria ~600 KiB na pilha do kernel).
    fn reset(&mut self) { self.tag.fill(EMPTY); self.stamp.fill(0); self.dirty.fill(0); }
    fn is_dirty(&self, i: usize) -> bool { self.dirty[i / 64] & (1 << (i % 64)) != 0 }
    fn set_dirty(&mut self, i: usize, d: bool) { if d { self.dirty[i / 64] |= 1 << (i % 64) } else { self.dirty[i / 64] &= !(1 << (i % 64)) } }
}

/// Contadores para o log.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct JStats {
    pub hits: u32,
    pub misses: u32,
    /// Transações gravadas e setores levados por elas.
    pub commits: u32,
    pub committed_sectors: u32,
    /// FLUSH CACHE mandados ao disco.
    pub flushes: u32,
    /// Pedidos de flush do NextFS que viraram só uma barreira (sem ida ao disco).
    pub barriers: u32,
    /// Transações reaplicadas na montagem (queda entre o commit e o fim).
    pub replayed: u32,
}

pub struct JDisk<D: BlockDevice> {
    inner: D,
    store: &'static mut JStore,
    /// Região do journal (LBA relativo a este dispositivo, setores).
    region: Option<(u32, u32)>,
    ndirty: usize,
    clock: u32,
    seq: u64,
    frees_pending: bool,
    direct_since_commit: bool,
    /// O cabeçalho do journal foi apagado sem flush ainda.
    inval_pending: bool,
    pending_since: Option<u64>,
    pub stats: JStats,
}

fn set_of(lba: u32) -> usize { ((lba ^ (lba >> 11)) as usize) % SETS }

impl<D: BlockDevice> JDisk<D> {
    pub fn new(inner: D, store: &'static mut JStore) -> Self {
        store.reset();
        Self { inner, store, region: None, ndirty: 0, clock: 0, seq: 1, frees_pending: false, direct_since_commit: false, inval_pending: false, pending_since: None, stats: JStats::default() }
    }
    pub fn inner(&self) -> &D { &self.inner }
    pub fn into_inner(self) -> D { self.inner }
    pub fn journal(&self) -> Option<(u32, u32)> { self.region }
    pub fn dirty_sectors(&self) -> usize { self.ndirty }

    fn lookup(&mut self, lba: u32) -> Option<usize> {
        let base = set_of(lba) * WAYS;
        (base..base + WAYS).find(|&i| self.store.tag[i] == lba)
    }
    fn touch(&mut self, i: usize) { self.clock = self.clock.wrapping_add(1); self.store.stamp[i] = self.clock; }

    /// Lugar para `lba` (vazio ou o limpo usado há mais tempo). Com as 4 vias sujas, grava a transação antes.
    fn place(&mut self, lba: u32) -> Result<usize, StorageError> {
        if let Some(i) = self.lookup(lba) { return Ok(i); }
        let base = set_of(lba) * WAYS;
        let pick = |s: &JStore| (base..base + WAYS).filter(|&i| !s.is_dirty(i)).min_by_key(|&i| if s.tag[i] == EMPTY { 0 } else { s.stamp[i].max(1) });
        let i = match pick(self.store) {
            Some(i) => i,
            None => { self.commit()?; pick(self.store).ok_or(StorageError::Io)? }
        };
        self.store.tag[i] = lba;
        Ok(i)
    }

    fn put_dirty(&mut self, lba: u32, d: &[u8]) -> Result<(), StorageError> {
        if lba >= self.inner.sector_count() { return Err(StorageError::OutOfRange); }
        let i = self.place(lba)?;
        self.store.data[i].copy_from_slice(d);
        if !self.store.is_dirty(i) { self.store.set_dirty(i, true); self.ndirty += 1; }
        self.touch(i);
        Ok(())
    }

    fn inner_flush(&mut self) -> Result<(), StorageError> { self.stats.flushes += 1; self.inner.flush() }

    /// Grava `n` setores seguidos de `lbas` (corridas contíguas, em lotes) a partir de `src(k)`.
    fn write_runs(&mut self, n: usize, from_journal: Option<u32>) -> Result<(), StorageError> {
        let mut k = 0;
        while k < n {
            let mut e = k + 1;
            while e < n && e - k < MAX_BATCH && self.store.lbas[e] == self.store.lbas[e - 1] + 1 { e += 1; }
            let len = (e - k) * SECTOR_SIZE;
            match from_journal {
                Some(data_lba) => { let s = &mut self.store.scratch[..len]; self.inner.read_sectors(data_lba + k as u32, s)?; }
                None => for (j, idx) in (k..e).enumerate() {
                    let slot = self.store.order[idx] as usize;
                    self.store.scratch[j * SECTOR_SIZE..(j + 1) * SECTOR_SIZE].copy_from_slice(&self.store.data[slot]);
                },
            }
            let lba = self.store.lbas[k];
            let (scratch, inner) = (&self.store.scratch[..len], &mut self.inner);
            if e - k == 1 { inner.write_sector_nf(lba, scratch.try_into().map_err(|_| StorageError::Io)?)?; } else { inner.write_sectors_nf(lba, scratch)?; }
            k = e;
        }
        Ok(())
    }

    /// Grava a transação pendente (todos os setores sujos) pelo journal. Sem journal: grava direto.
    pub fn commit(&mut self) -> Result<(), StorageError> {
        if self.ndirty == 0 {
            if self.direct_since_commit || self.inval_pending { self.inner_flush()?; self.direct_since_commit = false; self.inval_pending = false; }
            self.pending_since = None;
            return Ok(());
        }
        // setores sujos em ordem de LBA
        let mut n = 0;
        for i in 0..SLOTS { if self.store.is_dirty(i) { self.store.order[n] = i as u16; n += 1; } }
        {
            let s = &mut *self.store;
            let (order, tag) = (&mut s.order[..n], &s.tag);
            order.sort_unstable_by_key(|&i| tag[i as usize]);
            for k in 0..n { s.lbas[k] = s.tag[s.order[k] as usize]; }
        }
        if self.direct_since_commit { self.inner_flush()?; }
        self.inval_pending = false; // o cabeçalho novo substitui o apagamento pendente
        if let Some((start, _)) = self.region {
            // CRC da lista + dados
            let list_n = n.div_ceil(LBAS_PER_SECTOR);
            let mut crc = 0u32;
            let mut sec = [0u8; SECTOR_SIZE];
            for l in 0..list_n {
                sec = [0u8; SECTOR_SIZE];
                for (j, k) in (l * LBAS_PER_SECTOR..n.min((l + 1) * LBAS_PER_SECTOR)).enumerate() { sec[j * 4..j * 4 + 4].copy_from_slice(&self.store.lbas[k].to_le_bytes()); }
                crc = crc_update(crc, &sec);
                self.inner.write_sector_nf(start + 1 + l as u32, &sec)?;
            }
            for k in 0..n { crc = crc_update(crc, &self.store.data[self.store.order[k] as usize]); }
            // dados do journal em lotes contíguos
            let data_lba = start + 1 + list_n as u32;
            let mut k = 0;
            while k < n {
                let e = (k + MAX_BATCH).min(n);
                for (j, idx) in (k..e).enumerate() {
                    let slot = self.store.order[idx] as usize;
                    self.store.scratch[j * SECTOR_SIZE..(j + 1) * SECTOR_SIZE].copy_from_slice(&self.store.data[slot]);
                }
                let (scratch, inner) = (&self.store.scratch[..(e - k) * SECTOR_SIZE], &mut self.inner);
                inner.write_sectors_nf(data_lba + k as u32, scratch)?;
                k = e;
            }
            let _ = sec;
            let h = header(self.seq, n as u32, crc);
            self.inner.write_sector_nf(start, &h)?;
            self.inner_flush()?; // commit
        }
        self.write_runs(n, None)?;
        self.inner_flush()?;
        // o cabeçalho só pode sumir DEPOIS dos lugares de verdade estarem no disco; o flush dele fica para a próxima
        // gravação direta (que não pode ser sobrescrita por uma reaplicação velha) ou para o `durable`
        if let Some((start, _)) = self.region { self.inner.write_sector_nf(start, &[0u8; SECTOR_SIZE])?; self.inval_pending = true; }
        for k in 0..n { let i = self.store.order[k] as usize; self.store.set_dirty(i, false); }
        self.stats.commits += 1;
        self.stats.committed_sectors += n as u32;
        self.ndirty = 0;
        self.seq += 1;
        self.frees_pending = false;
        self.direct_since_commit = false;
        self.pending_since = None;
        Ok(())
    }

    /// Liga o journal na região `(lba, setores)`, reaplicando uma transação que tenha ficado entre o commit e o fim.
    /// Devolve quantos setores foram reaplicados.
    pub fn enable(&mut self, region: (u32, u32)) -> Result<u32, StorageError> {
        let (start, len) = region;
        if len < MIN_REGION || start.checked_add(len).is_none_or(|e| e > self.inner.sector_count()) { return Err(StorageError::OutOfRange); }
        self.commit()?; // o que houver sujo do modo sem journal
        let replayed = self.replay(start, len)?;
        self.region = Some(region);
        Ok(replayed)
    }

    fn replay(&mut self, start: u32, len: u32) -> Result<u32, StorageError> {
        let mut h = [0u8; SECTOR_SIZE];
        self.inner.read_sector(start, &mut h)?;
        let Some((seq, n, crc)) = parse_header(&h) else { return Ok(0) };
        let n = n as usize;
        let list_n = n.div_ceil(LBAS_PER_SECTOR);
        if n == 0 || n > SLOTS || (1 + list_n + n) as u32 > len { return Ok(0); }
        let mut c = 0u32;
        let mut sec = [0u8; SECTOR_SIZE];
        for l in 0..list_n {
            self.inner.read_sector(start + 1 + l as u32, &mut sec)?;
            c = crc_update(c, &sec);
            for (j, k) in (l * LBAS_PER_SECTOR..n.min((l + 1) * LBAS_PER_SECTOR)).enumerate() {
                self.store.lbas[k] = u32::from_le_bytes(sec[j * 4..j * 4 + 4].try_into().unwrap());
            }
        }
        let data_lba = start + 1 + list_n as u32;
        let mut k = 0;
        while k < n {
            let e = (k + MAX_BATCH).min(n);
            let s = &mut self.store.scratch[..(e - k) * SECTOR_SIZE];
            self.inner.read_sectors(data_lba + k as u32, s)?;
            c = crc_update(c, s);
            k = e;
        }
        if c != crc { return Ok(0); } // transação cortada pela queda antes do commit: o disco já está no estado anterior
        let total = self.inner.sector_count();
        if self.store.lbas[..n].iter().any(|&l| l >= total || (l >= start && l < start + len)) { return Ok(0); }
        self.write_runs(n, Some(data_lba))?;
        self.inner_flush()?;
        self.inner.write_sector_nf(start, &[0u8; SECTOR_SIZE])?;
        self.inner_flush()?;
        // o cache pode ter cópias velhas desses setores
        for k in 0..n { if let Some(i) = self.lookup(self.store.lbas[k]) { self.store.tag[i] = EMPTY; } }
        self.seq = seq + 1;
        self.stats.replayed += 1;
        Ok(n as u32)
    }

    /// O prazo venceu (o próximo `tick` grava)?
    pub fn due(&self, now_ms: u64) -> bool {
        (self.ndirty > 0 || self.direct_since_commit || self.inval_pending) && self.pending_since.is_some_and(|s| now_ms.saturating_sub(s) >= WRITEBACK_MS)
    }
    /// Chamado de tempos em tempos (trabalhador de E/S do kernel). Grava a transação se algo está sujo há
    /// [`WRITEBACK_MS`] ou mais. Devolve `Some(resultado)` quando gravou.
    pub fn tick(&mut self, now_ms: u64) -> Option<Result<(), StorageError>> {
        if self.ndirty == 0 && !self.direct_since_commit && !self.inval_pending { self.pending_since = None; return None; }
        let since = *self.pending_since.get_or_insert(now_ms);
        if now_ms.saturating_sub(since) < WRITEBACK_MS { return None; }
        Some(self.commit())
    }
}

fn header(seq: u64, n: u32, crc: u32) -> [u8; SECTOR_SIZE] {
    let mut h = [0u8; SECTOR_SIZE];
    h[0..8].copy_from_slice(MAGIC);
    h[8..16].copy_from_slice(&seq.to_le_bytes());
    h[16..20].copy_from_slice(&n.to_le_bytes());
    h[20..24].copy_from_slice(&crc.to_le_bytes());
    let hc = crc_update(0, &h[..508]);
    h[508..512].copy_from_slice(&hc.to_le_bytes());
    h
}
fn parse_header(h: &[u8; SECTOR_SIZE]) -> Option<(u64, u32, u32)> {
    if &h[0..8] != MAGIC || crc_update(0, &h[..508]) != u32::from_le_bytes(h[508..512].try_into().unwrap()) { return None; }
    Some((u64::from_le_bytes(h[8..16].try_into().unwrap()), u32::from_le_bytes(h[16..20].try_into().unwrap()), u32::from_le_bytes(h[20..24].try_into().unwrap())))
}

impl<D: BlockDevice> BlockDevice for JDisk<D> {
    fn sector_count(&self) -> u32 { self.inner.sector_count() }
    fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        if let Some(i) = self.lookup(lba) { *out = self.store.data[i]; self.touch(i); self.stats.hits += 1; return Ok(()); }
        self.stats.misses += 1;
        self.inner.read_sector(lba, out)?;
        let i = self.place(lba)?;
        self.store.data[i] = *out;
        self.touch(i);
        Ok(())
    }
    fn write_sector(&mut self, lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        if self.region.is_none() { return self.write_through(lba, data, true); }
        self.put_dirty(lba, data)
    }
    fn write_sector_nf(&mut self, lba: u32, data: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> {
        if self.region.is_none() { return self.write_through(lba, data, false); }
        self.put_dirty(lba, data)
    }
    /// Com journal, um flush do NextFS é só uma barreira: qualquer instantâneo do cache é consistente.
    fn flush(&mut self) -> Result<(), StorageError> {
        if self.region.is_none() { return self.inner_flush(); }
        self.stats.barriers += 1;
        Ok(())
    }
    fn durable(&mut self) -> Result<(), StorageError> {
        if self.region.is_none() { return self.inner_flush(); }
        self.commit()?;
        self.commit() // sem nada sujo: só o flush do cabeçalho apagado
    }
    fn note_free(&mut self) { self.frees_pending = true; }
    fn read_sectors(&mut self, lba: u32, out: &mut [u8]) -> Result<(), StorageError> {
        self.inner.read_sectors(lba, out)?;
        // o que está no cache é igual ou mais novo que o disco
        for (k, c) in out.chunks_exact_mut(SECTOR_SIZE).enumerate() {
            if let Some(i) = self.lookup(lba + k as u32) { c.copy_from_slice(&self.store.data[i]); }
        }
        Ok(())
    }
    fn write_sectors_nf(&mut self, lba: u32, data: &[u8]) -> Result<(), StorageError> {
        let n = data.len() / SECTOR_SIZE;
        if self.region.is_some() && n <= SMALL_WRITE {
            for (k, c) in data.chunks_exact(SECTOR_SIZE).enumerate() { self.put_dirty(lba + k as u32, c)?; }
            return Ok(());
        }
        // gravação direta: se a transação pendente libera blocos, ela vai antes (o bloco pode ser um desses)
        if self.region.is_some() && self.frees_pending && self.ndirty > 0 { self.commit()?; }
        if self.inval_pending { self.inner_flush()?; self.inval_pending = false; }
        let r = self.inner.write_sectors_nf(lba, data);
        if self.region.is_some() { self.direct_since_commit = true; }
        for (k, c) in data.chunks_exact(SECTOR_SIZE).enumerate() {
            if let Some(i) = self.lookup(lba + k as u32) {
                if r.is_ok() { self.store.data[i].copy_from_slice(c); }
                else if !self.store.is_dirty(i) { self.store.tag[i] = EMPTY; }
            }
        }
        r
    }
}

impl<D: BlockDevice> JDisk<D> {
    /// Sem journal: o comportamento da C22.7 (escrita direta; o cache só guarda o dado novo se a gravação deu certo).
    fn write_through(&mut self, lba: u32, data: &[u8; SECTOR_SIZE], flush: bool) -> Result<(), StorageError> {
        let r = if flush { self.inner.write_sector(lba, data) } else { self.inner.write_sector_nf(lba, data) };
        match (r, self.lookup(lba)) {
            (Ok(()), Some(i)) => { self.store.data[i] = *data; Ok(()) }
            (Ok(()), None) => { if let Ok(i) = self.place(lba) { self.store.data[i] = *data; self.touch(i); } Ok(()) }
            (Err(e), Some(i)) => { self.store.tag[i] = EMPTY; Err(e) }
            (Err(e), None) => Err(e),
        }
    }
}

#[cfg(test)]
mod tests {
    #[allow(unused_imports)]
    use std::{boxed::Box, vec::Vec};
    use super::*;

    fn store() -> &'static mut JStore { Box::leak(Box::new(JStore::new())) }

    /// Disco que só torna as gravações permanentes no flush; guarda a mídia de cada flush e conta as idas.
    #[derive(Clone)]
    pub struct Crash { pub media: Vec<[u8; SECTOR_SIZE]>, pub pending: Vec<(u32, [u8; SECTOR_SIZE])>, pub snaps: Vec<Vec<[u8; SECTOR_SIZE]>>, pub writes: u32, pub flushes: u32 }
    impl Crash {
        pub fn new(n: usize) -> Self { Self { media: std::vec![[0; SECTOR_SIZE]; n], pending: Vec::new(), snaps: Vec::new(), writes: 0, flushes: 0 } }
        fn commit(&mut self) { for (l, d) in self.pending.drain(..) { self.media[l as usize] = d; } self.snaps.push(self.media.clone()); }
    }
    impl BlockDevice for Crash {
        fn sector_count(&self) -> u32 { self.media.len() as u32 }
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError> {
            *out = self.pending.iter().rev().find(|p| p.0 == lba).map(|p| p.1).unwrap_or(self.media[lba as usize]); Ok(())
        }
        fn write_sector(&mut self, lba: u32, d: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> { self.writes += 1; self.pending.push((lba, *d)); self.flushes += 1; self.commit(); Ok(()) }
        fn write_sector_nf(&mut self, lba: u32, d: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> { self.writes += 1; self.pending.push((lba, *d)); Ok(()) }
        fn write_sectors_nf(&mut self, lba: u32, data: &[u8]) -> Result<(), StorageError> {
            self.writes += 1;
            for (k, c) in data.chunks_exact(SECTOR_SIZE).enumerate() { self.pending.push((lba + k as u32, c.try_into().unwrap())); }
            Ok(())
        }
        fn flush(&mut self) -> Result<(), StorageError> { self.flushes += 1; self.commit(); Ok(()) }
    }

    #[test]
    fn c228_crc_incremental_igual_ao_de_uma_vez() {
        let d: Vec<u8> = (0..5000u32).map(|i| (i * 7) as u8).collect();
        assert_eq!(crc_update(crc_update(0, &d[..1234]), &d[1234..]), crate::fs::nextfs::crc32(&d));
    }

    #[test]
    fn c228_metadados_ficam_na_memoria_ate_a_transacao() {
        let mut j = JDisk::new(Crash::new(8192), store());
        j.enable((6000, 2000)).unwrap();
        for k in 0..50u32 { j.write_sector_nf(10 + (k % 5), &[k as u8; SECTOR_SIZE]).unwrap(); j.flush().unwrap(); j.write_sector(100, &[k as u8; SECTOR_SIZE]).unwrap(); }
        assert_eq!(j.inner.flushes, 0, "nenhum FLUSH CACHE antes da transação");
        assert_eq!(j.dirty_sectors(), 6);
        let mut b = [0u8; SECTOR_SIZE];
        j.read_sector(100, &mut b).unwrap();
        assert_eq!(b[0], 49, "leitura vê o dado sujo");
        j.durable().unwrap();
        assert_eq!(j.inner.flushes, 3, "uma transação durável = 3 FLUSH CACHE, não 100");
        assert_eq!(j.inner.media[100][0], 49);
        assert_eq!(j.inner.media[14][0], 49);
        assert!(j.inner.media[6000].iter().all(|&x| x == 0), "cabeçalho do journal apagado no fim");
    }

    #[test]
    fn c228_queda_no_meio_da_transacao_reaplica_ou_descarta() {
        // estado inicial gravado
        let mut j = JDisk::new(Crash::new(8192), store());
        j.enable((6000, 2000)).unwrap();
        for l in 0..40u32 { j.write_sector_nf(l * 3, &[1; SECTOR_SIZE]).unwrap(); }
        j.durable().unwrap();
        // transação 2: todos viram 2
        for l in 0..40u32 { j.write_sector_nf(l * 3, &[2; SECTOR_SIZE]).unwrap(); }
        let before = j.inner.clone();
        j.durable().unwrap();
        let after = j.inner.clone();
        // cada flush da transação 2 é um ponto de queda; também "tudo pendente chegou" e "nada chegou"
        let mut points: Vec<Vec<[u8; SECTOR_SIZE]>> = after.snaps[before.snaps.len()..].to_vec();
        points.insert(0, before.media.clone());
        for (p, media) in points.into_iter().enumerate() {
            let mut d = Crash::new(0);
            d.media = media;
            let mut j2 = JDisk::new(d, store());
            j2.enable((6000, 2000)).unwrap();
            let vals: Vec<u8> = (0..40u32).map(|l| j2.inner.media[(l * 3) as usize][0]).collect();
            assert!(vals.iter().all(|&v| v == vals[0]) && (vals[0] == 1 || vals[0] == 2), "ponto {p}: transação pela metade {vals:?}");
        }
        // queda depois do commit (journal gravado) e antes dos lugares de verdade: reaplica
        let mut d = after.clone();
        let mut j3 = JDisk::new(d.clone(), store());
        j3.region = Some((6000, 2000));
        j3.seq = 7;
        for l in 0..40u32 { j3.write_sector_nf(l * 3, &[3; SECTOR_SIZE]).unwrap(); }
        // simula: grava só o journal e o flush do commit
        let jm = { j3.commit().unwrap(); j3.inner.snaps.iter().rev().nth(1).unwrap().clone() };
        d.media = jm;
        assert_eq!(d.media[0][0], 2, "na foto do commit os lugares de verdade ainda têm o valor antigo");
        let mut j4 = JDisk::new(d, store());
        assert_eq!(j4.enable((6000, 2000)).unwrap(), 40, "reaplicou a transação inteira");
        assert!((0..40u32).all(|l| j4.inner.media[(l * 3) as usize][0] == 3));
        assert_eq!(j4.stats.replayed, 1);
    }

    #[test]
    fn c228_gravacao_grande_vai_direto_e_libera_espera_a_transacao() {
        let mut j = JDisk::new(Crash::new(8192), store());
        j.enable((6000, 2000)).unwrap();
        j.write_sector_nf(5, &[9; SECTOR_SIZE]).unwrap();
        let big = std::vec![7u8; 64 * SECTOR_SIZE];
        j.write_sectors_nf(200, &big).unwrap();
        assert_eq!(j.dirty_sectors(), 1, "sem liberação pendente, o dado grande não força a transação");
        j.note_free();
        j.write_sector_nf(6, &[1; SECTOR_SIZE]).unwrap();
        j.write_sectors_nf(400, &big).unwrap();
        assert_eq!(j.dirty_sectors(), 0, "com bloco liberado pendente, a transação foi antes da gravação direta");
        assert_eq!(j.inner.media[5][0], 9);
        let small = std::vec![4u8; 8 * SECTOR_SIZE];
        j.write_sectors_nf(800, &small).unwrap();
        assert_eq!(j.dirty_sectors(), 8, "arquivo pequeno entra no cache");
        let mut out = std::vec![0u8; 16 * SECTOR_SIZE];
        j.read_sectors(796, &mut out).unwrap();
        assert!(out[4 * SECTOR_SIZE..12 * SECTOR_SIZE].iter().all(|&x| x == 4), "leitura em lote vê o que está sujo");
    }

    #[test]
    fn c228_cache_cheio_grava_e_continua() {
        let mut j = JDisk::new(Crash::new(1 << 16), store());
        j.enable((60000, 2000)).unwrap();
        for l in 0..5000u32 { j.write_sector_nf(l, &[(l % 251) as u8; SECTOR_SIZE]).unwrap(); }
        j.durable().unwrap();
        assert!(j.stats.commits >= 2);
        assert!((0..5000u32).all(|l| j.inner.media[l as usize][0] == (l % 251) as u8));
    }

    #[test]
    fn c228_tick_respeita_o_prazo() {
        let mut j = JDisk::new(Crash::new(8192), store());
        j.enable((6000, 2000)).unwrap();
        assert!(j.tick(0).is_none());
        j.write_sector_nf(3, &[1; SECTOR_SIZE]).unwrap();
        assert!(j.tick(100).is_none());
        assert!(j.tick(900).is_none());
        assert_eq!(j.tick(1100), Some(Ok(())));
        assert_eq!(j.dirty_sectors(), 0);
    }

    #[test]
    fn c228_sem_journal_e_como_antes() {
        let mut j = JDisk::new(Crash::new(512), store());
        j.write_sector_nf(3, &[1; SECTOR_SIZE]).unwrap();
        j.write_sector(4, &[2; SECTOR_SIZE]).unwrap();
        assert_eq!((j.inner.media[3][0], j.inner.media[4][0]), (1, 2), "escrita direta");
        assert!(j.enable((100, 10)).is_err(), "região pequena demais é recusada");
    }

    /// Disco que registra cada gravação e cada flush (para reconstruir a mídia em qualquer ponto de queda).
    struct LogDisk { n: usize, base: Vec<[u8; SECTOR_SIZE]>, cur: Vec<[u8; SECTOR_SIZE]>, log: Vec<Option<(u32, [u8; SECTOR_SIZE])>> }
    impl BlockDevice for LogDisk {
        fn sector_count(&self) -> u32 { self.n as u32 }
        fn read_sector(&mut self, lba: u32, out: &mut [u8; SECTOR_SIZE]) -> Result<(), StorageError> { *out = self.cur[lba as usize]; Ok(()) }
        fn write_sector(&mut self, lba: u32, d: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> { self.write_sector_nf(lba, d)?; self.flush() }
        fn write_sector_nf(&mut self, lba: u32, d: &[u8; SECTOR_SIZE]) -> Result<(), StorageError> { self.cur[lba as usize] = *d; self.log.push(Some((lba, *d))); Ok(()) }
        fn flush(&mut self) -> Result<(), StorageError> { self.log.push(None); Ok(()) }
    }

    #[test]
    fn c228_nextfs_com_journal_aguenta_queda_em_qualquer_ponto() {
        use crate::fs::nextfs::NextFs;
        use crate::fs::vfs::{FileKind, FileSystem};
        let n = 40_000usize; // ~20 MiB
        let fmt = crate::fs::nextfs3::NextFs3::format(LogDisk { n, base: Vec::new(), cur: std::vec![[0; SECTOR_SIZE]; n], log: Vec::new() }).unwrap();
        let mut d = fmt.into_device();
        d.base = d.cur.clone();
        d.log.clear();
        let (mut fs, info) = NextFs::mount_journaled(JDisk::new(d, store()), true).unwrap();
        assert!(info.created && info.region.is_some(), "journal criado no 1o mount: {info:?}");
        let pat = |len: usize, seed: u8| -> Vec<u8> { (0..len).map(|i| (i as u8).wrapping_mul(13).wrapping_add(seed).wrapping_add((i >> 9) as u8)).collect() };
        let big_a = pat(600_000, 1);
        let big_c = pat(900_000, 2);
        let versions: Vec<Vec<u8>> = (0..6).map(|v| pat(300 + v * 97, 50 + v as u8)).collect();
        let root = fs.root();
        let a = fs.create(root, "a.bin", FileKind::File).unwrap();
        for (k, c) in big_a.chunks(64 << 10).enumerate() { fs.write_at(a, (k * (64 << 10)) as u64, c).unwrap(); }
        let cfg = fs.create(root, "x.cfg", FileKind::File).unwrap();
        let mut now = 0u64;
        for (v, data) in versions.iter().enumerate() {
            fs.truncate(cfg, 0).unwrap();
            fs.write_at(cfg, 0, data).unwrap();
            now += 400;
            let _ = fs.device_mut().tick(now);
            if v == 2 {
                // libera os blocos de a.bin e grava c.bin por cima (gravações diretas reaproveitando blocos)
                fs.unlink(root, "a.bin").unwrap();
                let c = fs.create(root, "c.bin", FileKind::File).unwrap();
                for (k, ch) in big_c.chunks(64 << 10).enumerate() { fs.write_at(c, (k * (64 << 10)) as u64, ch).unwrap(); }
            }
        }
        fs.sync().unwrap();
        let st = fs.device_mut().stats;
        let d = fs.into_device().into_inner();
        let flushes = d.log.iter().filter(|e| e.is_none()).count();
        assert!(st.commits >= 2 && flushes < 40, "poucas idas de flush ({flushes}) para {} transações", st.commits);
        // todos os pontos de queda: em cada flush, (1) só o que foi confirmado, (2) com tudo o que estava pendente,
        // (3) com metade do pendente (ordem qualquer dentro do intervalo)
        let mut media = d.base.clone();
        let mut pending: Vec<(u32, [u8; SECTOR_SIZE])> = Vec::new();
        let mut checks = 0;
        let check = |m: &Vec<[u8; SECTOR_SIZE]>, what: &str| {
            let disk = LogDisk { n, base: Vec::new(), cur: m.clone(), log: Vec::new() };
            let (mut f, _) = NextFs::mount_journaled(JDisk::new(disk, store()), true).unwrap_or_else(|e| panic!("{what}: nao montou ({e:?})"));
            let root = f.root();
            let read = |f: &mut NextFs<JDisk<LogDisk>>, ino| { let sz = f.stat(ino).unwrap().size as usize; let mut b = std::vec![0u8; sz]; let mut o = 0; while o < sz { o += f.read_at(ino, o as u64, &mut b[o..]).unwrap(); } b };
            if let Ok(i) = f.lookup(root, "a.bin") { let b = read(&mut f, i); assert!(b == big_a[..b.len()], "{what}: a.bin com lixo"); }
            if let Ok(i) = f.lookup(root, "c.bin") { let b = read(&mut f, i); assert!(b == big_c[..b.len()], "{what}: c.bin com lixo"); }
            if let Ok(i) = f.lookup(root, "x.cfg") { let b = read(&mut f, i); assert!(versions.iter().any(|v| v.len() >= b.len() && v[..b.len()] == b[..]), "{what}: x.cfg com lixo ({} bytes)", b.len()); }
        };
        for (k, e) in d.log.iter().enumerate() {
            match e {
                Some(w) => pending.push(*w),
                None => {
                    check(&media, &std::format!("flush {k} antes"));
                    for par in 0..2 {
                        let mut half = media.clone();
                        for (j, (l, s)) in pending.iter().enumerate() { if j % 2 == par { half[*l as usize] = *s; } }
                        check(&half, &std::format!("flush {k} metade {par}"));
                    }
                    for (l, s) in pending.drain(..) { media[l as usize] = s; }
                    check(&media, &std::format!("flush {k} depois"));
                    checks += 3;
                }
            }
        }
        assert!(checks > 6);
        // no fim: o estado final inteiro
        let disk = LogDisk { n, base: Vec::new(), cur: media, log: Vec::new() };
        let (mut f, info) = NextFs::mount_journaled(JDisk::new(disk, store()), true).unwrap();
        assert!(!info.created && info.replayed == 0);
        let root = f.root();
        assert!(f.lookup(root, "a.bin").is_err());
        let c = f.lookup(root, "c.bin").unwrap();
        assert_eq!(f.stat(c).unwrap().size as usize, big_c.len());
        let x = f.lookup(root, "x.cfg").unwrap();
        assert_eq!(f.stat(x).unwrap().size as usize, versions[5].len());
    }
}
