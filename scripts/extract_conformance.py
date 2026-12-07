#!/usr/bin/env python3
"""Regenerate tests/conformance/ from the ofan code blocks of docs/reference/.

Usage: python3 scripts/extract_conformance.py docs/reference tests/conformance
"""
import re, sys, os
src, out = sys.argv[1], sys.argv[2]
parts = {1:'part1_lexical',2:'part2_structure',3:'part3_declarations',4:'part4_types',5:'part5_expressions',6:'part6_ownership',7:'part7_runtime'}
stats = {}
for n, name in parts.items():
    text = open(os.path.join(src, name + '.md'), encoding='utf-8').read().split('\n')
    sec = '0'; i = 0; k = 0
    d = os.path.join(out, f'part{n}'); os.makedirs(d, exist_ok=True)
    while i < len(text):
        line = text[i]
        m = re.match(r'^##+ (\d+\.\d+(?:\.\d+)?)\b', line)
        if m: sec = m.group(1)
        if line.strip() == '```ofan':
            j = i + 1; body = []
            while j < len(text) and text[j].strip() != '```':
                body.append(text[j]); j += 1
            first = body[0] if body else ''
            kind = 'compiles' if first.startswith('# compiles') else 'error' if first.startswith('# error') else 'panics' if first.startswith('# panics') else 'other'
            frag = any(re.search(r'\{\s*\.\.\.\s*\}|^\s*\.\.\.\s*$|\.\.\.;', b) for b in body)
            k += 1
            fn = f'{sec.replace(".", "_")}_{k:03d}_{kind}{"_fragment" if frag else ""}.ofan'
            open(os.path.join(d, fn), 'w', encoding='utf-8').write('\n'.join(body) + '\n')
            stats.setdefault(n, {}).setdefault(kind + ('/frag' if frag else ''), 0)
            stats[n][kind + ('/frag' if frag else '')] += 1
            i = j
        i += 1
for n, s in stats.items(): print(n, s)
