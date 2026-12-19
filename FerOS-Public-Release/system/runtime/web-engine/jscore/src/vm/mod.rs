//! N3a (C28): **motor de bytecode** do JavaScript.
//!
//! O interpretador de árvore (`rt.rs`) percorre a AST a cada execução: cada variável é procurada pelo nome, escopo a
//! escopo, comparando textos; cada volta de um `for (let i…)` cria um escopo novo; cada nó custa uma chamada recursiva.
//! Aqui cada função é traduzida uma vez (na primeira chamada) para instruções de **registradores**:
//!
//! * variável que nenhuma função interna enxerga mora num registrador da moldura (acesso por índice, sem nome);
//! * a que alguma função interna enxerga mora num escopo do heap (`Scope`, o mesmo do interpretador) numa posição fixa:
//!   o acesso é (saltos, posição), sem comparar nomes; os nomes continuam lá, então código que ainda roda na árvore
//!   (funções que o compilador recusa, classes, `with`) acha tudo como antes;
//! * o que não dá para resolver na tradução (globais, variáveis de uma função que roda na árvore) é procurado pelo nome;
//! * leitura e escrita de propriedade com *inline cache*: cada ponto do código lembra onde achou a propriedade da última
//!   vez (objeto, protótipo, posição) e confere só isso na seguinte;
//! * registradores numa pilha única do `Rt` (nenhuma alocação por chamada), argumentos copiados direto.
//!
//! C29: geradores e funções `async` rodam sempre aqui, como corrotinas (`coro.rs`).
//!
//! Função que usa algo que o compilador não traduz (`with`) continua no interpretador de árvore: os dois
//! convivem, chamam um ao outro e enxergam os mesmos objetos e escopos. Os testes rodam os dois lado a lado.
pub mod compile;
pub mod run;
pub mod coro;

use crate::ast::{Class, Func, Name};
use alloc::rc::Rc;
use alloc::vec::Vec;
use core::cell::Cell;

/// Registrador (índice na moldura).
pub type R = u16;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bin { Add, Sub, Mul, Div, Mod, Pow, BAnd, BOr, BXor, Shl, Shr, UShr, Lt, Gt, Le, Ge, Eq, Ne, SEq, SNe, In, InstOf }

impl Bin {
    pub fn of(op: &str) -> Option<Bin> {
        Some(match op {
            "+" => Bin::Add, "-" => Bin::Sub, "*" => Bin::Mul, "/" => Bin::Div, "%" => Bin::Mod, "**" => Bin::Pow,
            "&" => Bin::BAnd, "|" => Bin::BOr, "^" => Bin::BXor, "<<" => Bin::Shl, ">>" => Bin::Shr, ">>>" => Bin::UShr,
            "<" => Bin::Lt, ">" => Bin::Gt, "<=" => Bin::Le, ">=" => Bin::Ge, "==" => Bin::Eq, "!=" => Bin::Ne, "===" => Bin::SEq, "!==" => Bin::SNe,
            "in" => Bin::In, "instanceof" => Bin::InstOf, _ => return None,
        })
    }
    pub fn text(self) -> &'static str {
        match self {
            Bin::Add => "+", Bin::Sub => "-", Bin::Mul => "*", Bin::Div => "/", Bin::Mod => "%", Bin::Pow => "**", Bin::BAnd => "&", Bin::BOr => "|", Bin::BXor => "^",
            Bin::Shl => "<<", Bin::Shr => ">>", Bin::UShr => ">>>", Bin::Lt => "<", Bin::Gt => ">", Bin::Le => "<=", Bin::Ge => ">=", Bin::Eq => "==", Bin::Ne => "!=",
            Bin::SEq => "===", Bin::SNe => "!==", Bin::In => "in", Bin::InstOf => "instanceof",
        }
    }
}

/// Uma instrução. Registradores são `R`; `u32` são índices nas tabelas do [`Code`] (textos, funções, caches).
#[derive(Clone, Copy, Debug)]
pub enum Op {
    Undef(R), Null(R), Bool(R, bool), Num(R, f64), Str(R, u32), Mov(R, R),
    /// `this` da moldura; `this` procurado nos escopos (setas, construtores derivados, funções com `super`).
    This(R), ThisDyn(R), Callee(R), NewTarget(R),
    /// Variável num escopo do heap: (registrador, saltos a partir do escopo atual, posição).
    GetEnv(R, u16, u16), SetEnv(R, u16, u16),
    /// Declaração: grava e troca as marcas (sai da zona morta; `const` passa a valer).
    InitEnv(R, u16, u16, u8),
    /// Por nome (globais, funções que rodam na árvore). O último `u32` é o cache.
    GetName(R, u32, u32), TypeofName(R, u32), SetName(R, u32, u32),
    /// Programa: `var` e `function` viram propriedades do objeto global; `let`/`const`/`class` ficam no escopo global.
    DeclGlobalVar(u32), SetGlobalVar(R, u32), DeclLex(u32, u8), InitLex(R, u32, u8),
    PushScope(u16), PushFnScope(u16), PopScope, CloneScope,
    Bin(Bin, R, R, R), Not(R, R), Neg(R, R), ToNum(R, R), BitNot(R, R), Typeof(R, R),
    /// C31: ToNumeric (Number ou BigInt, para `++`/`--`) e literal BigInt (texto decimal na tabela).
    ToNumeric(R, R), Big(R, u32),
    /// `dst = número(src) + d` (`++`/`--`).
    Inc(R, R, f64),
    Jmp(u32), JmpT(R, u32), JmpF(R, u32), JmpNullish(R, u32), JmpNotUndef(R, u32),
    /// Volta de laço: conta os passos (laço sem fim vira erro) e pula.
    Loop(u32),
    NewObj(R), NewArr(R), ArrPush(R, R), ArrHole(R), ArrSpread(R, R),
    GetProp(R, R, u32, u32), SetProp(R, u32, R, u32), GetIdx(R, R, R), SetIdx(R, R, R),
    /// Objeto literal: propriedade própria (chave em registrador), acessor, `...x`, `__proto__: x`.
    DefProp(R, R, R), DefAcc(R, R, R, bool), ObjSpread(R, R), SetProtoLit(R, R),
    Delete(R, R, R),
    Closure(R, u32), Method(R, u32, R),
    /// Dá nome a uma função anônima (`const f = () => …`): (função, nome).
    SetFnName(R, R),
    /// (destino, função, this, primeiro argumento, quantos, nome para a mensagem de erro).
    Call(R, R, R, R, u16, u32), CallArr(R, R, R, R, u32),
    New(R, R, R, u16, u32), NewArr2(R, R, R, u32),
    SuperCall(R, R), SuperGet(R, R),
    Ret(R), Throw(R),
    /// Erro de tipo com a mensagem `u32` (gravar numa constante, etc.).
    TypeErr(u32), RefErr(u32),
    /// Iterável → array; chaves de `for…in`; próximo item (`end` = acabou); resto de array; `arguments`; parâmetro `...r`.
    ToArr(R, R), ForInKeys(R, R), ArrNext(R, R, R, u32), ArrRest(R, R, u16), Args(R), Rest(R, u16),
    /// Desestruturação de objeto: resto sem as chaves usadas; `undefined`/`null` não desestruturam.
    ObjRest(R, R, R), CheckCoercible(R),
    ToKey(R, R), StrCat(R, R, R),
    Regex(R, u32, u32), Await(R, R), Class(R, u32),
    /// Template marcado: o array de textos (com `raw`).
    TagArr(R, u32),
    /// Fim de `finally`: (código, valor, tabela de saídas).
    EndFin(R, R, u32),
    /// Lê `arr[i]` (i constante) sem converter a chave: desestruturação de array.
    GetI(R, R, u32),
    // ───── C29 (N3b): corrotinas e iteração preguiçosa ─────
    /// Gerador: para aqui depois dos parâmetros (a chamada devolve o objeto gerador; o corpo roda no 1º `next`).
    GenStart,
    /// `yield s`: o valor mandado pelo `next` cai em `d`.
    Yield(R, R),
    /// Passo do `yield*`: devolve `s` para fora; na volta, o valor em `d` e o modo (0 next, 1 throw, 2 return) em `m`.
    YieldDel(R, R, R),
    /// Iterador de `src` (`async`: `Symbol.asyncIterator`, ou o síncrono embrulhado): (iterador, next, origem, async).
    GetIter(R, R, R, bool),
    /// Um passo do `yield*` no iterador de dentro: (resultado, iterador, next, valor recebido, modo). Sem `return` no
    /// de dentro, o modo vira 3 (o de fora só retorna).
    DelStep(R, R, R, R, R),
    /// Resultado de iterador: erro se não é objeto; `d` = `done`.
    ResDone(R, R),
    /// for…of: array (e string, Set, Map) direto por posição; o resto pelo protocolo. (iterador, next, origem)
    IterInit(R, R, R),
    /// Próximo item: (item, iterador, next, posição, fim).
    IterNext(R, R, R, R, u32),
    /// Saída antes do fim (break, return, exceção): chama `return()` do iterador. (iterador, next, código do finally)
    IterClose(R, R, R),
    /// Desestruturação de array: os primeiros `n` itens (com resto, todos) e fecha o iterador. (destino, origem, n, resto)
    IterTake(R, R, u16, bool),
    /// for await: chama `return()` (o resultado é esperado pela instrução seguinte). (destino, iterador, código)
    AsyncIterClose(R, R, R),
}

/// C29: corrotina parada (gerador ou função async). `pc` = onde recomeça.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SuspKind { Start, Yield, YieldDel, Await }
pub struct Susp { pub pc: u32, pub depth: u16, pub env: Rc<crate::rt::Scope>, pub dst: R, pub mreg: R, pub kind: SuspKind }

/// Bloco protegido por `try`: de `start` a `end` (exclusive), quem lança cai em `target` com o valor em `reg`.
#[derive(Clone, Copy, Debug)]
pub struct Handler { pub start: u32, pub end: u32, pub target: u32, pub reg: R, pub depth: u16, pub comp: Option<R> }

/// Cache de propriedade de um ponto do código: objeto, onde estava (ele ou o protótipo) e a posição.
#[derive(Clone, Copy, Debug)]
pub struct Ic { pub recv: u32, pub holder: u32, pub slot: u32 }
impl Ic { pub const NADA: Ic = Ic { recv: u32::MAX, holder: u32::MAX, slot: 0 }; }

/// Uma função (ou um programa) traduzida.
pub struct Code {
    pub ops: Vec<Op>,
    pub strs: Vec<Rc<str>>,
    pub funcs: Vec<Rc<Func>>,
    pub classes: Vec<Rc<Class>>,
    pub tmpl: Vec<Vec<Name>>,
    pub handlers: Vec<Handler>,
    pub tables: Vec<Vec<u32>>,
    /// Escopos do heap: nomes e marcas iniciais (zona morta para `let`/`const`/`class`).
    pub layouts: Vec<Vec<(Name, u8)>>,
    pub ics: Vec<Cell<Ic>>,
    /// Cache de nome global: (tamanho do escopo global quando procurou, posição nele ou `u32::MAX`, posição da
    /// propriedade no objeto global).
    pub name_ics: Vec<Cell<(u32, u32, u32)>>,
    pub nregs: u16,
    pub nparams: u16,
    /// A moldura cria o escopo de função no começo (`PushFnScope` é a 1ª instrução).
    pub fn_scope: bool,
    /// (instrução, nome da expressão) para "não dá para ler 'x' de undefined (nome)".
    pub errnames: Vec<(u32, u32)>,
    /// Usa `arguments` ou `...resto` (a chamada precisa passar a lista de argumentos).
    pub uses_args: bool,
    /// O nome da própria função (expressão com nome) é lido por `Callee`, sem escopo de nome.
    pub callee: bool,
    /// `funcs[i]` é expressão de função (o nome dela vale só dentro dela).
    pub funcs_expr: Vec<bool>,
}

impl core::fmt::Debug for Code {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result { write!(f, "Code({} instruções, {} registradores)", self.ops.len(), self.nregs) }
}

/// Vale a pena traduzir agora: já foi chamada antes, ou é pequena, ou tem laço. Uma função grande chamada uma vez só
/// (o invólucro de uma biblioteca, a inicialização de uma página) roda na árvore: traduzir custaria mais que rodar.
pub fn hot(f: &Func) -> bool {
    if f.bc.get().is_some() { return true; }
    let c = f.calls.get() + 1;
    f.calls.set(c);
    if c >= 2 { return true; }
    let (n, laco) = tamanho(&f.body);
    laco || n <= 40
}
/// Um script: só com laço no nível de cima (o resto do nível de cima roda uma vez).
pub fn program_hot(p: &[crate::ast::Stmt]) -> bool { tamanho(p).1 }

/// Comandos (sem entrar em funções) e se há laço.
fn tamanho(b: &[crate::ast::Stmt]) -> (usize, bool) {
    use crate::ast::Stmt;
    let mut n = 0;
    let mut laco = false;
    fn go(s: &Stmt, n: &mut usize, laco: &mut bool) {
        *n += 1;
        match s {
            Stmt::For(_, _, _, b) | Stmt::ForIn(_, _, _, _, b) | Stmt::While(_, b) | Stmt::DoWhile(b, _) => { *laco = true; go(b, n, laco); }
            Stmt::If(_, t, e) => { go(t, n, laco); if let Some(e) = e { go(e, n, laco); } }
            Stmt::Block(b) => for s in b { go(s, n, laco); },
            Stmt::Labeled(_, b) | Stmt::With(_, b) => go(b, n, laco),
            Stmt::Try(b, c, f) => { for s in b { go(s, n, laco); } if let Some((_, c)) = c { for s in c { go(s, n, laco); } } if let Some(f) = f { for s in f { go(s, n, laco); } } }
            Stmt::Switch(_, cs) => for (_, b) in cs { for s in b { go(s, n, laco); } },
            _ => {}
        }
    }
    for s in b { go(s, &mut n, &mut laco); }
    (n, laco)
}

/// O bytecode de `f`, traduzindo na primeira vez. `None` = roda na árvore.
pub fn code_of(f: &Rc<Func>) -> Option<Rc<Code>> {
    if let Some(c) = f.bc.get() { return c.clone(); }
    let (chain, callee) = f.lazy.borrow_mut().take().unwrap_or_default();
    let c = compile::function(f, &chain, callee).ok();
    let _ = f.bc.set(c.clone());
    c
}

/// Texto das instruções (diagnóstico).
pub fn dump(c: &Code) -> alloc::string::String {
    let mut s = alloc::string::String::new();
    for (i, op) in c.ops.iter().enumerate() { s.push_str(&alloc::format!("{i:4} {op:?}\n")); }
    s
}

#[cfg(test)]
mod tests;
