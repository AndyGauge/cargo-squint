#!/usr/bin/env python3
"""Copy the repository's documentation into site/content/docs/ for Zola.

The docs stay single-sourced where they live (README.md, AGENTS.md, docs/, the agent
skills); this script gives each a page with front matter: title (first heading, or the
skill's name), date (last commit touching the file, so the feed is in order),
description (first paragraph), and links rewritten: to other synced docs as internal
links, to anything else in the repository as GitHub links.

Run from anywhere: python3 site/sync.py
"""

import json
import re
import subprocess
import sys
from datetime import date
from pathlib import Path

SITE = Path(__file__).resolve().parent
REPO = SITE.parent
OUT = SITE / "content" / "docs"

# (source, page slug, weight in the docs section, title override)
SOURCES = [
    ("README.md", "guide", 1, "User guide"),
    ("AGENTS.md", "agents", 2, "For AI agents and contributors"),
    ("docs/RULES.md", "rules", 3, None),
    ("docs/RESEARCH.md", "research", 10, None),
    ("docs/ECOSYSTEM-STUDY.md", "ecosystem-study", 11, None),
    ("docs/2026-11-9-research-older-projects.md", "older-projects", 12, None),
]
for skill in sorted((REPO / "squint-battery-pack" / "skills").glob("*/SKILL.md")):
    SOURCES.append((str(skill.relative_to(REPO)), f"skill-{skill.parent.name}", 20, None))


def config_value(key):
    text = (SITE / "config.toml").read_text()
    return re.search(rf'^{key}\s*=\s*"([^"]+)"', text, re.M).group(1)


REPO_URL = config_value("repo")
BRANCH = config_value("branch")


def last_commit_date(path):
    out = subprocess.run(
        ["git", "log", "-1", "--format=%cs", "--", path], cwd=REPO, capture_output=True, text=True
    ).stdout.strip()
    return out or date.today().isoformat()


def split_front_matter(text):
    """YAML front matter (agent skills) as a dict of simple `key: value` lines."""
    if not text.startswith("---\n"):
        return {}, text
    end = text.index("\n---", 4)
    meta = {}
    for line in text[4:end].splitlines():
        if ":" in line and not line.startswith(" "):
            key, value = line.split(":", 1)
            meta[key.strip()] = value.strip().strip('"')
    return meta, text[end + 4 :].lstrip("\n")


def take_title(body):
    """The first `# Heading`, removed from the body (the page template shows it)."""
    m = re.search(r"^# (.+)\n+", body, re.M)
    if not m:
        return None, body
    return m.group(1).strip(), body[: m.start()] + body[m.end() :]


def first_paragraph(body):
    for para in re.split(r"\n\s*\n", body):
        para = para.strip()
        if para and not para.startswith(("#", "```", "|", "<", "-", "*", ">", "!")):
            text = re.sub(r"\[([^\]]+)\]\([^)]+\)", r"\1", " ".join(para.split()))
            text = text.replace("`", "")
            return text if len(text) <= 220 else text[:217].rsplit(" ", 1)[0] + "…"
    return ""


def rewrite_links(body, source):
    """Relative links: to synced docs → `@/docs/<slug>.md`, else → GitHub."""
    slugs = {src: slug for src, slug, _, _ in SOURCES}
    base = (REPO / source).parent
    in_code = False
    out = []
    for line in body.split("\n"):
        if line.lstrip().startswith("```"):
            in_code = not in_code
        if not in_code:
            line = re.sub(r"(!?)\[([^\]]*)\]\(([^)\s]+)\)", lambda m: link(m, base, slugs), line)
        out.append(line)
    return "\n".join(out)


def link(m, base, slugs):
    bang, text, target = m.groups()
    if re.match(r"^([a-z]+:|#|@/)", target):
        return m.group(0)
    path, _, anchor = target.partition("#")
    resolved = (base / path).resolve()
    try:
        rel = str(resolved.relative_to(REPO))
    except ValueError:
        return m.group(0)
    if rel in slugs and not bang:
        return f"[{text}](@/docs/{slugs[rel]}.md{'#' + anchor if anchor else ''})"
    kind = "tree" if resolved.is_dir() else ("raw" if bang else "blob")
    url = f"{REPO_URL}/{kind}/{BRANCH}/{rel}" + (f"#{anchor}" if anchor else "")
    return f"{bang}[{text}]({url})"


def toml_string(s):
    return json.dumps(s, ensure_ascii=False)


def main():
    OUT.mkdir(parents=True, exist_ok=True)
    for old in OUT.glob("*.md"):
        if old.name != "_index.md":
            old.unlink()
    for source, slug, weight, title_override in SOURCES:
        text = (REPO / source).read_text()
        meta, body = split_front_matter(text)
        heading, body = take_title(body)
        title = title_override or (
            f"Agent skill: {meta['name']}" if "name" in meta else heading or slug
        )
        title = title.replace("`", "")
        description = meta.get("description") or first_paragraph(body)
        body = rewrite_links(body, source)
        front = "\n".join(
            [
                "+++",
                f"title = {toml_string(title)}",
                f"description = {toml_string(description)}",
                f"date = {last_commit_date(source)}",
                f"weight = {weight}",
                "[extra]",
                f"source = {toml_string(source)}",
                "+++",
                "",
            ]
        )
        (OUT / f"{slug}.md").write_text(front + body)
        print(f"  {source} -> content/docs/{slug}.md", file=sys.stderr)


if __name__ == "__main__":
    main()
