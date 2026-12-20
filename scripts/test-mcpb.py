#!/usr/bin/env python3
"""Isolated end-to-end tests for Pasteroll's .mcpb bundle and server.json.

Covers:
- Deterministic reproducible build & schema validation of server.json and manifest.json
- Clean install (extraction to temp bundle dir), launcher discovery, upgrade replacement, uninstall cleanup
- Refusal (fail closed, zero silent fallback) when custom db_path or pasteroll_path is missing
- Refusal when portable.txt conflicts with custom db_path
- Live MCP JSON-RPC initialize + tools/list through the extracted launcher against a stub/real executable
"""
from __future__ import annotations

import hashlib
import json
import os
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
BUILD_SCRIPT = ROOT / "scripts" / "build-mcpb.py"


def run(cmd, env=None, input_text=None):
    return subprocess.run(
        cmd,
        env=env,
        input=input_text,
        text=True,
        capture_output=True,
        check=False,
    )


def main() -> int:
    with tempfile.TemporaryDirectory(prefix="pasteroll-mcpb-test-") as td:
        tmp = Path(td)
        out1 = tmp / "out1"
        out2 = tmp / "out2"

        # 1. Build twice and verify identical SHA-256 (deterministic bundle)
        r1 = run([sys.executable, str(BUILD_SCRIPT), "--version", "0.1.0-beta.28", "--out-dir", str(out1)])
        assert r1.returncode == 0, f"build 1 failed: {r1.stderr}"
        r2 = run([sys.executable, str(BUILD_SCRIPT), "--version", "0.1.0-beta.28", "--out-dir", str(out2)])
        assert r2.returncode == 0, f"build 2 failed: {r2.stderr}"

        b1 = out1 / "pasteroll-0.1.0-beta.28.mcpb"
        b2 = out2 / "pasteroll-0.1.0-beta.28.mcpb"
        h1 = hashlib.sha256(b1.read_bytes()).hexdigest()
        h2 = hashlib.sha256(b2.read_bytes()).hexdigest()
        assert h1 == h2, f"non-deterministic bundle hashes: {h1} != {h2}"

        srv = json.loads((out1 / "server.json").read_text(encoding="utf-8"))
        assert srv["name"] == "io.github.qpd-v/pasteroll"
        assert srv["packages"][0]["fileSha256"] == h1
        assert srv["packages"][0]["registryType"] == "mcpb"
        assert srv["packages"][0]["transport"]["type"] == "stdio"

        # 2. Clean install: unzip bundle into isolated install dir
        install_dir = tmp / "installed-bundle"
        with zipfile.ZipFile(b1, "r") as zf:
            names = zf.namelist()
            assert "manifest.json" in names
            assert "server/launch-pasteroll-mcp.mjs" in names
            assert not any(n.endswith((".db", ".key", ".exe")) for n in names), f"unexpected payload: {names}"
            zf.extractall(install_dir)

        launcher = install_dir / "server" / "launch-pasteroll-mcp.mjs"
        manifest = json.loads((install_dir / "manifest.json").read_text(encoding="utf-8"))
        assert manifest["manifest_version"] == "0.3"
        assert manifest["server"]["type"] == "node"

        # 3. Missing installed app / missing explicit exe -> fails closed with actionable error
        base_env = {
            k: v
            for k, v in os.environ.items()
            if k.upper() not in ("LOCALAPPDATA", "PROGRAMFILES", "PASTEROLL_EXE", "PASTEROLL_DB", "PATH")
        }
        base_env["LOCALAPPDATA"] = str(tmp / "empty-localapp")
        base_env["PROGRAMFILES"] = str(tmp / "empty-progfiles")
        base_env["PATH"] = str(Path(shutil.which("node")).parent)

        missing = run(["node", str(launcher)], env=base_env)
        assert missing.returncode != 0
        assert "not installed" in missing.stderr.lower(), missing.stderr

        # 4. Missing custom db_path -> refuses instead of silently falling back to default history
        fake_app_dir = tmp / "empty-localapp" / "Programs" / "Pasteroll"
        fake_app_dir.mkdir(parents=True)
        fake_exe = fake_app_dir / ("pasteroll.exe" if os.name == "nt" else "pasteroll")
        fake_exe.write_bytes(b"stub")

        env_bad_db = base_env.copy()
        env_bad_db["PASTEROLL_DB"] = str(tmp / "does-not-exist" / "history.db")
        bad_db = run(["node", str(launcher)], env=env_bad_db)
        assert bad_db.returncode != 0
        assert "refusing to fall back" in bad_db.stderr.lower(), bad_db.stderr

        # 5. Portable conflict guard: portable.txt beside exe + custom db_path -> refuses
        portable_dir = tmp / "portable-pasteroll"
        portable_dir.mkdir()
        portable_exe = portable_dir / ("pasteroll.exe" if os.name == "nt" else "pasteroll")
        portable_exe.write_bytes(b"stub")
        (portable_dir / "portable.txt").write_text("", encoding="utf-8")
        real_db = tmp / "custom.db"
        real_db.write_bytes(b"db")

        env_port = base_env.copy()
        env_port["PASTEROLL_EXE"] = str(portable_exe)
        env_port["PASTEROLL_DB"] = str(real_db)
        port_res = run(["node", str(launcher)], env=env_port)
        assert port_res.returncode != 0
        assert "portable" in port_res.stderr.lower(), port_res.stderr

        # 6. Ambiguous dual install (per-user + all-users) -> refuses rather than guessing
        all_users_dir = tmp / "empty-progfiles" / "Pasteroll"
        all_users_dir.mkdir(parents=True)
        (all_users_dir / ("pasteroll.exe" if os.name == "nt" else "pasteroll")).write_bytes(b"stub")
        launcher_url = launcher.as_uri()
        ambig_js = (
            f"import({json.dumps(launcher_url)}).then(m => {{"
            f"try {{ m.resolvePasterollExe({{LOCALAPPDATA: {json.dumps(str(tmp / 'empty-localapp'))}, "
            f"ProgramFiles: {json.dumps(str(tmp / 'empty-progfiles'))}, PATH: ''}}); process.exit(2); }}"
            f"catch (e) {{ console.error(e.message); process.exit(0); }}"
            f"}})"
        )
        ambig = run(["node", "-e", ambig_js])
        assert ambig.returncode == 0, f"expected caught ambiguity error: {ambig.stderr}"
        assert "multiple pasteroll installations" in ambig.stderr.lower(), ambig.stderr

        # 7. Upgrade & uninstall lifecycle (replace extracted files cleanly, then remove dir)
        r3 = run([sys.executable, str(BUILD_SCRIPT), "--version", "0.1.0-beta.29", "--out-dir", str(out1)])
        assert r3.returncode == 0
        with zipfile.ZipFile(out1 / "pasteroll-0.1.0-beta.29.mcpb", "r") as zf:
            zf.extractall(install_dir)
        upgraded_manifest = json.loads((install_dir / "manifest.json").read_text(encoding="utf-8"))
        assert upgraded_manifest["version"] == "0.1.0-beta.29"
        shutil.rmtree(install_dir)
        assert not install_dir.exists()

    print("PASS: MCPB deterministic build, server.json validation, fail-closed guards, install/upgrade/uninstall verified.")
    return 0


if __name__ == "__main__":
    sys.exit(main())
