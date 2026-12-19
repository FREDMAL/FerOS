#!/usr/bin/env python3
"""C29 — contratos estaticos: geradores e async como corrotinas, for...of preguicoso, Proxy/Reflect completos."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
J = R / "system/runtime/web-engine/jscore"
rd = lambda p: (J / p).read_text()
mod, comp, run, coro, rt, bi, ps = rd("src/vm/mod.rs"), rd("src/vm/compile.rs"), rd("src/vm/run.rs"), rd("src/vm/coro.rs"), rd("src/rt.rs"), rd("src/builtins.rs"), rd("src/parser.rs")
tests = rd("src/tests_c29.rs")
checks = {
    "instrucoes de corrotina": all(x in mod for x in ["GenStart,", "Yield(R, R)", "YieldDel(R, R, R)", "pub struct Susp"]),
    "executor retoma de onde parou": "pub fn exec(rt: &mut Rt, code: &Rc<Code>, mut env: Rc<Scope>, fr: &Frame, b: usize, start: Start)" in run and "Inject::Return(v)" in run,
    "return() passa pelos finally": "h.comp.is_some() && h.start <= at" in run,
    "await para de verdade numa corrotina": "if fr.coro {" in run and "SuspKind::Await" in run,
    "geradores e async no bytecode": "fn supported(f: &Func) -> bool { body_ok" in comp and "if f.generator { x.emit(Op::GenStart); }" in comp,
    "yield* repassa next/throw/return": "fn yield_star(" in comp and "pub fn del_step(" in coro,
    "registradores guardados no objeto": "s.regs = rt.vms.drain(base..).collect();" in coro and "Gen(Rc<RefCell<crate::vm::coro::Gen>>)" in rt,
    "gerador async com fila": "queue: VecDeque<(Mode, Value, Oid)>" in coro and "fn ag_drain(" in coro,
    "for await": "Expr::Unary(\"@await\"" in ps and "fn for_of(" in comp and "Op::AsyncIterClose" in comp,
    "for...of preguicoso que fecha o iterador": "Op::IterClose(it, nx, c)" in comp and "pub fn iter_close(" in coro and "fn exec_for_of(" in rt,
    "desestruturacao pega so o necessario": "Op::IterTake(" in comp and "pub fn iter_take(" in rt,
    "13 armadilhas do Proxy": all(f'"{t}"' in rt + bi for t in ["get", "set", "has", "deleteProperty", "ownKeys", "getOwnPropertyDescriptor", "defineProperty", "getPrototypeOf", "setPrototypeOf", "isExtensible", "preventExtensions", "apply", "construct"]),
    "Proxy revogavel de verdade": "Kind::Proxy(Value::Null, Value::Null)" in bi and "o Proxy foi revogado" in rt,
    "testes nos dois motores": all(t in tests for t in ["fn geradores_basicos", "fn for_of_fecha_o_iterador", "fn async_de_verdade", "fn geradores_async_e_for_await", "fn proxy_e_reflect", "fn corrotinas_casos_de_canto"]),
    "documentado": (R / "docs/STATUS-C29.md").exists() and "C29: **1ª parte entregue**" in (R / "docs/ROADMAP-NAVEGADOR.md").read_text(),
}
for n, ok in checks.items(): print(("PASS " if ok else "FAIL ") + n)
print(f"{sum(checks.values())}/{len(checks)} contratos")
raise SystemExit(0 if all(checks.values()) else 1)
