//! O interpretador: heap de objetos, escopos, avaliação da árvore, chamadas, classes, exceções e conversões.
//!
//! * Objetos vivem num heap (`Vec`) e são referidos por índice (`Oid`): ciclos entre objetos não vazam, porque o heap
//!   inteiro é jogado fora quando a página muda, e um coletor (marca e varre) roda entre as tarefas.
//! * Escopos são `Rc`: o de uma chamada some ao voltar, a não ser que uma closure o guarde.
//! * Limites para a GUI nunca travar: passos por tarefa (laço infinito vira erro), profundidade de chamadas e tamanho
//!   do heap.
use crate::ast::*;
use crate::value::*;
use alloc::boxed::Box;
use alloc::collections::BTreeMap;
use alloc::format;
use alloc::rc::Rc;
use alloc::string::{String, ToString};
use alloc::vec;
use alloc::vec::Vec;
use core::cell::RefCell;

pub type NativeFn = fn(&mut Rt, Value, &[Value], &Value) -> Res;

#[derive(Debug, Clone)]
pub enum Ctl {
    Throw(Value),
    Break(Option<Name>),
    Continue(Option<Name>),
    Return(Value),
    /// Fim forçado (laço infinito, memória, pilha): nenhum `catch` pega.
    Abort(Rc<str>),
}
pub type Res<T = Value> = Result<T, Ctl>;

/// Passos (nós avaliados) por tarefa: ~1-2 s no Surface Go. Um script que passa disso é parado.
pub const STEP_LIMIT: u64 = 30_000_000;
/// Nome reservado (impossível no código) da variável que guarda o objeto de um `with`.
const WITH: &str = "\0with";
/// Chamadas aninhadas (a pilha da GUI é de 1 MiB).
pub const MAX_CALL_DEPTH: usize = 180;
/// Objetos no heap de uma página.
pub const MAX_OBJECTS: usize = 1_500_000;

/// C3.183: relógio de parede (ms) que a GUI injeta (`set_clock`). Com ele, cada fase tem também um prazo em tempo real
/// (`Rt::deadline`): no Surface Go os passos andam bem mais devagar que no host, e uma página pesada segurava a GUI
/// inteira por segundos a cada tecla. Sem relógio (testes, host) só o teto de passos vale.
static CLOCK: core::sync::atomic::AtomicPtr<()> = core::sync::atomic::AtomicPtr::new(core::ptr::null_mut());
pub fn set_clock(f: fn() -> u64) { CLOCK.store(f as *mut (), core::sync::atomic::Ordering::Relaxed); }
fn global_clock() -> Option<fn() -> u64> {
    let p = CLOCK.load(core::sync::atomic::Ordering::Relaxed);
    // SEGURANCA: só `set_clock` grava aqui, sempre um `fn() -> u64`
    if p.is_null() { None } else { Some(unsafe { core::mem::transmute::<*mut (), fn() -> u64>(p) }) }
}
/// O relógio é consultado a cada tantos passos (barato: um passo custa ~100 ns no Surface).
const CLOCK_EVERY: u64 = 2048;

#[derive(Clone)]
pub enum PVal { Data(Value), Acc(Option<Oid>, Option<Oid>) }

#[derive(Clone)]
pub struct Slot { pub key: Rc<str>, pub val: PVal, pub enumerable: bool, pub writable: bool, pub configurable: bool }

/// Propriedades em ordem de inserção, com índice quando ficam muitas.
#[derive(Clone, Default)]
pub struct Props { pub slots: Vec<Slot>, index: Option<BTreeMap<Rc<str>, usize>> }
impl Props {
    pub fn find(&self, k: &str) -> Option<usize> {
        match &self.index { Some(ix) => ix.get(k).copied(), None => self.slots.iter().position(|s| &*s.key == k) }
    }
    pub fn get(&self, k: &str) -> Option<&Slot> { self.find(k).map(|i| &self.slots[i]) }
    pub fn set(&mut self, k: Rc<str>, val: PVal, enumerable: bool) {
        match self.find(&k) {
            Some(i) => { let s = &mut self.slots[i]; s.val = val; }
            None => {
                if let Some(ix) = &mut self.index { ix.insert(k.clone(), self.slots.len()); }
                self.slots.push(Slot { key: k, val, enumerable, writable: true, configurable: true });
                if self.index.is_none() && self.slots.len() > 12 { self.index = Some(self.slots.iter().enumerate().map(|(i, s)| (s.key.clone(), i)).collect()); }
            }
        }
    }
    pub fn remove(&mut self, k: &str) -> bool {
        let Some(i) = self.find(k) else { return false };
        self.slots.remove(i);
        if self.index.is_some() { self.index = Some(self.slots.iter().enumerate().map(|(i, s)| (s.key.clone(), i)).collect()); }
        true
    }
}

#[derive(Clone)]
pub enum PromiseState { Pending(Vec<(Value, Value, Option<Oid>)>), Fulfilled(Value), Rejected(Value) }

#[derive(Clone)]
pub enum Kind {
    Plain,
    Array(Vec<Value>),
    /// Função do usuário: código, escopo capturado, objeto "home" (para `super`) e a classe (campos de instância).
    Closure(Rc<Func>, Rc<Scope>, Option<Oid>, Option<Rc<Class>>, Option<Rc<Scope>>),
    Native(NativeFn, Value),
    Bound(Value, Value, Vec<Value>),
    Error,
    Prim(Value),
    Date(f64),
    RegExp(Rc<crate::regex::Regex>),
    Map(Vec<(Value, Value)>),
    Set(Vec<Value>),
    Promise(PromiseState),
    Node(u32),
    Args,
    /// Iterador nativo: (alvo, posição, tipo: 0 valores, 1 chaves, 2 entradas).
    Iter(Value, usize, u8),
    /// `new Proxy(alvo, manipulador)`.
    Proxy(Value, Value),
    /// C29: gerador ou função async parada (corrotina do bytecode).
    Gen(Rc<RefCell<crate::vm::coro::Gen>>),
    /// C31: `ArrayBuffer` (os bytes), array tipado e `DataView` (visões sobre os bytes de um buffer).
    Buffer(crate::typed::Bytes),
    Typed(crate::typed::View),
    DataView(crate::typed::View),
}

#[derive(Clone)]
pub struct Obj { pub proto: Option<Oid>, pub props: Props, pub kind: Kind, pub extensible: bool, pub class: &'static str }

pub const F_CONST: u8 = 1;
pub const F_TDZ: u8 = 2;
/// C31: ligação de `import` (o valor é o número da célula; quem lê vai ao módulo que exporta).
pub const F_IMPORT: u8 = 4;

pub struct Scope {
    pub vars: RefCell<Vec<(Name, Value, u8)>>,
    pub parent: Option<Rc<Scope>>,
    /// `this` desta função (setas não têm: o de fora vale).
    pub this: RefCell<Option<Value>>,
    pub func: Option<Oid>,
    pub new_target: Value,
    /// Escopo do programa: nomes não achados vão ao objeto global.
    pub global: bool,
}
impl Scope {
    pub fn new(parent: Option<Rc<Scope>>) -> Rc<Scope> { Rc::new(Scope { vars: RefCell::new(Vec::new()), parent, this: RefCell::new(None), func: None, new_target: Value::Undef, global: false }) }
    pub fn declare(&self, n: &Name, v: Value, flags: u8) {
        let mut vs = self.vars.borrow_mut();
        match vs.iter_mut().find(|x| x.0 == *n) { Some(x) => { if flags & F_TDZ == 0 || x.2 & F_TDZ != 0 { x.1 = v; x.2 = flags; } } None => vs.push((n.clone(), v, flags)) }
    }
}

/// Protótipos e construtores nativos que o interpretador precisa achar.
#[derive(Default, Clone, Copy)]
pub struct Protos {
    pub object: Option<Oid>, pub function: Option<Oid>, pub array: Option<Oid>, pub string: Option<Oid>, pub number: Option<Oid>,
    pub boolean: Option<Oid>, pub error: Option<Oid>, pub type_error: Option<Oid>, pub range_error: Option<Oid>, pub syntax_error: Option<Oid>,
    pub reference_error: Option<Oid>, pub regexp: Option<Oid>, pub date: Option<Oid>, pub map: Option<Oid>, pub set: Option<Oid>,
    pub promise: Option<Oid>, pub symbol: Option<Oid>, pub iterator: Option<Oid>, pub node: Option<Oid>, pub element: Option<Oid>,
    pub document: Option<Oid>, pub event: Option<Oid>, pub style: Option<Oid>, pub class_list: Option<Oid>, pub node_list: Option<Oid>,
    pub async_function: Option<Oid>,
    /// C29: %GeneratorPrototype%, %AsyncGeneratorPrototype% e os protótipos das funções geradoras.
    pub generator: Option<Oid>, pub async_generator: Option<Oid>, pub generator_function: Option<Oid>, pub async_generator_function: Option<Oid>,
    /// C31: BigInt.prototype.
    pub bigint: Option<Oid>,
}

pub struct Timer { pub id: u32, pub due: u64, pub every: Option<u64>, pub func: Value, pub args: Vec<Value> }

pub struct Rt {
    pub heap: Vec<Option<Obj>>,
    free: Vec<u32>,
    pub global: Oid,
    pub gscope: Rc<Scope>,
    pub protos: Protos,
    pub steps: u64,
    pub step_limit: u64,
    /// Passos somados de todas as tarefas e teto da fase atual (carregar a página, um clique, um timer): o navegador
    /// renova o teto a cada fase, então uma página com dezenas de scripts pesados não trava a tela.
    pub used: u64,
    pub budget: u64,
    /// C3.183: relógio (ms) e prazo da fase atual (`u64::MAX` = sem prazo); `aborted_late` conta as paradas por prazo.
    pub clock: Option<fn() -> u64>,
    pub deadline: u64,
    pub aborted_late: u32,
    pub depth: usize,
    /// Fila de microtarefas (promessas): (função, argumento).
    pub jobs: Vec<(Value, Value)>,
    pub timers: Vec<Timer>,
    pub next_timer: u32,
    pub now_ms: u64,
    /// C24 (N2½): `requestAnimationFrame` pendentes (id, função): rodam uma vez no próximo quadro do Compasso.
    pub raf: Vec<(u32, Value)>,
    /// Cancelados durante o quadro em curso (o pedido já saiu de `raf`).
    pub raf_dead: Vec<u32>,
    pub in_frame: bool,
    /// Mensagens do `console` e erros não tratados (para o registro do navegador).
    pub console: Vec<String>,
    pub sym_counter: u32,
    pub sym_iterator: Value,
    pub dom: crate::dom::Dom,
    /// Objeto JS de cada nó do DOM (para devolver sempre o mesmo).
    pub node_objs: Vec<Option<Oid>>,
    /// Ouvintes de eventos: (nó, tipo, função, só uma vez).
    pub listeners: Vec<(u32, Rc<str>, Value, bool)>,
    /// Pedidos para o navegador (navegar, alerta, título...).
    pub host: crate::dom::HostOut,
    pub random_state: u64,
    /// C28 (N3a): funções e scripts rodam no bytecode (`false` = só o interpretador de árvore, para comparar).
    pub vm: bool,
    /// Traduz tudo na primeira vez (testes: cobre o compilador inteiro; normal: só o que vale a pena).
    pub vm_eager: bool,
    /// Registradores de todas as molduras do bytecode.
    pub vms: Vec<Value>,
    /// C29: corrotina que acabou de parar (`yield`/`await`); quem a rodou pega na volta.
    pub suspend: Option<crate::vm::Susp>,
    pub sym_async_iterator: Value,
    /// C31: os símbolos bem conhecidos que o motor consulta (chaves de propriedade).
    pub wk: WellKnown,
    /// C31: módulos ES lidos nesta página e as células das ligações de `import`.
    pub modules: Vec<crate::module::ModRec>,
    pub import_cells: Vec<crate::module::ImportCell>,
}

/// C31: chaves dos símbolos bem conhecidos (`Symbol.toPrimitive` etc.), criadas na instalação dos built-ins.
#[derive(Default, Clone)]
pub struct WellKnown {
    pub to_primitive: Rc<str>, pub has_instance: Rc<str>, pub to_string_tag: Rc<str>, pub is_concat_spreadable: Rc<str>,
    pub species: Rc<str>, pub unscopables: Rc<str>, pub match_: Rc<str>, pub match_all: Rc<str>, pub replace: Rc<str>,
    pub search: Rc<str>, pub split: Rc<str>,
    /// `Function.prototype[Symbol.hasInstance]`: com ele, `instanceof` segue pelo caminho comum (sem chamar nada)
    pub ordinary_has_instance: Option<Oid>,
}

/// C31: dicas do ToPrimitive.
pub const HINT_DEFAULT: u8 = 0;
pub const HINT_NUMBER: u8 = 1;
pub const HINT_STRING: u8 = 2;

fn type_name(v: &Value) -> &'static str {
    match v { Value::Undef => "undefined", Value::Null => "null", Value::Bool(_) => "boolean", Value::Num(_) => "number", Value::Str(_) => "string", Value::Sym(_) => "symbol", Value::Obj(_) => "object", Value::Big(_) => "bigint" }
}

impl Rt {
    pub fn new() -> Rt {
        let gscope = Rc::new(Scope { vars: RefCell::new(Vec::new()), parent: None, this: RefCell::new(None), func: None, new_target: Value::Undef, global: true });
        let mut rt = Rt {
            heap: Vec::new(), free: Vec::new(), global: Oid(0), gscope, protos: Protos::default(), steps: 0, step_limit: STEP_LIMIT, used: 0, budget: u64::MAX, clock: global_clock(), deadline: u64::MAX, aborted_late: 0, depth: 0,
            jobs: Vec::new(), timers: Vec::new(), next_timer: 1, now_ms: 0, raf: Vec::new(), raf_dead: Vec::new(), in_frame: false, console: Vec::new(), sym_counter: 0, sym_iterator: Value::Undef,
            dom: crate::dom::Dom::new(), node_objs: Vec::new(), listeners: Vec::new(), host: Default::default(), random_state: 0x2545_F491_4F6C_DD1D,
            vm: true, vm_eager: false, vms: Vec::new(), suspend: None, sym_async_iterator: Value::Undef, wk: WellKnown::default(), modules: Vec::new(), import_cells: Vec::new(),
        };
        rt.global = rt.alloc(Obj { proto: None, props: Props::default(), kind: Kind::Plain, extensible: true, class: "Window" });
        *rt.gscope.this.borrow_mut() = Some(Value::Obj(rt.global));
        crate::builtins::install(&mut rt);
        // C31: como o about:blank de um navegador: <html><head></head><body></body></html> (bibliotecas como o
        // jQuery conferem `document.documentElement` ao carregar); a `Page` troca pelo documento de verdade
        rt.dom.parse_document("<html><head></head><body></body></html>");
        crate::dom::install(&mut rt);
        crate::module::install(&mut rt);
        // fetch, XMLHttpRequest, URL, URLSearchParams, FormData, AbortController (em JavaScript)
        if let Err(e) = rt.run_script(include_str!("prelude.js")) { rt.console.push(alloc::format!("[erro interno] prelúdio: {e}")); }
        rt.console.clear();
        rt
    }

    // ───────────── heap ─────────────

    pub fn alloc(&mut self, o: Obj) -> Oid {
        if let Some(i) = self.free.pop() { self.heap[i as usize] = Some(o); return Oid(i); }
        self.heap.push(Some(o));
        Oid(self.heap.len() as u32 - 1)
    }
    pub fn obj(&self, o: Oid) -> &Obj { self.heap[o.0 as usize].as_ref().expect("objeto coletado") }
    pub fn obj_mut(&mut self, o: Oid) -> &mut Obj { self.heap[o.0 as usize].as_mut().expect("objeto coletado") }
    pub fn live_objects(&self) -> usize { self.heap.len() - self.free.len() }

    pub fn new_obj_proto(&mut self, proto: Option<Oid>, kind: Kind, class: &'static str) -> Res<Oid> {
        if self.heap.len() - self.free.len() >= MAX_OBJECTS { return Err(Ctl::Abort("memória do script esgotada".into())); }
        Ok(self.alloc(Obj { proto, props: Props::default(), kind, extensible: true, class }))
    }
    pub fn new_object(&mut self) -> Res<Oid> { let p = self.protos.object; self.new_obj_proto(p, Kind::Plain, "Object") }
    pub fn new_array(&mut self, v: Vec<Value>) -> Res<Value> { let p = self.protos.array; Ok(Value::Obj(self.new_obj_proto(p, Kind::Array(v), "Array")?)) }
    pub fn native(&mut self, name: &str, f: NativeFn, len: u32) -> Oid {
        let p = self.protos.function;
        let o = self.alloc(Obj { proto: p, props: Props::default(), kind: Kind::Native(f, Value::Undef), extensible: true, class: "Function" });
        self.define(o, "name", Value::str(name), false);
        self.define(o, "length", Value::Num(len as f64), false);
        o
    }
    pub fn native_data(&mut self, name: &str, f: NativeFn, data: Value) -> Res<Value> {
        let o = self.native(name, f, 0);
        if let Kind::Native(_, d) = &mut self.obj_mut(o).kind { *d = data; }
        Ok(Value::Obj(o))
    }
    /// Define uma propriedade de dados (enumerável ou não), sem passar por setters.
    pub fn define(&mut self, o: Oid, k: &str, v: Value, enumerable: bool) { self.obj_mut(o).props.set(Rc::from(k), PVal::Data(v), enumerable); }
    pub fn method(&mut self, o: Oid, name: &str, f: NativeFn, len: u32) { let fo = self.native(name, f, len); self.define(o, name, Value::Obj(fo), false); }
    pub fn getter(&mut self, o: Oid, name: &str, f: NativeFn) { let fo = self.native(name, f, 0); self.obj_mut(o).props.set(Rc::from(name), PVal::Acc(Some(fo), None), false); }
    pub fn accessor(&mut self, o: Oid, name: &str, g: NativeFn, s: NativeFn) {
        let go = self.native(name, g, 0);
        let so = self.native(name, s, 1);
        self.obj_mut(o).props.set(Rc::from(name), PVal::Acc(Some(go), Some(so)), false);
    }

    // ───────────── erros ─────────────

    pub fn error_obj(&mut self, proto: Option<Oid>, msg: &str) -> Value {
        let Ok(o) = self.new_obj_proto(proto, Kind::Error, "Error") else { return Value::str(msg) };
        self.define(o, "message", Value::str(msg), false);
        self.define(o, "stack", Value::str(""), false);
        Value::Obj(o)
    }
    pub fn throw<T>(&mut self, proto: Option<Oid>, msg: &str) -> Res<T> { let e = self.error_obj(proto, msg); Err(Ctl::Throw(e)) }
    pub fn type_err<T>(&mut self, msg: &str) -> Res<T> { let p = self.protos.type_error; self.throw(p, msg) }
    pub fn range_err<T>(&mut self, msg: &str) -> Res<T> { let p = self.protos.range_error; self.throw(p, msg) }
    pub fn ref_err<T>(&mut self, msg: &str) -> Res<T> { let p = self.protos.reference_error; self.throw(p, msg) }

    fn tick(&mut self) -> Res<()> {
        self.steps += 1;
        self.used += 1;
        if self.steps > self.step_limit { return Err(Ctl::Abort("script demorou demais (laço sem fim?) e foi parado".into())); }
        if self.used > self.budget { return Err(Ctl::Abort("a página usou tempo demais de processador e o script foi parado".into())); }
        if self.used % CLOCK_EVERY == 0 && self.deadline != u64::MAX {
            if let Some(c) = self.clock {
                if c() >= self.deadline {
                    self.deadline = 0; // o resto desta fase para logo (callbacks seguintes, microtarefas)
                    self.aborted_late += 1;
                    return Err(Ctl::Abort("a página demorou demais e o script foi parado para a tela não travar".into()));
                }
            }
        }
        Ok(())
    }
    /// C28: `n` passos de uma vez (o bytecode conta as instruções e confere nas voltas de laço e nas chamadas).
    #[inline]
    pub fn charge(&mut self, n: u64) -> Res<()> {
        let before = self.used;
        self.steps += n;
        self.used += n;
        if self.steps > self.step_limit { return Err(Ctl::Abort("script demorou demais (laço sem fim?) e foi parado".into())); }
        if self.used > self.budget { return Err(Ctl::Abort("a página usou tempo demais de processador e o script foi parado".into())); }
        if (before ^ self.used) >= CLOCK_EVERY && self.deadline != u64::MAX {
            if let Some(c) = self.clock {
                if c() >= self.deadline {
                    self.deadline = 0;
                    self.aborted_late += 1;
                    return Err(Ctl::Abort("a página demorou demais e o script foi parado para a tela não travar".into()));
                }
            }
        }
        Ok(())
    }
    /// C3.183: abre uma fase com teto de `steps` passos e, havendo relógio, `ms` milissegundos de tempo real.
    pub fn phase(&mut self, steps: u64, ms: u64) {
        self.budget = self.used.saturating_add(steps);
        self.deadline = match self.clock { Some(c) => c().saturating_add(ms), None => u64::MAX };
    }
    /// Passou do prazo da fase (para quem roda vários scripts seguidos ceder a vez).
    pub fn late(&self) -> bool { self.deadline != u64::MAX && self.clock.is_some_and(|c| c() >= self.deadline) }

    // ───────────── conversões ─────────────

    pub fn to_primitive(&mut self, v: &Value, hint_string: bool) -> Res<Value> { self.to_prim(v, if hint_string { HINT_STRING } else { HINT_NUMBER }) }
    /// C31: ToPrimitive com a dica da especificação (`HINT_DEFAULT` em `+` e `==`): `Symbol.toPrimitive` primeiro;
    /// `Date` sem dica vira texto.
    pub fn to_prim(&mut self, v: &Value, hint: u8) -> Res<Value> {
        let Value::Obj(o) = v else { return Ok(v.clone()) };
        if let Kind::Prim(p) = &self.obj(*o).kind { return Ok(p.clone()); }
        let is_date = matches!(self.obj(*o).kind, Kind::Date(_));
        let tp = self.wk.to_primitive.clone();
        if !tp.is_empty() && !is_date {
            let ex = self.get(v, &tp)?;
            if !ex.is_nullish() {
                if !self.is_callable(&ex) { return self.type_err("Symbol.toPrimitive não é uma função"); }
                let h = Value::str(match hint { HINT_STRING => "string", HINT_NUMBER => "number", _ => "default" });
                let r = self.call(&ex, v.clone(), &[h])?;
                if matches!(r, Value::Obj(_)) { return self.type_err("Symbol.toPrimitive devolveu um objeto"); }
                return Ok(r);
            }
        }
        if is_date && tp.len() > 0 {
            // Date.prototype[Symbol.toPrimitive] pode ter sido trocado: só o padrão segue pelo atalho
            let ex = self.get(v, &tp)?;
            if let Value::Obj(f) = &ex { if !matches!(self.obj(*f).kind, Kind::Native(..)) {
                let h = Value::str(match hint { HINT_STRING => "string", HINT_NUMBER => "number", _ => "default" });
                let r = self.call(&ex, v.clone(), &[h])?;
                if matches!(r, Value::Obj(_)) { return self.type_err("Symbol.toPrimitive devolveu um objeto"); }
                return Ok(r);
            } }
            if hint == HINT_NUMBER { if let Kind::Date(t) = self.obj(*o).kind { return Ok(Value::Num(t)); } }
        }
        let hint_string = hint == HINT_STRING || (hint == HINT_DEFAULT && is_date);
        let order = if hint_string { ["toString", "valueOf"] } else { ["valueOf", "toString"] };
        for m in order {
            let f = self.get(v, m)?;
            if self.is_callable(&f) {
                let r = self.call(&f, v.clone(), &[])?;
                if !matches!(r, Value::Obj(_)) { return Ok(r); }
            }
        }
        self.type_err("não consegui converter o objeto para um valor primitivo")
    }
    pub fn to_number(&mut self, v: &Value) -> Res<f64> {
        Ok(match v {
            Value::Undef => f64::NAN, Value::Null => 0.0, Value::Bool(b) => if *b { 1.0 } else { 0.0 }, Value::Num(n) => *n,
            Value::Str(s) => str_to_num(s), Value::Sym(_) => return self.type_err("símbolo não vira número"),
            Value::Big(_) => return self.type_err("não dá para converter um BigInt em número (use Number(x))"),
            Value::Obj(_) => { let p = self.to_primitive(v, false)?; return self.to_number(&p); }
        })
    }
    /// C31: ToNumeric: Number ou BigInt.
    pub fn to_numeric(&mut self, v: &Value) -> Res<Value> {
        match v {
            Value::Num(_) | Value::Big(_) => Ok(v.clone()),
            Value::Obj(_) => { let p = self.to_prim(v, HINT_NUMBER)?; if let Value::Big(_) = p { return Ok(p); } Ok(Value::Num(self.to_number(&p)?)) }
            _ => Ok(Value::Num(self.to_number(v)?)),
        }
    }
    pub fn to_str(&mut self, v: &Value) -> Res<Rc<str>> {
        Ok(match v {
            Value::Str(s) => s.clone(),
            Value::Undef => "undefined".into(), Value::Null => "null".into(), Value::Bool(b) => if *b { "true".into() } else { "false".into() },
            Value::Num(n) => Rc::from(num_to_string(*n).as_str()),
            Value::Big(b) => Rc::from(b.to_string_radix(10).as_str()),
            Value::Sym(_) => return self.type_err("símbolo não vira texto"),
            Value::Obj(_) => { let p = self.to_primitive(v, true)?; return self.to_str(&p); }
        })
    }
    pub fn to_string_lossy(&mut self, v: &Value) -> String {
        match v { Value::Sym(s) => sym_text(s), _ => self.to_str(v).map(|s| s.to_string()).unwrap_or_else(|_| "[objeto]".into()) }
    }
    pub fn to_object(&mut self, v: &Value) -> Res<Oid> {
        match v {
            Value::Obj(o) => Ok(*o),
            Value::Undef | Value::Null => self.type_err(&format!("não dá para ler propriedades de {}", type_name(v))),
            _ => { let p = match v { Value::Str(_) => self.protos.string, Value::Num(_) => self.protos.number, Value::Bool(_) => self.protos.boolean, Value::Big(_) => self.protos.bigint, _ => self.protos.symbol }; self.new_obj_proto(p, Kind::Prim(v.clone()), "Object") }
        }
    }
    pub fn key_of(&mut self, v: &Value) -> Res<Rc<str>> {
        match v { Value::Sym(s) => Ok(s.clone()), Value::Num(n) if *n >= 0.0 && n.fract() == 0.0 && *n < 4e9 => Ok(Rc::from(format!("{}", *n as u64).as_str())), _ => { let p = self.to_primitive(v, true)?; if let Value::Sym(s) = p { return Ok(s); } self.to_str(&p) } }
    }
    pub fn typeof_(&self, v: &Value) -> &'static str {
        match v {
            Value::Obj(o) => if self.is_callable(v) { "function" } else { let _ = o; "object" },
            Value::Null => "object",
            _ => type_name(v),
        }
    }
    pub fn is_callable(&self, v: &Value) -> bool {
        match v { Value::Obj(o) => match &self.obj(*o).kind { Kind::Closure(..) | Kind::Native(..) | Kind::Bound(..) => true, Kind::Proxy(t, _) => self.is_callable(t), _ => false }, _ => false }
    }
    pub fn is_array(&self, v: &Value) -> bool { match v { Value::Obj(o) => match &self.obj(*o).kind { Kind::Array(_) => true, Kind::Proxy(t, _) => self.is_array(t), _ => false }, _ => false } }

    pub fn loose_eq(&mut self, a: &Value, b: &Value) -> Res<bool> {
        // C31: BigInt com Number, texto e booleano compara o valor matemático
        match (a, b) {
            (Value::Big(x), Value::Big(y)) => return Ok(x == y),
            (Value::Big(x), Value::Num(n)) | (Value::Num(n), Value::Big(x)) => return Ok(x.cmp_f64(*n) == Some(core::cmp::Ordering::Equal)),
            (Value::Big(x), Value::Str(t)) | (Value::Str(t), Value::Big(x)) => return Ok(crate::bigint::BigInt::from_js_str(t).is_some_and(|y| **x == y)),
            (Value::Big(_), Value::Bool(t)) => return self.loose_eq(a, &Value::Num(if *t { 1.0 } else { 0.0 })),
            (Value::Bool(t), Value::Big(_)) => return self.loose_eq(&Value::Num(if *t { 1.0 } else { 0.0 }), b),
            _ => {}
        }
        Ok(match (a, b) {
            (Value::Undef | Value::Null, Value::Undef | Value::Null) => true,
            (Value::Undef | Value::Null, _) | (_, Value::Undef | Value::Null) => false,
            (Value::Num(_), Value::Str(_)) | (Value::Str(_), Value::Num(_)) | (Value::Bool(_), _) | (_, Value::Bool(_)) => {
                if matches!((a, b), (Value::Bool(_), Value::Bool(_))) { return Ok(a == b); }
                if matches!(a, Value::Obj(_)) || matches!(b, Value::Obj(_)) {
                    let (x, y) = (self.to_prim(a, HINT_DEFAULT)?, self.to_prim(b, HINT_DEFAULT)?);
                    return self.loose_eq(&x, &y);
                }
                self.to_number(a)? == self.to_number(b)?
            }
            (Value::Obj(_), Value::Obj(_)) => a == b,
            (Value::Obj(_), _) => { let x = self.to_prim(a, HINT_DEFAULT)?; self.loose_eq(&x, b)? }
            (_, Value::Obj(_)) => { let y = self.to_prim(b, HINT_DEFAULT)?; self.loose_eq(a, &y)? }
            _ => a == b,
        })
    }

    // ───────────── propriedades ─────────────

    /// Acha a propriedade seguindo os protótipos: (objeto onde está, valor).
    pub(crate) fn lookup(&self, mut o: Oid, k: &str) -> Option<(Oid, PVal)> {
        for _ in 0..1000 {
            let ob = self.obj(o);
            if let Some(s) = ob.props.get(k) { return Some((o, s.val.clone())); }
            o = ob.proto?;
        }
        None
    }

    pub fn get(&mut self, v: &Value, k: &str) -> Res<Value> { self.get_with_this(v, k, v) }

    pub fn get_with_this(&mut self, v: &Value, k: &str, this: &Value) -> Res<Value> {
        let o = match v {
            Value::Str(s) => {
                if k == "length" { return Ok(Value::Num(s.encode_utf16().count() as f64)); }
                if let Some(i) = array_index(k) { return Ok(utf16_at(s, i).map(|c| Value::Str(Rc::from(c.as_str()))).unwrap_or(Value::Undef)); }
                match self.protos.string { Some(p) => p, None => return Ok(Value::Undef) }
            }
            Value::Num(_) => match self.protos.number { Some(p) => p, None => return Ok(Value::Undef) },
            Value::Bool(_) => match self.protos.boolean { Some(p) => p, None => return Ok(Value::Undef) },
            Value::Big(_) => match self.protos.bigint { Some(p) => p, None => return Ok(Value::Undef) },
            Value::Sym(s) => { if k == "description" { return Ok(sym_description(s).map(Value::str).unwrap_or(Value::Undef)); } match self.protos.symbol { Some(p) => p, None => return Ok(Value::Undef) } }
            Value::Undef | Value::Null => return self.type_err(&format!("não dá para ler '{}' de {}", k, type_name(v))),
            Value::Obj(o) => *o,
        };
        // objetos com propriedades "virtuais"
        match &self.obj(o).kind {
            Kind::Proxy(t, h) => {
                let (t, h) = (t.clone(), h.clone());
                return match self.trap(&h, "get")? { Some(f) => self.call(&f, h, &[t, Self::key_value(k), this.clone()]), None => self.get_with_this(&t, k, this) };
            }
            Kind::Array(a) => {
                if k == "length" { return Ok(Value::Num(a.len() as f64)); }
                if let Some(i) = array_index(k) { if let Some(x) = a.get(i) { if !x.is_hole() { return Ok(x.clone()); } } }
            }
            Kind::Prim(Value::Str(s)) if k == "length" => return Ok(Value::Num(s.encode_utf16().count() as f64)),
            // C31: índice de array tipado nunca vai ao protótipo
            Kind::Typed(tv) => if let Some(i) = crate::typed::numeric_key(k) { return Ok(i.and_then(|i| tv.get(i)).unwrap_or(Value::Undef)); },
            Kind::Node(n) => { let n = *n; if let Some(r) = crate::dom::node_get(self, n, k) { return r; } }
            Kind::Closure(f, ..) if k == "prototype" && !f.arrow && self.obj(o).props.get("prototype").is_none() && !(f.is_async && !f.generator) => {
                // C29: o `prototype` de uma função geradora é o protótipo dos objetos geradores dela (sem `constructor`)
                if f.generator {
                    let gp = if f.is_async { self.protos.async_generator } else { self.protos.generator };
                    let p = self.new_obj_proto(gp, Kind::Plain, "Object")?;
                    self.define(o, "prototype", Value::Obj(p), false);
                    return Ok(Value::Obj(p));
                }
                let p = self.new_object()?;
                self.define(p, "constructor", Value::Obj(o), false);
                self.define(o, "prototype", Value::Obj(p), false);
                return Ok(Value::Obj(p));
            }
            _ => {}
        }
        match self.lookup(o, k) {
            Some((_, PVal::Data(x))) => Ok(x),
            Some((_, PVal::Acc(Some(g), _))) => self.call(&Value::Obj(g), this.clone(), &[]),
            Some((_, PVal::Acc(None, _))) => Ok(Value::Undef),
            None => Ok(Value::Undef),
        }
    }

    pub fn put(&mut self, v: &Value, k: &str, val: Value) -> Res<()> {
        let Value::Obj(o) = v else {
            if v.is_nullish() { return self.type_err(&format!("não dá para gravar '{}' em {}", k, type_name(v))); }
            return Ok(()); // primitivos: ignora (modo não estrito)
        };
        let o = *o;
        if let Kind::Proxy(t, h) = self.obj(o).kind.clone() {
            return match self.trap(&h, "set")? { Some(f) => { self.call(&f, h, &[t, Self::key_value(k), val, v.clone()])?; Ok(()) } None => self.put(&t, k, val) };
        }
        if let Kind::Typed(tv) = &self.obj(o).kind {
            if let Some(i) = crate::typed::numeric_key(k) { let tv = tv.clone(); return self.typed_store(&tv, i, &val); }
        }
        match &mut self.obj_mut(o).kind {
            Kind::Array(a) => {
                if k == "length" {
                    let n = match &val { Value::Num(n) if *n >= 0.0 && n.fract() == 0.0 && *n < 4.3e9 => *n as usize, _ => return self.range_err("tamanho de array inválido") };
                    if n > 50_000_000 { return Err(Ctl::Abort("array grande demais".into())); }
                    a.resize(n, Value::hole());
                    return Ok(());
                }
                if let Some(i) = array_index(k) {
                    if i < a.len() { a[i] = val; return Ok(()); }
                    if i < a.len() + 1_000_000 { a.resize(i, Value::hole()); a.push(val); return Ok(()); }
                }
            }
            Kind::Node(n) => { let n = *n; if let Some(r) = crate::dom::node_set(self, n, k, &val) { return r; } }
            _ => {}
        }
        match self.lookup(o, k) {
            Some((_, PVal::Acc(_, Some(s)))) => { self.call(&Value::Obj(s), v.clone(), &[val])?; return Ok(()); }
            Some((_, PVal::Acc(_, None))) => return Ok(()),
            Some((owner, PVal::Data(_))) if owner == o => {
                let ob = self.obj_mut(o);
                if let Some(i) = ob.props.find(k) { if ob.props.slots[i].writable { ob.props.slots[i].val = PVal::Data(val); } }
                return Ok(());
            }
            _ => {}
        }
        if !self.obj(o).extensible { return Ok(()); }
        self.obj_mut(o).props.set(Rc::from(k), PVal::Data(val), true);
        Ok(())
    }

    pub fn has_property(&mut self, o: Oid, k: &str) -> bool { self.has_prop(o, k).unwrap_or(false) }
    /// C29: `k in o` (o erro de uma armadilha `has` chega a quem perguntou).
    /// C31: grava num array tipado (converte primeiro, mesmo fora dos limites, como manda a especificação).
    pub fn typed_store(&mut self, tv: &crate::typed::View, i: Option<usize>, val: &Value) -> Res<()> {
        let v = if tv.ty.is_big() { Value::Big(self.to_bigint(val)?) } else { Value::Num(match val { Value::Num(n) => *n, _ => self.to_number(val)? }) };
        if let Some(i) = i { tv.set_raw(i, &v); }
        Ok(())
    }
    /// C31: ToBigInt.
    pub fn to_bigint(&mut self, v: &Value) -> Res<Rc<crate::bigint::BigInt>> {
        use crate::bigint::BigInt;
        let p = self.to_prim(v, HINT_NUMBER)?;
        match p {
            Value::Big(b) => Ok(b),
            Value::Bool(t) => Ok(Rc::new(BigInt::from_u64(t as u64))),
            Value::Str(s) => match BigInt::from_js_str(&s) { Some(b) => Ok(Rc::new(b)), None => { let e = self.protos.syntax_error; self.throw(e, &format!("não dá para converter \"{s}\" em BigInt")) } },
            Value::Num(_) => self.type_err("não dá para converter um Number em BigInt aqui (use BigInt(x))"),
            _ => self.type_err("não dá para converter isso em BigInt"),
        }
    }

    pub fn has_prop(&mut self, o: Oid, k: &str) -> Res<bool> {
        if let Kind::Proxy(t, h) = self.obj(o).kind.clone() {
            return match self.trap(&h, "has")? { Some(f) => Ok(self.call(&f, h, &[t, Self::key_value(k)])?.truthy()), None => match t { Value::Obj(to) => self.has_prop(to, k), _ => Ok(false) } };
        }
        Ok(self.has_own_or_proto(o, k))
    }
    fn has_own_or_proto(&mut self, o: Oid, k: &str) -> bool {
        match &self.obj(o).kind {
            Kind::Array(a) => { if k == "length" { return true; } if let Some(i) = array_index(k) { if i < a.len() && !a[i].is_hole() { return true; } } }
            Kind::Typed(tv) => if let Some(i) = crate::typed::numeric_key(k) { return i.is_some_and(|i| i < tv.len && tv.alive()); },
            Kind::Node(n) => { let n = *n; if crate::dom::node_get(self, n, k).is_some() { return true; } }
            _ => {}
        }
        self.lookup(o, k).is_some()
    }
    pub fn delete(&mut self, o: Oid, k: &str) -> bool { self.delete_prop(o, k).unwrap_or(false) }
    /// C29: `delete o[k]` (o erro de uma armadilha `deleteProperty` chega a quem apagou).
    pub fn delete_prop(&mut self, o: Oid, k: &str) -> Res<bool> {
        if let Kind::Proxy(t, h) = self.obj(o).kind.clone() {
            return match self.trap(&h, "deleteProperty")? { Some(f) => Ok(self.call(&f, h, &[t, Self::key_value(k)])?.truthy()), None => match t { Value::Obj(to) => self.delete_prop(to, k), _ => Ok(false) } };
        }
        Ok(self.delete_own(o, k))
    }
    fn delete_own(&mut self, o: Oid, k: &str) -> bool {
        if let Kind::Array(a) = &mut self.obj_mut(o).kind { if let Some(i) = array_index(k) { if i < a.len() { a[i] = Value::hole(); return true; } } }
        if let Kind::Typed(tv) = &self.obj(o).kind { if let Some(i) = crate::typed::numeric_key(k) { return !i.is_some_and(|i| i < tv.len); } }
        let ob = self.obj_mut(o);
        if let Some(s) = ob.props.get(k) { if !s.configurable { return false; } }
        ob.props.remove(k);
        true
    }
    /// Chaves próprias enumeráveis (índices primeiro, como manda a ordem do JS).
    /// Chaves próprias, passando pela armadilha `ownKeys` de um Proxy.
    pub fn keys(&mut self, o: Oid, only_enum: bool) -> Vec<Rc<str>> {
        if let Kind::Proxy(t, h) = self.obj(o).kind.clone() {
            if let Ok(Some(trap)) = self.trap(&h, "ownKeys") {
                let Ok(r) = self.call(&trap, h.clone(), &[t.clone()]) else { return Vec::new() };
                let list = self.iterate(&r).unwrap_or_default();
                let all: Vec<Rc<str>> = list.iter().filter_map(|k| self.key_of(k).ok()).collect();
                if !only_enum { return all; }
                // Object.keys(proxy): só as enumeráveis (pela armadilha getOwnPropertyDescriptor, ou no alvo)
                let gopd = self.trap(&h, "getOwnPropertyDescriptor").ok().flatten();
                let mut out = Vec::new();
                for k in all {
                    if k.starts_with('\0') { continue; }
                    let en = match &gopd {
                        Some(f) => match self.call(f, h.clone(), &[t.clone(), Self::key_value(&k)]) { Ok(d @ Value::Obj(_)) => self.get(&d, "enumerable").map(|e| e.truthy()).unwrap_or(false), _ => false },
                        None => match &t { Value::Obj(to) => { let to = *to; match self.obj(to).props.get(&k).map(|s| s.enumerable) { Some(e) => e, None => matches!(&self.obj(to).kind, Kind::Array(_)) || self.has_property(to, &k) } } _ => false },
                    };
                    if en { out.push(k); }
                }
                return out;
            }
            return match t { Value::Obj(to) => self.keys(to, only_enum), _ => Vec::new() };
        }
        self.own_keys(o, only_enum)
    }
    /// Armadilha `nome` do manipulador de um Proxy (se for função).
    pub fn trap(&mut self, h: &Value, name: &str) -> Res<Option<Value>> {
        if h.is_nullish() { return self.type_err("o Proxy foi revogado"); }
        let f = self.get(h, name)?;
        Ok(if self.is_callable(&f) { Some(f) } else { None })
    }
    /// C29: `Object.getPrototypeOf` (armadilha `getPrototypeOf` de um Proxy).
    pub fn proto_of(&mut self, o: Oid) -> Res<Option<Oid>> {
        if let Kind::Proxy(t, h) = self.obj(o).kind.clone() {
            return match self.trap(&h, "getPrototypeOf")? {
                Some(f) => match self.call(&f, h, &[t])? { Value::Obj(p) => Ok(Some(p)), Value::Null => Ok(None), _ => self.type_err("getPrototypeOf do Proxy precisa devolver objeto ou null") },
                None => match t { Value::Obj(to) => self.proto_of(to), _ => Ok(None) },
            };
        }
        Ok(self.obj(o).proto)
    }
    /// C29: `Object.setPrototypeOf` → conseguiu (objeto não extensível ou ciclo: não).
    pub fn set_proto(&mut self, o: Oid, p: Option<Oid>) -> Res<bool> {
        if let Kind::Proxy(t, h) = self.obj(o).kind.clone() {
            return match self.trap(&h, "setPrototypeOf")? {
                Some(f) => Ok(self.call(&f, h, &[t, p.map(Value::Obj).unwrap_or(Value::Null)])?.truthy()),
                None => match t { Value::Obj(to) => self.set_proto(to, p), _ => Ok(false) },
            };
        }
        if self.obj(o).proto == p { return Ok(true); }
        if !self.obj(o).extensible { return Ok(false); }
        let mut q = p;
        for _ in 0..10_000 { match q { Some(x) if x == o => return Ok(false), Some(x) => q = self.obj(x).proto, None => break } }
        self.obj_mut(o).proto = p;
        Ok(true)
    }
    /// C29: `Object.isExtensible` / `Object.preventExtensions` (armadilhas do Proxy).
    pub fn is_extensible(&mut self, o: Oid) -> Res<bool> {
        if let Kind::Proxy(t, h) = self.obj(o).kind.clone() {
            return match self.trap(&h, "isExtensible")? { Some(f) => Ok(self.call(&f, h, &[t])?.truthy()), None => match t { Value::Obj(to) => self.is_extensible(to), _ => Ok(false) } };
        }
        Ok(self.obj(o).extensible)
    }
    pub fn prevent_extensions(&mut self, o: Oid) -> Res<bool> {
        if let Kind::Proxy(t, h) = self.obj(o).kind.clone() {
            return match self.trap(&h, "preventExtensions")? { Some(f) => Ok(self.call(&f, h, &[t])?.truthy()), None => match t { Value::Obj(to) => self.prevent_extensions(to), _ => Ok(false) } };
        }
        self.obj_mut(o).extensible = false;
        Ok(true)
    }

    /// Chave de propriedade como valor JS (símbolos voltam a ser `Symbol`).
    pub fn key_value(k: &str) -> Value { if k.starts_with('\0') && k[1..].contains('\0') { Value::Sym(Rc::from(k)) } else { Value::str(k) } }

    pub fn own_keys(&self, o: Oid, only_enum: bool) -> Vec<Rc<str>> {
        let ob = self.obj(o);
        let mut v: Vec<Rc<str>> = Vec::new();
        match &ob.kind {
            Kind::Array(a) => for (i, x) in a.iter().enumerate() { if !x.is_hole() { v.push(Rc::from(format!("{i}").as_str())); } },
            Kind::Typed(tv) => if tv.alive() { for i in 0..tv.len { v.push(Rc::from(format!("{i}").as_str())); } },
            Kind::Prim(Value::Str(s)) => for i in 0..s.encode_utf16().count() { v.push(Rc::from(format!("{i}").as_str())); },
            _ => {}
        }
        let mut idx: Vec<(usize, Rc<str>)> = Vec::new();
        for s in &ob.props.slots {
            if (only_enum && !s.enumerable) || s.key.starts_with('\0') { continue; }
            match array_index(&s.key) { Some(i) => idx.push((i, s.key.clone())), None => {} }
        }
        idx.sort_by_key(|x| x.0);
        v.extend(idx.into_iter().map(|x| x.1));
        for s in &ob.props.slots {
            if (only_enum && !s.enumerable) || s.key.starts_with('\0') || array_index(&s.key).is_some() { continue; }
            v.push(s.key.clone());
        }
        v
    }

    // ───────────── chamadas ─────────────

    pub fn call(&mut self, f: &Value, this: Value, args: &[Value]) -> Res {
        let Value::Obj(fo) = f else { let n = self.to_string_lossy(f); return self.type_err(&format!("{} não é uma função", clip(&n))); };
        let fo = *fo;
        self.depth += 1;
        if self.depth > MAX_CALL_DEPTH { self.depth -= 1; return self.range_err("pilha de chamadas cheia (recursão demais)"); }
        let r = self.call_inner(fo, this, args, Value::Undef);
        self.depth -= 1;
        r
    }

    fn call_inner(&mut self, fo: Oid, this: Value, args: &[Value], new_target: Value) -> Res {
        // C29: gerador e função async: corrotina no bytecode (para no `yield`/`await` e volta depois)
        if let Kind::Closure(func, scope, _, class, _) = &self.obj(fo).kind {
            if func.generator || func.is_async {
                let (func, scope, has_class) = (func.clone(), scope.clone(), class.is_some());
                if let Some(r) = crate::vm::coro::call(self, fo, &func, scope, this.clone(), args, new_target.clone(), has_class) { return r; }
            }
        }
        // C28: closure já traduzida, sem classe nem gerador: direto para o bytecode (sem copiar o `Kind`)
        if self.vm {
            if let Kind::Closure(func, scope, _, None, _) = &self.obj(fo).kind {
                if !func.generator && !func.is_async {
                    if let Some(Some(code)) = func.bc.get() {
                        let (code, scope, arrow, is_async) = (code.clone(), scope.clone(), func.arrow, func.is_async);
                        let this = if arrow { Value::Undef } else if this.is_nullish() && !func.strict { Value::Obj(self.global) } else { this };
                        let fr = crate::vm::run::Frame { callee: fo, this, args, new_target, arrow, coro: false };
                        let r = crate::vm::run::run(self, &code, scope, &fr);
                        return if is_async { self.async_result(r) } else { r };
                    }
                }
            }
        }
        match self.obj(fo).kind.clone() {
            Kind::Native(f, data) => f(self, this, args, &data),
            Kind::Proxy(t, h) => match self.trap(&h, "apply")? {
                Some(f) => { let a = self.new_array(args.to_vec())?; self.call(&f, h, &[t, this, a]) }
                None => self.call(&t, this, args),
            },
            Kind::Bound(t, bthis, bargs) => {
                let mut a = bargs.clone();
                a.extend_from_slice(args);
                if new_target.is_nullish() { self.call(&t, bthis, &a) } else { self.construct(&t, &a, None) }
            }
            Kind::Closure(func, scope, home, class, _) => {
                if func.generator { return self.type_err("geradores (function*) ainda não são suportados"); }
                if class.is_some() && new_target.is_nullish() { return self.type_err("construtor de classe precisa de 'new'"); }
                let this = if func.arrow { None } else if this.is_nullish() && class.is_none() && !func.strict { Some(Value::Obj(self.global)) } else { Some(this) };
                // C28 (N3a): função traduzida roda no bytecode (a tradução vem na hora em que vale a pena)
                if self.vm && (self.vm_eager || crate::vm::hot(&func)) {
                    if let Some(code) = crate::vm::code_of(&func) {
                        let fr = crate::vm::run::Frame { callee: fo, this: this.unwrap_or(Value::Undef), args, new_target, arrow: func.arrow, coro: false };
                        let r = crate::vm::run::run(self, &code, scope, &fr);
                        if func.is_async { return self.async_result(r); }
                        return r;
                    }
                }
                let sc = Rc::new(Scope { vars: RefCell::new(Vec::new()), parent: Some(scope), this: RefCell::new(this), func: Some(fo), new_target, global: false });
                let _ = home;
                let r = self.run_function(&func, &sc, args);
                if func.is_async { return self.async_result(r); }
                r
            }
            _ => self.type_err("o objeto não é uma função"),
        }
    }

    fn run_function(&mut self, func: &Rc<Func>, sc: &Rc<Scope>, args: &[Value]) -> Res {
        if func.uses_args {
            let a = self.new_array(args.to_vec())?;
            sc.declare(&Rc::from("arguments"), a, 0);
        }
        for (i, (p, d)) in func.params.iter().enumerate() {
            let mut v = args.get(i).cloned().unwrap_or(Value::Undef);
            if matches!(v, Value::Undef) { if let Some(d) = d { v = self.eval(d, sc)?; } }
            self.bind(p, v, sc, Some(VarKind::Let))?;
        }
        if let Some(r) = &func.rest {
            let rest = args.get(func.params.len()..).map(|s| s.to_vec()).unwrap_or_default();
            let a = self.new_array(rest)?;
            self.bind(r, a, sc, Some(VarKind::Let))?;
        }
        if let Some(e) = &func.expr_body { return self.eval(e, sc); }
        self.hoist(&func.body, sc, true);
        match self.exec_block_in(&func.body, sc) {
            Ok(()) => Ok(Value::Undef),
            Err(Ctl::Return(v)) => Ok(v),
            Err(Ctl::Break(_)) | Err(Ctl::Continue(_)) => Ok(Value::Undef),
            Err(e) => Err(e),
        }
    }

    /// `async function`: o resultado vira uma promessa (já resolvida: o corpo roda até o fim de uma vez).
    fn async_result(&mut self, r: Res) -> Res {
        match r {
            Ok(v) => crate::builtins::promise_resolved(self, v),
            Err(Ctl::Throw(e)) => crate::builtins::promise_rejected(self, e),
            Err(e) => Err(e),
        }
    }

    pub fn construct(&mut self, f: &Value, args: &[Value], new_target: Option<Value>) -> Res {
        let Value::Obj(fo) = f else { return self.type_err("não é um construtor") };
        let fo = *fo;
        let nt = new_target.unwrap_or_else(|| f.clone());
        self.depth += 1;
        if self.depth > MAX_CALL_DEPTH { self.depth -= 1; return self.range_err("pilha de chamadas cheia (recursão demais)"); }
        let r = (|| -> Res {
            match self.obj(fo).kind.clone() {
                Kind::Native(nf, data) => {
                    // nativos sabem construir: recebem `this` = marcador com o protótipo do new.target
                    let proto = match self.get(&nt, "prototype")? { Value::Obj(p) => Some(p), _ => self.protos.object };
                    let marker = Value::Obj(self.new_obj_proto(proto, Kind::Plain, "Object")?);
                    let r = nf(self, marker.clone(), args, &data_with_new(&data))?;
                    Ok(if matches!(r, Value::Obj(_)) { r } else { marker })
                }
                Kind::Bound(t, _, bargs) => { let mut a = bargs.clone(); a.extend_from_slice(args); self.construct(&t, &a, None) }
                Kind::Proxy(t, h) => match self.trap(&h, "construct")? {
                    Some(f) => { let a = self.new_array(args.to_vec())?; self.call(&f, h, &[t, a, nt.clone()]) }
                    None => self.construct(&t, args, Some(if nt == Value::Obj(fo) { t.clone() } else { nt.clone() })),
                },
                Kind::Closure(func, _, _, class, _) => {
                    if func.arrow || (func.name.is_none() && false) { return self.type_err("setas não são construtores"); }
                    if func.generator || func.is_async { return self.type_err("geradores e funções async não são construtores"); }
                    let derived = func.derived || class.as_ref().is_some_and(|c| c.extends.is_some());
                    let proto = match self.get(&nt, "prototype")? { Value::Obj(p) => Some(p), _ => self.protos.object };
                    let obj = Value::Obj(self.new_obj_proto(proto, Kind::Plain, "Object")?);
                    if !derived { if let Some(c) = &class { self.init_fields(fo, c, &obj)?; } }
                    let r = self.call_inner(fo, obj.clone(), args, nt.clone())?;
                    Ok(if matches!(r, Value::Obj(_)) { r } else { obj })
                }
                _ => self.type_err("não é um construtor"),
            }
        })();
        self.depth -= 1;
        r
    }

    /// Campos de instância de uma classe (`x = 1;`), com `this` = o objeto novo.
    pub fn init_fields(&mut self, ctor: Oid, class: &Rc<Class>, obj: &Value) -> Res<()> {
        let scope = match &self.obj(ctor).kind { Kind::Closure(_, s, _, _, fs) => fs.clone().unwrap_or_else(|| s.clone()), _ => return Ok(()) };
        for (is_static, key, kind, val) in &class.members {
            if *is_static || *kind != MemberKind::Field { continue; }
            let sc = Rc::new(Scope { vars: RefCell::new(Vec::new()), parent: Some(scope.clone()), this: RefCell::new(Some(obj.clone())), func: Some(ctor), new_target: Value::Undef, global: false });
            let k = self.prop_key(key, &sc)?;
            let v = self.eval(val, &sc)?;
            if let Value::Obj(o) = obj { self.obj_mut(*o).props.set(k, PVal::Data(v), true); }
        }
        Ok(())
    }

    // ───────────── escopos ─────────────

    pub fn lookup_var(&mut self, n: &str, sc: &Rc<Scope>) -> Res<Value> {
        let mut s = Some(sc.clone());
        while let Some(c) = s {
            let hit = c.vars.borrow().iter().find(|x| &*x.0 == n || &*x.0 == WITH).map(|x| (x.0.clone(), x.1.clone(), x.2));
            if let Some((name, v, fl)) = hit {
                if &*name == WITH {
                    if let Value::Obj(o) = &v { if self.has_property(*o, n) { return self.get(&v, n); } }
                    // nome não está no objeto do `with`: segue procurando (pode haver variável normal neste escopo)
                    if let Some(x) = c.vars.borrow().iter().find(|x| &*x.0 == n) { return Ok(x.1.clone()); }
                } else {
                    if fl & F_TDZ != 0 { return self.ref_err(&format!("'{n}' usada antes de ser declarada")); }
                    if fl & F_IMPORT != 0 { return crate::module::read_import(self, &v); }
                    return Ok(v);
                }
            }
            // C31: o escopo de um módulo marca `global` (os nomes dele são fixos) mas tem o global de verdade por cima
            if c.global && c.parent.is_some() { s = c.parent.clone(); continue; }
            if c.global {
                let g = self.global;
                if self.has_property(g, n) { return self.get(&Value::Obj(g), n); }
                if n == "undefined" { return Ok(Value::Undef); }
                return self.ref_err(&format!("{n} não está definido"));
            }
            s = c.parent.clone();
        }
        self.ref_err(&format!("{n} não está definido"))
    }

    pub(crate) fn assign_var(&mut self, n: &Name, v: Value, sc: &Rc<Scope>) -> Res<()> {
        let mut s = Some(sc.clone());
        while let Some(c) = s {
            let with = c.vars.borrow().iter().find(|x| &*x.0 == WITH).map(|x| x.1.clone());
            if let Some(Value::Obj(o)) = &with { if self.has_property(*o, n) { return self.put(&Value::Obj(*o), n, v); } }
            {
                let mut vs = c.vars.borrow_mut();
                if let Some(x) = vs.iter_mut().find(|x| x.0 == *n) {
                    if x.2 & F_IMPORT != 0 { drop(vs); return self.type_err(&format!("'{n}' foi importada: não dá para mudar")); }
                    if x.2 & F_TDZ != 0 { drop(vs); return self.ref_err(&format!("'{n}' usada antes de ser declarada")); }
                    if x.2 & F_CONST != 0 { drop(vs); return self.type_err(&format!("'{n}' é constante")); }
                    x.1 = v;
                    return Ok(());
                }
            }
            if c.global && c.parent.is_none() { let g = Value::Obj(self.global); return self.put(&g, n, v); }
            s = c.parent.clone();
        }
        Ok(())
    }

    /// Escopo de função/programa mais próximo (onde vão os `var`).
    fn var_scope(sc: &Rc<Scope>) -> Rc<Scope> {
        let mut s = sc.clone();
        loop {
            if s.global || s.func.is_some() { return s; }
            match s.parent.clone() { Some(p) => s = p, None => return s }
        }
    }

    fn declare_var(&mut self, n: &Name, v: Option<Value>, sc: &Rc<Scope>, kind: VarKind) -> Res<()> {
        match kind {
            VarKind::Var => {
                let vs = Self::var_scope(sc);
                if vs.global && vs.parent.is_none() {
                    let g = self.global;
                    match v { Some(v) => self.obj_mut(g).props.set(n.clone(), PVal::Data(v), true), None => if !self.has_property(g, n) { self.obj_mut(g).props.set(n.clone(), PVal::Data(Value::Undef), true) } }
                } else {
                    let exists = vs.vars.borrow().iter().any(|x| x.0 == *n);
                    match v { Some(v) => { if exists { self.assign_var(n, v, &vs)?; } else { vs.declare(n, v, 0); } } None => if !exists { vs.declare(n, Value::Undef, 0); } }
                }
            }
            VarKind::Let => sc.declare(n, v.unwrap_or(Value::Undef), 0),
            VarKind::Const => sc.declare(n, v.unwrap_or(Value::Undef), F_CONST),
        }
        Ok(())
    }

    /// Liga um padrão a um valor: declaração (`kind`) ou atribuição (`None`).
    pub fn bind(&mut self, p: &Pat, v: Value, sc: &Rc<Scope>, kind: Option<VarKind>) -> Res<()> {
        match p {
            Pat::Id(n) => match kind { Some(k) => self.declare_var(n, Some(v), sc, k), None => self.assign_var(n, v, sc) },
            Pat::Expr(e) => self.assign_to(e, v, sc),
            Pat::Obj(props, rest) => {
                if v.is_nullish() { return self.type_err("não dá para desestruturar undefined/null"); }
                let mut used = Vec::new();
                for (k, pat, d) in props {
                    let key = self.prop_key(k, sc)?;
                    let mut x = self.get(&v, &key)?;
                    if matches!(x, Value::Undef) { if let Some(d) = d { x = self.eval(d, sc)?; } }
                    used.push(key);
                    self.bind(pat, x, sc, kind)?;
                }
                if let Some(r) = rest {
                    let o = self.new_object()?;
                    if let Value::Obj(src) = &v { for k in self.keys(*src, true) { if !used.contains(&k) { let x = self.get(&v, &k)?; self.define(o, &k, x, true); } } }
                    self.bind(r, Value::Obj(o), sc, kind)?;
                }
                Ok(())
            }
            Pat::Arr(items, rest) => {
                let all = self.iter_take(&v, items.len(), rest.is_some())?;
                for (i, it) in items.iter().enumerate() {
                    let Some((pat, d)) = it else { continue };
                    let mut x = all.get(i).cloned().unwrap_or(Value::Undef);
                    if matches!(x, Value::Undef) { if let Some(d) = d { x = self.eval(d, sc)?; } }
                    self.bind(pat, x, sc, kind)?;
                }
                if let Some(r) = rest { let a = self.new_array(all.get(items.len()..).map(|s| s.to_vec()).unwrap_or_default())?; self.bind(r, a, sc, kind)?; }
                Ok(())
            }
        }
    }

    /// `var` e funções sobem para o topo; `let`/`const`/`class` ficam "mortos" até a declaração (TDZ).
    pub fn hoist(&mut self, body: &[Stmt], sc: &Rc<Scope>, function_level: bool) {
        if function_level { let mut names = Vec::new(); collect_vars(body, &mut names); for n in names { let _ = self.declare_var(&n, None, sc, VarKind::Var); } }
        for s in body {
            match s {
                Stmt::Func(f) => { if let Some(n) = &f.name { let fv = self.make_closure(f, sc, None); if sc.global && sc.parent.is_none() { let g = self.global; self.obj_mut(g).props.set(n.clone(), PVal::Data(fv), true); } else { sc.declare(n, fv, 0); } } }
                Stmt::Var(VarKind::Let | VarKind::Const, d) => for (p, _) in d { let mut ns = Vec::new(); pat_names(p, &mut ns); for n in ns { sc.declare(&n, Value::Undef, F_TDZ); } },
                Stmt::Class(c) => if let Some(n) = &c.name { sc.declare(n, Value::Undef, F_TDZ); },
                Stmt::Export(ExportDecl::Decl(s) | ExportDecl::DefaultDecl(s)) => self.hoist(core::slice::from_ref(&**s), sc, false),
                Stmt::Export(ExportDecl::Default(_)) => sc.declare(&Rc::from("*default*"), Value::Undef, F_TDZ),
                _ => {}
            }
        }
    }

    pub fn make_closure(&mut self, f: &Rc<Func>, sc: &Rc<Scope>, home: Option<Oid>) -> Value {
        f.tree_made.set(true);
        self.make_closure_raw(f, sc, home)
    }
    /// C28: closure criada pelo bytecode (não marca a função como criada pela árvore).
    pub fn make_closure_raw(&mut self, f: &Rc<Func>, sc: &Rc<Scope>, home: Option<Oid>) -> Value {
        let p = if f.generator { if f.is_async { self.protos.async_generator_function } else { self.protos.generator_function }.or(self.protos.function) }
            else if f.is_async { self.protos.async_function.or(self.protos.function) } else { self.protos.function };
        let o = self.alloc(Obj { proto: p, props: Props::default(), kind: Kind::Closure(f.clone(), sc.clone(), home, None, None), extensible: true, class: "Function" });
        if let Some(n) = &f.name { self.define(o, "name", Value::Str(n.clone()), false); }
        self.define(o, "length", Value::Num(f.params.iter().take_while(|p| p.1.is_none()).count() as f64), false);
        Value::Obj(o)
    }

    // ───────────── instruções ─────────────

    pub fn exec_block_in(&mut self, body: &[Stmt], sc: &Rc<Scope>) -> Res<()> {
        for s in body { self.exec(s, sc)?; }
        Ok(())
    }

    fn block(&mut self, body: &[Stmt], sc: &Rc<Scope>) -> Res<()> {
        // só cria um escopo novo se o bloco declara algo com escopo de bloco
        let needs = body.iter().any(|s| matches!(s, Stmt::Var(VarKind::Let | VarKind::Const, _) | Stmt::Func(_) | Stmt::Class(_)));
        if !needs { return self.exec_block_in(body, sc); }
        let inner = Scope::new(Some(sc.clone()));
        self.hoist(body, &inner, false);
        self.exec_block_in(body, &inner)
    }

    pub fn exec(&mut self, s: &Stmt, sc: &Rc<Scope>) -> Res<()> {
        self.tick()?;
        match s {
            Stmt::Expr(e) => { self.eval(e, sc)?; }
            Stmt::Var(k, decls) => {
                for (p, init) in decls {
                    match init {
                        Some(e) => {
                            let v = self.eval_named(e, sc, p)?;
                            self.bind(p, v, sc, Some(*k))?;
                        }
                        None => if *k != VarKind::Var { self.bind(p, Value::Undef, sc, Some(*k))?; },
                    }
                }
            }
            Stmt::Func(_) => {}
            Stmt::Class(c) => { let v = self.eval_class(c, sc)?; if let Some(n) = &c.name { sc.declare(n, v, 0); } }
            Stmt::Return(e) => { let v = match e { Some(e) => self.eval(e, sc)?, None => Value::Undef }; return Err(Ctl::Return(v)); }
            Stmt::If(c, t, e) => { if self.eval(c, sc)?.truthy() { self.exec(t, sc)?; } else if let Some(e) = e { self.exec(e, sc)?; } }
            Stmt::Block(b) => self.block(b, sc)?,
            Stmt::Empty | Stmt::Import(..) => {}
            Stmt::Export(d) => match d {
                ExportDecl::Decl(s) | ExportDecl::DefaultDecl(s) => self.exec(s, sc)?,
                ExportDecl::Default(e) => {
                    let v = self.eval(e, sc)?;
                    // `export default function () {}` em expressão e setas anônimas: o nome é "default"
                    if let (Expr::Function(f), Value::Obj(o)) = (e, &v) { if f.name.is_none() { self.define(*o, "name", Value::str("default"), false); } }
                    sc.declare(&Rc::from("*default*"), v, 0);
                }
                ExportDecl::Named(..) | ExportDecl::All(..) => {}
            },
            Stmt::Throw(e) => { let v = self.eval(e, sc)?; return Err(Ctl::Throw(v)); }
            Stmt::With(o, body) => {
                let v = self.eval(o, sc)?;
                if v.is_nullish() { return self.type_err("with em null/undefined"); }
                let inner = Scope::new(Some(sc.clone()));
                inner.declare(&Name::from(WITH), v, 0);
                self.exec(body, &inner)?;
            }
            Stmt::While(c, body) => {
                while self.eval(c, sc)?.truthy() {
                    match self.exec(body, sc) { Ok(()) => {} Err(Ctl::Break(None)) => break, Err(Ctl::Continue(None)) => continue, Err(e) => return Err(e) }
                }
            }
            Stmt::DoWhile(body, c) => loop {
                match self.exec(body, sc) { Ok(()) => {} Err(Ctl::Break(None)) => break, Err(Ctl::Continue(None)) => {} Err(e) => return Err(e) }
                if !self.eval(c, sc)?.truthy() { break; }
            },
            Stmt::For(init, test, upd, body) => self.exec_for(init, test, upd, body, sc, None)?,
            Stmt::ForIn(kind, pat, of, obj, body) => self.exec_for_in(*kind, pat, *of, obj, body, sc, None)?,
            Stmt::Break(l) => return Err(Ctl::Break(l.clone())),
            Stmt::Continue(l) => return Err(Ctl::Continue(l.clone())),
            Stmt::Labeled(l, body) => {
                let r = match &**body {
                    Stmt::For(i, t, u, b) => self.exec_for(i, t, u, b, sc, Some(l)),
                    Stmt::ForIn(k, p, of, o, b) => self.exec_for_in(*k, p, *of, o, b, sc, Some(l)),
                    other => self.exec(other, sc),
                };
                match r { Err(Ctl::Break(Some(x))) if x == *l => {} r => r? }
            }
            Stmt::Try(body, catch, fin) => {
                let r = self.block(body, sc);
                let r = match (r, catch) {
                    (Err(Ctl::Throw(e)), Some((param, cbody))) => {
                        let inner = Scope::new(Some(sc.clone()));
                        if let Some(p) = param { self.bind(p, e, &inner, Some(VarKind::Let))?; }
                        self.hoist(cbody, &inner, false);
                        self.exec_block_in(cbody, &inner)
                    }
                    (r, _) => r,
                };
                if let Some(f) = fin { self.block(f, sc)?; }
                r?;
            }
            Stmt::Switch(d, cases) => {
                let v = self.eval(d, sc)?;
                let inner = Scope::new(Some(sc.clone()));
                for (_, b) in cases { self.hoist(b, &inner, false); }
                let mut start = None;
                for (i, (t, _)) in cases.iter().enumerate() {
                    if let Some(t) = t { let x = self.eval(t, &inner)?; if x == v { start = Some(i); break; } }
                }
                if start.is_none() { start = cases.iter().position(|c| c.0.is_none()); }
                if let Some(st) = start {
                    for (_, b) in &cases[st..] {
                        match self.exec_block_in(b, &inner) { Ok(()) => {} Err(Ctl::Break(None)) => return Ok(()), Err(e) => return Err(e) }
                    }
                }
            }
        }
        Ok(())
    }

    fn loop_ctl(r: Res<()>, label: Option<&Name>) -> Result<bool, Ctl> {
        // Ok(true) = continua o laço, Ok(false) = sai
        match r {
            Ok(()) => Ok(true),
            Err(Ctl::Break(None)) => Ok(false),
            Err(Ctl::Continue(None)) => Ok(true),
            Err(Ctl::Break(Some(l))) if Some(&l) == label => Ok(false),
            Err(Ctl::Continue(Some(l))) if Some(&l) == label => Ok(true),
            Err(e) => Err(e),
        }
    }

    fn exec_for(&mut self, init: &Option<ForInit>, test: &Option<Expr>, upd: &Option<Expr>, body: &Stmt, sc: &Rc<Scope>, label: Option<&Name>) -> Res<()> {
        let mut lexical: Vec<Name> = Vec::new();
        let mut scope = sc.clone();
        match init {
            Some(ForInit::Var(k, d)) => {
                if *k != VarKind::Var { scope = Scope::new(Some(sc.clone())); for (p, _) in d { pat_names(p, &mut lexical); } }
                for (p, e) in d { let v = match e { Some(e) => self.eval(e, &scope)?, None => Value::Undef }; self.bind(p, v, &scope, Some(*k))?; }
            }
            Some(ForInit::Expr(e)) => { self.eval(e, sc)?; }
            None => {}
        }
        // `let` no for: cada volta tem a sua cópia (closures dentro do laço veem o valor daquela volta); a cópia
        // nova nasce antes do incremento, como manda a especificação
        let copy = |from: &Rc<Scope>| -> Rc<Scope> {
            let s = Scope::new(Some(sc.clone()));
            for n in &lexical { let v = from.vars.borrow().iter().find(|x| x.0 == *n).map(|x| x.1.clone()).unwrap_or(Value::Undef); s.declare(n, v, 0); }
            s
        };
        if !lexical.is_empty() { scope = copy(&scope); }
        loop {
            if let Some(t) = test { if !self.eval(t, &scope)?.truthy() { break; } }
            if !Self::loop_ctl(self.exec(body, &scope), label)? { break; }
            if !lexical.is_empty() { scope = copy(&scope); }
            if let Some(u) = upd { self.eval(u, &scope)?; }
        }
        Ok(())
    }

    #[allow(clippy::too_many_arguments)]
    fn exec_for_in(&mut self, kind: Option<VarKind>, pat: &Pat, of: bool, obj: &Expr, body: &Stmt, sc: &Rc<Scope>, label: Option<&Name>) -> Res<()> {
        if of { return self.exec_for_of(kind, pat, obj, body, sc, label); }
        let v = self.eval(obj, sc)?;
        let items: Vec<Value> = self.for_in_keys(&v)?;
        for it in items {
            let s = if kind.is_some_and(|k| k != VarKind::Var) { Scope::new(Some(sc.clone())) } else { sc.clone() };
            self.bind(pat, it, &s, kind)?;
            if !Self::loop_ctl(self.exec(body, &s), label)? { break; }
        }
        Ok(())
    }

    /// C29: for…of preguiçoso na árvore (o mesmo do bytecode): fecha o iterador ao sair antes do fim. `for await`
    /// (função async que roda na árvore) espera cada passo como o `await` daqui (esvaziando as microtarefas).
    fn exec_for_of(&mut self, kind: Option<VarKind>, pat: &Pat, obj: &Expr, body: &Stmt, sc: &Rc<Scope>, label: Option<&Name>) -> Res<()> {
        let (obj, asy) = match obj { Expr::Unary("@await", x) => (&**x, true), _ => (obj, false) };
        let v = self.eval(obj, sc)?;
        let (it, next) = if asy { crate::vm::coro::get_iter(self, &v, true)? } else { crate::vm::coro::iter_init(self, &v)? };
        let mut idx = 0usize;
        loop {
            let item = if asy {
                let r = self.call(&next, it.clone(), &[])?;
                let r = crate::builtins::await_value(self, r)?;
                if !matches!(r, Value::Obj(_)) { return self.type_err("o resultado do iterador não é um objeto"); }
                if self.get(&r, "done")?.truthy() { break; }
                self.get(&r, "value")?
            } else if matches!(next, Value::Undef) {
                let x = match &it { Value::Obj(o) => match &self.obj(*o).kind { Kind::Array(a) => a.get(idx).cloned().map(Value::unhole), _ => None }, _ => None };
                idx += 1;
                match x { Some(x) => x, None => break }
            } else {
                self.tick()?;
                match crate::vm::coro::iter_step(self, &it, &next)? { Some(x) => x, None => break }
            };
            let s = if kind.is_some_and(|k| k != VarKind::Var) { Scope::new(Some(sc.clone())) } else { sc.clone() };
            let r = match self.bind(pat, item, &s, kind) { Ok(()) => self.exec(body, &s), Err(e) => Err(e) };
            let r = Self::loop_ctl(r, label);
            let close = |rt: &mut Rt, thrown: bool| -> Res<()> {
                if asy {
                    let f = match rt.get(&it, "return") { Ok(f) => f, Err(e) => return if thrown { Ok(()) } else { Err(e) } };
                    if f.is_nullish() { return Ok(()); }
                    let r = rt.call(&f, it.clone(), &[]).and_then(|r| crate::builtins::await_value(rt, r));
                    if thrown { Ok(()) } else { r.map(|_| ()) }
                } else if matches!(next, Value::Undef) { Ok(()) } else { crate::vm::coro::iter_close(rt, &it, thrown) }
            };
            match r {
                Ok(true) => {}
                Ok(false) => { close(self, false)?; break; }
                Err(Ctl::Abort(m)) => return Err(Ctl::Abort(m)),
                Err(Ctl::Throw(e)) => { close(self, true)?; return Err(Ctl::Throw(e)); }
                Err(e) => { close(self, false)?; return Err(e); }
            }
        }
        Ok(())
    }

    /// Chaves de `for (k in v)`: as enumeráveis do objeto e dos protótipos (sem os nativos).
    pub fn for_in_keys(&mut self, v: &Value) -> Res<Vec<Value>> {
        if v.is_nullish() { return Ok(Vec::new()); }
        let mut keys = Vec::new();
        let mut o = Some(self.to_object(v)?);
        let mut seen: Vec<Rc<str>> = Vec::new();
        while let Some(x) = o {
            for k in self.keys(x, false) {
                let enumerable = self.obj(x).props.get(&k).map_or(true, |s| s.enumerable);
                if !seen.contains(&k) { seen.push(k.clone()); if enumerable { keys.push(Value::Str(k)); } }
            }
            o = self.obj(x).proto;
            if o == self.protos.object || o == self.protos.array || o == self.protos.function { break; }
        }
        Ok(keys)
    }

    /// Todos os valores de um iterável (arrays, strings, Map, Set, NodeList, `arguments` e objetos com
    /// `[Symbol.iterator]`).
    /// C29: desestruturação de array: os primeiros `n` itens (com `all`, todos) e fecha o iterador que sobrou
    /// (um gerador sem fim desestrutura sem travar).
    pub fn iter_take(&mut self, v: &Value, n: usize, all: bool) -> Res<Vec<Value>> {
        let (it, next) = crate::vm::coro::iter_init(self, v)?;
        if matches!(next, Value::Undef) {
            let a = match &it { Value::Obj(o) => match &self.obj(*o).kind { Kind::Array(a) => a.iter().map(|x| x.clone().unhole()).collect(), _ => Vec::new() }, _ => Vec::new() };
            return Ok(if all { a } else { a.into_iter().take(n).collect() });
        }
        let mut out = Vec::new();
        while all || out.len() < n {
            self.tick()?;
            match crate::vm::coro::iter_step(self, &it, &next)? { Some(x) => out.push(x), None => return Ok(out) }
            if out.len() > 10_000_000 { return Err(Ctl::Abort("iterável sem fim".into())); }
        }
        crate::vm::coro::iter_close(self, &it, false)?;
        Ok(out)
    }

    pub fn iterate(&mut self, v: &Value) -> Res<Vec<Value>> {
        match v {
            Value::Str(s) => return Ok(s.chars().map(|c| Value::Str(Rc::from(c.to_string().as_str()))).collect()),
            Value::Obj(o) => {
                match &self.obj(*o).kind {
                    Kind::Array(a) => return Ok(a.iter().map(|x| x.clone().unhole()).collect()),
                    Kind::Typed(tv) => { let tv = tv.clone(); return Ok((0..tv.len).filter_map(|i| tv.get(i)).collect()); }
                    Kind::Set(s) => return Ok(s.clone()),
                    Kind::Map(m) => { let m = m.clone(); let mut out = Vec::new(); for (k, x) in m { out.push(self.new_array(vec![k, x])?); } return Ok(out); }
                    Kind::Iter(..) => {}
                    _ => {}
                }
                let it_key = match &self.sym_iterator { Value::Sym(s) => s.clone(), _ => Rc::from("") };
                let f = self.get(v, &it_key)?;
                if !self.is_callable(&f) {
                    // tipo-array (NodeList, HTMLCollection, `arguments`)
                    let n = self.get(v, "length")?;
                    if let Value::Num(n) = n { let mut out = Vec::new(); for i in 0..(n as usize).min(10_000_000) { out.push(self.get(v, &format!("{i}"))?); } return Ok(out); }
                    return self.type_err("o valor não é iterável");
                }
                let it = self.call(&f, v.clone(), &[])?;
                let next = self.get(&it, "next")?;
                let mut out = Vec::new();
                loop {
                    self.tick()?;
                    let r = self.call(&next, it.clone(), &[])?;
                    if self.get(&r, "done")?.truthy() { break; }
                    out.push(self.get(&r, "value")?);
                    if out.len() > 10_000_000 { return Err(Ctl::Abort("iterável sem fim".into())); }
                }
                Ok(out)
            }
            _ => { let n = self.to_string_lossy(v); self.type_err(&format!("{} não é iterável", clip(&n))) }
        }
    }

    // ───────────── expressões ─────────────

    pub fn prop_key(&mut self, k: &PropName, sc: &Rc<Scope>) -> Res<Rc<str>> {
        match k { PropName::Id(n) => Ok(n.clone()), PropName::Computed(e) => { let v = self.eval(e, sc)?; self.key_of(&v) } }
    }

    /// Avalia dando nome a funções anônimas (`const f = () => …` tem `f.name == "f"`).
    fn eval_named(&mut self, e: &Expr, sc: &Rc<Scope>, p: &Pat) -> Res<Value> {
        let v = self.eval(e, sc)?;
        if let (Pat::Id(n), Expr::Function(f), Value::Obj(o)) = (p, e, &v) { if f.name.is_none() { self.define(*o, "name", Value::Str(n.clone()), false); } }
        Ok(v)
    }

    pub(crate) fn this_of(&mut self, sc: &Rc<Scope>) -> Res<Value> {
        let mut s = Some(sc.clone());
        while let Some(c) = s {
            if c.func.is_some() || c.global {
                if let Some(t) = c.this.borrow().clone() { return Ok(t); }
                if c.global { return Ok(Value::Undef); }
                // seta: continua para fora; construtor derivado antes de super(): erro
                if let Some(f) = c.func { if let Kind::Closure(func, ..) = &self.obj(f).kind { if !func.arrow { return self.ref_err("'this' antes de chamar super()"); } } }
            }
            s = c.parent.clone();
        }
        Ok(Value::Undef)
    }
    /// Função não-seta que contém este ponto (para `super` e `new.target`).
    pub(crate) fn enclosing_func(&self, sc: &Rc<Scope>) -> Option<(Oid, Rc<Scope>)> {
        let mut s = Some(sc.clone());
        while let Some(c) = s {
            if let Some(f) = c.func { if let Kind::Closure(func, ..) = &self.obj(f).kind { if !func.arrow { return Some((f, c.clone())); } } }
            s = c.parent.clone();
        }
        None
    }

    pub fn eval(&mut self, e: &Expr, sc: &Rc<Scope>) -> Res<Value> {
        self.tick()?;
        Ok(match e {
            Expr::Num(n) => Value::Num(*n),
            Expr::BigInt(d) => Value::Big(Rc::new(crate::bigint::BigInt::parse(d, 10).unwrap_or_default())),
            Expr::ImportCall(x) => { let spec = self.eval(x, sc)?; return crate::module::dynamic_import(self, &spec, sc); }
            Expr::ImportMeta => return crate::module::import_meta(self, sc),
            Expr::Str(s) => Value::Str(s.clone()),
            Expr::Bool(b) => Value::Bool(*b),
            Expr::Null => Value::Null,
            Expr::Undefined => Value::Undef,
            Expr::Template(parts, exprs) => {
                let mut s = String::from(&*parts[0]);
                for (i, x) in exprs.iter().enumerate() { let v = self.eval(x, sc)?; s.push_str(&self.to_str(&v)?); s.push_str(parts.get(i + 1).map_or("", |p| p)); }
                Value::Str(Rc::from(s.as_str()))
            }
            Expr::Tagged(tag, parts, exprs) => {
                let strs = self.new_array(parts.iter().map(|p| Value::Str(p.clone())).collect())?;
                let raw = self.new_array(parts.iter().map(|p| Value::Str(p.clone())).collect())?;
                if let Value::Obj(o) = &strs { self.define(*o, "raw", raw, false); }
                let mut args = vec![strs];
                for x in exprs { args.push(self.eval(x, sc)?); }
                let (f, this) = self.callee(tag, sc)?;
                self.call(&f, this, &args)?
            }
            Expr::Regex(b, f) => crate::builtins::new_regexp(self, b, f)?,
            Expr::This => self.this_of(sc)?,
            Expr::Id(n) => self.lookup_var(n, sc)?,
            Expr::Array(items) => {
                let mut v = Vec::with_capacity(items.len());
                for it in items {
                    match it { None => v.push(Value::hole()), Some(Expr::Spread(x)) => { let x = self.eval(x, sc)?; v.extend(self.iterate(&x)?); } Some(x) => v.push(self.eval(x, sc)?) }
                }
                self.new_array(v)?
            }
            Expr::Object(props) => self.eval_object(props, sc)?,
            Expr::Function(f) => {
                let v = self.make_closure(f, sc, None);
                // expressão de função com nome: o nome vale dentro dela
                if let (Some(n), false) = (&f.name, f.arrow) {
                    if let Value::Obj(o) = &v {
                        let inner = Scope::new(Some(sc.clone()));
                        inner.declare(n, v.clone(), 0);
                        if let Kind::Closure(_, s, ..) = &mut self.obj_mut(*o).kind { *s = inner; }
                    }
                }
                v
            }
            Expr::Class(c) => self.eval_class(c, sc)?,
            Expr::Unary(op, x) => self.eval_unary(op, x, sc)?,
            Expr::Update(prefix, d, x) => {
                let old = self.eval(x, sc)?;
                let (oldn, new) = match self.to_numeric(&old)? {
                    Value::Big(b) => { let one = crate::bigint::BigInt::from_i64(*d as i64); let nb = Value::Big(Rc::new(b.add(&one))); (Value::Big(b), nb) }
                    v => { let n = self.to_number(&v)?; (Value::Num(n), Value::Num(n + d)) }
                };
                self.assign_to(x, new.clone(), sc)?;
                if *prefix { new } else { oldn }
            }
            Expr::Binary(..) => {
                // `a + b + c + …` é uma árvore funda para a esquerda: avalia pela espinha, sem recursão
                let mut spine: Vec<(&'static str, &Expr)> = Vec::new();
                let mut cur = e;
                while let Expr::Binary(op, l, r) = cur { spine.push((op, r)); cur = l; }
                let mut acc = self.eval(cur, sc)?;
                for (op, r) in spine.iter().rev() { let y = self.eval(r, sc)?; acc = self.binop(op, &acc, &y)?; }
                acc
            }
            Expr::Logical(op, a, b) => {
                let x = self.eval(a, sc)?;
                match *op { "&&" => if x.truthy() { self.eval(b, sc)? } else { x }, "||" => if x.truthy() { x } else { self.eval(b, sc)? }, _ => if x.is_nullish() { self.eval(b, sc)? } else { x } }
            }
            Expr::Cond(c, a, b) => if self.eval(c, sc)?.truthy() { self.eval(a, sc)? } else { self.eval(b, sc)? },
            Expr::Assign(op, target, val) => self.eval_assign(op, target, val, sc)?,
            Expr::Seq(v) => { let mut last = Value::Undef; for x in v { last = self.eval(x, sc)?; } last }
            Expr::Member(..) | Expr::Index(..) | Expr::Call(..) => self.chain(e, sc)?.map(|x| x.0).unwrap_or(Value::Undef),
            Expr::New(f, args) => {
                let fv = self.eval(f, sc)?;
                let a = self.eval_args(args, sc)?;
                if !self.is_callable(&fv) { let n = self.expr_name(f); return self.type_err(&format!("{n} não é um construtor")); }
                self.construct(&fv, &a, None)?
            }
            Expr::Spread(_) => return self.type_err("'...' fora de lugar"),
            Expr::Super => return self.type_err("'super' fora de lugar"),
            Expr::Await(x) => { let v = self.eval(x, sc)?; crate::builtins::await_value(self, v)? }
            Expr::Yield(..) => return self.type_err("yield ainda não é suportado"),
            Expr::NewTarget => self.enclosing_func(sc).map(|(_, s)| s.new_target.clone()).unwrap_or(Value::Undef),
        })
    }

    fn expr_name(&self, e: &Expr) -> String {
        match e { Expr::Id(n) => n.to_string(), Expr::Member(o, n, _) => format!("{}.{}", self.expr_name(o), n), Expr::Call(f, ..) => format!("{}(...)", self.expr_name(f)), _ => "a expressão".into() }
    }

    fn eval_args(&mut self, args: &[Expr], sc: &Rc<Scope>) -> Res<Vec<Value>> {
        let mut v = Vec::with_capacity(args.len());
        for a in args { if let Expr::Spread(x) = a { let x = self.eval(x, sc)?; v.extend(self.iterate(&x)?); } else { v.push(self.eval(a, sc)?); } }
        Ok(v)
    }

    /// Cadeia de membros/chamadas com `?.`: `None` = curto-circuito (algum `?.` achou null/undefined).
    /// Devolve (valor, `this` para chamar o valor).
    fn chain(&mut self, e: &Expr, sc: &Rc<Scope>) -> Res<Option<(Value, Value)>> {
        match e {
            Expr::Member(o, name, opt) => {
                if matches!(**o, Expr::Super) { return self.super_get(name, sc).map(|v| Some((v, self.this_of(sc).unwrap_or(Value::Undef)))); }
                let Some((base, _)) = self.chain(o, sc)? else { return Ok(None) };
                if *opt && base.is_nullish() { return Ok(None); }
                if base.is_nullish() { let n = self.expr_name(o); return self.type_err(&format!("não dá para ler '{name}' de {} ({n})", type_name(&base))); }
                let v = self.get(&base, name)?;
                Ok(Some((v, base)))
            }
            Expr::Index(o, i, opt) => {
                let Some((base, _)) = self.chain(o, sc)? else { return Ok(None) };
                if *opt && base.is_nullish() { return Ok(None); }
                let k = self.eval(i, sc)?;
                if base.is_nullish() { let n = self.expr_name(o); let ks = self.to_string_lossy(&k); return self.type_err(&format!("não dá para ler '{ks}' de {} ({n})", type_name(&base))); }
                if let (Value::Obj(ob), Value::Num(n)) = (&base, &k) { if let Kind::Array(a) = &self.obj(*ob).kind { if *n >= 0.0 && n.fract() == 0.0 { return Ok(Some((a.get(*n as usize).cloned().unwrap_or(Value::Undef).unhole(), base.clone()))); } } }
                let key = self.key_of(&k)?;
                let v = self.get(&base, &key)?;
                Ok(Some((v, base)))
            }
            Expr::Call(f, args, opt) => {
                if matches!(**f, Expr::Super) {
                    let a = self.eval_args(args, sc)?;
                    return self.super_call(&a, sc).map(|v| Some((v, Value::Undef)));
                }
                let Some((fv, this)) = (match &**f { Expr::Member(..) | Expr::Index(..) | Expr::Call(..) => self.chain(f, sc)?, other => Some((self.eval(other, sc)?, Value::Undef)) }) else { return Ok(None) };
                if *opt && fv.is_nullish() { return Ok(None); }
                let a = self.eval_args(args, sc)?;
                if !self.is_callable(&fv) { let n = self.expr_name(f); return self.type_err(&format!("{n} não é uma função")); }
                let r = self.call(&fv, this, &a)?;
                Ok(Some((r, Value::Undef)))
            }
            other => Ok(Some((self.eval(other, sc)?, Value::Undef))),
        }
    }

    fn callee(&mut self, f: &Expr, sc: &Rc<Scope>) -> Res<(Value, Value)> {
        match f { Expr::Member(..) | Expr::Index(..) => Ok(self.chain(f, sc)?.unwrap_or((Value::Undef, Value::Undef))), _ => Ok((self.eval(f, sc)?, Value::Undef)) }
    }

    pub(crate) fn super_get(&mut self, name: &str, sc: &Rc<Scope>) -> Res<Value> {
        let Some((f, _)) = self.enclosing_func(sc) else { return self.type_err("'super' fora de um método") };
        let home = match &self.obj(f).kind { Kind::Closure(_, _, h, ..) => *h, _ => None };
        let Some(h) = home else { return self.type_err("'super' fora de um método") };
        let Some(p) = self.obj(h).proto else { return Ok(Value::Undef) };
        let this = self.this_of(sc).unwrap_or(Value::Undef);
        self.get_with_this(&Value::Obj(p), name, &this)
    }

    pub(crate) fn super_call(&mut self, args: &[Value], sc: &Rc<Scope>) -> Res<Value> {
        let Some((f, fscope)) = self.enclosing_func(sc) else { return self.type_err("super() fora de um construtor") };
        let Some(parent) = self.obj(f).proto else { return self.type_err("super() sem classe pai") };
        let nt = fscope.new_target.clone();
        let this = match fscope.this.borrow().clone() { Some(t) => t, None => Value::Undef };
        // o objeto já foi criado com o protótipo certo: o construtor pai roda sobre ele
        let r = match self.obj(parent).kind.clone() {
            Kind::Closure(..) => { self.depth += 1; let r = self.call_inner(parent, this.clone(), args, nt); self.depth -= 1; r? }
            Kind::Native(nf, data) => nf(self, this.clone(), args, &data_with_new(&data))?,
            _ => return self.type_err("a classe pai não é um construtor"),
        };
        let this = if matches!(r, Value::Obj(_)) && r != this { *fscope.this.borrow_mut() = Some(r.clone()); r } else { this };
        if let Kind::Closure(_, _, _, Some(c), _) = self.obj(f).kind.clone() { self.init_fields(f, &c, &this)?; }
        Ok(Value::Undef)
    }

    fn eval_object(&mut self, props: &[Prop], sc: &Rc<Scope>) -> Res<Value> {
        let o = self.new_object()?;
        for p in props {
            match p {
                Prop::KV(k, v) => {
                    let key = self.prop_key(k, sc)?;
                    let val = if let Expr::Function(f) = v { if !f.arrow { self.make_closure(f, sc, Some(o)) } else { self.eval(v, sc)? } } else { self.eval(v, sc)? };
                    if let (Expr::Function(f), Value::Obj(fo)) = (v, &val) { if f.name.is_none() { self.define(*fo, "name", Value::Str(key.clone()), false); } }
                    if &*key == "__proto__" && !matches!(k, PropName::Computed(_)) { if let Value::Obj(p) = val { self.obj_mut(o).proto = Some(p); } else if matches!(val, Value::Null) { self.obj_mut(o).proto = None; } continue; }
                    self.obj_mut(o).props.set(key, PVal::Data(val), true);
                }
                Prop::Get(k, f) | Prop::Set(k, f) => {
                    let key = self.prop_key(k, sc)?;
                    let fv = self.make_closure(f, sc, Some(o));
                    let fo = fv.as_obj();
                    let is_get = matches!(p, Prop::Get(..));
                    let cur = self.obj(o).props.get(&key).map(|s| s.val.clone());
                    let (g, s) = match cur { Some(PVal::Acc(g, s)) => (g, s), _ => (None, None) };
                    let val = if is_get { PVal::Acc(fo, s) } else { PVal::Acc(g, fo) };
                    self.obj_mut(o).props.set(key, val, true);
                }
                Prop::Spread(e) => {
                    let v = self.eval(e, sc)?;
                    match &v {
                        Value::Obj(src) => for k in self.keys(*src, true) { let x = self.get(&v, &k)?; self.obj_mut(o).props.set(k, PVal::Data(x), true); },
                        Value::Str(s) => for (i, c) in s.chars().enumerate() { self.define(o, &format!("{i}"), Value::Str(Rc::from(c.to_string().as_str())), true); },
                        _ => {}
                    }
                }
            }
        }
        Ok(Value::Obj(o))
    }

    pub fn eval_class(&mut self, c: &Rc<Class>, sc: &Rc<Scope>) -> Res<Value> {
        let parent = match &c.extends { Some(e) => Some(self.eval(e, sc)?), None => None };
        let (proto_parent, ctor_parent) = match &parent {
            None => (self.protos.object, self.protos.function),
            Some(Value::Null) => (None, self.protos.function),
            Some(p @ Value::Obj(po)) => { let pp = self.get(p, "prototype")?; (pp.as_obj(), Some(*po)) }
            Some(_) => return self.type_err("'extends' precisa de uma classe"),
        };
        let cscope = Scope::new(Some(sc.clone()));
        let proto = self.new_obj_proto(proto_parent, Kind::Plain, "Object")?;
        let derived = parent.is_some();
        let ctor_func = match &c.ctor {
            Some(f) => f.clone(),
            None => {
                // construtor padrão: `constructor(...args) { super(...args) }` nas derivadas
                let body = if derived { vec![Stmt::Expr(Expr::Call(Box::new(Expr::Super), vec![Expr::Spread(Box::new(Expr::Id(Rc::from("args"))))], false))] } else { Vec::new() };
                Rc::new(Func { name: c.name.clone(), params: Vec::new(), rest: if derived { Some(Pat::Id(Rc::from("args"))) } else { None }, body, expr_body: None, arrow: false, is_async: false, generator: false, uses_args: false, derived, bc: Default::default(), lazy: Default::default(), fv: Default::default(), calls: Default::default(), tree_made: Default::default(), strict: false })
            }
        };
        let ctor = self.alloc(Obj { proto: ctor_parent, props: Props::default(), kind: Kind::Closure(ctor_func.clone(), cscope.clone(), Some(proto), Some(c.clone()), Some(cscope.clone())), extensible: true, class: "Function" });
        self.define(ctor, "prototype", Value::Obj(proto), false);
        self.define(ctor, "name", Value::Str(c.name.clone().unwrap_or_else(|| Rc::from(""))), false);
        self.define(ctor, "length", Value::Num(ctor_func.params.len() as f64), false);
        self.define(proto, "constructor", Value::Obj(ctor), false);
        if let Some(n) = &c.name { cscope.declare(n, Value::Obj(ctor), F_CONST); }
        for (is_static, key, kind, val) in &c.members {
            let target = if *is_static { ctor } else { proto };
            if *kind == MemberKind::Field {
                if *is_static {
                    let s = Rc::new(Scope { vars: RefCell::new(Vec::new()), parent: Some(cscope.clone()), this: RefCell::new(Some(Value::Obj(ctor))), func: Some(ctor), new_target: Value::Undef, global: false });
                    let k = self.prop_key(key, &s)?;
                    let v = self.eval(val, &s)?;
                    if !k.is_empty() { self.obj_mut(ctor).props.set(k, PVal::Data(v), true); }
                }
                continue;
            }
            let k = self.prop_key(key, &cscope)?;
            let Expr::Function(f) = val else { continue };
            let fv = self.make_closure(f, &cscope, Some(target));
            match kind {
                MemberKind::Method => self.obj_mut(target).props.set(k, PVal::Data(fv), false),
                MemberKind::Get | MemberKind::Set => {
                    let cur = self.obj(target).props.get(&k).map(|s| s.val.clone());
                    let (g, s) = match cur { Some(PVal::Acc(g, s)) => (g, s), _ => (None, None) };
                    let v = if *kind == MemberKind::Get { PVal::Acc(fv.as_obj(), s) } else { PVal::Acc(g, fv.as_obj()) };
                    self.obj_mut(target).props.set(k, v, false);
                }
                MemberKind::Field => {}
            }
        }
        Ok(Value::Obj(ctor))
    }

    fn eval_unary(&mut self, op: &str, x: &Expr, sc: &Rc<Scope>) -> Res<Value> {
        Ok(match op {
            "typeof" => {
                if let Expr::Id(n) = x { match self.lookup_var(n, sc) { Ok(v) => return Ok(Value::str(self.typeof_(&v))), Err(Ctl::Throw(_)) => return Ok(Value::str("undefined")), Err(e) => return Err(e) } }
                let v = self.eval(x, sc)?;
                Value::str(self.typeof_(&v))
            }
            "delete" => match x {
                Expr::Member(o, n, _) => { let b = self.eval(o, sc)?; match b { Value::Obj(ob) => Value::Bool(self.delete_prop(ob, n)?), _ => Value::Bool(true) } }
                Expr::Index(o, i, _) => { let b = self.eval(o, sc)?; let k = self.eval(i, sc)?; let k = self.key_of(&k)?; match b { Value::Obj(ob) => Value::Bool(self.delete_prop(ob, &k)?), _ => Value::Bool(true) } }
                _ => { self.eval(x, sc)?; Value::Bool(true) }
            },
            "void" => { self.eval(x, sc)?; Value::Undef }
            "!" => Value::Bool(!self.eval(x, sc)?.truthy()),
            "-" => { let v = self.eval(x, sc)?; match self.to_numeric(&v)? { Value::Big(b) => Value::Big(Rc::new(b.neg())), n => Value::Num(-self.to_number(&n)?) } }
            "+" => { let v = self.eval(x, sc)?; Value::Num(self.to_number(&v)?) }
            "~" => { let v = self.eval(x, sc)?; match self.to_numeric(&v)? { Value::Big(b) => Value::Big(Rc::new(b.not())), n => Value::Num(!to_int32(self.to_number(&n)?) as f64) } }
            _ => Value::Undef,
        })
    }

    pub fn binop(&mut self, op: &str, x: &Value, y: &Value) -> Res<Value> {
        Ok(match op {
            "+" => {
                if let (Value::Num(a), Value::Num(b)) = (x, y) { return Ok(Value::Num(a + b)); }
                let (a, b) = (self.to_prim(x, HINT_DEFAULT)?, self.to_prim(y, HINT_DEFAULT)?);
                if matches!(a, Value::Str(_)) || matches!(b, Value::Str(_)) {
                    let (sa, sb) = (self.to_str(&a)?, self.to_str(&b)?);
                    if sa.len() + sb.len() > 64 << 20 { return Err(Ctl::Abort("texto grande demais".into())); }
                    let mut s = String::with_capacity(sa.len() + sb.len());
                    s.push_str(&sa); s.push_str(&sb);
                    Value::Str(Rc::from(s.as_str()))
                } else {
                    let (na, nb) = (self.to_numeric(&a)?, self.to_numeric(&b)?);
                    if matches!(na, Value::Big(_)) || matches!(nb, Value::Big(_)) { return self.big_op("+", &na, &nb); }
                    Value::Num(self.to_number(&na)? + self.to_number(&nb)?)
                }
            }
            "-" | "*" | "/" | "%" | "**" | "&" | "|" | "^" | "<<" | ">>" | ">>>" if matches!(x, Value::Big(_) | Value::Obj(_)) || matches!(y, Value::Big(_) | Value::Obj(_)) => {
                let (a, b) = (self.to_numeric(x)?, self.to_numeric(y)?);
                if matches!(a, Value::Big(_)) || matches!(b, Value::Big(_)) { return self.big_op(op, &a, &b); }
                return self.binop(op, &a, &b);
            }
            "-" | "*" | "/" | "%" | "**" => {
                let (a, b) = (self.to_number(x)?, self.to_number(y)?);
                Value::Num(match op { "-" => a - b, "*" => a * b, "/" => a / b, "%" => libm::fmod(a, b), _ => pow(a, b) })
            }
            "==" => Value::Bool(self.loose_eq(x, y)?),
            "!=" => Value::Bool(!self.loose_eq(x, y)?),
            "===" => Value::Bool(x == y),
            "!==" => Value::Bool(x != y),
            "<" | ">" | "<=" | ">=" => {
                let (a, b) = (self.to_primitive(x, false)?, self.to_primitive(y, false)?);
                if let (Value::Str(p), Value::Str(q)) = (&a, &b) {
                    let c = p.encode_utf16().cmp(q.encode_utf16());
                    return Ok(Value::Bool(match op { "<" => c.is_lt(), ">" => c.is_gt(), "<=" => c.is_le(), _ => c.is_ge() }));
                }
                // C31: BigInt compara com Number e com texto pelo valor
                if matches!(a, Value::Big(_)) || matches!(b, Value::Big(_)) {
                    use core::cmp::Ordering;
                    let c: Option<Ordering> = match (&a, &b) {
                        (Value::Big(p), Value::Big(q)) => Some(p.cmp(q)),
                        (Value::Big(p), Value::Str(t)) => crate::bigint::BigInt::from_js_str(t).map(|q| p.cmp(&q)),
                        (Value::Str(t), Value::Big(q)) => crate::bigint::BigInt::from_js_str(t).map(|p| p.cmp(q)),
                        (Value::Big(p), other) => { let n = self.to_number(other)?; p.cmp_f64(n) }
                        (other, Value::Big(q)) => { let n = self.to_number(other)?; q.cmp_f64(n).map(|o| o.reverse()) }
                        _ => None,
                    };
                    return Ok(Value::Bool(match c { None => false, Some(c) => match op { "<" => c.is_lt(), ">" => c.is_gt(), "<=" => c.is_le(), _ => c.is_ge() } }));
                }
                let (p, q) = (self.to_number(&a)?, self.to_number(&b)?);
                if p.is_nan() || q.is_nan() { return Ok(Value::Bool(false)); }
                Value::Bool(match op { "<" => p < q, ">" => p > q, "<=" => p <= q, _ => p >= q })
            }
            "&" | "|" | "^" | "<<" | ">>" | ">>>" => {
                let (a, b) = (self.to_number(x)?, self.to_number(y)?);
                let (ia, ib) = (to_int32(a), to_uint32(b) & 31);
                Value::Num(match op { "&" => (ia & to_int32(b)) as f64, "|" => (ia | to_int32(b)) as f64, "^" => (ia ^ to_int32(b)) as f64, "<<" => ia.wrapping_shl(ib) as f64, ">>" => (ia >> ib) as f64, _ => (to_uint32(a) >> ib) as f64 })
            }
            "instanceof" => Value::Bool(self.instance_of(x, y)?),
            "in" => {
                let Value::Obj(o) = y else { return self.type_err("'in' precisa de um objeto à direita") };
                let k = self.key_of(x)?;
                Value::Bool(self.has_prop(*o, &k)?)
            }
            _ => return self.type_err("operador desconhecido"),
        })
    }

    /// C31: aritmética de BigInt (os dois lados já numéricos; misturar com Number é erro).
    pub fn big_op(&mut self, op: &str, a: &Value, b: &Value) -> Res<Value> {
        use crate::bigint::BigInt;
        let (Value::Big(x), Value::Big(y)) = (a, b) else { return self.type_err("não dá para misturar BigInt com outros tipos (converta antes)") };
        let small = |rt: &mut Rt, y: &BigInt| -> Res<i64> { if y.bit_len() > 40 { return rt.range_err("BigInt grande demais para o deslocamento"); } Ok(if y.neg { -(y.to_f64() as i64).abs() } else { y.to_f64() as i64 }) };
        let r = match op {
            "+" => x.add(y), "-" => x.sub(y), "*" => x.mul(y),
            "/" => match x.divrem(y) { Some((q, _)) => q, None => return self.range_err("divisão de BigInt por zero") },
            "%" => match x.divrem(y) { Some((_, r)) => r, None => return self.range_err("divisão de BigInt por zero") },
            "**" => {
                if y.neg { return self.range_err("expoente negativo de BigInt"); }
                if y.bit_len() > 32 || (x.bit_len() as u64) * (y.to_f64() as u64) > 1 << 24 { if x.bit_len() <= 1 { return Ok(Value::Big(Rc::new(if x.is_zero() { BigInt::zero() } else if x.neg && y.mag[0] & 1 == 1 { x.as_ref().clone() } else { BigInt::from_u64(1) }))); } return self.range_err("BigInt grande demais"); }
                x.pow(y.to_f64() as u64)
            }
            "&" => x.and(y), "|" => x.or(y), "^" => x.xor(y),
            "<<" => { let n = small(self, y)?; if n > 1 << 24 { return self.range_err("BigInt grande demais"); } x.shl(n) }
            ">>" => { let n = small(self, y)?; if n < -(1 << 24) { return self.range_err("BigInt grande demais"); } x.shr(n) }
            ">>>" => return self.type_err("BigInt não tem deslocamento sem sinal (>>>)"),
            _ => return self.type_err("operador desconhecido"),
        };
        if r.bit_len() > 1 << 24 { return self.range_err("BigInt grande demais"); }
        Ok(Value::Big(Rc::new(r)))
    }

    pub fn instance_of(&mut self, x: &Value, f: &Value) -> Res<bool> {
        // C31: `Symbol.hasInstance` (o de `Function.prototype` é o caminho comum logo abaixo)
        if let Value::Obj(fo) = f {
            let hk = self.wk.has_instance.clone();
            if !hk.is_empty() {
                if let Some((_, pv)) = self.lookup(*fo, &hk) {
                    let h = match pv { PVal::Data(v) => v, PVal::Acc(Some(g), _) => self.call(&Value::Obj(g), f.clone(), &[])?, PVal::Acc(None, _) => Value::Undef };
                    let ordinary = matches!((&h, self.wk.ordinary_has_instance), (Value::Obj(a), Some(b)) if *a == b);
                    if !ordinary && !h.is_nullish() {
                        if !self.is_callable(&h) { return self.type_err("Symbol.hasInstance não é uma função"); }
                        let r = self.call(&h, f.clone(), &[x.clone()])?;
                        return Ok(r.truthy());
                    }
                }
            }
        }
        self.ordinary_instance_of(x, f)
    }
    pub fn ordinary_instance_of(&mut self, x: &Value, f: &Value) -> Res<bool> {
        if !self.is_callable(f) { return self.type_err("o lado direito de instanceof não é uma função"); }
        if let Value::Obj(fo) = f { if let Kind::Bound(t, ..) = &self.obj(*fo).kind { let t = t.clone(); return self.instance_of(x, &t); } }
        // interfaces do DOM por tipo de nó (`el instanceof HTMLInputElement`): o construtor diz quais tags valem
        if let Value::Obj(fo) = f {
            if let Some(PVal::Data(Value::Str(tags))) = self.obj(*fo).props.get("\0tags").map(|s| s.val.clone()) {
                let Some(n) = self.node_of(x) else { return Ok(false) };
                let name: &str = match &self.dom.nodes[n as usize].kind { crate::dom::NodeKind::Element { tag, .. } => tag, crate::dom::NodeKind::Text(_) => "#text", crate::dom::NodeKind::Comment(_) => "#comment", crate::dom::NodeKind::Fragment => "#fragment", crate::dom::NodeKind::Document => "#document" };
                return Ok(tags.split(',').any(|t| t == name || (t == "*" && !name.starts_with('#'))));
            }
        }
        let Value::Obj(mut o) = x.clone() else { return Ok(false) };
        let p = self.get(f, "prototype")?;
        let Value::Obj(p) = p else { return Ok(false) };
        for _ in 0..1000 {
            match self.proto_of(o)? { Some(q) if q == p => return Ok(true), Some(q) => o = q, None => return Ok(false) }
        }
        Ok(false)
    }

    fn eval_assign(&mut self, op: &str, target: &Pat, val: &Expr, sc: &Rc<Scope>) -> Res<Value> {
        // `obj.p = v` / `obj[k] op= v`: o objeto (e a chave) são avaliados ANTES do valor e uma vez só
        // (jQuery: `(b = x.sel = {...}).pseudos.nth = b.pseudos.eq`; `a[i++] += 1`)
        if let Pat::Expr(te) = target {
            let place = match &**te {
                Expr::Member(o, n, _) if !matches!(**o, Expr::Super) => Some((self.eval(o, sc)?, n.clone())),
                Expr::Index(o, i, _) if !matches!(**o, Expr::Super) => { let b = self.eval(o, sc)?; let k = self.eval(i, sc)?; let k = self.key_of(&k)?; Some((b, k)) }
                _ => None,
            };
            if let Some((base, key)) = place {
                if base.is_nullish() { let n = self.expr_name(te); return self.type_err(&format!("não dá para definir '{key}' em {} ({n})", if matches!(base, Value::Null) { "null" } else { "undefined" })); }
                let v = if op == "=" { self.eval(val, sc)? } else {
                    let cur = self.get(&base, &key)?;
                    match op {
                        "&&=" => if !cur.truthy() { return Ok(cur); } else { self.eval(val, sc)? },
                        "||=" => if cur.truthy() { return Ok(cur); } else { self.eval(val, sc)? },
                        "??=" => if !cur.is_nullish() { return Ok(cur); } else { self.eval(val, sc)? },
                        _ => { let r = self.eval(val, sc)?; self.binop(&op[..op.len() - 1], &cur, &r)? }
                    }
                };
                self.put(&base, &key, v.clone())?;
                return Ok(v);
            }
        }
        if op == "=" {
            let v = self.eval(val, sc)?;
            if let (Pat::Id(n), Expr::Function(f), Value::Obj(o)) = (target, val, &v) { if f.name.is_none() { self.define(*o, "name", Value::Str(n.clone()), false); } }
            self.bind(target, v.clone(), sc, None)?;
            return Ok(v);
        }
        let te = match target { Pat::Id(n) => Expr::Id(n.clone()), Pat::Expr(e) => (**e).clone(), _ => return self.type_err("alvo inválido") };
        let cur = self.eval(&te, sc)?;
        let v = match op {
            "&&=" => if !cur.truthy() { return Ok(cur); } else { self.eval(val, sc)? },
            "||=" => if cur.truthy() { return Ok(cur); } else { self.eval(val, sc)? },
            "??=" => if !cur.is_nullish() { return Ok(cur); } else { self.eval(val, sc)? },
            _ => { let r = self.eval(val, sc)?; self.binop(&op[..op.len() - 1], &cur, &r)? }
        };
        self.assign_to(&te, v.clone(), sc)?;
        Ok(v)
    }

    fn assign_to(&mut self, target: &Expr, v: Value, sc: &Rc<Scope>) -> Res<()> {
        match target {
            Expr::Id(n) => self.assign_var(n, v, sc),
            Expr::Member(o, n, _) => { let b = self.eval(o, sc)?; self.put(&b, n, v) }
            Expr::Index(o, i, _) => {
                let b = self.eval(o, sc)?;
                let k = self.eval(i, sc)?;
                if let (Value::Obj(ob), Value::Num(n)) = (&b, &k) {
                    if let Kind::Array(a) = &mut self.obj_mut(*ob).kind { if *n >= 0.0 && n.fract() == 0.0 && (*n as usize) < a.len() { a[*n as usize] = v; return Ok(()); } }
                }
                let key = self.key_of(&k)?;
                self.put(&b, &key, v)
            }
            _ => self.type_err("alvo de atribuição inválido"),
        }
    }

    // ───────────── programas, tarefas e erros ─────────────

    /// Roda um script inteiro (código-fonte). Erros viram texto no console e no `Err`.
    pub fn run_script(&mut self, src: &str) -> Result<Value, String> {
        let prog = match crate::parser::parse(src) { Ok(p) => p, Err(e) => { let m = format!("erro de sintaxe: {} (posição {})", e.msg, e.pos); self.console.push(m.clone()); return Err(m); } };
        // pode ser chamado de dentro de outro código (timer com texto, `javascript:`): a profundidade volta ao que era
        let outer = self.depth;
        if outer == 0 { self.steps = 0; }
        let sc = self.gscope.clone();
        // C28 (N3a): o programa também vira bytecode (o que o compilador recusa roda na árvore)
        let compiled = if self.vm && (self.vm_eager || crate::vm::program_hot(&prog)) { crate::vm::compile::program(&prog).ok() } else { None };
        let r = match compiled {
            Some((code, pending)) => {
                crate::vm::compile::commit(pending);
                let g = self.global;
                let fr = crate::vm::run::Frame { callee: g, this: Value::Obj(g), args: &[], new_target: Value::Undef, arrow: false, coro: false };
                crate::vm::run::run(self, &code, sc, &fr)
            }
            None => {
                self.hoist(&prog, &sc, true);
                let mut last = Value::Undef;
                (|| -> Res<()> { for s in &prog { if let Stmt::Expr(e) = s { last = self.eval(e, &sc)?; } else { self.exec(s, &sc)?; } } Ok(()) })().map(|_| last)
            }
        };
        self.depth = outer;
        let r = match r { Ok(v) => Ok(v), Err(e) => Err(self.report(e)) };
        self.run_jobs();
        r
    }

    /// Erro que escapou de uma tarefa → texto (vai para o console).
    pub fn report(&mut self, e: Ctl) -> String {
        let m = match e {
            Ctl::Throw(v) => {
                let msg = if let Value::Obj(o) = &v { if matches!(self.obj(*o).kind, Kind::Error) {
                    let name = self.get(&v, "name").ok().map(|n| self.to_string_lossy(&n)).unwrap_or_default();
                    let msg = self.get(&v, "message").ok().map(|n| self.to_string_lossy(&n)).unwrap_or_default();
                    format!("{name}: {msg}")
                } else { self.to_string_lossy(&v) } } else { self.to_string_lossy(&v) };
                format!("erro não tratado: {msg}")
            }
            Ctl::Abort(m) => format!("script parado: {m}"),
            _ => "controle de fluxo fora de lugar".into(),
        };
        self.console.push(m.clone());
        m
    }

    /// Chama uma função como tarefa (evento, timer): conta passos do zero e relata erros. Pode acontecer DENTRO de
    /// outro código (`el.click()` num ouvinte dispara os outros ouvintes): aí a profundidade continua de onde estava e
    /// volta a ela no fim (zerar aqui fazia o contador das chamadas de fora dar a volta e travar tudo em "recursão").
    pub fn call_task(&mut self, f: &Value, this: Value, args: &[Value]) -> Option<Value> {
        let outer = self.depth;
        if outer == 0 { self.steps = 0; }
        let r = self.call(f, this, args);
        self.depth = outer;
        let out = match r { Ok(v) => Some(v), Err(e) => { self.report(e); None } };
        self.run_jobs();
        out
    }

    /// Esvazia a fila de microtarefas (reações de promessas).
    pub fn run_jobs(&mut self) {
        // microtarefas só rodam quando a pilha esvazia (fim da tarefa de fora)
        if self.depth != 0 { return; }
        let mut n = 0;
        while !self.jobs.is_empty() && n < 100_000 {
            let (f, arg) = self.jobs.remove(0);
            self.steps = 0;
            if let Err(e) = self.call(&f, Value::Undef, &[arg]) { self.depth = 0; self.report(e); }
            n += 1;
        }
    }

    /// Roda os timers vencidos até `now` (ms). Devolve quantos rodaram.
    pub fn run_timers(&mut self, now: u64) -> usize {
        self.now_ms = now;
        let mut ran = 0;
        for _ in 0..64 {
            let Some(i) = self.timers.iter().enumerate().filter(|(_, t)| t.due <= now).min_by_key(|(_, t)| t.due).map(|(i, _)| i) else { break };
            let (f, args, every, id) = { let t = &self.timers[i]; (t.func.clone(), t.args.clone(), t.every, t.id) };
            match every { Some(ms) => self.timers[i].due = now + ms.max(4), None => { self.timers.remove(i); } }
            if let Value::Str(code) = &f { let c = code.clone(); let _ = self.run_script(&c); } else { self.call_task(&f, Value::Undef, &args); }
            let _ = id;
            ran += 1;
        }
        ran
    }

    pub fn raf_cancelled(&self, id: u32) -> bool { self.raf_dead.contains(&id) }
    pub fn raf_cancel_clear(&mut self) { self.raf_dead.clear(); self.in_frame = false; }

    /// Próximo timer (ms), para o navegador saber quando acordar.
    pub fn next_timer_due(&self) -> Option<u64> { self.timers.iter().map(|t| t.due).min() }

    /// Símbolo novo: chave "\0<descrição>\0<n>" (nunca colide com um nome escrito no código).
    pub fn new_symbol(&mut self, desc: &str) -> Value {
        self.sym_counter += 1;
        Value::Sym(Rc::from(format!("\0{}\0{}", desc, self.sym_counter).as_str()))
    }

    pub fn random(&mut self) -> f64 {
        // xorshift64*
        let mut x = self.random_state ^ self.now_ms.wrapping_mul(0x9E37_79B9_7F4A_7C15);
        x ^= x >> 12; x ^= x << 25; x ^= x >> 27;
        self.random_state = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 11) as f64 / (1u64 << 53) as f64
    }
}

impl Default for Rt { fn default() -> Self { Self::new() } }

fn data_with_new(d: &Value) -> Value { d.clone() }

fn clip(s: &str) -> String { if s.chars().count() > 40 { let mut t: String = s.chars().take(39).collect(); t.push('…'); t } else { s.into() } }

pub fn pow(a: f64, b: f64) -> f64 {
    if b.is_nan() { return f64::NAN; }
    if b == 0.0 { return 1.0; }
    if (a == 1.0 || a == -1.0) && b.is_infinite() { return f64::NAN; }
    libm::pow(a, b)
}

/// Caractere UTF-16 na posição `i` (como `s[i]` do JS), devolvido como texto.
pub fn utf16_at(s: &str, i: usize) -> Option<String> {
    let u = s.encode_utf16().nth(i)?;
    Some(String::from_utf16_lossy(&[u]))
}

fn pat_names(p: &Pat, out: &mut Vec<Name>) {
    match p {
        Pat::Id(n) => out.push(n.clone()),
        Pat::Obj(v, r) => { for (_, p, _) in v { pat_names(p, out); } if let Some(r) = r { pat_names(r, out); } }
        Pat::Arr(v, r) => { for (p, _) in v.iter().flatten() { pat_names(p, out); } if let Some(r) = r { pat_names(r, out); } }
        Pat::Expr(_) => {}
    }
}

/// Nomes de `var` de um corpo (sem entrar em funções aninhadas).
fn collect_vars(body: &[Stmt], out: &mut Vec<Name>) {
    for s in body { collect_vars_stmt(s, out); }
}
fn collect_vars_stmt(s: &Stmt, out: &mut Vec<Name>) {
    match s {
        Stmt::Var(VarKind::Var, d) => for (p, _) in d { pat_names(p, out); },
        Stmt::If(_, t, e) => { collect_vars_stmt(t, out); if let Some(e) = e { collect_vars_stmt(e, out); } }
        Stmt::Block(b) => collect_vars(b, out),
        Stmt::For(init, _, _, b) => { if let Some(ForInit::Var(VarKind::Var, d)) = init { for (p, _) in d { pat_names(p, out); } } collect_vars_stmt(b, out); }
        Stmt::ForIn(Some(VarKind::Var), p, _, _, b) => { pat_names(p, out); collect_vars_stmt(b, out); }
        Stmt::ForIn(_, _, _, _, b) | Stmt::While(_, b) | Stmt::DoWhile(b, _) | Stmt::Labeled(_, b) | Stmt::With(_, b) => collect_vars_stmt(b, out),
        Stmt::Try(b, c, f) => { collect_vars(b, out); if let Some((_, c)) = c { collect_vars(c, out); } if let Some(f) = f { collect_vars(f, out); } }
        Stmt::Switch(_, cases) => for (_, b) in cases { collect_vars(b, out); },
        Stmt::Export(ExportDecl::Decl(s)) => collect_vars_stmt(s, out),
        // funções em blocos (modo não estrito) também valem no escopo da função
        _ => {}
    }
}

#[allow(dead_code)]
fn unused(_: Box<()>) {}
