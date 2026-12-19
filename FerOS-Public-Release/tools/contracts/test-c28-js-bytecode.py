#!/usr/bin/env python3
"""C28 — contratos estaticos: JavaScript do navegador em bytecode (etapa N3a)."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
J = R / "system/runtime/web-engine/jscore"
rd = lambda p: (J / p).read_text()
mod, comp, run, rt, ast, tests = rd("src/vm/mod.rs"), rd("src/vm/compile.rs"), rd("src/vm/run.rs"), rd("src/rt.rs"), rd("src/ast.rs"), rd("src/tests.rs")
checks = {
    "bytecode de registradores": "pub enum Op {" in mod and "GetEnv(R, u16, u16)" in mod and "pub nregs: u16" in mod,
    "variavel capturada vai para o heap, o resto fica em registrador": "fn heap(&self, n: &Name) -> bool" in comp and "captured_in(" in comp and "fn free_vars(" in comp,
    "nomes livres calculados uma vez por funcao": "pub fv: core::cell::OnceCell" in ast and "f.fv.get_or_init(" in comp,
    "finally atravessado por return/break/continue": "fn route(&mut self, exit: Exit)" in comp and "Op::EndFin(c, v, t)" in run,
    "inline cache de propriedade": "pub struct Ic { pub recv: u32, pub holder: u32, pub slot: u32 }" in mod and "fn get_prop(" in run and "fn set_prop(" in run,
    "cache de nome global": "pub name_ics: Vec<Cell<(u32, u32, u32)>>" in mod and "fn get_name(" in run,
    "registradores numa pilha unica": "pub vms: Vec<Value>" in rt and "rt.vms.truncate(base)" in run,
    # C29: geradores passaram a ser corrotinas do bytecode; `with` continua na arvore
    "convive com a arvore (with)": "fn supported(f: &Func) -> bool {" in comp and "Stmt::With(..) => false" in comp,
    "traducao em camadas": "pub fn hot(f: &Func) -> bool" in mod and "pub tree_made: core::cell::Cell<bool>" in ast and "!g.tree_made.get()" in comp,
    "o interpretador chama o bytecode": "crate::vm::run::run(self, &code, scope, &fr)" in rt and "crate::vm::compile::program(&prog)" in rt,
    "teto de passos e pilha continuam valendo": "pub fn charge(&mut self, n: u64)" in rt and "MAX_CALL_DEPTH" in run and "recursao_funda_cabe_na_pilha" in rd("src/vm/tests.rs"),
    "testes nos dois motores lado a lado": "let tree = run_with(src, false);" in tests and (J / "tests/bibliotecas.rs").exists(),
    "documentado": (R / "docs/STATUS-C28.md").exists() and "C28: **entregue" in (R / "docs/ROADMAP-NAVEGADOR.md").read_text(),
}
for n, ok in checks.items(): print(("PASS " if ok else "FAIL ") + n)
print(f"{sum(checks.values())}/{len(checks)} contratos")
raise SystemExit(0 if all(checks.values()) else 1)
