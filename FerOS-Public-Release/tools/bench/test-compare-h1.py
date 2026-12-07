#!/usr/bin/env python3
"""Testes do comparador H1: direção, unidades, ausências e integridade."""
import importlib.util
from pathlib import Path
import tempfile

P = Path(__file__).with_name("compare-h1.py")
spec = importlib.util.spec_from_file_location("compare_h1", P)
m = importlib.util.module_from_spec(spec)
spec.loader.exec_module(m)

assert m.compare_metric("ipc", {"status":"OK","unit":"cycles/op","median":"100"}, {"status":"OK","unit":"cycles/op","median":"80"})[0]["reading"] == "melhorou"
rows = m.compare_metric("kernel_frame_pool", {"status":"OK","unit":"pages","largest_free_run":"10","free":"100","allocated":"50","fragmentation_permille":"900"}, {"status":"OK","unit":"pages","largest_free_run":"20","free":"110","allocated":"40","fragmentation_permille":"800"})
assert [r["reading"] for r in rows] == ["melhorou", "melhorou", "melhorou", "melhorou"]
assert m.compare_metric("kernel_frame_pool", {"status":"OK","unit":"pages","largest_free_run":"10"}, {"status":"OK","unit":"pages","largest_free_run":"5"})[0]["reading"] == "piorou"
assert m.compare_metric("ipc", {"status":"NOT_MEASURED"}, {"status":"OK","unit":"cycles/op","median":"5"})[0]["change_pct"] is None
assert m.compare_metric("ipc", {"status":"OK","unit":"cycles"}, {"status":"OK","unit":"ns"})[0]["status"] == "UNIT_MISMATCH"
assert m.compare_metric("ipc", None, {"status":"OK"})[0]["status"] == "MISSING"
with tempfile.TemporaryDirectory() as d:
    p = Path(d) / "log"
    p.write_text("[H1] BEGIN version=1\n[H1] metric=x status=OK unit=cycles/op median=1\n[H1] END report_schema=key_value_v1\n")
    parsed = m.parse(p)
    assert parsed["begin"] and parsed["end"] and parsed["metrics"]["x"]["median"] == "1"
print("PASS: 7/7 testes do comparador H1")
