"""Real SDK/host regression for user-edit preservation, not an AI success."""
import asyncio
import importlib.util
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from mcp.client.stdio import stdio_client, StdioServerParameters
from mcp.client.session import ClientSession


async def main():
    repo = Path(__file__).resolve().parents[2]
    spec = importlib.util.spec_from_file_location("guard_transport", repo / "scripts/openarchi-mcp.py")
    transport = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(transport)
    with tempfile.TemporaryDirectory(prefix="oa-task-guard-live-", dir="/tmp") as folder:
        root = Path(folder)
        socket = str(root / "ipc/app.sock")
        env = {**os.environ, "OPENARCHI_AUTOMATION_WRITE": "1", "OPENARCHI_AUTOMATION_JOURNAL_DIR": str(root / "journal")}
        host = subprocess.Popen([str(repo / "target/debug/examples/automation_protocol_host"), socket], env=env, stdin=subprocess.PIPE)
        try:
            for _ in range(100):
                if Path(socket).exists():
                    break
                assert host.poll() is None
                await asyncio.sleep(.02)
            def direct(method, arguments):
                response = transport.call_host(socket, method, arguments)
                assert "error" not in response, response
                return response["result"]
            target = direct("get_target", {})["target"]
            fence = root / "task.json"
            fence.write_text(json.dumps({"target": target, "revision": 0}))
            server = StdioServerParameters(command=sys.executable, args=[str(Path(__file__).with_name("server.py")), "--socket", socket, "--task-guard", str(fence)])
            async with stdio_client(server) as (read, write):
                async with ClientSession(read, write) as client:
                    await client.initialize()
                    await client.list_tools()
                    async def call(method, arguments):
                        result = await client.call_tool(method, arguments)
                        assert not result.is_error, (method, result.structured_content)
                        return result.structured_content
                    wall = {"command": "wall", "parameters": {"start": {"x": 0., "y": 0.}, "end": {"x": 6., "y": 0.}, "thickness": .2, "height": 3.}}
                    created = await call("prepare_discovered_change", {"target": target, "expected_revision": 0, "change": {"version": 1, "creates": [{"name": "guard-wall", "story": 0, "layer": 0, "material": "concrete", "geometry": wall}]}})
                    await call("commit_change", {"target": target, "preview_id": created["preview_id"], "request_id": "task-create"})
                    desired = json.loads(json.dumps(wall))
                    desired["parameters"]["height"] = 3.2
                    pending = await call("prepare_discovered_change", {"target": target, "expected_revision": 1, "change": {"version": 1, "edits": [{"operation": "update", "target": {"kind": "existing", "value": 1}, "geometry": desired}]}})
                    # Explicit injected user edit through the same host's
                    # existing shared command endpoint. It is test provenance,
                    # never described as actual mouse input or AI modeling.
                    user = {"type": "wall", **wall["parameters"], "height": 3.6}
                    preview = direct("prepare_native_change", {"target": target, "expected_revision": 1, "change": {"version": 1, "edits": [{"operation": "update", "target": {"kind": "existing", "value": 1}, "geometry": user}]}})
                    direct("commit_change", {"target": target, "preview_id": preview["preview_id"], "request_id": "explicit-user-edit-fixture"})
                    assert (await call("get_context", target))["revision"] == 2
                    rejected = await client.call_tool("commit_change", {"target": target, "preview_id": pending["preview_id"], "request_id": "task-old-preview"})
                    assert rejected.is_error and rejected.structured_content["error"]["code"] == "TASK_CONTEXT_CHANGED"
                    # Fresh reads must not renew task authorization.
                    rejected = await client.call_tool("prepare_discovered_change", {"target": target, "expected_revision": 2, "change": {"version": 1, "edits": [{"operation": "update", "target": {"kind": "existing", "value": 1}, "geometry": desired}]}})
                    assert rejected.is_error and rejected.structured_content["error"]["code"] == "TASK_CONTEXT_CHANGED"
                    assert (await call("cancel_operation", {"target": target, "preview_id": pending["preview_id"]}))["status"] == "cancelled"
                    current = await call("query_model", {"target": target, "expected_revision": 2, "fields": ["id", "shape"], "limit": 10})
                    assert current["elements"][0]["shape"]["height"] == 3.6
                    assert (await call("get_context", target))["revision"] == 2
                    print("Task fence real SDK/host: old commit + fresh-revision reprepare rejected, read/cancel allowed, injected user height3.6 and revision2 preserved; no AI/native-input claim")
        finally:
            host.communicate(b"quit\n", timeout=6)
            assert host.returncode == 0


if __name__ == "__main__":
    asyncio.run(main())
