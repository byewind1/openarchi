"""Actual SDK/host protocol regression; scripted fixture, not an external AI benchmark or GUI proof."""
import argparse
import asyncio
import copy
import hashlib
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
from mcp.client.session import ClientSession
from mcp.client.stdio import StdioServerParameters, stdio_client
from jsonschema import Draft202012Validator

async def run(args, mode):
    with tempfile.TemporaryDirectory(prefix="oa-spatial-", dir="/tmp") as root:
        root = Path(root)
        sock = root / "ipc/app.sock"
        env = {**os.environ, "OPENARCHI_AUTOMATION_WRITE": "1", "OPENARCHI_AUTOMATION_JOURNAL_DIR": str(root / "journal")}
        command = [args.host, str(sock)] + ([args.project] if args.project else [])
        host = subprocess.Popen(command, env=env, stdin=subprocess.PIPE, stdout=subprocess.PIPE, stderr=subprocess.PIPE)
        calls = []
        try:
            for _ in range(200):
                if sock.exists():
                    break
                assert host.poll() is None, host.stderr.read().decode()
                await asyncio.sleep(.025)
            server = StdioServerParameters(command=sys.executable, args=[str(Path(__file__).with_name("server.py")), "--socket", str(sock), "--catalog-mode", mode])
            async with stdio_client(server) as (read, write):
                async with ClientSession(read, write) as client:
                    await client.initialize()
                    schemas = {t.name: t.input_schema for t in (await client.list_tools()).tools}
                    async def call(name, params, error=False):
                        Draft202012Validator(schemas[name]).validate(params)
                        result = await client.call_tool(name, params)
                        calls.append({"name": name, "arguments": params, "error": result.is_error, "result": result.structured_content})
                        assert result.is_error == error, calls[-1]
                        return result.structured_content
                    target = (await call("get_target", {}))["target"]
                    ctx = await call("get_context", target)
                    tool = "prepare_discovered_change" if mode == "progressive" else "prepare_native_change"
                    catalog = await call("search_commands", {"target": target, "query": "patch_spatial", "limit": 10})
                    assert catalog["commands"] == [{"name":"patch_spatial", "version":1, "native_type":False}]
                    description = await call("describe_command", {**target, "command":"patch_spatial"})
                    Draft202012Validator.check_schema(description["input_schema"])
                    if not args.project:
                        shapes = [
                            {"type":"concept_mass","outline":[{"x":-7,"y":2},{"x":4,"y":2},{"x":4,"y":9},{"x":-7,"y":9}],"holes":[[{"x":-4,"y":4},{"x":-2,"y":4},{"x":-2,"y":6},{"x":-4,"y":6}]],"height":7.5,"bottom_offset":-1.75},
                            {"type":"zone","space_name":"讨论空间","purpose":"Seminar","outline":[{"x":20,"y":1},{"x":26,"y":1},{"x":26,"y":6},{"x":20,"y":6}],"height":3.2},
                        ]
                        creates = []
                        for i,g in enumerate(shapes):
                            geometry = g if mode == "full" else {"command":g["type"], "parameters":{k:v for k,v in g.items() if k != "type"}}
                            creates.append({"name":f"fixture-{i}","story":0,"layer":0,"material":"timber","geometry":geometry})
                        p = await call(tool, {"target":target,"expected_revision":ctx["revision"],"change":{"version":1,"creates":creates}})
                        await call("commit_change", {"target":target,"preview_id":p["preview_id"],"request_id":f"create-{mode}"})
                        ctx = await call("get_context", target)
                    async def query(revision):
                        result = await call("query_model", {"target":target,"expected_revision":revision,"fields":["id","name","story","layer","material","design_option","shape","spatial_edit","quantities"],"limit":100})
                        assert result["next_cursor"] is None, "bounded fixture must be complete"
                        return result["elements"]
                    before = await query(ctx["revision"])
                    chosen = next(e for e in before if e["spatial_edit"] is not None and e["design_option"] == ctx["active_design_option"])
                    id_ = chosen["id"]
                    kind = chosen["spatial_edit"]["type"]
                    old_height = chosen["spatial_edit"]["height"]
                    height = old_height + .625 if old_height < 98 else old_height - .625
                    patch = {"operation":"patch_spatial","target":{"kind":"existing","value":id_},"patch":{"type":kind,"height":height}}
                    Draft202012Validator(description["input_schema"]).validate(patch)
                    request = {"target":target,"expected_revision":ctx["revision"],"change":{"version":1,"edits":[patch]}}
                    p = await call(tool, request)
                    assert p["changes"][0]["spatial_parameters"]["before"]["height_m"] == old_height
                    assert p["changes"][0]["spatial_parameters"]["after"]["height_m"] == height
                    assert await query(ctx["revision"]) == before
                    await call("cancel_operation", {"target":target,"preview_id":p["preview_id"]})
                    assert await query(ctx["revision"]) == before
                    p = await call(tool, request)
                    op = {"target":target,"request_id":f"patch-{mode}"}
                    committed = await call("commit_change", {**op,"preview_id":p["preview_id"]})
                    assert committed["status"] == "committed"
                    assert (await call("get_operation", op))["receipt"] == committed["receipt"]
                    current = await call("get_context", target)
                    after = await query(current["revision"])
                    changed = next(e for e in after if e["id"] == id_)
                    assert abs(changed["spatial_edit"]["height"] - height) < 1e-7
                    # Compare all other objects, and every untouched scalar/contour on the ordinary fixture.
                    assert [e for e in before if e["id"] != id_] == [e for e in after if e["id"] != id_]
                    if not args.project:
                        expected = copy.deepcopy(chosen["shape"])
                        expected["spec"]["height"] = height
                        assert changed["shape"] == expected
                        assert abs(changed["quantities"]["concept_volume_m3"] - 73 * height) < 1e-7
                    await call("undo_operation", op)
                    current = await call("get_context", target)
                    assert await query(current["revision"]) == before
                    return {"mode":mode,"project":args.project,"selected_id":id_,"before_height":old_height,"after_height":height,"checks":"catalog/schema/preview/no-mutation/cancel/commit/receipt/independent-read/undo","calls":calls,"native_gui":"not_run","external_ai_benchmark":"not_run"}
        finally:
            host.stdin.write(b"\n"); host.stdin.flush()
            host.wait(timeout=20)
            assert host.returncode == 0, host.stderr.read().decode()

async def main():
    p = argparse.ArgumentParser()
    p.add_argument("--host", required=True)
    p.add_argument("--project")
    p.add_argument("--output", type=Path, required=True)
    args = p.parse_args()
    original = hashlib.sha256(Path(args.project).read_bytes()).hexdigest() if args.project else None
    reports = [await run(args, mode) for mode in ["full", "progressive"]]
    if args.project:
        assert hashlib.sha256(Path(args.project).read_bytes()).hexdigest() == original
    args.output.write_text(json.dumps({"status":"pass","original_sha256":original,"reports":reports},ensure_ascii=False,indent=2))
    print(json.dumps({"status":"pass","modes":2,"project_unchanged":True,"output":str(args.output)}))

if __name__ == "__main__":
    asyncio.run(main())
