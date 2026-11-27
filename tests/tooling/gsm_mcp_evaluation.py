"""Official MCP SDK -> live ApplicationHost evaluator, no model mutation."""
import asyncio
import json
from pathlib import Path
import sys
from mcp.client.stdio import stdio_client, StdioServerParameters
from mcp.client.session import ClientSession


async def main():
    endpoint, request_path, output_path = sys.argv[1:]
    request = json.loads(Path(request_path).read_text())
    repo = Path(__file__).resolve().parents[2]
    server = StdioServerParameters(command=sys.executable, args=[str(repo/'tools/mcp-adapter/server.py'), '--socket', endpoint])
    async with stdio_client(server) as (read, write):
        async with ClientSession(read, write) as client:
            await client.initialize()
            tools = {t.name:t for t in (await client.list_tools()).tools}
            schema = tools['evaluate_gsm_object'].input_schema
            assert set(schema['required']) == {'target','expected_revision','instance'}
            assert tools['evaluate_gsm_object'].annotations.read_only_hint
            for name in ('inspect_gsm_library','query_gsm_library'):
                assert tools[name].input_schema.get('properties'), name
            result = await client.call_tool('evaluate_gsm_object', request)
            assert not result.is_error, result
            value = result.structured_content
            assert value['read_only'] and value['section']=='triangles' and len(value['items'])==2
            rejected = await client.call_tool('evaluate_gsm_object', {**request,'expected_revision':request['expected_revision']+1})
            assert rejected.is_error and rejected.structured_content['error']['code']=='REVISION_CONFLICT'
            Path(output_path).write_text(json.dumps({'status':'pass','schema':schema,'success':value,'rejection':rejected.structured_content},ensure_ascii=False,indent=2))
            print(json.dumps({'status':'pass','evaluation_input_sha256':value['evaluation_input_sha256']}))


if __name__=='__main__':
    asyncio.run(main())
