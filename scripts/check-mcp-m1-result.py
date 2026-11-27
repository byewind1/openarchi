#!/usr/bin/env python3
"""Independent M1 checks of saved native geometry and actual MCP trace (no model assertions)."""
import argparse
import json
from pathlib import Path


def check(events_path, project_path):
    events = [json.loads(line) for line in Path(events_path).read_text().splitlines()]
    calls = [event['item'] for event in events if event['type'] == 'item.completed' and event.get('item', {}).get('type') == 'mcp_tool_call']
    def result(call):
        r = call.get('result') or {}
        return r.get('structured_content') or r.get('structuredContent') or {}
    committed = [c for c in calls if c.get('tool') == 'commit_change' and result(c).get('status') == 'committed']
    assert committed, 'No actual successful commit'
    receipt = result(committed[0])['receipt']
    ids = receipt['resolved_references']
    assert len(ids) == 6 and len(set(ids.values())) == 6, 'Expected six distinct native IDs'
    project = json.loads(Path(project_path).read_text())
    elements = {e['id']: e for e in project['elements']}
    created = [elements[element_id] for element_id in ids.values()]
    walls = [e for e in created if e['shape']['kind'] == 'Wall']
    assert len(walls) == 4
    expected = {frozenset([a,b]) for a,b in [((30,30),(38,30)),((38,30),(38,36)),((38,36),(30,36)),((30,36),(30,30))]}
    actual = set()
    for wall in walls:
        shape = wall['shape']
        point = lambda key: (shape[key]['x'],shape[key]['y'])
        actual.add(frozenset([point('start'),point('end')]))
        assert abs(shape['height']-3) < 1e-9
        assert abs(shape['thickness']-.2) < 1e-9
    assert actual == expected
    slabs = [e for e in created if e['shape']['kind'] == 'Slab']
    assert len(slabs) == 1
    slab = slabs[0]['shape']
    assert slab['min'] == {'x':30.,'y':30.} and slab['max'] == {'x':38.,'y':36.}
    assert abs(slab['thickness']-.2) < 1e-9
    doors = [e for e in created if e['shape']['kind'] == 'Opening' and e['shape']['opening']=='Door']
    assert len(doors) == 1
    door = doors[0]['shape']; south = next(w for w in walls if w['shape']['start']=={'x':30.,'y':30.} and w['shape']['end']=={'x':38.,'y':30.})
    assert door['host_wall'] == south['id']
    for key,value in {'offset':2.,'width':.9,'height':2.1,'sill':0.}.items(): assert abs(door[key]-value)<1e-9
    reads = [e for c in calls if c.get('tool')=='query_model' for e in result(c).get('elements',[])]
    assert any(e.get('id')==south['id'] and abs(e.get('shape',{}).get('height',0)-3.4)<1e-9 for e in reads), 'No independent readback of modified height'
    assert any(c.get('tool')=='undo_operation' and result(c).get('status')=='undone' for c in calls)
    reopens = [c for c in calls if c.get('tool')=='reopen_project' and result(c).get('status')=='reopened']
    assert len(reopens)>=2
    usage = next(e['usage'] for e in events if e['type']=='turn.completed')
    return {'saved_geometry':'pass','modified_height_readback':'pass','safe_undo':'pass','reopen_count':len(reopens),'created_ids':sorted(ids.values()),'usage':usage,'actual_cost':None,'native_ui':'unverified'}


if __name__ == '__main__':
    parser=argparse.ArgumentParser();parser.add_argument('events');parser.add_argument('project');args=parser.parse_args()
    print(json.dumps(check(args.events,args.project),indent=2))
