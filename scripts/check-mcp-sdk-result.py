#!/usr/bin/env python3
"""Independent saved parameters and real CLI/MCP trace checker; never drives writes."""
import argparse,json,math
from pathlib import Path

def check(root):
    base=json.loads((root/'projects/baseline.json').read_text())
    final=json.loads((root/'projects/sdk3-native.json').read_text())
    base_ids={e['id']:e for e in base['elements']}
    final_ids={e['id']:e for e in final['elements']}
    assert all(final_ids.get(k)==v for k,v in base_ids.items()),'preexisting elements changed'
    assert len(final_ids)==len(base_ids)+8
    for key,value in base.items():
        if key not in {'elements','next_id','_openarchi_save_id'}:assert final[key]==value,key
    assert final['_openarchi_save_id']!=base['_openarchi_save_id']
    new={e['name']:e for e in final['elements'] if e['id'] not in base_ids}
    assert set(new)=={'sdk3-'+name for name in ['wall','slab','column','beam','roof','stair','window','polyline']}
    g=lambda name:new['sdk3-'+name]['shape']
    xy=lambda coords:[{'x':x,'y':y} for x,y in coords]
    outer=xy([(40,40),(48,40),(48,46),(40,46)]);hole=xy([(42,42),(43,42),(43,43),(42,43)])
    assert all(e['story']==0 and e['layer']==1 and e['material']=='Concrete' for e in new.values())
    assert g('wall')=={'kind':'Wall','start':{'x':40.,'y':40.},'end':{'x':48.,'y':40.},'height':3.6,'thickness':.2}
    slab=new['sdk3-slab'];assert slab['slab_contour']['elevation']==.4 and len(slab['slab_contour']['holes'])==1 and slab['shape']['thickness']==.3
    assert slab['slab_contour']['points']==outer and slab['slab_contour']['holes'][0]['points']==hole
    column=g('column');assert column['height']==3.5 and column['width']==.4 and column['depth']==.5 and column['axis_rotation']==30 and column['inclination']=={'slant_degrees':75.,'direction_degrees':-90.}
    assert column['center']=={'x':52.,'y':40.} and column['bottom_offset']==0
    beam=g('beam');assert beam['slant_angle']==10 and beam['top_offset']==3 and beam['width']==.3 and beam['height']==.5
    assert beam['start']=={'x':52.,'y':42.} and beam['end']=={'x':57.,'y':42.}
    roof=g('roof')['spec'];assert roof['pitch']==20 and roof['pivot_offset']==4 and len(roof['contour']['holes'])==1
    assert roof['contour']['outer']==outer and roof['contour']['holes']==[hole] and roof['pivot_start']==outer[0] and roof['pivot_end']==outer[1] and roof['rise_left']
    assert g('stair')['spec']['start']=={'x':60.,'y':40.} and g('stair')['spec']['end']=={'x':64.8,'y':40.}
    assert g('stair')['spec']['risers']==18 and g('stair')['spec']['total_rise']==3.2
    assert g('window')=={'kind':'Opening','host_wall':new['sdk3-wall']['id'],'opening':'Window','width':1.2,'height':1.2,'sill':1.,'offset':2.5}
    line=g('polyline');assert line['kind']=='Polyline' and not line['arcs'] and line['points']==xy([(40,50),(46,50),(46,53)])
    assert math.isclose(sum(math.hypot(b['x']-a['x'],b['y']-a['y']) for a,b in zip(line['points'],line['points'][1:])),9)
    events=[json.loads(l) for l in (root/'eval/events.jsonl').read_text().splitlines()]
    calls=[e['item'] for e in events if e['type']=='item.completed' and e.get('item',{}).get('type')=='mcp_tool_call']
    assert not any(e.get('item',{}).get('type') in {'command_execution','file_change','web_search'} for e in events),'non MCP tool used'
    ok=[i for i in calls if i['status']=='completed']
    commits=[i for i in ok if i['tool']=='commit_change'];assert [i['arguments']['request_id'] for i in commits]==['sdk3-create','sdk3-height']
    assert len(commits[0]['result']['structured_content']['receipt']['changed_ids'])==8
    assert len([i for i in ok if i['tool']=='undo_operation' and i['arguments']['request_id']=='sdk3-height'])==1
    rows=[row for i in ok if i['tool']=='query_model' for row in i['result']['structured_content']['elements']]
    assert any(r.get('id')==new['sdk3-column']['id'] and r.get('shape',{}).get('height')==4 for r in rows),'updated height never read back'
    assert any(r.get('id')==new['sdk3-slab']['id'] and r.get('quantities',{}).get('nominal',{}).get('value')==47 for r in rows),'hole area not read'
    assert any(i['tool']=='validate_model' and i['result']['structured_content']['valid'] for i in ok)
    reopened=[i for i in ok if i['tool']=='reopen_project'];assert len(reopened)==1
    contexts=[i['result']['structured_content'] for i in ok if i['tool']=='get_context']
    assert contexts[-1]['target']['project_id']==contexts[0]['target']['project_id']
    assert contexts[-1]['target']['document_session_id']!=contexts[0]['target']['document_session_id']
    failures=[{'tool':i['tool'],'arguments':i['arguments'],'result':i.get('result')} for i in calls if i['status']!='completed']
    usage=[e['usage'] for e in events if e['type']=='turn.completed'];assert len(usage)==1
    return {'modeling_roundtrip':'pass','preexisting_elements_exact':len(base_ids),'new_native_elements':8,'request_ids':['sdk3-create','sdk3-height'],'independent_trace_checks':'pass','failures':failures,'usage':usage[0],'actual_currency_cost':None,'note':'three discovery INVALID_LIMIT failures retained; not a frozen M4 sample; no desktop visual assertion'}

if __name__=='__main__':
    parser=argparse.ArgumentParser();parser.add_argument('root',type=Path);args=parser.parse_args()
    result=check(args.root);(args.root/'independent-result.json').write_text(json.dumps(result,ensure_ascii=False,indent=2)+'\n');print(json.dumps({k:v for k,v in result.items() if k!='failures'},ensure_ascii=False))
