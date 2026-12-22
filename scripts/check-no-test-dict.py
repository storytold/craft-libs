#!/usr/bin/env python3
"""Check the Norwegian test dictionary against Bokmålsordboka (ordbokapi.org).

Reads crates/proof/src/no/grammar/test_dict.rs, looks each gendered noun up in the public
GraphQL API and reports a noun whose gender the dictionary does not give. Also checks that the
adjectives in ADJECTIVE_PAIRS are listed as adjectives.

Needs the network, so it is not part of CI: run it by hand after editing the fixture.
Only single Norwegian words are sent; nothing from the API is stored in the repository.
Exit status: 0 when everything matches, 1 on a mismatch, 2 when the API cannot be used (unreachable,
cut off or answering with an error) or the fixture cannot be read or parsed.

Flags in the fixture: A and C are common gender, B, D and E neuter.
"""

import http.client
import json
import pathlib
import re
import sys
import time
import urllib.request

ROOT = pathlib.Path(__file__).resolve().parent.parent / "crates/proof/src/no/grammar"
API = "https://api.ordbokapi.org/graphql"
QUERY = "query($w:String!){suggestions(word:$w){exact{word articles{dictionary wordClass gender}}}}"
COMMON = {"Hankjoenn", "Hokjoenn", "HankjoennHokjoenn"}


class ApiError(Exception):
    """The API answered, but with an error instead of data."""


def lookup(word):
    """(wordClass, gender) pairs Bokmålsordboka lists for `word` as a lemma."""
    body = json.dumps({"query": QUERY, "variables": {"w": word}}).encode()
    request = urllib.request.Request(API, body, {"Content-Type": "application/json"})
    with urllib.request.urlopen(request, timeout=30) as response:
        try:
            body = json.load(response)
        except ValueError as error:
            # HTML or truncated JSON behind a successful status is an API failure, not a mismatch.
            raise ApiError(f"the API's answer for {word!r} is not JSON: {error}") from error
    if not isinstance(body, dict) or body.get("errors") or not body.get("data"):
        raise ApiError(f"the API answered with an error for {word!r}: {body.get('errors') if isinstance(body, dict) else body!r}")
    try:
        data = body["data"]["suggestions"]["exact"]
        return {(a["wordClass"], a["gender"] or "") for e in data for a in e["articles"] if a["dictionary"].startswith("Bokm")}
    except (KeyError, TypeError, AttributeError) as error:
        raise ApiError(f"the API's answer for {word!r} has an unexpected shape: {error!r}") from error


# One `("ny", "nytt")` entry of ADJECTIVE_PAIRS, with the trailing comma Rust allows inside it.
ADJECTIVE_ENTRY = re.compile(r'\(\s*"(\w+)"\s*,\s*"\w+"\s*,?\s*\)')


def read(path):
    """The text of `path`, or None after reporting why it cannot be read."""
    try:
        return path.read_text(encoding="utf-8")
    except (OSError, UnicodeDecodeError) as error:
        print(f"cannot read {path}: {error}", file=sys.stderr)
        return None


def main():
    fixture, agreement = read(ROOT / "test_dict.rs"), read(ROOT / "agreement.rs")
    if fixture is None or agreement is None:
        return 2
    dic = re.search(r'const DIC: &str = "\d+\n(.*?)";', fixture, re.S)
    if not dic:
        print("cannot find `const DIC` in test_dict.rs: has the fixture's layout changed?", file=sys.stderr)
        return 2
    pairs = re.search(r"const\s+ADJECTIVE_PAIRS\s*:\s*&\[\s*\(\s*&str\s*,\s*&str\s*\)\s*\]\s*=\s*&\[(.*?)\];", agreement, re.S)
    nouns = []
    for entry in dic.group(1).splitlines():
        word, _, flags = entry.partition("/")
        gender = {"common" if f in "AC" else "neuter" for f in flags if f in "ABCDE"}
        if len(gender) == 1:
            nouns.append((word, gender.pop()))
    adjectives = ADJECTIVE_ENTRY.findall(pairs.group(1)) if pairs else []
    # Anything left between the entries but commas, white space and comments is an entry this
    # script cannot read: checking the rest would report success without it.
    leftover = re.sub(r"//[^\n]*|[\s,]", "", ADJECTIVE_ENTRY.sub("", pairs.group(1))) if pairs else ""
    if not nouns or not adjectives or leftover:
        print("cannot read the nouns or the ADJECTIVE_PAIRS table: has the fixture's layout changed?", file=sys.stderr)
        return 2
    bad = 0
    # The flags' suffixes are `A`/`B` `-en`/`-et` and `C`/`D` `-n`/`-t`: a noun in `-e` takes
    # the second pair, any other the first, or its definite form is not a word (`løpt`, `lakeen`).
    for entry in dic.group(1).splitlines():
        word, _, flags = entry.partition("/")
        for f in flags:
            if (f in "ABE" and word.endswith("e")) or (f in "CD" and not word.endswith("e")):
                print(f"noun {word}: flag {f} does not fit a word ending in {word[-1]!r}")
                bad += 1
    try:
        for word, gender in nouns:
            found = {g for c, g in lookup(word) if c == "Substantiv"}
            wanted = COMMON if gender == "common" else {"Inkjekjoenn"}
            if not found & wanted:
                print(f"noun {word}: the fixture says {gender}, Bokmålsordboka says {sorted(found) or 'not a noun'}")
                bad += 1
            time.sleep(0.15)
        for word in adjectives:
            if "Adjektiv" not in {c for c, _ in lookup(word)}:
                print(f"adjective {word}: not listed as an adjective")
                bad += 1
            time.sleep(0.15)
    except (OSError, http.client.HTTPException, ApiError) as error:
        print(f"cannot use {API}: {error}", file=sys.stderr)
        return 2
    print(f"checked {len(nouns)} nouns and {len(adjectives)} adjectives: {bad} mismatch(es)")
    return 1 if bad else 0


if __name__ == "__main__":
    sys.exit(main())
