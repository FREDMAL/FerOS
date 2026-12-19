#!/usr/bin/env python3
"""C31 — contratos estaticos: Symbol completo, BigInt, arrays tipados/DataView, WeakRef, modulos ES, Intl, buracos."""
from pathlib import Path
R = Path(__file__).resolve().parents[2]
J = R / "system/runtime/web-engine/jscore"
rd = lambda p: (J / p).read_text()
rt, b, page, pre, par, lex = rd("src/rt.rs"), rd("src/builtins.rs"), rd("src/page.rs"), rd("src/prelude.js"), rd("src/parser.rs"), rd("src/lexer.rs")
sym, big, bigi, typ, tv, weak, intl, mod_, tests = rd("src/builtins_sym.rs"), rd("src/bigint.rs"), rd("src/builtins_big.rs"), rd("src/builtins_typed.rs"), rd("src/typed.rs"), rd("src/builtins_weak.rs"), rd("src/builtins_intl.rs"), rd("src/module.rs"), rd("src/tests_c31.rs")
run, val = rd("src/vm/run.rs"), rd("src/value.rs")
checks = {
    "ToPrimitive com Symbol.toPrimitive e dicas": "pub fn to_prim(&mut self, v: &Value, hint: u8)" in rt and "HINT_DEFAULT" in rt,
    "instanceof com Symbol.hasInstance": "pub fn ordinary_instance_of(" in rt and "ordinary_has_instance" in sym,
    "toStringTag, isConcatSpreadable e metodos de texto delegados": "pub(super) fn tag_of(" in sym and "pub(super) fn spreadable(" in sym and "sym::delegate(rt, &this, a, |w| &w.split)" in b,
    "BigInt de precisao arbitraria": "fn divmod_mag(" in big and "pub fn as_int_n(" in big and "fn divisao_confere_com_a_lenta" in big,
    "BigInt no valor, no lexico e nos operadores": "Big(Rc<crate::bigint::BigInt>)" in val and "Tok::BigInt" in lex and "pub fn big_op(" in rt and "Op::Big(d, k)" in run,
    "objeto global BigInt": "\"asIntN\"" in bigi and "\"asUintN\"" in bigi,
    "arrays tipados como visoes de um buffer": "pub struct View { pub buf: Bytes" in tv and "Typed(crate::typed::View)" in rt and "Buffer(crate::typed::Bytes)" in rt,
    "DataView com ordem de bytes": "dv_rw!(\"getFloat64\", \"setFloat64\", Ta::F64)" in typ and "dv_rw!(\"getBigInt64\"" in typ,
    "atalho do bytecode para arrays tipados": "Kind::Typed(tv) => Some(tv.get(" in run,
    "WeakRef e FinalizationRegistry": "\"WeakRef\"" in weak and "\"FinalizationRegistry\"" in weak and "fn weak_ok(" in weak,
    "modulos: parser de import/export": "fn import_decl(" in par and "fn export_decl(" in par and "pub fn parse_module(" in par,
    "modulos: ligacoes vivas e ciclos": "pub fn read_import(" in mod_ and "fn resolve_export(" in mod_ and "F_IMPORT" in rt,
    "modulos: import() e import.meta": "pub fn dynamic_import(" in mod_ and "pub fn import_meta(" in mod_,
    "modulos: carregador no preludio": "__fer_module_page" in pre and "loadGraph" in pre,
    "pagina: script type=module e nomodule": "fn start_modules(" in page and "\"nomodule\"" in page and "modules_done" in page,
    "Intl: os sete servicos": all(f'"{n}"' in intl for n in ["NumberFormat", "DateTimeFormat", "Collator", "PluralRules", "RelativeTimeFormat", "ListFormat"]) and "getCanonicalLocales" in intl,
    "toLocaleString pelo Intl": "pub(crate) fn format_number_value(" in intl and "pub(crate) fn format_date_value(" in intl,
    "buracos de array": "pub fn hole()" in val and "fn this_vec_raw(" in b,
    "testes contra o Node": all(t in tests for t in ["fn simbolos_bem_conhecidos", "fn bigint", "fn arrays_tipados_e_dataview", "fn weakref_e_colecoes_fracas", "fn intl_minimo", "fn modulos_es", "fn pagina_com_modulos", "fn arrays_com_buracos"]),
    "QEMU: pagina com modulos no test-net": "modulos.html" in (R / "tools/qemu/test-net.py").read_text(),
    "o enxugador do net-svc mantem modulos embutidos": '"module"' in (R / "system/runtime/netcore/src/slim.rs").read_text() and "fn c31_modulo_embutido_fica" in (R / "system/runtime/netcore/src/slim.rs").read_text(),
    "navegador: pagina de modulos pela rede (host)": "fn c31_modulos_es_baixam_pela_rede_e_rodam" in (R / "sdk/fer-core/src/shell/browser.rs").read_text(),
    "documentado": (R / "docs/STATUS-C31.md").exists() and "C31: **2ª parte entregue**" in (R / "docs/ROADMAP-NAVEGADOR.md").read_text(),
}
for n, ok in checks.items(): print(("PASS " if ok else "FAIL ") + n)
print(f"{sum(checks.values())}/{len(checks)} contratos")
raise SystemExit(0 if all(checks.values()) else 1)
