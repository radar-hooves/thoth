#!/usr/bin/env python3
"""Refuse an edit to a file the factory owns, measured against this app's own stamp.

`.template-parity.json` holds the sha256 of every factory-owned file as the factory
rendered it for this app, its dependency floors, the permanent variants and omitted
slices the factory records for it, and the files the app owns. A file that no longer
matches its stamp was edited here; a stamped file that is gone was deleted here.
Both fail. A factory release that moved a file changes nothing here until the app
takes the release, which rewrites the manifest.

A temporary difference is a line in `.canonical-exceptions`:
  parity:<path>  YYYY-MM-DD  until:YYYY-MM-DD  <owner/repo#N>  # reason
(`deps:<name>` for a dependency floor), at most 30 days long, naming the tracker
that retires it. A line whose file now matches its stamp is deleted by this script.

Usage: python3 .github/template-parity.py [repo-root]
"""

from __future__ import annotations

import base64
import datetime as dt
import fnmatch
import hashlib
import json
import pathlib
import re
import sys

try:
    import tomllib
except ImportError:  # Python < 3.11
    tomllib = None

MANIFEST_NAME = ".template-parity.json"
EXCEPTIONS_NAME = ".canonical-exceptions"
MAX_DAYS = 30
EXCEPTION_LINE = re.compile(
    r"^(?P<key>\S+)\s+(?P<date>\d{4}-\d{2}-\d{2})\s+until:(?P<until>\d{4}-\d{2}-\d{2})"
    r"\s+(?P<tracker>\S+)\s*#\s*(?P<reason>.*\S)\s*$"
)
TRACKER = re.compile(r"^(?:[A-Za-z0-9._-]+/)?[A-Za-z0-9._-]*#\d+$")

# A file with no include directive ends with this line: the factory owns what is above
# it, the app what is below. The marker itself is compared, so deleting it fails.
APP_TAIL_MARKER = b"# App-owned below this line; the factory owns everything above it."

# A factory test is owed only by an app that has the module it exercises: an app that
# has excepted or ratified the module has argued the test too.
TEST_SUBJECTS = {
    "backend/tests/test_fanout.py": ("backend/src/{package}/services/fanout.py",),
    "backend/tests/test_rate_limit.py": (
        "backend/src/{package}/rate_limit.py",
        "backend/src/{package}/proxy_trust.py",
    ),
    "backend/tests/test_mcp_auth.py": (
        "backend/src/{package}/mcp/auth.py",
        "backend/src/{package}/mcp/actors.py",
        "backend/src/{package}/mcp/http_auth.py",
    ),
    "backend/tests/test_system_health.py": ("backend/src/{package}/api/system/router.py",),
    "backend/tests/test_admin_api.py": ("backend/src/{package}/entitlements.py",),
    "backend/tests/test_mcp_stateless.py": ("backend/src/{package}/mcp/http_auth.py",),
    "frontend/src/dev-identity.test.ts": ("frontend/dev-identity.ts",),
    "frontend/src/database-guard.test.ts": ("frontend/database-guard.ts",),
    "frontend/src/lib/api/client.test.ts": ("frontend/src/lib/api/client.ts",),
    "frontend/src/lib/api/error.test.ts": ("frontend/src/lib/api/error.ts",),
    "frontend/src/lib/auth.svelte.test.ts": ("frontend/src/lib/auth.svelte.ts",),
    "frontend/src/hooks.client.test.ts": ("frontend/src/hooks.client.ts",),
    "backend/tests/test_explicit_test_server_guard.py": ("backend/tests/support/explicit_server_guard.py",),
}


IMAGE_PIN = re.compile(rb"@sha256:[0-9a-f]{64}")


def factory_part(data: bytes) -> bytes:
    index = data.find(APP_TAIL_MARKER)
    return data if index == -1 else data[: index + len(APP_TAIL_MARKER)]


def digest(data: bytes) -> str:
    """The sha256 of the factory's part with every `@sha256:<64 hex>` image pin blanked, so a Renovate digest bump is parity-neutral."""
    return hashlib.sha256(IMAGE_PIN.sub(b"@sha256:", factory_part(data))).hexdigest()


def as_hex(value: str) -> str:
    """A manifest digest as hex: 43-character unpadded base64url (what the factory writes) or 64-character hex."""
    if len(value) != 43:
        return value
    try:
        return base64.urlsafe_b64decode(value + "=").hex()
    except ValueError:
        return value


def hash_file(path: pathlib.Path, stamped: str | None = None) -> str | None:
    """The file's digest; a manifest written before pins were blanked holds the raw hash, which `stamped` still matches."""
    try:
        data = path.read_bytes()
        raw = hashlib.sha256(factory_part(data)).hexdigest()
        return raw if raw == stamped else digest(data)
    except OSError:
        return None


def flat_yaml(path: pathlib.Path) -> dict[str, str]:
    """A copier answers file: `key: value` lines, a long value folded onto indented
    lines, a list as `- item` lines (returned as `[a, b]`)."""
    values: dict[str, str] = {}
    items: dict[str, list[str]] = {}
    current = None
    for line in path.read_text().splitlines():
        if not line or line.lstrip().startswith("#"):
            continue
        stripped = line.strip()
        if stripped.startswith("- ") or stripped == "-":
            if current and not values[current]:
                items.setdefault(current, []).append(stripped[1:].strip().strip("\"'"))
        elif line[0].isspace():
            if current:
                values[current] = f"{values[current]} {stripped}".strip()
        elif ":" in line:
            key, _, value = line.partition(":")
            current = key.strip()
            values[current] = value.strip()
        else:
            current = None
    for key, listed in items.items():
        values[key] = f"[{', '.join(listed)}]"
    return {k: v.strip("\"'") for k, v in values.items()}


def load_answers(root: pathlib.Path) -> dict[str, str]:
    path = root / ".copier-answers.yml"
    answers = flat_yaml(path) if path.is_file() else {}
    if not answers.get("package_name") and answers.get("project_name"):
        answers["package_name"] = answers["project_name"].replace("-", "_")
    return answers


def dependency_specs(pyproject: pathlib.Path) -> dict[str, str]:
    """Every dependency and dependency-group entry of the backend, name-normalised,
    extras dropped: the version is the shared contract."""
    if tomllib is None or not pyproject.is_file():
        return {}
    data = tomllib.loads(pyproject.read_text())
    declared = list(data.get("project", {}).get("dependencies", []) or [])
    for group in (data.get("dependency-groups") or {}).values():
        declared += [d for d in group if isinstance(d, str)]
    specs = {}
    for raw in declared:
        m = re.match(r"^([A-Za-z0-9._-]+)(?:\[[^\]]*\])?\s*(.*)$", raw.strip())
        if m and m.group(2).strip():
            specs[m.group(1).lower().replace("_", "-")] = m.group(2).strip()
    return specs


def npm_dependency_specs(package_json: pathlib.Path) -> dict[str, str]:
    if not package_json.is_file():
        return {}
    data = json.loads(package_json.read_text())
    return {
        name: spec.strip()
        for group in ("dependencies", "devDependencies")
        for name, spec in (data.get(group) or {}).items()
        if isinstance(spec, str) and spec.strip()
    }


def declared_dependency_specs(root: pathlib.Path) -> dict[str, str]:
    return dependency_specs(root / "backend" / "pyproject.toml") | npm_dependency_specs(
        root / "frontend" / "package.json"
    )


def is_app_owned(path: str, owned: set[str]) -> bool:
    """Copier never overwrites it (a trailing slash names a directory)."""
    return path in owned or any(e.endswith("/") and path.startswith(e) for e in owned)


def resolve(logical: str, answers: dict[str, str], root: pathlib.Path) -> str:
    """A manifest key as the path this app holds. An app exposing one API-version
    segment (`api/v2/system/`) nests its slices a level deeper."""
    package = answers.get("package_name", "")
    actual = logical.replace("{package}", package)
    if (root / actual).exists():
        return actual
    prefix = f"backend/src/{package}/api/"
    api_dir = root / prefix
    if not package or not actual.startswith(prefix) or not api_dir.is_dir():
        return actual
    versions = sorted(p.name for p in api_dir.iterdir() if p.is_dir() and re.fullmatch(r"v\d+", p.name))
    if len(versions) != 1:
        return actual
    candidate = actual.replace(prefix, f"{prefix}{versions[0]}/", 1)
    return candidate if (root / candidate).exists() else actual


def load_exceptions(root: pathlib.Path) -> tuple[dict[str, str], list[str]]:
    """(key -> "date until .., tracker — reason", rejections). A line this cannot
    honour is a rejection and fails the check: a repo that believes it holds an
    exception is never silently ungoverned."""
    granted: dict[str, str] = {}
    rejections: list[str] = []
    path = root / EXCEPTIONS_NAME
    if not path.is_file():
        return granted, rejections
    today = dt.date.today()
    for lineno, raw in enumerate(path.read_text().splitlines(), start=1):
        line = raw.strip()
        if not line or line.startswith("#"):
            continue
        where = f"{EXCEPTIONS_NAME}:{lineno}: {line}"
        if not (m := EXCEPTION_LINE.match(line)):
            rejections.append(
                f"{where}\n    is not an exception. The whole grammar is\n"
                "      <key>  YYYY-MM-DD  until:YYYY-MM-DD  <owner/repo#N>  # reason"
            )
            continue
        try:
            dated = dt.date.fromisoformat(m["date"])
            until = dt.date.fromisoformat(m["until"])
        except ValueError:
            rejections.append(f"{where}\n    carries a date that is not a real date")
            continue
        key = m["key"]
        if until < dated:
            rejections.append(f"{where}\n    {key} expires ({until}) before it was written ({dated})")
        elif (until - dated).days > MAX_DAYS:
            rejections.append(f"{where}\n    {key} runs {(until - dated).days} days; the ceiling is {MAX_DAYS}")
        elif not TRACKER.match(m["tracker"]):
            rejections.append(f"{where}\n    {m['tracker']!r} is not a tracker (owner/repo#N, repo#N or #N)")
        elif until < today:
            rejections.append(f"{where}\n    {key} expired on {until}: close {m['tracker']} or re-date the line")
        else:
            granted[key] = f"{m['date']} until {until}, {m['tracker']} — {m['reason']}"
    return granted, rejections


def covering_slice(key: str, cover: dict[str, list[str]]) -> str | None:
    path = key.split(":", 1)[1] if key.startswith("parity:") else key
    for name, patterns in sorted(cover.items()):
        if any(fnmatch.fnmatchcase(path, p) for p in patterns):
            return name
    return None


def version_of(spec: str) -> tuple[int, ...] | None:
    m = re.search(r"(\d+(?:\.\d+)*)", spec)
    return tuple(int(p) for p in m.group(1).split(".")) if m else None


def floor_met(actual: str, stamped: str) -> bool:
    a, s = version_of(actual), version_of(stamped)
    return a is not None and s is not None and a >= s


def check(root: pathlib.Path) -> int:
    manifest_path = root / MANIFEST_NAME
    if not manifest_path.is_file():
        print(f"error: {MANIFEST_NAME} is absent — a stamp writes it; restore it from the stamp commit")
        return 1
    manifest = json.loads(manifest_path.read_text())
    if "app_owned" not in manifest:
        print(f"error: {MANIFEST_NAME} has no app_owned list; update the app to the factory's current release")
        return 1
    answers = load_answers(root)
    owned = set(manifest["app_owned"])
    variants = manifest.get("variants", {})
    declared_slices = flat_yaml_list(answers.get("omitted_slices", ""))
    cover = {k: v for k, v in manifest.get("omitted", {}).items() if k in declared_slices}
    granted, rejections = load_exceptions(root)
    held = {
        logical: as_hex(value)
        for logical, value in manifest.get("held", {}).items()
        if (root / resolve(logical, answers, root)).is_file()
    }
    files = {k: as_hex(v) for k, v in manifest.get("files", {}).items()} | held

    drifted: list[str] = []
    absent: list[str] = []
    retirable: list[str] = []
    notes: list[str] = []
    matched = 0

    for logical, stamped in sorted(files.items()):
        rel = resolve(logical, answers, root)
        key = f"parity:{rel}"
        path = root / rel
        if is_app_owned(logical, owned):
            continue
        if logical in variants or rel in variants:
            notes.append(f"ratified variant: {rel}")
            continue
        if covering_slice(rel, cover) and hash_file(path, stamped) != stamped:
            continue
        if key in granted:
            notes.append(f"exception: {rel}  ({granted[key]})")
            if hash_file(path, stamped) == stamped:
                retirable.append(key)
            continue
        subjects = TEST_SUBJECTS.get(logical, ())
        if any(f"parity:{resolve(s, answers, root)}" in granted for s in subjects):
            notes.append(f"exception: {rel}  (covered by its module's exception)")
            continue
        if any(s in variants for s in subjects):
            notes.append(f"ratified variant: {rel}  (its subject is a ratified variant)")
            continue
        actual = hash_file(path, stamped)
        if actual == stamped:
            matched += 1
        elif actual is None:
            absent.append(f"  {rel}")
        else:
            drifted.append(f"  {rel}")

    dep_drift: list[str] = []
    dep_absent: list[str] = []
    actual_deps = declared_dependency_specs(root)
    for name, want in sorted(manifest.get("deps", {}).items()):
        if f"deps:{name}" in variants:
            notes.append(f"ratified variant: deps:{name}")
            continue
        got = actual_deps.get(name)
        if covering_slice(f"deps:{name}", cover) and got != want:
            continue
        if f"deps:{name}" in granted:
            notes.append(f"exception: {name}  ({granted[f'deps:{name}']})")
            if got == want:
                retirable.append(f"deps:{name}")
            continue
        if (got is not None and floor_met(got, want)) or got == want:
            matched += 1
        elif got is None:
            if tomllib is not None or "/" in name or name.startswith("@"):
                dep_absent.append(f"  {name}  (factory declares {want})")
        else:
            dep_drift.append(f"  {name}  declares {got}, the factory's floor is {want}")

    for line in notes:
        print(line)
    if rejections:
        print("\nEXCEPTION FILE REJECTED — these lines are not exceptions:")
        print("\n".join(f"  {r}" for r in rejections))
    if dep_absent:
        print("\nDEPENDENCY MISSING — the factory declares these and this app does not:")
        print("\n".join(dep_absent))
    if dep_drift:
        print("\nDEPENDENCY FLOORS BELOW THE FACTORY'S:")
        print("\n".join(dep_drift))
        print("\nRaise the floor, or record `deps:<package>  YYYY-MM-DD  until:YYYY-MM-DD  <owner/repo#N>  # why`.")
    if absent:
        print("\nMISSING — the factory ships these and this app deleted them:")
        print("\n".join(absent))
    if drifted:
        print("\nTEMPLATE PARITY FAILED — these files were edited here:")
        print("\n".join(drifted))
        print(
            "\nThey match the manifest this app was stamped with in neither case, so someone edited a\n"
            "file the factory owns. A change right for this app is right for every app: make it in\n"
            "the factory and take the release. To differ for a while, add to .canonical-exceptions\n"
            "  parity:<path>  YYYY-MM-DD  until:YYYY-MM-DD  <owner/repo#N>  # why"
        )
    if retirable:
        exceptions = root / EXCEPTIONS_NAME
        kept = [
            line
            for line in exceptions.read_text().splitlines(True)
            if not line.split() or line.split()[0] not in retirable
        ]
        exceptions.write_text("".join(kept))
        print(f"\nretired {len(retirable)} settled exception line(s) from {EXCEPTIONS_NAME}: {', '.join(retirable)}")

    failed = len(drifted) + len(absent) + len(dep_drift) + len(dep_absent) + len(rejections)
    print(f"\ntemplate-parity: {matched} files and dependency floors match this app's stamp, {failed} edited here")
    return 1 if failed else 0


def flat_yaml_list(raw: str) -> list[str]:
    return [s.strip("\"' ") for s in raw.strip().strip("[]").split(",") if s.strip("\"' ")]


if __name__ == "__main__":
    sys.exit(check(pathlib.Path(sys.argv[1] if len(sys.argv) > 1 else ".").resolve()))
