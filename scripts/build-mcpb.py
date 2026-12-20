#!/usr/bin/env python3
"""Build a deterministic, versioned Pasteroll .mcpb bundle and validated server.json.

Produces:
- dist/pasteroll-<version>.mcpb (ZIP archive with manifest.json v0.3 + thin stdio launcher)
- packaging/mcpb/server.json (validated Official MCP Registry manifest for io.github.qpd-v/pasteroll)

Security checks enforced automatically:
- No personal data, keys, history.db, or private drafts inside the bundle.
- Deterministic ZIP timestamps & sorted file order so fileSha256 is reproducible.
- Validates schema fields per https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json.
"""
from __future__ import annotations

import argparse
import hashlib
import json
import re
import sys
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
PKG_DIR = ROOT / "packaging" / "mcpb"
LAUNCHER_SRC = PKG_DIR / "server" / "launch-pasteroll-mcp.mjs"
SERVER_JSON_OUT = PKG_DIR / "server.json"
MANIFEST_OUT = PKG_DIR / "manifest.json"
FIXED_ZIP_TIME = (2026, 1, 1, 0, 0, 0)

FORBIDDEN_PARTS = (".key", ".db", ".wal", ".shm", ".env", "GEMINI-PASTEROLL", "secret")


sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))
from release_artifacts import release_version


def workspace_version() -> str:
    return release_version()


def build_manifest(version: str) -> dict:
    return {
        "manifest_version": "0.3",
        "name": "pasteroll",
        "display_name": "Pasteroll",
        "version": version,
        "description": "Local, read-only MCP bridge to your installed Pasteroll clipboard handoffs (off by default, no network access).",
        "long_description": (
            "Launches your installed Pasteroll executable in read-only stdio MCP mode (`pasteroll mcp`). "
            "Never bundles a duplicate binary so Pasteroll updates, versioned consent, secret redaction, "
            "and 30-minute temporary handoffs always stay authoritative."
        ),
        "author": {
            "name": "qpd-v",
            "url": "https://github.com/qpd-v",
        },
        "repository": {
            "type": "git",
            "url": "https://github.com/qpd-v/pasteroll",
        },
        "homepage": "https://pasteroll.com/agents/",
        "documentation": "https://pasteroll.com/agents/",
        "support": "https://github.com/qpd-v/pasteroll/issues",
        "license": "MIT OR Apache-2.0",
        "keywords": ["mcp", "clipboard", "local-first", "ocr", "privacy"],
        "server": {
            "type": "node",
            "entry_point": "server/launch-pasteroll-mcp.mjs",
            "mcp_config": {
                "command": "node",
                "args": ["${__dirname}/server/launch-pasteroll-mcp.mjs"],
                "env": {
                    "PASTEROLL_EXE": "${user_config.pasteroll_path}",
                    "PASTEROLL_DB": "${user_config.db_path}",
                },
            },
        },
        "tools": [
            {"name": "brain_status", "description": "Inspect Agent access status, active handoff metadata, and limits without revealing private history."},
            {"name": "brain_list", "description": "List authorized handoff or legacy roll metadata and optional short previews (never PNG bytes)."},
            {"name": "brain_read", "description": "Read authorized clips with optional time, app, kind, and favorites filters."},
            {"name": "brain_search", "description": "Multi-word search across authorized text, file names, and opted-in local OCR text."},
            {"name": "brain_get", "description": "Fetch one or more authorized items by handle or ID within the total response budget."},
        ],
        "compatibility": {
            "platforms": ["win32", "linux"],
            "runtimes": {"node": ">=18.0.0"},
        },
        "user_config": {
            "pasteroll_path": {
                "type": "file",
                "title": "Pasteroll executable path (optional)",
                "description": "Leave empty to use your standard Pasteroll installation, or pick pasteroll.exe / pasteroll for Portable mode.",
                "required": False,
            },
            "db_path": {
                "type": "file",
                "title": "Custom history.db path (optional)",
                "description": "Leave empty for the default profile. Never used with Portable mode; missing paths fail closed instead of falling back.",
                "required": False,
            },
        },
    }


def build_server_json(version: str, bundle_name: str, sha256_hex: str) -> dict:
    return {
        "$schema": "https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json",
        "name": "io.github.qpd-v/pasteroll",
        "title": "Pasteroll",
        "description": "Local encrypted clipboard history with opt-in temporary handoffs over read-only stdio MCP.",
        "repository": {
            "url": "https://github.com/qpd-v/pasteroll",
            "source": "github",
        },
        "version": version,
        "websiteUrl": "https://pasteroll.com/agents/",
        "packages": [
            {
                "registryType": "mcpb",
                "identifier": f"https://github.com/qpd-v/pasteroll/releases/download/v{version}/{bundle_name}",
                "fileSha256": sha256_hex,
                "transport": {
                    "type": "stdio",
                },
            }
        ],
    }


def validate_server_json(doc: dict) -> None:
    assert doc.get("$schema") == "https://static.modelcontextprotocol.io/schemas/2025-12-11/server.schema.json"
    assert doc.get("name") == "io.github.qpd-v/pasteroll"
    assert doc.get("title") == "Pasteroll"
    assert isinstance(doc.get("version"), str) and doc["version"]
    pkgs = doc.get("packages")
    assert isinstance(pkgs, list) and len(pkgs) == 1
    pkg = pkgs[0]
    assert pkg.get("registryType") == "mcpb"
    ident = pkg.get("identifier", "")
    assert ident.startswith("https://github.com/qpd-v/pasteroll/releases/download/v")
    assert ident.endswith(".mcpb") and "mcp" in ident.lower()
    sha = pkg.get("fileSha256", "")
    assert re.fullmatch(r"[0-9a-f]{64}", sha), f"Invalid fileSha256: {sha}"
    assert pkg.get("transport") == {"type": "stdio"}


def write_deterministic_zip(out_path: Path, files: dict[str, bytes]) -> str:
    out_path.parent.mkdir(parents=True, exist_ok=True)
    for arcname, data in sorted(files.items()):
        lower = arcname.lower()
        for bad in FORBIDDEN_PARTS:
            if bad.lower() in lower:
                raise ValueError(f"Refusing to pack suspicious file into MCPB: {arcname}")
        if b"BEGIN PRIVATE KEY" in data or b"ghp_" in data:
            raise ValueError(f"Refusing to pack potential secret inside {arcname}")

    with zipfile.ZipFile(out_path, "w", compression=zipfile.ZIP_DEFLATED, compresslevel=9) as zf:
        for arcname in sorted(files.keys()):
            zi = zipfile.ZipInfo(arcname, date_time=FIXED_ZIP_TIME)
            zi.compress_type = zipfile.ZIP_DEFLATED
            zi.create_system = 3  # Unix permissions portable across platforms
            zi.external_attr = (0o755 if arcname.endswith(".mjs") else 0o644) << 16
            zf.writestr(zi, files[arcname])

    return hashlib.sha256(out_path.read_bytes()).hexdigest()


def main() -> int:
    ap = argparse.ArgumentParser(description=__doc__)
    ap.add_argument("--version", help="Override package version (defaults to Cargo.toml workspace version)")
    ap.add_argument("--out-dir", default=str(ROOT / "dist"), help="Directory for the built .mcpb bundle")
    ap.add_argument("--write-repo-files", action="store_true", help="Also write packaging/mcpb/manifest.json and server.json")
    args = ap.parse_args()

    ver = args.version or workspace_version()
    bundle_name = f"pasteroll-{ver}.mcpb"
    out_dir = Path(args.out_dir)
    bundle_path = out_dir / bundle_name

    manifest = build_manifest(ver)
    manifest_bytes = (json.dumps(manifest, indent=2) + "\n").encode("utf-8")
    launcher_bytes = LAUNCHER_SRC.read_bytes().replace(b"\r\n", b"\n")

    files = {
        "manifest.json": manifest_bytes,
        "server/launch-pasteroll-mcp.mjs": launcher_bytes,
    }
    sha = write_deterministic_zip(bundle_path, files)
    server_doc = build_server_json(ver, bundle_name, sha)
    validate_server_json(server_doc)
    server_bytes = (json.dumps(server_doc, indent=2) + "\n").encode("utf-8")

    (out_dir / "server.json").write_bytes(server_bytes)
    if args.write_repo_files:
        MANIFEST_OUT.write_bytes(manifest_bytes)
        SERVER_JSON_OUT.write_bytes(server_bytes)

    print(f"Built {bundle_path} (sha256={sha})")
    return 0


if __name__ == "__main__":
    sys.exit(main())
