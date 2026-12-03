"""Resolve the verified upstream branch in the disposable integration build."""
import json
from pathlib import Path
import subprocess
p=Path("crates/print/Cargo.toml")
s=p.read_text()
old="8ae097ef941b432b0e7671b1ec3a506800e65e57"
head="6262857d8209d819610c2e6e7a20f6215230bf62"
assert s.count(old)==1
p.write_bytes(s.replace(old,head).encode())
graph=json.loads(subprocess.check_output(["cargo","metadata","--format-version","1"]))
ws,=(node for node in graph["packages"] if node["name"]=="craft-print")
backend,=(dep for dep in ws["dependencies"] if dep["name"]=="winprint")
assert backend["source"].endswith(head),backend
actual,=(node for node in graph["packages"] if node["name"]=="winprint")
assert actual["source"].endswith("#"+head),actual["source"]
print(actual["source"])
