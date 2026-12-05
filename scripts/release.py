#!/usr/bin/env python3
"""Prepare a semantic release and Keep a Changelog entry from Git history."""

from __future__ import annotations

import argparse
import json
import re
import subprocess
import sys
from dataclasses import dataclass
from datetime import date
from pathlib import Path


ROOT = Path(__file__).resolve().parents[1]
CHANGELOG = ROOT / "CHANGELOG.md"
HEADER = """# Changelog

All notable changes to this project are documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/),
and this project adheres to [Semantic Versioning](https://semver.org/spec/v2.0.0.html).
"""
SEMVER = re.compile(r"^v?(0|[1-9]\d*)\.(0|[1-9]\d*)\.(0|[1-9]\d*)$")
CHANGELOG_HEADING = re.compile(r"^## \[([^\]]+)\](?:\s+[-–—]\s+.*)?\s*$", re.MULTILINE)
EMAIL = re.compile(r"\b[\w.+-]+@[\w.-]+\.[A-Za-z]{2,}\b")
LONG_ID = re.compile(r"(?<!\d)\d{12,}(?!\d)")
URL_QUERY = re.compile(r"(https?://[^\s?#]+)\?[^\s#]+")
SENSITIVE_SUBJECT = re.compile(
    r"\b(password|passwd|secret|api[_ -]?key|access[_ -]?key|private[_ -]?key|bearer)\b\s*[:=]\s*\S+",
    re.IGNORECASE,
)


@dataclass(frozen=True)
class VersionSource:
    path: Path
    kind: str


def git(*args: str, check: bool = True) -> str:
    result = subprocess.run(
        ["git", *args],
        cwd=ROOT,
        check=False,
        capture_output=True,
        text=True,
    )
    if check and result.returncode:
        raise RuntimeError(result.stderr.strip() or f"git {' '.join(args)} failed")
    return result.stdout.strip()


def semver(value: str) -> tuple[int, int, int] | None:
    match = SEMVER.fullmatch(value.strip())
    return tuple(map(int, match.groups())) if match else None


def find_version_source() -> VersionSource:
    candidates = [
        (ROOT / "VERSION", "plain"),
        (ROOT / "package.json", "json"),
        (ROOT / "Cargo.toml", "cargo"),
        (ROOT / "hugo.toml", "toml"),
        (ROOT / "theme.toml", "toml"),
        (ROOT / "README.md", "readme"),
    ]
    for path, kind in candidates:
        if path.is_file():
            try:
                read_version(VersionSource(path, kind))
                return VersionSource(path, kind)
            except (ValueError, KeyError, json.JSONDecodeError):
                continue
    raise RuntimeError("No supported project version source was found.")


def read_version(source: VersionSource) -> str:
    if source.kind == "plain":
        value = source.path.read_text(encoding="utf-8").strip()
    elif source.kind == "json":
        value = str(json.loads(source.path.read_text(encoding="utf-8"))["version"])
    elif source.kind == "cargo":
        section = ""
        value = ""
        for line in source.path.read_text(encoding="utf-8").splitlines():
            section_match = re.match(r"\s*\[([^]]+)\]\s*$", line)
            if section_match:
                section = section_match.group(1)
            if section in {"package", "workspace.package"}:
                version_match = re.match(r'\s*version\s*=\s*"([^"]+)"', line)
                if version_match:
                    value = version_match.group(1)
                    break
    elif source.kind == "toml":
        match = re.search(r'^version\s*=\s*["\']([^"\']+)["\']\s*$', source.path.read_text(encoding="utf-8"), re.MULTILINE)
        value = match.group(1) if match else ""
    else:
        match = re.search(r"^\*\*Current version:\*\* `([^`]+)`", source.path.read_text(encoding="utf-8"), re.MULTILINE)
        value = match.group(1) if match else ""
    if not semver(value):
        raise ValueError(f"{source.path.name} does not contain a semantic version")
    return value


def write_version(source: VersionSource, version: str) -> None:
    text = source.path.read_text(encoding="utf-8")
    if source.kind == "plain":
        text = f"{version}\n"
    elif source.kind == "json":
        data = json.loads(text)
        data["version"] = version
        text = json.dumps(data, indent=2, ensure_ascii=False) + "\n"
    elif source.kind == "cargo":
        section = ""
        lines = text.splitlines(keepends=True)
        for index, line in enumerate(lines):
            section_match = re.match(r"\s*\[([^]]+)\]\s*$", line)
            if section_match:
                section = section_match.group(1)
            if section in {"package", "workspace.package"} and re.match(r'\s*version\s*=\s*"', line):
                lines[index] = re.sub(r'(version\s*=\s*")[^"]+(".*)', rf"\g<1>{version}\2", line, count=1)
                break
        else:
            raise RuntimeError(f"Could not update the version in {source.path.name}")
        text = "".join(lines)
    elif source.kind == "toml":
        text, count = re.subn(
            r'(^version\s*=\s*["\'])[^"\']+(["\']\s*$)',
            rf"\g<1>{version}\2",
            text,
            count=1,
            flags=re.MULTILINE,
        )
        if not count:
            text = f'version = "{version}"\n' + text
    else:
        text, count = re.subn(
            r"(^\*\*Current version:\*\* `)[^`]+(`\s*$)",
            rf"\g<1>{version}\2",
            text,
            count=1,
            flags=re.MULTILINE,
        )
        if not count:
            raise RuntimeError("Could not update the Current version entry in README.md")
    source.path.write_text(text, encoding="utf-8")


def tagged_releases() -> list[tuple[str, str, int, tuple[int, int, int]]]:
    releases: list[tuple[str, str, int, tuple[int, int, int]]] = []
    for tag in git("tag", "--list").splitlines():
        version = semver(tag)
        if version is None:
            continue
        commit = git("rev-parse", f"{tag}^{{commit}}", check=False)
        if not commit or subprocess.run(
            ["git", "merge-base", "--is-ancestor", commit, "HEAD"],
            cwd=ROOT,
            check=False,
            capture_output=True,
        ).returncode:
            continue
        timestamp = int(git("log", "-1", "--format=%ct", commit))
        releases.append((tag, commit, timestamp, version))
    releases.sort(key=lambda item: (item[2], item[3]))
    # Several repositories keep both v-prefixed and unprefixed aliases.
    # Retain one heading per release commit, preferring the highest semver tag.
    by_commit: dict[str, tuple[str, str, int, tuple[int, int, int]]] = {}
    for release in releases:
        current = by_commit.get(release[1])
        if current is None or (release[3], not release[0].startswith("v")) > (
            current[3],
            not current[0].startswith("v"),
        ):
            by_commit[release[1]] = release
    return sorted(by_commit.values(), key=lambda item: (item[2], item[3]))


def commit_subjects(revision_range: str | None) -> list[str]:
    args = ["log", "--no-merges", "--reverse", "--format=%s"]
    if revision_range:
        args.append(revision_range)
    raw = git(*args)
    subjects: list[str] = []
    for subject in raw.splitlines():
        clean = subject.strip()
        if not clean or SENSITIVE_SUBJECT.search(clean):
            continue
        clean = EMAIL.sub("[email redacted]", clean)
        clean = LONG_ID.sub("[identifier redacted]", clean)
        clean = URL_QUERY.sub(r"\1?[query redacted]", clean)
        subjects.append(clean)
    return subjects


def category(subject: str) -> str:
    match = re.match(r"^(?:\w+\([^)]*\))?!?:\s*(.*)$", subject)
    prefix = subject.split(":", 1)[0].lower() if ":" in subject else ""
    if prefix.startswith("feat"):
        return "Added"
    if prefix.startswith("fix"):
        return "Fixed"
    if prefix.startswith("security"):
        return "Security"
    if prefix.startswith("revert"):
        return "Removed"
    if match and match.group(1).lower().startswith(("remove", "drop", "delete")):
        return "Removed"
    if match and match.group(1).lower().startswith(("add", "introduce", "support")):
        return "Added"
    return "Changed"


def grouped_bullets(subjects: list[str]) -> str:
    groups: dict[str, list[str]] = {}
    seen: set[tuple[str, str]] = set()
    for subject in subjects:
        section = category(subject)
        key = (section, subject)
        if key in seen:
            continue
        seen.add(key)
        groups.setdefault(section, []).append(subject)
    order = ["Added", "Changed", "Deprecated", "Removed", "Fixed", "Security"]
    chunks = [f"### {section}\n\n" + "\n".join(f"- {item}" for item in groups[section]) for section in order if groups.get(section)]
    return "\n\n".join(chunks)


def release_date(commit: str) -> str:
    return git("log", "-1", "--format=%cs", commit)


def render_bootstrap() -> str:
    releases = tagged_releases()
    output = [HEADER.rstrip(), "", "## [Unreleased]", ""]
    latest_commit = releases[-1][1] if releases else None
    current_range = f"{latest_commit}..HEAD" if latest_commit else None
    unreleased = grouped_bullets(commit_subjects(current_range))
    if unreleased:
        output.extend([unreleased, ""])
    previous_commit: str | None = None
    for tag, commit, _, version in releases:
        revision_range = f"{previous_commit}..{commit}" if previous_commit else commit
        bullets = grouped_bullets(commit_subjects(revision_range))
        if bullets:
            output.extend([f"## [{'.'.join(map(str, version))}] - {release_date(commit)}", "", bullets, ""])
        previous_commit = commit
    return "\n".join(output).rstrip() + "\n"


def changelog_versions(text: str) -> list[tuple[int, int, int]]:
    result = []
    for heading in CHANGELOG_HEADING.findall(text):
        version = semver(heading)
        if version:
            result.append(version)
    return result


def bootstrap_changelog() -> None:
    if CHANGELOG.exists():
        print("CHANGELOG.md already exists; leaving it unchanged.")
        return
    CHANGELOG.write_text(render_bootstrap(), encoding="utf-8")
    print("Created CHANGELOG.md from reachable Git tags and commit subjects.")


def bump_version(current: tuple[int, int, int], bump: str) -> str:
    major, minor, patch = current
    if bump == "major":
        return f"{major + 1}.0.0"
    if bump == "minor":
        return f"{major}.{minor + 1}.0"
    return f"{major}.{minor}.{patch + 1}"


def unreleased_content(text: str) -> str:
    headings = list(CHANGELOG_HEADING.finditer(text))
    for index, heading in enumerate(headings):
        if heading.group(1) == "Unreleased":
            end = headings[index + 1].start() if index + 1 < len(headings) else len(text)
            return text[heading.end() : end].strip()
    return ""


def prepend_release(text: str, version: str, bullets: str) -> str:
    body = unreleased_content(text)
    parts = [part for part in (body, bullets) if part]
    release_body = "\n\n".join(parts) or "- No changes recorded since the previous release."
    headings = list(CHANGELOG_HEADING.finditer(text))
    unreleased_heading = next((heading for heading in headings if heading.group(1) == "Unreleased"), None)
    if unreleased_heading:
        rest_start = next(
            (heading.start() for heading in headings if heading.start() > unreleased_heading.start()),
            len(text),
        )
        prefix = text[: unreleased_heading.start()]
        rest = text[rest_start:].lstrip()
    else:
        prefix = text.rstrip() + "\n\n"
        rest = ""
    updated = (
        prefix.rstrip()
        + "\n\n## [Unreleased]\n\n"
        + f"## [{version}] - {date.today().isoformat()}\n\n"
        + release_body.rstrip()
    )
    if rest:
        updated += "\n\n" + rest.rstrip()
    return updated.rstrip() + "\n"


def prepare_release(bump: str) -> None:
    source = find_version_source()
    current_text = read_version(source)
    current = semver(current_text)
    assert current is not None
    tags = tagged_releases()
    changelog = CHANGELOG.read_text(encoding="utf-8") if CHANGELOG.exists() else render_bootstrap()
    if not CHANGELOG.exists():
        CHANGELOG.write_text(changelog, encoding="utf-8")

    if not tags:
        if changelog_versions(changelog):
            raise RuntimeError(
                "No reachable semantic version tag was found, but CHANGELOG.md already records a release. "
                "Tag the current release before preparing another one."
            )
        version = "0.1.0"
        all_subjects = [] if unreleased_content(changelog) else commit_subjects(None)
    else:
        latest_tag, latest_commit, _, tagged_version = tags[-1]
        if current < tagged_version:
            raise RuntimeError(
                f"Project version {current_text} is behind latest reachable tag {latest_tag}; synchronize it first."
            )
        version = bump_version(current, bump)
        all_subjects = commit_subjects(f"{latest_commit}..HEAD")

    new_changelog = prepend_release(changelog, version, grouped_bullets(all_subjects))
    if current_text != version:
        write_version(source, version)
    CHANGELOG.write_text(new_changelog, encoding="utf-8")
    print(f"Prepared {version}; review the version file and CHANGELOG.md, then commit and tag the release.")


def main() -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bump", nargs="?", choices=("patch", "minor", "major"))
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--bootstrap", action="store_true", help="Create a missing changelog from tags and commits")
    mode.add_argument("--version", action="store_true", help="Print the current project version")
    args = parser.parse_args()
    try:
        if args.version:
            print(read_version(find_version_source()))
        elif args.bootstrap:
            bootstrap_changelog()
        elif args.bump:
            prepare_release(args.bump)
        else:
            parser.error("pass patch, minor, or major; or use --bootstrap / --version")
    except (OSError, RuntimeError, ValueError, json.JSONDecodeError) as error:
        print(f"release: {error}", file=sys.stderr)
        return 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
