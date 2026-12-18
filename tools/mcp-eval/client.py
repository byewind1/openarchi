"""Shared existing Codex CLI/MCP profile, used by both finite evaluation layers.

No credential/config writes or fallback provider. argv is passed directly to
Popen, never shell-expanded. Authentication remains managed by the existing CLI.
"""
import json
from pathlib import Path

REPO = Path(__file__).resolve().parents[2]
WRITE_TOOLS = ["commit_change", "undo_operation", "cancel_operation", "save_project", "reopen_project", "recover_operation", "recover_document"]


def arguments(workdir, server_args, model, reasoning, schema, answer):
    args = ["codex", "exec", "--ignore-user-config", "--ephemeral", "--skip-git-repo-check",
            "-C", str(workdir), "--json", "-m", model,
            "-c", "model_reasoning_effort=" + json.dumps(reasoning),
            "-c", 'approval_policy="never"', "-s", "read-only",
            "-c", "mcp_servers.openarchi.command=" + json.dumps(str(REPO / "tools/mcp-adapter/.venv/bin/python")),
            "-c", "mcp_servers.openarchi.args=" + json.dumps(server_args),
            "-c", "mcp_servers.openarchi.required=true"]
    for name in WRITE_TOOLS:
        args += ["-c", f'mcp_servers.openarchi.tools.{name}.approval_mode="approve"']
    return args + ["--output-schema", str(schema), "-o", str(answer), "-"]
