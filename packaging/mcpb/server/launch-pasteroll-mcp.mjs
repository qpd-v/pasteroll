#!/usr/bin/env node
/**
 * Thin MCPB stdio launcher for Pasteroll (`pasteroll mcp`).
 *
 * Security & update properties:
 * - Never ships a stale duplicate Pasteroll binary that could bypass updates or consent.
 * - Launches the user's installed `pasteroll` executable with `mcp` over inherited stdio.
 * - Honors explicit `PASTEROLL_EXE` and `PASTEROLL_DB` (from MCPB `user_config`).
 * - Never silently falls back to a different history/profile when a configured path is missing
 *   or when multiple installations exist ambiguously.
 */
import { spawn } from "node:child_process";
import fs from "node:fs";
import os from "node:os";
import path from "node:path";

const isWin = process.platform === "win32";

function fail(message) {
  process.stderr.write(`[pasteroll-mcpb] ${message}\n`);
  process.exit(1);
}

function isFile(p) {
  try {
    return fs.statSync(p).isFile();
  } catch {
    return false;
  }
}

function findInPath(exeName) {
  const pathEnv = process.env.PATH || "";
  for (const dir of pathEnv.split(path.delimiter)) {
    if (!dir) continue;
    const candidate = path.join(dir, exeName);
    if (isFile(candidate)) return candidate;
  }
  return null;
}

export function resolvePasterollExe(env = process.env) {
  const configured = (env.PASTEROLL_EXE || "").trim();
  if (configured) {
    if (!isFile(configured)) {
      throw new Error(
        `Configured pasteroll_path does not exist: ${configured}. Fix the path in your MCP bundle settings; Pasteroll will not silently fall back to another copy.`
      );
    }
    return path.resolve(configured);
  }

  const candidates = [];
  if (isWin) {
    const localApp = env.LOCALAPPDATA || env.LocalAppData || "";
    const progFiles = env.ProgramFiles || env.PROGRAMFILES || "C:\\Program Files";
    if (localApp) candidates.push(path.join(localApp, "Programs", "Pasteroll", "pasteroll.exe"));
    if (progFiles) candidates.push(path.join(progFiles, "Pasteroll", "pasteroll.exe"));
  } else {
    const home = env.HOME || os.homedir();
    if (home) candidates.push(path.join(home, ".local", "bin", "pasteroll"));
    candidates.push("/usr/local/bin/pasteroll", "/usr/bin/pasteroll");
  }

  const found = [];
  const seen = new Set();
  for (const c of candidates) {
    const norm = isWin ? c.toLowerCase() : c;
    if (!seen.has(norm) && isFile(c)) {
      seen.add(norm);
      found.push(path.resolve(c));
    }
  }

  if (found.length === 1) return found[0];
  if (found.length > 1) {
    throw new Error(
      `Multiple Pasteroll installations found (${found.join(", ")}). Set pasteroll_path explicitly so Pasteroll never connects to the wrong profile.`
    );
  }

  const fromPath = findInPath(isWin ? "pasteroll.exe" : "pasteroll");
  if (fromPath) return path.resolve(fromPath);

  throw new Error(
    "Pasteroll is not installed (or not found in standard locations). Install Pasteroll from https://pasteroll.com/download/ or set pasteroll_path (for Portable mode)."
  );
}

export function buildLaunchArgs(exePath, env = process.env) {
  const args = ["mcp"];
  const configuredDb = (env.PASTEROLL_DB || "").trim();
  const portableMarker = path.join(path.dirname(exePath), "portable.txt");
  const isPortable = isFile(portableMarker);

  if (configuredDb) {
    if (isPortable) {
      throw new Error(
        `Portable Pasteroll (${exePath}) manages its own adjacent data folder and refuses custom db_path (${configuredDb}). Clear db_path or point pasteroll_path to a standard install.`
      );
    }
    if (!isFile(configuredDb)) {
      throw new Error(
        `Configured db_path does not exist: ${configuredDb}. Refusing to fall back to the default clipboard history.`
      );
    }
    args.push("--db", path.resolve(configuredDb));
  }
  return args;
}

function main() {
  let exe;
  let args;
  try {
    exe = resolvePasterollExe(process.env);
    args = buildLaunchArgs(exe, process.env);
  } catch (err) {
    fail(err instanceof Error ? err.message : String(err));
  }

  const child = spawn(exe, args, {
    stdio: "inherit",
    windowsHide: true,
  });

  child.on("error", (err) => {
    fail(`Failed to start ${exe}: ${err.message}`);
  });

  for (const sig of ["SIGINT", "SIGTERM"]) {
    process.on(sig, () => {
      if (!child.killed) child.kill(sig);
    });
  }

  child.on("exit", (code, signal) => {
    if (signal) process.exit(1);
    process.exit(code ?? 1);
  });
}

// Run when executed directly (not imported by tests)
const invoked = process.argv[1] && path.resolve(process.argv[1]);
if (invoked && invoked.endsWith("launch-pasteroll-mcp.mjs")) {
  main();
}
