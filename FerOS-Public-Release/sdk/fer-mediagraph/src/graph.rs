//! O "roster" do grafo (`BMediaRoster`): registra nós, conecta saídas a entradas negociando o formato, calcula a
//! latência de cada caminho, escolhe o mestre do relógio (a saída de áudio, como no BeOS) e gera os comandos de
//! start/stop/seek para todos os nós com os tempos certos.
use crate::format::{negotiate, MediaFormat};
use crate::node::NodeKind;
use crate::wire::Msg;
use alloc::string::String;
use alloc::vec::Vec;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NodeInfo {
    pub id: u32,
    pub name: String,
    pub kind: NodeKind,
    /// Latência de processamento (µs).
    pub latency: u64,
    /// Porta do nó no kernel (para onde vão os comandos e os buffers).
    pub port: i32,
    pub output: Option<MediaFormat>,
    pub input: Option<MediaFormat>,
    /// O nó pode ser a fonte de tempo (saída de áudio).
    pub clock_master: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Connection { pub from: u32, pub to: u32, pub format: MediaFormat }

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GraphError { NoNode, NoOutput, NoInput, InputBusy, Format, Cycle }

#[derive(Clone, Debug, Default)]
pub struct Roster { nodes: Vec<NodeInfo>, conns: Vec<Connection>, next: u32 }

impl Roster {
    pub fn new() -> Roster { Roster { nodes: Vec::new(), conns: Vec::new(), next: 1 } }

    pub fn register(&mut self, mut n: NodeInfo) -> u32 {
        n.id = self.next;
        self.next += 1;
        let id = n.id;
        self.nodes.push(n);
        id
    }
    pub fn node(&self, id: u32) -> Option<&NodeInfo> { self.nodes.iter().find(|n| n.id == id) }
    pub fn connections(&self) -> &[Connection] { &self.conns }

    fn reaches(&self, from: u32, target: u32) -> bool {
        let mut stack = alloc::vec![from];
        let mut seen = Vec::new();
        while let Some(x) = stack.pop() {
            if x == target { return true; }
            if seen.contains(&x) { continue; }
            seen.push(x);
            stack.extend(self.conns.iter().filter(|c| c.from == x).map(|c| c.to));
        }
        false
    }

    /// Liga a saída de `from` à entrada de `to`. Cada entrada aceita uma conexão; ciclos são recusados.
    pub fn connect(&mut self, from: u32, to: u32) -> Result<MediaFormat, GraphError> {
        let a = self.node(from).ok_or(GraphError::NoNode)?;
        let b = self.node(to).ok_or(GraphError::NoNode)?;
        let out = a.output.ok_or(GraphError::NoOutput)?;
        let inp = b.input.ok_or(GraphError::NoInput)?;
        if self.conns.iter().any(|c| c.to == to) { return Err(GraphError::InputBusy); }
        if from == to || self.reaches(to, from) { return Err(GraphError::Cycle); }
        let f = negotiate(out, inp).ok_or(GraphError::Format)?;
        self.conns.push(Connection { from, to, format: f });
        Ok(f)
    }

    pub fn disconnect(&mut self, from: u32, to: u32) -> bool {
        let n = self.conns.len();
        self.conns.retain(|c| !(c.from == from && c.to == to));
        self.conns.len() != n
    }

    /// Latência a jusante de `id`: a maior soma de latências de um caminho dele até uma saída final (sem contar ele).
    pub fn downstream_latency(&self, id: u32) -> u64 {
        self.conns.iter().filter(|c| c.from == id).map(|c| self.node(c.to).map_or(0, |n| n.latency) + self.downstream_latency(c.to)).max().unwrap_or(0)
    }
    /// Latência total de um nó: a própria + a jusante (com quanto de antecedência ele precisa começar).
    pub fn total_latency(&self, id: u32) -> u64 { self.node(id).map_or(0, |n| n.latency) + self.downstream_latency(id) }

    /// Mestre do relógio: o primeiro nó que pode sê-lo e está conectado (a saída de áudio).
    pub fn clock_master(&self) -> Option<u32> {
        self.nodes.iter().find(|n| n.clock_master && self.conns.iter().any(|c| c.to == n.id || c.from == n.id)).map(|n| n.id)
    }

    /// Comandos para todos: latência a jusante de cada um e `Start` no mesmo tempo de apresentação.
    pub fn start_all(&self, perf: i64) -> Vec<(i32, Msg)> {
        let mut out = Vec::new();
        for n in &self.nodes { out.push((n.port, Msg::Latency(self.downstream_latency(n.id)))); }
        // consumidores primeiro: quando o primeiro buffer chegar, quem o recebe ja esta rodando
        let mut order: Vec<&NodeInfo> = self.nodes.iter().collect();
        order.sort_by_key(|n| self.total_latency(n.id));
        for n in order { out.push((n.port, Msg::Start { perf })); }
        out
    }
    pub fn stop_all(&self, perf: i64) -> Vec<(i32, Msg)> { self.nodes.iter().map(|n| (n.port, Msg::Stop { perf })).collect() }
    pub fn seek_all(&self, to: i64) -> Vec<(i32, Msg)> { self.nodes.iter().map(|n| (n.port, Msg::Seek { to })).collect() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::format::{LAYOUT_NV12, MediaFormat};

    fn n(name: &str, kind: NodeKind, latency: u64, port: i32, output: Option<MediaFormat>, input: Option<MediaFormat>, clock_master: bool) -> NodeInfo {
        NodeInfo { id: 0, name: name.into(), kind, latency, port, output, input, clock_master }
    }

    #[test]
    fn connect_negotiates_and_latency_flows_upstream() {
        let mut r = Roster::new();
        let video = MediaFormat::RawVideo { width: 1280, height: 720, layout: LAYOUT_NV12, fps_milli: 0 };
        let audio = MediaFormat::RawAudio { rate: 48_000, channels: 2, sample_bytes: 2 };
        let demux = r.register(n("demux", NodeKind::Producer, 2_000, 10, Some(MediaFormat::Wildcard), None, false));
        let vdec = r.register(n("vdec", NodeKind::Filter, 20_000, 11, Some(video), Some(MediaFormat::Wildcard), false));
        let vout = r.register(n("vout", NodeKind::Consumer, 8_000, 12, None, Some(MediaFormat::RawVideo { width: 0, height: 0, layout: LAYOUT_NV12, fps_milli: 0 }), false));
        let adec = r.register(n("adec", NodeKind::Filter, 5_000, 13, Some(audio), Some(MediaFormat::Wildcard), false));
        let aout = r.register(n("aout", NodeKind::Consumer, 30_000, 14, None, Some(MediaFormat::RawAudio { rate: 0, channels: 2, sample_bytes: 2 }), true));
        assert_eq!(r.connect(demux, vdec), Ok(MediaFormat::Wildcard));
        assert_eq!(r.connect(vdec, vout), Ok(video));
        assert_eq!(r.connect(adec, aout), Ok(audio));
        assert_eq!(r.connect(adec, vout), Err(GraphError::InputBusy));
        assert_eq!(r.connect(vout, demux), Err(GraphError::NoOutput));
        assert_eq!(r.connect(vdec, aout), Err(GraphError::InputBusy));
        assert_eq!(r.downstream_latency(demux), 28_000, "vdec 20 ms + vout 8 ms");
        assert_eq!(r.total_latency(demux), 30_000);
        assert_eq!(r.clock_master(), Some(aout), "a saida de audio e o relogio");
        let cmds = r.start_all(0);
        assert!(cmds.contains(&(10, Msg::Latency(28_000))));
        let starts: Vec<i32> = cmds.iter().filter(|c| matches!(c.1, Msg::Start { .. })).map(|c| c.0).collect();
        assert_eq!(starts.first(), Some(&12), "a saida de video (menor latencia total) comeca primeiro");
        let pos = |p: i32| starts.iter().position(|&x| x == p).unwrap();
        assert!(pos(11) < pos(10), "o decodificador antes de quem o alimenta");
        assert_eq!(*starts.last().unwrap(), 13, "quem tem a maior latencia total (audio: 35 ms) comeca por ultimo");
    }

    #[test]
    fn cycles_are_refused() {
        let mut r = Roster::new();
        let f = Some(MediaFormat::Wildcard);
        let a = r.register(n("a", NodeKind::Filter, 1, 1, f, f, false));
        let b = r.register(n("b", NodeKind::Filter, 1, 2, f, f, false));
        r.connect(a, b).unwrap();
        assert_eq!(r.connect(b, a), Err(GraphError::Cycle));
        assert!(r.disconnect(a, b));
        assert_eq!(r.connect(b, a), Ok(MediaFormat::Wildcard));
    }
}
