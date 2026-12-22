#!/usr/bin/env python3
"""Links a pull request to the situations of docs/SYNC-STATUS.md it moves, and labels it `sync:<area>`.

A pull request names its situations on a line of its description, `Sync: F9, V5` (or `Sync: none`), or with the IDs
in its title, "(F11)". The line is optional: a pull request that does not touch the sync says nothing and passes.
The check fails only when a declared ID is not a row of the list, so a typo does not go unnoticed. A pull request
that edits a row of the list is linked to that row even when it did not say so. A pull request from a fork is checked
but gets no label: GitHub gives its run a read-only token.

vimp.app/status (VI-MP/web, tools/build-status.py) reads the same three sources, so keep the rules in sync with it.

Run by .github/workflows/sync-tag.yml with PR_NUMBER, REPO and GH_TOKEN set. `python3 tools/sync_tag.py --list FILE
PR_JSON` checks a pull request offline (PR_JSON: the GitHub API's pull request, plus a "files" list).
`python3 tools/sync_tag.py --check` checks that every row of the list reads as vimp.app/status reads it (five cells, a
known state, a whole %): one row that does not stops the deploy of the whole of vimp.app. The tests run it.
"""
import json
import os
import re
import subprocess
import sys

LIST = os.path.join(os.path.dirname(__file__), "..", "docs", "SYNC-STATUS.md")
ID = r"[A-Z]+\d+"


def gh(*args, data=None):
    out = subprocess.run(["gh", "api", *args], input=data, capture_output=True, text=True)
    if out.returncode:
        raise RuntimeError(out.stderr.strip())
    return json.loads(out.stdout) if out.stdout.strip() else None


def areas(md):
    """{id: area name} from the rows of the list, in file order."""
    found, cur = {}, None
    for line in md.replace("\r\n", "\n").split("\n"):
        if line.startswith("## "):
            cur = line[3:].strip()
        m = re.match(rf"\| ({ID}) \|", line)
        if m and cur:
            found[m.group(1)] = cur
    return found


STATES = ("Done", "Untested", "Partial", "Off", "Missing")  # VI-MP/web tools/build-status.py, STATES


def bad_rows(md):
    """The rows build-status.py refuses: not five cells, a state it does not know, or a % that is not a whole number
    from 0 to 100."""
    bad = []
    for line in md.replace("\r\n", "\n").split("\n"):
        if not re.match(rf"\| ({ID}) \|", line):
            continue
        c = [x.strip() for x in line.strip().strip("|").split("|")]
        if len(c) != 5 or c[2] not in STATES or not c[4].isdigit() or int(c[4]) > 100:
            bad.append(line)
    return bad


def label_of(area):
    return ("sync:" + re.sub(r"[^a-z0-9]+", "-", area.lower()).strip("-"))[:50].rstrip("-")


def declared(pr):
    """(ids from the `Sync:` line, ids from the title, said `none`)."""
    body = pr.get("body") or ""
    line = next((m.group(1) for m in re.finditer(r"(?im)^\s*Sync:[ \t]*(.*)$", body)), "")
    line = re.sub(r"<!--.*?-->", "", line)
    ids = re.findall(rf"\b{ID}\b", line)
    title = re.findall(rf"\(({ID}(?:\s*,\s*{ID})*)\)", pr.get("title", ""))
    return ids, [i for t in title for i in re.findall(ID, t)], bool(re.search(r"\bnone\b", line, re.I))


def edited_rows(files):
    ids = []
    for f in files:
        if f.get("filename") == "docs/SYNC-STATUS.md":
            ids += re.findall(rf"(?m)^[+-]\| ({ID}) \|", f.get("patch") or "")
    return ids


def analyse(md, pr):
    known = areas(md)
    said, titled, none = declared(pr)
    edited = edited_rows(pr.get("files", []))
    bad = [i for i in said if i not in known]
    ids = sorted({i for i in said + titled + edited if i in known}, key=list(known).index)
    labels = sorted({label_of(known[i]) for i in ids})
    return ids, labels, bad, none


def from_fork(pr, repo):
    """True when the pull request comes from another repository (or from a fork deleted since: no head repo)."""
    head = (pr.get("head") or {}).get("repo") or {}
    return head.get("full_name", "").lower() != repo.lower()


def main():
    if sys.argv[1:2] == ["--check"]:
        with open(LIST, encoding="utf-8") as f:
            bad = bad_rows(f.read())
        for line in bad:
            print(f"::error file=docs/SYNC-STATUS.md::A row vimp.app/status cannot read (state one of {', '.join(STATES)}; "
                  f"% a whole number): {line}")
        return 1 if bad else 0
    if sys.argv[1:2] == ["--list"]:
        with open(sys.argv[2], encoding="utf-8") as f:
            md = f.read()
        with open(sys.argv[3], encoding="utf-8") as f:
            pr = json.load(f)
        ids, labels, bad, _ = analyse(md, pr)
        print(ids, labels, "UNKNOWN:" if bad else "", bad)
        return 1 if bad else 0
    repo, number = os.environ["REPO"], os.environ["PR_NUMBER"]
    with open(LIST, encoding="utf-8") as f:  # the base branch's list: the workflow checks out no pull request code
        md = f.read()
    pr = gh(f"repos/{repo}/pulls/{number}")
    pr["files"] = gh(f"repos/{repo}/pulls/{number}/files?per_page=100")
    ids, labels, bad, none = analyse(md, pr)
    if labels and from_fork(pr, repo):
        print(f"::notice::A pull request from a fork gets no label (read-only token). It would be: {', '.join(labels)}")
        labels = []
    for lab in labels:
        try:  # a label that exists answers 422: fine
            gh("-X", "POST", f"repos/{repo}/labels", "-f", f"name={lab}", "-f", "color=1d76db",
               "-f", "description=Sync area (docs/SYNC-STATUS.md)")
        except RuntimeError:
            pass
    if labels:
        gh("-X", "POST", f"repos/{repo}/issues/{number}/labels", "--input", "-", data=json.dumps({"labels": labels}))
    print(f"situations: {', '.join(ids) or ('none declared' if none else 'not a sync change')}; labels: {', '.join(labels) or '-'}")
    if bad:
        print(f"::error::Not in docs/SYNC-STATUS.md: {', '.join(bad)}. Fix the `Sync:` line of the description "
              "(or write `Sync: none`).")
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
