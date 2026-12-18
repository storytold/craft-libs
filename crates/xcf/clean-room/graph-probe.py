"""Run hand-authored GEGL CLI probes. No XCF files, images or library bindings."""
import datetime
import hashlib
import json
from pathlib import Path
import re
import subprocess
import sys
import xml.etree.ElementTree as ET


def cases():
    # Discovery and controls. The executable has no --version output here.
    yield ["--version"], []
    yield ["--help"], []
    yield ["color", "value=#458321", "crop", "width=4", "height=6",
           "gaussian-blur", "clip-extent=1"], ["value", "clip-extent"]
    base = ["color", "value=rgb(0.2,0.3,0.4)", "crop", "width=7", "height=8"]
    yield base + ["noise-reduction", "iterations=2.8"], ["value", "iterations"]
    yield base + ["gegl:gegl", "string=gaussian-blur clip-extent=on"], ["error"]
    yield ["--info", "gegl:noise-rgb"], ["correlated", "independent", "seed"]
    yield ["--info", "gegl:checkerboard"], ["x-offset", "color1"]
    yield ["checkerboard", "x-offset=-3.9", "color1=rgba(0.2,0.4,0.75,0.25)",
           "color2=#3476", "noise-rgb", "correlated=yes", "independent=YES",
           "linear=on", "seed=-1"], ["x-offset", "color1", "color2", "correlated",
                                       "independent", "linear", "seed"]

    def boolean(value):
        return (["checkerboard", "noise-rgb", "correlated=" + value,
                 "independent=" + value], ["correlated", "independent"])

    for value in ("true", "TrUe", "T", "yes", "Yes", "y", "on", "1", "2", "-1",
                  "false", "FALSE", "no", "off", "0", "nonsense", "1.0", "enabled"):
        yield boolean(value)
    for value in ("3", "-3", "+7", "3.99", "-3.99", "3e1", "7foo", "junk",
                  "0x20", "6rel", "16777217", "2147483647", "2147483648",
                  "4294967294", "4294967295", "4294967296"):
        yield ["checkerboard", "x-offset=" + value, "noise-rgb", "seed=" + value], ["x-offset", "seed"]
    for value in ("#345", "#3456", "#345678", "#3456789a", "red", "ReD", "white",
                  "black", "transparent", "none", "gray", "grey", "orange", "green",
                  "blue", "pink", "lemonchiffon", "rgb(0.2,0.3,0.4)",
                  "rgba(0.2,0.3,0.4,0.5)", "rgb(0.2 0.3 0.4)", "rgb(20%,30%,40%)",
                  "rgb(2,-1,0.5)", "srgb(0.2,0.3,0.4)", "srgba(0.2,0.3,0.4,0.5)",
                  "cmyk(0,0.2,0.3,0.4)", "cmyka(0,0.2,0.3,0.4,0.5)",
                  "RGB(0.2,0.3,0.4)", "nonsense"):
        yield ["color", "value=" + value], ["value"]
    for value in ("TRUE", "True", "yes", "YES", "Y", "t", "ON", "On", "yEs",
                  "oN", "True ", "1a"):
        yield boolean(value)
    for value in ("aqua", "fuchsia", "lime", "navy", "olive", "purple", "silver",
                  "teal", "yellow", "cyan", "magenta", "maroon", "rgba(2,0,0,0.5)",
                  "rgb(-1,0,0)", "rgb(255,0,0)", "rgb(0.3, 0.4, 0.5)",
                  "rgba(0,0,0,2)", "cmyka(0.1,0.2,0.3,0.4,0.7)",
                  "rgb'(0.2,0.4,0.6)", "rgba'(0.2,0.4,0.6,0.8)"):
        yield ["color", "value=" + value], ["value"]
    for args in (["gegl:checkerboard", "x_offset=9"], ["checkerboard", "X-OFFSET=9"],
                 ["Checkerboard", "x-offset=9"], ["checkerboard", "x-offset=1", "x-offset=3"]):
        yield args, ["x-offset"]
    for chain in ("gaussian-blur clip_extent=on", 'gaussian-blur clip-extent="false"',
                  'gaussian-blur clip-extent="false', "gaussian-blur clip-extent='false'",
                  "gaussian-blur clip-extent=no # hello", "crop 'one two'=1",
                  'crop "one two"=1', r"crop one\ two=1", r'crop "one\qtwo"=1',
                  r"crop 'one\qtwo'=1", "crop one' two'=1", r'crop "one\"two"=1',
                  "crop one#two=1", "crop #one=1\nnext=1", "crop one\\\ntwo=1",
                  r'crop "one\$two"=1', 'crop "one\\\ntwo"=1', r'crop "one\\two"=1',
                  'crop "one\\\x60two"=1', r'crop "one\ntwo"=1', 'crop "one[ ]"=1',
                  'crop "one\'two"=1', r'crop "one\ttwo"=1', 'crop "one;two"=1'):
        yield ["checkerboard", "gegl:gegl", "string=" + chain], ["error"]


def observe(exe, args, fields):
    cmd = args if args[0].startswith("--") else ["-X", "--", *args]
    try:
        proc = subprocess.run([exe, *cmd], capture_output=True, timeout=15, check=False)
    except subprocess.TimeoutExpired as timeout:
        return dict(argv=cmd, outcome="timeout", timeout_seconds=timeout.timeout)
    stdout = proc.stdout.decode("utf-8", errors="replace")
    rec = dict(argv=cmd, status=proc.returncode, stderr=bool(proc.stderr.strip()))
    if cmd[0] == "--info":
        types = dict(re.findall(r"^(\S+)\s+\[(\w+)\]", stdout, re.MULTILINE))
        rec["types"] = {key: types.get(key) for key in fields}
    elif cmd[0] == "-X":
        try:
            tree = ET.fromstring(stdout)
        except ET.ParseError:
            rec["xml"] = False
            return rec
        rec["operations"] = [node.get("operation") for node in tree.iter("node")]
        for key in fields:
            item = tree.find(f".//param[@name='{key}']")
            if item is None:
                continue
            value = item.text or ""
            if key == "error":
                # Keep only our decoded probe key, never the program's wording.
                match = re.search(r"^\S+ \S+ \S+ (.*?) \S+,", value, re.DOTALL)
                rec["graph_error"] = bool(value)
                if match:
                    rec["rejected_key"] = match.group(1)
            else:
                rec[key] = value
    else:
        rec["usage"] = "usage:" in (stdout + proc.stderr.decode("utf-8", errors="replace")).lower()
    return rec


if __name__ == "__main__":
    executable = Path(sys.argv[1]).resolve(strict=True)
    print(json.dumps({"sha256": hashlib.sha256(executable.read_bytes()).hexdigest(),
                      "utc": datetime.datetime.now(datetime.timezone.utc).isoformat()}))
    for index, (arguments, keys) in enumerate(cases(), 1):
        print(json.dumps({"run": index, **observe(executable, arguments, keys)}), flush=True)
