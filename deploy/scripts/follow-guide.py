#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Follow a guide word for word: run its bash blocks in order, in one shell.

    follow-guide.py GUIDE.md [--section "Quick start"]... [--skip TEXT]... [--may-fail TEXT]... [--timeout S]

Each command is printed and its exit code noted. A command that contains a --may-fail text has
to fail. The run ends with 1 if any command did something else than the guide promises.
"""
import argparse, re, subprocess, sys, tempfile, textwrap


def blocks(text, sections):
    """(heading, commands) for every shell block. A `#` inside a block is a comment, no heading."""
    heading, found, inside = "", [], None
    for line in text.splitlines():
        fence = re.match(r"\s*```(\w*)", line)
        if inside is None and fence:
            inside = (fence[1] in ("bash", "sh", "shell", "console"), [])
        elif inside is not None and fence:
            if inside[0] and (not sections or any(s.lower() in heading.lower() for s in sections)):
                found.append((heading, "\n".join(inside[1])))
            inside = None
        elif inside is not None:
            inside[1].append(line)
        elif re.match(r"#{1,6} ", line):
            heading = line.lstrip("# ").strip()
    return found


def commands(block):
    """Whole commands: continued lines, here-documents and open control words stay together."""
    lines, now = block.splitlines(), ""
    for line in lines:
        now += line + "\n"
        if line.rstrip().endswith("\\"):
            continue
        check = subprocess.run(["bash", "-n"], input=now, text=True, capture_output=True)
        here = re.search(r"<<-?\s*['\"]?(\w+)", now)
        if check.returncode or (here and not re.search(rf"(?m)^\s*{here[1]}$", now)):
            continue
        if re.sub(r"(?m)^\s*#.*$", "", now).strip():
            yield now
        now = ""
    if now.strip():
        yield now


a = argparse.ArgumentParser()
a.add_argument("guide")
a.add_argument("--section", action="append", default=[])
a.add_argument("--skip", action="append", default=[])
a.add_argument("--may-fail", action="append", default=[])
a.add_argument("--timeout", type=int, default=1800)
o = a.parse_args()
script, n = ["set +e", "wrong=0"], 0
for heading, block in blocks(open(o.guide).read(), o.section):
    for c in commands(textwrap.dedent(block)):
        if any(s in c for s in o.skip):
            script.append(f"echo; echo '--- left out ({heading})'")
            continue
        n += 1
        tag = f"GUIDE_{n}"
        script += [f"echo; cat <<'{tag}'", f"[{heading}] $ {c.rstrip()}", tag, c.rstrip(), "code=$?"]
        good = "-ne" if any(s in c for s in o.may_fail) else "-eq"
        script.append(f'[ $code {good} 0 ] || {{ echo "!!! exit $code"; wrong=$((wrong+1)); }}')
script.append('echo; echo "$wrong command(s) did something else than the guide says"; [ $wrong -eq 0 ]')
if not n:
    sys.exit("no commands found")
with tempfile.NamedTemporaryFile("w", suffix=".sh") as f:
    f.write("\n".join(script))
    f.flush()
    sys.exit(subprocess.run(["bash", f.name], timeout=o.timeout).returncode)
