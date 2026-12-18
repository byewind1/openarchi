"""Capture actual official MCP tools/list; read-only, no model invocation."""
import argparse,asyncio,json,sys
from pathlib import Path
from mcp.client.stdio import stdio_client,StdioServerParameters
from mcp.client.session import ClientSession
async def main(socket,mode,out):
 server=Path(__file__).resolve().parents[1]/'mcp-adapter/server.py'
 async with stdio_client(StdioServerParameters(command=sys.executable,args=[str(server),'--socket',socket,'--catalog-mode',mode])) as (read,write):
  async with ClientSession(read,write) as client:
   initialized=await client.initialize();result=await client.list_tools();value=result.model_dump(mode='json',by_alias=True,exclude_none=True)
   value['negotiated_protocol']=initialized.protocol_version
   Path(out).write_text(json.dumps(value,ensure_ascii=False,sort_keys=True,indent=2)+'\n')
if __name__=='__main__':
 p=argparse.ArgumentParser();p.add_argument('--socket',required=True);p.add_argument('--mode',choices=['full','progressive'],required=True);p.add_argument('--out',required=True);a=p.parse_args();asyncio.run(main(a.socket,a.mode,a.out))
