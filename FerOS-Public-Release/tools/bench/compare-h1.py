#!/usr/bin/env python3
"""Compara logs H1 do Fer e gera relatorio Markdown/JSON sem inventar medidas."""
import argparse
import json
import re
import sys
from datetime import datetime, timezone
from pathlib import Path

LINE = re.compile(r"\[H1\] metric=([a-zA-Z0-9_]+) (.*)")
PAIR = re.compile(r"([a-zA-Z0-9_]+)=([^ ]+)")

# Quanto menor, melhor: latencia/custo. Quanto maior, melhor: capacidade livre.
LOWER_BETTER = {"median", "p95", "p99", "avg", "min", "max", "allocated", "fragmentation_permille"}
HIGHER_BETTER = {"free", "largest_free_run"}


def parse(path: Path):
    metrics, duplicates = {}, []
    lines = path.read_text(errors="replace").splitlines()
    begin = any("[H1] BEGIN" in line for line in lines)
    end = any("[H1] END" in line for line in lines)
    for line in lines:
        m = LINE.search(line)
        if not m:
            continue
        name = m.group(1)
        if name in metrics:
            duplicates.append(name)
        fields = dict(PAIR.findall(m.group(2)))
        fields["_raw"] = line.strip()
        metrics[name] = fields
    return {"metrics": metrics, "begin": begin, "end": end, "duplicates": sorted(set(duplicates))}


def num(value):
    try:
        return float(value)
    except (TypeError, ValueError):
        return None


def fmt(value):
    if value is None:
        return "—"
    return f"{value:g}"


def compare_metric(name, before, after):
    if before is None or after is None:
        return [{"name": name, "status": "MISSING", "field": None, "before": None, "after": None, "change_pct": None, "reading": "métrica ausente em uma captura"}]
    sa, sb = before.get("status", "?"), after.get("status", "?")
    if sa != "OK" or sb != "OK":
        return [{"name": name, "status": f"{sa}/{sb}", "field": None, "before": None, "after": None, "change_pct": None, "reading": "sem comparação numérica; NOT_MEASURED/NO_SAMPLES não vira zero"}]
    ua, ub = before.get("unit"), after.get("unit")
    if ua != ub:
        return [{"name": name, "status": "UNIT_MISMATCH", "field": None, "before": ua, "after": ub, "change_pct": None, "reading": "unidades diferentes"}]

    fields = ("largest_free_run", "free", "allocated", "fragmentation_permille") if name == "kernel_frame_pool" else ("median", "avg", "p95", "p99", "max", "min")
    fields = [key for key in fields if key in before and key in after and num(before[key]) is not None and num(after[key]) is not None]
    if not fields:
        return [{"name": name, "status": "NO_COMPARABLE_FIELD", "field": None, "before": None, "after": None, "change_pct": None, "reading": "nenhum campo numérico comum"}]
    rows = []
    for field in fields:
        av, bv = num(before[field]), num(after[field])
        change = ((bv - av) / abs(av) * 100.0) if av else (0.0 if bv == 0 else None)
        if field in HIGHER_BETTER:
            reading = "melhorou" if bv > av else "piorou" if bv < av else "inalterado"
        elif field in LOWER_BETTER:
            reading = "melhorou" if bv < av else "piorou" if bv > av else "inalterado"
        else:
            reading = "comparado; direção não definida"
        rows.append({"name": name, "status": "OK", "field": field, "unit": ua, "before": av, "after": bv, "change_pct": change, "reading": reading})
    return rows


def main():
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("before", type=Path)
    ap.add_argument("after", type=Path)
    ap.add_argument("--out", type=Path, help="grava também o relatório Markdown neste caminho")
    ap.add_argument("--json", dest="json_out", type=Path, help="grava os dados estruturados em JSON")
    args = ap.parse_args()
    a, b = parse(args.before), parse(args.after)
    names = sorted(set(a["metrics"]) | set(b["metrics"]))
    rows = [row for n in names for row in compare_metric(n, a["metrics"].get(n), b["metrics"].get(n))]
    ok = sum(r["status"] == "OK" for r in rows)
    comparable = [r for r in rows if r["status"] == "OK"]
    improved = sum(r["reading"] == "melhorou" for r in comparable)
    worsened = sum(r["reading"] == "piorou" for r in comparable)
    report = {
        "schema": "fer-h1-comparison-v2",
        "generated_utc": datetime.now(timezone.utc).isoformat(),
        "before": str(args.before), "after": str(args.after),
        "capture": {"before_begin": a["begin"], "before_end": a["end"], "after_begin": b["begin"], "after_end": b["end"]},
        "duplicates": {"before": a["duplicates"], "after": b["duplicates"]},
        "summary": {"metrics_total": len(rows), "comparable": ok, "improved": improved, "worsened": worsened, "unchanged": ok - improved - worsened},
        "metrics": rows,
    }
    out = ["# Fer H1 — relatório comparativo", "", f"- Antes: `{args.before}`", f"- Depois: `{args.after}`", "- Schema: `fer-h1-comparison-v2`", "",
           "## Integridade das capturas", "", f"- Antes: BEGIN={'OK' if a['begin'] else 'AUSENTE'}, END={'OK' if a['end'] else 'AUSENTE'}",
           f"- Depois: BEGIN={'OK' if b['begin'] else 'AUSENTE'}, END={'OK' if b['end'] else 'AUSENTE'}",
           f"- Métricas duplicadas: antes={', '.join(a['duplicates']) or 'nenhuma'}; depois={', '.join(b['duplicates']) or 'nenhuma'}", "",
           "## Resumo", "", f"- Métricas encontradas: {len(rows)}", f"- Comparáveis: {ok}", f"- Melhoraram: {improved}", f"- Pioraram: {worsened}", "", "## Detalhamento", "",
           "| Métrica | Campo | Antes | Depois | Variação | Leitura |", "|---|---|---:|---:|---:|---|"]
    for r in rows:
        variation = "—" if r.get("change_pct") is None else f"{r['change_pct']:+.2f}%"
        unit = f" ({r.get('unit')})" if r.get("unit") else ""
        out.append(f"| {r['name']} | {r.get('field') or r['status']} | {fmt(r.get('before'))}{unit} | {fmt(r.get('after'))}{unit} | {variation} | {r['reading']} |")
    out += ["", "## Interpretação", "", "A comparação usa somente campos numéricos comuns com a mesma unidade. Em latências/custos, menor é melhor; em memória livre/maior bloco livre, maior é melhor; em fragmentação, menor é melhor. Métricas ausentes ou `NOT_MEASURED` não são convertidas em zero.", "",
            "**Limite:** este relatório compara as medições emitidas pelo kernel; não transforma proxy de scheduler em troca real de contexto, intervalo IRQ em latência de entrega, nem ciclos TSC em nanossegundos."]
    markdown = "\n".join(out) + "\n"
    print(markdown, end="")
    if args.out:
        args.out.write_text(markdown)
    if args.json_out:
        args.json_out.write_text(json.dumps(report, indent=2, ensure_ascii=False) + "\n")
    # Capturas incompletas geram aviso, mas ainda permitem inspecionar métricas disponíveis.
    if not all((a["begin"], a["end"], b["begin"], b["end"])):
        print("AVISO: uma ou ambas as capturas não têm BEGIN/END completos.", file=sys.stderr)


if __name__ == "__main__":
    main()
