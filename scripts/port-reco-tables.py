#!/usr/bin/env python3
"""Regenerates crates/reco/src/tables.rs from the Android app's sources.

The word lists behind "Pedir musica" and the smart queue (styles, regions, moods, request words...) are the
same on both apps. They are data, so they are copied by this script and never edited by hand: when Android
changes one, run

    python3 scripts/port-reco-tables.py ../aura-hi-res-v2 && cargo fmt -p aura-reco

and the diff shows what changed. The logic that reads them is hand-written Rust, checked against Android's
own Kotlin in crates/reco/tests/parity.rs.
"""
import json
import re
import sys
from pathlib import Path

SRC = "app/src/main/kotlin/com/music/echo"
FILES = [
    ("music_style", "reco/MusicStyle.kt"),
    ("genre_lane", "reco/GenreLane.kt"),
    ("title_language", "reco/CollectionContinuation.kt"),
    ("no_repeat_key", "playback/NoRepeatKey.kt"),
    ("constraints", "api/AiPlaylistConstraints.kt"),
    ("generator", "playlistimport/AiPlaylistGenerator.kt"),
    ("era", "playlistimport/MusicRequestEra.kt"),
    ("instrumental", "playlistimport/MusicRequestInstrumental.kt"),
    ("intent", "playlistimport/MusicRequestIntent.kt"),
    ("karaoke", "playlistimport/MusicRequestKaraoke.kt"),
    ("live", "playlistimport/MusicRequestLive.kt"),
    ("matching", "playlistimport/MusicRequestMatch.kt"),
    ("moods", "playlistimport/MusicRequestMoods.kt"),
    ("personal", "playlistimport/MusicRequestPersonal.kt"),
    ("query", "playlistimport/MusicRequestQuery.kt"),
    ("refine", "playlistimport/MusicRequestRefine.kt"),
    ("region", "playlistimport/MusicRequestRegion.kt"),
    ("spelling", "playlistimport/MusicRequestSpelling.kt"),
    ("type_ahead", "playlistimport/MusicRequestTypeAhead.kt"),
    ("words", "playlistimport/MusicRequestWords.kt"),
]


def strip_comments(s):
    out, i = [], 0
    while i < len(s):
        if s.startswith('"""', i):
            j = s.index('"""', i + 3) + 3
        elif s[i] in "\"'":
            q, j = s[i], i + 1
            while s[j] != q:
                j += 2 if s[j] == "\\" else 1
            j += 1
        elif s.startswith("//", i):
            j = s.find("\n", i)
            i = len(s) if j < 0 else j
            continue
        elif s.startswith("/*", i):
            i = s.index("*/", i) + 2
            continue
        else:
            j = i + 1
        out.append(s[i:j])
        i = j
    return "".join(out)


TOKEN = re.compile(r'\s*("""(?:.|\n)*?"""|"(?:\\.|[^"\\])*"|[A-Za-z_][\w.]*(?:<[^()]*?>)?|\d+|[(),+=])')
LISTS = ("listOf", "setOf", "mapOf", "emptyList")


class Skip(Exception):
    pass


class Parser:
    def __init__(self, text, pos, consts):
        self.t, self.p, self.c = text, pos, consts

    def peek(self):
        m = TOKEN.match(self.t, self.p)
        return m.group(1) if m else None

    def next(self):
        m = TOKEN.match(self.t, self.p)
        if not m:
            raise Skip()
        self.p = m.end()
        return m.group(1)

    def expr(self):
        v = self.atom()
        while self.peek() in ("to", "+"):
            if self.next() == "to":
                v = (v, self.atom())
            else:
                v = v + self.atom()
        return v

    def args(self):
        pos, named = [], {}
        self.next()
        while self.peek() != ")":
            save = self.p
            name = self.next()
            if re.fullmatch(r"\w+", name) and self.peek() == "=":
                self.next()
                named[name] = self.expr()
            else:
                self.p = save
                pos.append(self.expr())
            if self.peek() == ",":
                self.next()
        self.next()
        return pos, named

    def atom(self):
        t = self.next()
        if t == "(":
            v = self.expr()
            self.next()
            return v
        if t.startswith('"'):
            if "$" in t:
                raise Skip()
            return json.loads(t)
        if t.isdigit():
            return int(t)
        if t in ("true", "false"):
            return t == "true"
        base = t.split("<")[0]
        if self.peek() == "(":
            pos, named = self.args()
            if base in LISTS:
                return pos
            if base == "demonym":
                return [pos[0] + e for e in ("o", "a", "os", "as")]
            if base in ("Style", "Region"):
                return {"kind": base, "pos": pos, **named}
            raise Skip()
        if base in self.c:
            return self.c[base]
        if re.match(r"[A-Z]\w*\.[A-Z_]+$", base):
            return base.split(".")[1]
        raise Skip()


def rust(v):
    if isinstance(v, bool):
        return str(v).lower()
    if isinstance(v, int):
        return str(v)
    if isinstance(v, str):
        return json.dumps(v, ensure_ascii=False)
    if isinstance(v, tuple):
        return "(" + ", ".join(rust(x) for x in v) + ")"
    if isinstance(v, list):
        return "&[" + ", ".join(rust(x) for x in v) + "]"
    raise TypeError(v)


def shape(v):
    if isinstance(v, bool):
        return "bool"
    if isinstance(v, int):
        return "i32"
    if isinstance(v, str):
        return "&str"
    if isinstance(v, tuple):
        return "(" + ", ".join(shape(x) for x in v) + ")"
    kinds = {shape(x) for x in v if x != []}
    if len(kinds) > 1:
        raise Skip()
    return "&[" + (kinds.pop() if kinds else "&str") + "]"


def style(s):
    p = s["pos"]
    return (
        f"Style {{ id: {rust(p[0])}, family: {rust(p[1])}, words: {rust(p[2])}, search: {rust(p[3])}, "
        f"latin_native: {rust(s.get('latinNative', False))}, feminine: {rust(s.get('feminine', False))}, "
        f"parent: {'Some(' + rust(s['parent']) + ')' if s.get('parent') else 'None'}, related: {rust(s.get('related', []))}, "
        f"request_words: {rust(s.get('requestWords', []))}, variants: {rust(s.get('variants', []))} }}"
    )


def main():
    root = Path(sys.argv[1])
    out = [
        "//! Word lists shared with Aura for Android. Generated by `scripts/port-reco-tables.py`; do not edit.",
        "",
    ]
    for mod, path in FILES:
        text = strip_comments((root / SRC / path).read_text())
        consts = {"MusicStyle.WORSHIP": "worship", "TitleLanguage.ES": "es", "TitleLanguage.EN": "en", "TitleLanguage.PT": "pt"}
        consts.update((k, json.loads(v)) for k, v in re.findall(r'const val (\w+) = ("[^"$]*")', text))
        found = {}
        for m in re.finditer(r"\bval ([A-Za-z_]+)\b[^=\n]*=\s*(?=(?:listOf|setOf|mapOf)\b)", text):
            try:
                value = Parser(text, m.end(), consts).expr()
                if value and m.group(1) not in found:
                    found[m.group(1)] = value
            except Skip:
                pass
        body = []
        if mod == "music_style":
            extras = dict(found.pop("REQUEST_EXTRAS"))
            more = dict(found["MORE_VARIANTS"])
            styles = found.pop("BASE")
            for s in styles:
                req, var = extras.get(s["pos"][0], ([], []))
                s["requestWords"] = s.get("requestWords", []) + req
                s["variants"] = s.get("variants", []) + var
            styles += found.pop("NEW_STYLES")
            for s in styles:
                s["variants"] = s.get("variants", []) + more.get(s["pos"][0], [])
            body.append("use crate::music_style::Style;")
            body.append("pub const ALL: &[Style] = &[" + ", ".join(map(style, styles)) + "];")
        for name, value in found.items():
            if isinstance(value[0], dict):
                rows = ", ".join(
                    f"Region {{ id: {rust(r['pos'][0])}, search: {rust(r['pos'][1])}, words: {rust(r['pos'][2])}, "
                    f"implied: {rust(r.get('implied', []))} }}"
                    for r in value
                )
                body.append("use crate::request::region::Region;")
                body.append(f"pub const {name}: &[Region] = &[{rows}];")
                continue
            try:
                kind = shape(value)
            except Skip:
                continue
            const = re.sub(r"(?<=[a-z])(?=[A-Z])", "_", name).upper()
            body.append(f"pub const {const}: {kind} = {rust(value)};")
        out.append(f"pub mod {mod} {{\n" + "\n".join(body) + "\n}\n")
    Path(__file__).resolve().parent.parent.joinpath("crates/reco/src/tables.rs").write_text("\n".join(out))


main()
