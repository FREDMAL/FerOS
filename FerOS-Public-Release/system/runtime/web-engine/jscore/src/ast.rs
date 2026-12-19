//! Árvore sintática do JavaScript que o interpretador percorre.
use alloc::boxed::Box;
use alloc::rc::Rc;
use alloc::vec::Vec;

pub type Name = Rc<str>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum VarKind { Var, Let, Const }

#[derive(Debug)]
pub enum Pat {
    Id(Name),
    /// `{a, b: c, ...r}` com padrões.
    Obj(Vec<(PropName, Pat, Option<Expr>)>, Option<Box<Pat>>),
    /// `[a, , b = 1, ...r]`.
    Arr(Vec<Option<(Pat, Option<Expr>)>>, Option<Box<Pat>>),
    /// Alvo de atribuição qualquer (`a.b`, `a[0]`) dentro de uma desestruturação em atribuição.
    Expr(Box<Expr>),
}

#[derive(Debug, Clone)]
pub enum PropName { Id(Name), Computed(Box<Expr>) }

impl Clone for Pat {
    fn clone(&self) -> Pat {
        match self {
            Pat::Id(n) => Pat::Id(n.clone()),
            Pat::Obj(v, r) => Pat::Obj(v.iter().map(|(k, p, d)| (k.clone(), p.clone(), d.clone())).collect(), r.clone()),
            Pat::Arr(v, r) => Pat::Arr(v.clone(), r.clone()),
            Pat::Expr(e) => Pat::Expr(e.clone()),
        }
    }
}

#[derive(Debug)]
pub struct Func {
    pub name: Option<Name>,
    pub params: Vec<(Pat, Option<Expr>)>,
    pub rest: Option<Pat>,
    pub body: Vec<Stmt>,
    /// Corpo de seta com expressão (`x => x + 1`).
    pub expr_body: Option<Box<Expr>>,
    pub arrow: bool,
    pub is_async: bool,
    pub generator: bool,
    /// Usa `arguments` (só então o objeto é criado).
    pub uses_args: bool,
    /// Construtor de classe derivada (`super(...)` precisa rodar antes de `this`).
    pub derived: bool,
    /// C28 (N3a): o bytecode desta função, traduzido na primeira chamada (`Some(None)` = roda na árvore).
    pub bc: core::cell::OnceCell<Option<Rc<crate::vm::Code>>>,
    /// Escopos de fora vistos pela função que a criou no bytecode (para a tradução, na primeira chamada).
    pub lazy: core::cell::RefCell<Option<(Vec<crate::vm::compile::Outer>, bool)>>,
    /// Nomes livres (calculados uma vez, para a tradução das funções de fora).
    pub fv: core::cell::OnceCell<Rc<alloc::collections::BTreeSet<Name>>>,
    /// Chamadas no interpretador de árvore até agora (a tradução espera a segunda, se a função é grande e sem laço).
    pub calls: core::cell::Cell<u32>,
    /// O interpretador de árvore já criou closures desta função: o bytecode dela não pode supor os escopos da de fora.
    pub tree_made: core::cell::Cell<bool>,
    /// C31: código de módulo (modo estrito): `this` de uma chamada solta fica `undefined`.
    pub strict: bool,
}

#[derive(Debug, Clone)]
pub struct Class {
    pub name: Option<Name>,
    pub extends: Option<Box<Expr>>,
    pub ctor: Option<Rc<Func>>,
    /// (estático, chave, tipo, valor).
    pub members: Vec<(bool, PropName, MemberKind, Expr)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MemberKind { Method, Get, Set, Field }

#[derive(Debug, Clone)]
pub enum Prop { KV(PropName, Expr), Get(PropName, Rc<Func>), Set(PropName, Rc<Func>), Spread(Expr) }

#[derive(Debug, Clone)]
pub enum Expr {
    Num(f64),
    /// C31: `123n` (dígitos decimais).
    BigInt(Rc<str>),
    /// C31: `import(especificador)` e `import.meta`.
    ImportCall(Box<Expr>),
    ImportMeta,
    Str(Name),
    Template(Vec<Name>, Vec<Expr>),
    Tagged(Box<Expr>, Vec<Name>, Vec<Expr>),
    Regex(Name, Name),
    Bool(bool),
    Null,
    Undefined,
    This,
    Super,
    Id(Name),
    Array(Vec<Option<Expr>>),
    Spread(Box<Expr>),
    Object(Vec<Prop>),
    Function(Rc<Func>),
    Class(Rc<Class>),
    Unary(&'static str, Box<Expr>),
    /// `++x`/`x++` (prefixo?, +1/-1).
    Update(bool, f64, Box<Expr>),
    Binary(&'static str, Box<Expr>, Box<Expr>),
    Logical(&'static str, Box<Expr>, Box<Expr>),
    Assign(&'static str, Box<Pat>, Box<Expr>),
    Cond(Box<Expr>, Box<Expr>, Box<Expr>),
    /// `a.b` (opcional = `?.`).
    Member(Box<Expr>, Name, bool),
    Index(Box<Expr>, Box<Expr>, bool),
    /// chamada (opcional = `f?.()`).
    Call(Box<Expr>, Vec<Expr>, bool),
    New(Box<Expr>, Vec<Expr>),
    Seq(Vec<Expr>),
    Await(Box<Expr>),
    Yield(Option<Box<Expr>>, bool),
    NewTarget,
}

#[derive(Debug, Clone)]
pub enum ForInit { Var(VarKind, Vec<(Pat, Option<Expr>)>), Expr(Expr) }

#[derive(Debug, Clone)]
pub enum Stmt {
    Expr(Expr),
    Var(VarKind, Vec<(Pat, Option<Expr>)>),
    Func(Rc<Func>),
    Class(Rc<Class>),
    Return(Option<Expr>),
    If(Expr, Box<Stmt>, Option<Box<Stmt>>),
    Block(Vec<Stmt>),
    For(Option<ForInit>, Option<Expr>, Option<Expr>, Box<Stmt>),
    /// `for (x in o)` / `for (x of a)`: (declaração, alvo, é `of`, objeto, corpo).
    ForIn(Option<VarKind>, Pat, bool, Expr, Box<Stmt>),
    While(Expr, Box<Stmt>),
    DoWhile(Box<Stmt>, Expr),
    Break(Option<Name>),
    Continue(Option<Name>),
    Throw(Expr),
    Try(Vec<Stmt>, Option<(Option<Pat>, Vec<Stmt>)>, Option<Vec<Stmt>>),
    Switch(Expr, Vec<(Option<Expr>, Vec<Stmt>)>),
    Labeled(Name, Box<Stmt>),
    /// `with (obj) corpo` (modo antigo; modelos do lodash/underscore usam).
    With(Expr, Box<Stmt>),
    Empty,
    /// C31: `import … from 'm'` (só no topo de um módulo).
    Import(Vec<ImportSpec>, Rc<str>),
    /// C31: `export …` (só no topo de um módulo).
    Export(ExportDecl),
}

/// C31: uma ligação de `import`.
#[derive(Clone, Debug)]
pub enum ImportSpec {
    /// `import x from` (o `default`)
    Default(Name),
    /// `import { a as b }`: (nome exportado, nome local)
    Named(Name, Name),
    /// `import * as ns`
    Namespace(Name),
}

/// C31: as formas de `export`.
#[derive(Clone, Debug)]
pub enum ExportDecl {
    /// `export var/let/const/function/class …`
    Decl(Box<Stmt>),
    /// `export default <expressão>;`
    Default(Expr),
    /// `export default function/class …` (com o nome local: o próprio, ou `*default*`)
    DefaultDecl(Box<Stmt>),
    /// `export { a, b as c } [from 'm']`: (nome local ou importado, nome exportado)
    Named(Vec<(Name, Name)>, Option<Rc<str>>),
    /// `export * [as ns] from 'm'`
    All(Option<Name>, Rc<str>),
}

impl Clone for Func {
    fn clone(&self) -> Func {
        Func { name: self.name.clone(), params: self.params.clone(), rest: self.rest.clone(), body: self.body.clone(), expr_body: self.expr_body.clone(),
            arrow: self.arrow, is_async: self.is_async, generator: self.generator, uses_args: self.uses_args, derived: self.derived, bc: Default::default(), lazy: Default::default(), fv: Default::default(), calls: Default::default(), tree_made: Default::default(), strict: self.strict }
    }
}
