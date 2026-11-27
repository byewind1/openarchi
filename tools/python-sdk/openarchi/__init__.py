"""Bounded, offline proposal builder. No model writes or automatic commit."""
import copy
import math
import re
from types import SimpleNamespace

__version__ = '0.1.0'


class BuildContext:
    def __init__(self, snapshot, parameters):
        self.snapshot = copy.deepcopy(snapshot)
        self.parameters = copy.deepcopy(parameters)
        self.story_id = snapshot['context']['active_story']
        self.selection = tuple(snapshot['context']['selection'])
        self.objects = tuple(copy.deepcopy(snapshot.get('objects', [])))


class Proposal:
    def __init__(self, ctx):
        self.ctx = ctx
        self.creates = []
        self.assumptions = []
        self.mass = SimpleNamespace(rectangle=self.rectangle, polygon=self.polygon)

    def rectangle(self, *, key, origin, width, depth, height, story=None, layer=0, material='concrete'):
        x, y = origin
        if width <= 0 or depth <= 0:
            raise ValueError('Rectangle dimensions must be positive')
        return self.polygon(key=key, outline=[(x,y),(x+width,y),(x+width,y+depth),(x,y+depth)],
                            height=height, story=story, layer=layer, material=material)

    def polygon(self, *, key, outline, height, holes=(), bottom_offset=0., story=None, layer=0, material='concrete'):
        if not isinstance(key, str) or not re.fullmatch(r'[A-Za-z][A-Za-z0-9_-]{0,63}', key):
            raise ValueError('Use a stable ASCII output key of 1-64 characters')
        if len(self.creates) >= 32 or any(c['name'] == key for c in self.creates):
            raise ValueError('At most 32 masses with unique keys')
        if height <= 0 or not math.isfinite(height) or not math.isfinite(bottom_offset):
            raise ValueError('Height must be finite and positive; offset must be finite')
        def points(ring):
            result = [{'x': float(x), 'y': float(y)} for x,y in ring]
            if len(result) < 3 or len(result) > 256 or any(not math.isfinite(p[a]) for p in result for a in ['x','y']):
                raise ValueError('A bounded finite polygon is required')
            return result
        self.creates.append({'name':key,'story':self.ctx.story_id if story is None else story,
                             'layer':layer,'material':material,'geometry':{'type':'concept_mass',
                             'outline':points(outline),'holes':[points(h) for h in holes],
                             'height':height,'bottom_offset':bottom_offset}})
        return key

    def declare_assumption(self, text):
        if not isinstance(text, str) or len(text.encode()) > 512 or len(self.assumptions) >= 16:
            raise ValueError('Assumptions exceed the bounded declaration limit')
        self.assumptions.append(text)

    def artifact(self):
        if not self.creates:
            raise ValueError('Script must produce at least one mass')
        return {'version':1,'creates':self.creates,'edits':[]}
