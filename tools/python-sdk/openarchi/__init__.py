"""Bounded, offline proposal builder. No model writes or automatic commit."""
import copy
import math
import os
import re
from types import SimpleNamespace

__version__ = '0.2.5'

KEY = re.compile(r'[A-Za-z][A-Za-z0-9_-]{0,63}')
MATERIALS = {
    'concrete', 'plaster', 'timber', 'greenery', 'paving', 'glass',
    'road', 'soil', 'metal', 'fabric', 'black_iron', 'aluminium',
    'white_plaster',
}
MATERIAL_IDS = {
    'concrete': 1, 'plaster': 2, 'timber': 3, 'greenery': 4, 'paving': 5,
    'glass': 6, 'road': 7, 'soil': 8, 'metal': 9, 'fabric': 10,
    'black_iron': 11, 'aluminium': 12, 'white_plaster': 13,
}


def _finite(value):
    return isinstance(value, (int, float)) and math.isfinite(value)


def _offset_alias(primary, legacy, default, primary_name, legacy_name):
    """Resolve a clearer parameter name while keeping the legacy keyword."""
    if primary is None and legacy is None:
        return default
    if primary is None:
        return legacy
    if legacy is None:
        return primary
    if not _finite(primary) or not _finite(legacy):
        raise ValueError(
            f'{primary_name} and {legacy_name} must be finite')
    if primary != legacy:
        raise ValueError(
            f'{primary_name} conflicts with legacy {legacy_name}: '
            f'{primary_name}={primary!r} vs {legacy_name}={legacy!r}. '
            f'Pass only {primary_name} (the two names are aliases).')
    return primary


class BuildContext:
    def __init__(self, snapshot, parameters):
        self.snapshot = copy.deepcopy(snapshot)
        self.parameters = copy.deepcopy(parameters)
        self.story_id = snapshot['context']['active_story']
        self.selection = tuple(snapshot['context']['selection'])
        self.objects = tuple(copy.deepcopy(snapshot.get('objects', [])))


class GridOrthogonal:
    """Label→coordinate lookup for the axes returned by :meth:`Proposal.grid_orthogonal`."""

    def __init__(self, xs, ys, x_labels, y_labels):
        self.xs = tuple(float(value) for value in xs)
        self.ys = tuple(float(value) for value in ys)
        self.x_labels = tuple(str(label) for label in x_labels)
        self.y_labels = tuple(str(label) for label in y_labels)
        self._x = dict(zip(self.x_labels, self.xs))
        self._y = dict(zip(self.y_labels, self.ys))

    def point(self, x_label, y_label):
        """Return ``(x, y)`` at the intersection of two named axes."""
        x_label, y_label = str(x_label), str(y_label)
        if x_label not in self._x:
            raise KeyError(f'unknown X grid label {x_label!r}')
        if y_label not in self._y:
            raise KeyError(f'unknown Y grid label {y_label!r}')
        return (self._x[x_label], self._y[y_label])

    def x(self, label):
        """Return the X coordinate of one named vertical grid line."""
        label = str(label)
        if label not in self._x:
            raise KeyError(f'unknown X grid label {label!r}')
        return self._x[label]

    def y(self, label):
        """Return the Y coordinate of one named horizontal grid line."""
        label = str(label)
        if label not in self._y:
            raise KeyError(f'unknown Y grid label {label!r}')
        return self._y[label]


def _point(value, label='point'):
    try:
        x, y = value
    except (TypeError, ValueError):
        raise ValueError(f'{label} must be an (x, y) pair')
    if not _finite(x) or not _finite(y):
        raise ValueError(f'{label} coordinates must be finite')
    return {'x': float(x), 'y': float(y)}


def _points(ring):
    result = [_point(p) for p in ring]
    if len(result) < 3 or len(result) > 256:
        raise ValueError('A bounded finite polygon is required')
    return result


def _arc(value):
    if not isinstance(value, dict):
        raise ValueError('arc must be a dict with radius, clockwise, large_arc')
    radius = value.get('radius')
    if not _finite(radius) or radius <= 0:
        raise ValueError('arc radius must be finite and positive')
    return {
        'radius': float(radius),
        'clockwise': bool(value.get('clockwise', False)),
        'large_arc': bool(value.get('large_arc', False)),
    }


def _arcs(arcs, expected_len):
    items = list(arcs)
    if not items:
        return []
    if len(items) != expected_len:
        raise ValueError('arcs must be empty or match outline length')
    return [None if item is None else _arc(item) for item in items]


class Proposal:
    def __init__(self, ctx):
        self.ctx = ctx
        self.creates = []
        self._surface_definitions = {}
        self._surface_ids = {name: number for name, number in MATERIAL_IDS.items()}
        snapshot_surfaces = ctx.snapshot.get('surfaces', {})
        self._next_surface_id = int(snapshot_surfaces.get('next_id', 14))
        for surface in snapshot_surfaces.get('surfaces', []):
            self._surface_ids[str(surface.get('name', '')).strip().casefold()] = int(surface['id'])
        self.assumptions = []
        self.source_version = 1
        self.base_run_id = None
        self.update_policy = None
        self.mass = SimpleNamespace(rectangle=self.rectangle, polygon=self.polygon)
        self.wall = SimpleNamespace(segment=self.wall_segment, rectangle=self.wall_rectangle, arc=self.wall_arc)
        self.slab = SimpleNamespace(rectangle=self.slab_rectangle, polygon=self.slab_polygon)
        self.opening = SimpleNamespace(door=self.opening_door, window=self.opening_window,
                                       void=self.opening_void, corner_window=self.opening_corner_window,
                                       wall_void=self.opening_wall_void)
        self.column = SimpleNamespace(rectangular=self.column_rectangular,
                                      circular=self.column_circular)
        self.beam = SimpleNamespace(segment=self.beam_segment, arc=self.beam_arc)
        self.roof = SimpleNamespace(rectangle=self.roof_rectangle, polygon=self.roof_polygon)
        self.curtain_wall = SimpleNamespace(segment=self.curtain_wall_segment, arc=self.curtain_wall_arc)
        self.stair = SimpleNamespace(straight=self.stair_straight,
                                     u_turn=self.stair_u_turn,
                                     l_turn=self.stair_l_turn)
        self.gsm = SimpleNamespace(place=self.gsm_place)
        self.ramp = SimpleNamespace(straight=self.ramp_straight)
        self.railing = SimpleNamespace(segment=self.railing_segment)
        self.zone = SimpleNamespace(polygon=self.zone_polygon)
        self.grid = SimpleNamespace(line=self.grid_line, orthogonal=self.grid_orthogonal)
        self.surface = SimpleNamespace(define=self.surface_define)

    # -- shared validation -------------------------------------------------
    def _v2(self):
        self.source_version = 2

    def _limit(self):
        return 256 if self.source_version >= 2 else 32

    def _story(self, story):
        return self.ctx.story_id if story is None else story

    def surface_define(self, *, name, color, transparency=0):
        """Declare a named RGB/transparency surface before referencing it as material."""
        self._v2()
        if not isinstance(name, str):
            raise ValueError('surface name must be a string')
        name = name.strip()
        if not name or len(name.encode()) > 256:
            raise ValueError('surface name must contain 1-256 UTF-8 bytes')
        if not isinstance(color, (list, tuple)) or len(color) != 3:
            raise ValueError('color must be an (r, g, b) triple')
        rgb = []
        for channel in color:
            if (not isinstance(channel, int) or isinstance(channel, bool)
                    or not 0 <= channel <= 255):
                raise ValueError('color channels must be integers 0..255')
            rgb.append(channel)
        if (not isinstance(transparency, int) or isinstance(transparency, bool)
                or not 0 <= transparency <= 95):
            raise ValueError('transparency must be an integer 0..95')
        key = name.casefold()
        if key not in self._surface_ids:
            self._surface_ids[key] = self._next_surface_id
            self._next_surface_id += 1
        entry = self._surface_definitions.get(key)
        if entry is None:
            self._surface_definitions[key] = {
                'operation': 'upsert_surface', 'name': name,
                'color': rgb, 'transparency': transparency}
        else:
            entry['color'] = rgb
            entry['transparency'] = transparency
        return name

    def _surface_id_for(self, name):
        if not isinstance(name, str):
            raise ValueError('frame_material and panel_material must be surface names')
        key = name.strip().casefold()
        if key not in self._surface_ids:
            raise ValueError(
                'Unknown material; use a built-in name, a defined surface, or call proposal.surface.define() first')
        return self._surface_ids[key]

    def _geometry(self, key, story, layer, material, geometry):
        if not isinstance(key, str) or not KEY.fullmatch(key):
            raise ValueError('Use a stable ASCII output key of 1-64 characters')
        if (not isinstance(material, str) or not material.strip()
                or material.strip().casefold() not in self._surface_ids):
            raise ValueError(
                'Material must be a built-in name or a surface defined with proposal.surface.define()')
        story = self._story(story)
        if not isinstance(story, int) or not isinstance(layer, int):
            raise ValueError('Story and layer must be integers')
        if len(self.creates) >= self._limit() or any(c['name'] == key for c in self.creates):
            raise ValueError('Too many elements or duplicate key')
        self.creates.append({'name': key, 'story': story, 'layer': layer,
                             'material': material, 'geometry': geometry})
        return key

    def _positive(self, **values):
        for label, value in values.items():
            if not _finite(value) or value <= 0:
                raise ValueError(f'{label} must be finite and positive')

    # -- v1: concept masses ------------------------------------------------
    def rectangle(self, *, key, origin, width, depth, height, story=None, layer=0, material='concrete'):
        x, y = origin
        if width <= 0 or depth <= 0:
            raise ValueError('Rectangle dimensions must be positive')
        return self.polygon(key=key, outline=[(x, y), (x + width, y), (x + width, y + depth), (x, y + depth)],
                            height=height, story=story, layer=layer, material=material)

    def polygon(self, *, key, outline, height, holes=(), bottom_offset=0., story=None, layer=0, material='concrete'):
        if height <= 0 or not math.isfinite(height) or not math.isfinite(bottom_offset):
            raise ValueError('Height must be finite and positive; offset must be finite')
        return self._geometry(key, story, layer, material, {
            'type': 'concept_mass', 'outline': _points(outline),
            'holes': [_points(h) for h in holes], 'height': height,
            'bottom_offset': bottom_offset})

    # -- v2: architectural core -------------------------------------------
    def wall_segment(self, *, key, start, end, thickness, height, bottom_offset=0., arc=None, story=None, layer=0, material='concrete'):
        self._v2()
        self._positive(thickness=thickness, height=height)
        if not _finite(bottom_offset) or not (-100. <= bottom_offset <= 100.):
            raise ValueError('bottom_offset must be finite and within -100..=100 m')
        geom = {
            'type': 'wall', 'start': _point(start, 'start'), 'end': _point(end, 'end'),
            'thickness': thickness, 'height': height}
        if bottom_offset != 0.:
            geom['bottom_offset'] = float(bottom_offset)
        if arc is not None:
            geom['arc'] = _arc(arc)
        return self._geometry(key, story, layer, material, geom)

    def wall_arc(self, *, key, start, end, radius, clockwise=False, large_arc=False, thickness, height, bottom_offset=0., story=None, layer=0, material='white_plaster'):
        """Create a circular-arc wall (WallContour::Arc)."""
        return self.wall_segment(
            key=key, start=start, end=end, thickness=thickness, height=height,
            bottom_offset=bottom_offset,
            arc={'radius': radius, 'clockwise': clockwise, 'large_arc': large_arc},
            story=story, layer=layer, material=material)

    def wall_rectangle(self, *, key, origin, width, depth, thickness, height, story=None, layer=0, material='concrete'):
        x, y = origin
        self._positive(width=width, depth=depth)
        corners = [(x, y), (x + width, y), (x + width, y + depth), (x, y + depth)]
        keys = []
        for index in range(4):
            keys.append(self.wall_segment(key=f'{key}_{index + 1}', start=corners[index],
                                          end=corners[(index + 1) % 4], thickness=thickness,
                                          height=height, story=story, layer=layer, material=material))
        return tuple(keys)

    def slab_rectangle(self, *, key, origin, width, depth, thickness, elevation=None, top_offset=None, story=None, layer=0, material='concrete'):
        """Create a rectangular slab.

        top_offset (legacy alias: elevation) is the offset relative to the top
        face of the owning story. 相对所属楼层顶面偏移，首层传 0，二层传 0 不要叠楼层标高。
        Passing both top_offset and elevation with different values raises
        ValueError; equal values are accepted.
        """
        top_offset = _offset_alias(top_offset, elevation, 0., 'top_offset', 'elevation')
        x, y = origin
        self._positive(width=width, depth=depth, thickness=thickness)
        return self.slab_polygon(key=key, outline=[(x, y), (x + width, y), (x + width, y + depth), (x, y + depth)],
                                 thickness=thickness, top_offset=top_offset, story=story, layer=layer, material=material)

    def slab_polygon(self, *, key, outline, thickness, arcs=(), holes=(), elevation=None, top_offset=None, story=None, layer=0, material='concrete'):
        """Create a polygonal slab with optional perimeter arc edges.

        top_offset (legacy alias: elevation) is the offset relative to the top
        face of the owning story. 相对所属楼层顶面偏移，首层传 0，二层传 0 不要叠楼层标高。
        Passing both top_offset and elevation with different values raises
        ValueError; equal values are accepted.
        """
        self._v2()
        self._positive(thickness=thickness)
        top_offset = _offset_alias(top_offset, elevation, 0., 'top_offset', 'elevation')
        if not _finite(top_offset):
            raise ValueError('top_offset (alias: elevation) must be finite')
        pts = _points(outline)
        geom = {
            'type': 'slab', 'outline': pts,
            'holes': [_points(h) for h in holes], 'thickness': thickness,
            'elevation': top_offset}
        parsed_arcs = _arcs(arcs, len(pts))
        if parsed_arcs:
            geom['arcs'] = parsed_arcs
        return self._geometry(key, story, layer, material, geom)

    def _opening(self, kind, key, host, width, height, sill, center_offset, story, layer, material, joinery=None):
        self._v2()
        self._positive(width=width, height=height)
        if not _finite(sill) or not _finite(center_offset):
            raise ValueError('sill and center_offset must be finite')
        if not isinstance(host, str) or not KEY.fullmatch(host):
            raise ValueError('Opening host must be an earlier stable key')
        geom = {
            'type': 'opening', 'host': {'kind': 'temporary', 'value': host},
            'opening': kind, 'width': width, 'height': height, 'sill': sill,
            'offset': center_offset}
        if joinery is not None:
            geom['joinery'] = joinery
        return self._geometry(key, story, layer, material, geom)

    def opening_door(self, *, key, host, width=0.9, height=2.1, sill=0., center_offset=None, offset=None, door_style='single', story=None, layer=0, material='timber'):
        """Create a door opening in a host wall.

        center_offset (legacy alias: offset) is the distance from the wall
        reference-line start to the opening's centre, not its left edge.
        窗/门中心沿墙起点距离，不是左边缘。 The legal range is
        [width/2, wall_length - width/2]. Passing both names with different
        values raises ValueError; equal values are accepted.
        door_style accepts 'single' or 'double'.
        """
        if door_style not in ('single', 'double'):
            raise ValueError("door_style must be 'single' or 'double'")
        center_offset = _offset_alias(center_offset, offset, 0., 'center_offset', 'offset')
        joinery = {'door_style': 'double'} if door_style == 'double' else None
        return self._opening('door', key, host, width, height, sill, center_offset, story, layer, material, joinery=joinery)

    def opening_window(self, *, key, host, width=1.5, height=1.4, sill=0.9, center_offset=None, offset=None, story=None, layer=0, material='timber'):
        """Create a window opening in a host wall.

        center_offset (legacy alias: offset) is the distance from the wall
        reference-line start to the opening's centre, not its left edge.
        窗/门中心沿墙起点距离，不是左边缘。 The legal range is
        [width/2, wall_length - width/2]. Passing both names with different
        values raises ValueError; equal values are accepted.
        """
        center_offset = _offset_alias(center_offset, offset, 0., 'center_offset', 'offset')
        return self._opening('window', key, host, width, height, sill, center_offset, story, layer, material)

    def opening_wall_void(self, *, key, host, width, height, sill, center_offset,
                          story=None, layer=0, material='white_plaster'):
        """Cut a clean rectangular through-opening in a host wall with no frame, leaf or pane."""
        return self._opening('void', key, host, width, height, sill, center_offset,
                             story, layer, material)

    def opening_void(self, *, key, position, width=1.0, height=None, depth=0.5, rotation_degrees=0., orientation='horizontal', shape='rectangular', diameter=None, segments=24, host_element_id=None, story=None, layer=0, material='concrete'):
        """Create a generic frameless VoidOpening (e.g. solarium framing aperture)."""
        self._v2()
        try:
            px, py, pz = position
        except (TypeError, ValueError):
            raise ValueError('position must be an (x, y, z) tuple')
        if not all(_finite(v) for v in (px, py, pz, depth, rotation_degrees)):
            raise ValueError('VoidOpening coordinates, depth and rotation must be finite')
        if orientation not in ('horizontal', 'vertical'):
            raise ValueError("orientation must be 'horizontal' or 'vertical'")
        self._positive(depth=depth)
        if shape == 'rectangular':
            h = width if height is None else height
            self._positive(width=width, height=h)
            profile = {'kind': 'rectangular', 'width_m': float(width), 'height_m': float(h)}
        elif shape == 'circular':
            d = width if diameter is None else diameter
            self._positive(diameter=d)
            if not isinstance(segments, int) or not 8 <= segments <= 64:
                raise ValueError('segments must be an integer between 8 and 64')
            profile = {'kind': 'circular', 'diameter_m': float(d), 'segments': segments}
        else:
            raise ValueError("shape must be 'rectangular' or 'circular'")
        spec = {
            'position': [float(px), float(py), float(pz)],
            'rotation_degrees': float(rotation_degrees),
            'extrusion_length_m': float(depth),
            'orientation': orientation,
            'profile': profile,
        }
        if host_element_id is not None:
            if not isinstance(host_element_id, int) or host_element_id <= 0:
                raise ValueError('host_element_id must be a positive integer element id')
            spec['host_element_id'] = host_element_id
        return self._geometry(key, story, layer, material, {'type': 'void_opening', 'spec': spec})

    def opening_corner_window(self, *, key, corner, wing1_angle_degrees=0., wing2_angle_degrees=90., wing1_length_m=1.5, wing2_length_m=1.5, height_m=1.5, sill_height_m=0.9, frame_width_m=0.06, frame_depth_m=0.14, glass_thickness_m=0.02, corner_post=True, story=None, layer=0, material='timber'):
        """Create a native CornerWindow at the intersection of two wall wings."""
        self._v2()
        self._positive(wing1_length_m=wing1_length_m, wing2_length_m=wing2_length_m,
                       height_m=height_m, frame_width_m=frame_width_m,
                       frame_depth_m=frame_depth_m, glass_thickness_m=glass_thickness_m)
        if not _finite(wing1_angle_degrees) or not _finite(wing2_angle_degrees) or not _finite(sill_height_m) or sill_height_m < 0:
            raise ValueError('CornerWindow angles must be finite and sill_height_m >= 0')
        return self._geometry(key, story, layer, material, {
            'type': 'corner_window', 'spec': {
                'corner': _point(corner, 'corner'),
                'wing1_angle_degrees': float(wing1_angle_degrees),
                'wing2_angle_degrees': float(wing2_angle_degrees),
                'wing1_length_m': float(wing1_length_m),
                'wing2_length_m': float(wing2_length_m),
                'height_m': float(height_m),
                'sill_height_m': float(sill_height_m),
                'frame_width_m': float(frame_width_m),
                'frame_depth_m': float(frame_depth_m),
                'glass_thickness_m': float(glass_thickness_m),
                'corner_post': bool(corner_post),
            }})

    def column_rectangular(self, *, key, center, width, depth, height, bottom_offset=0., axis_rotation_degrees=0., story=None, layer=0, material='concrete'):
        self._v2()
        self._positive(width=width, depth=depth, height=height)
        return self._geometry(key, story, layer, material, {
            'type': 'column', 'center': _point(center, 'center'),
            'section': {'section': 'rectangular', 'width': width, 'depth': depth},
            'height': height, 'bottom_offset': bottom_offset,
            'axis_rotation_degrees': axis_rotation_degrees})

    def column_circular(self, *, key, center, diameter, height, bottom_offset=0., story=None, layer=0, material='concrete'):
        self._v2()
        self._positive(diameter=diameter, height=height)
        return self._geometry(key, story, layer, material, {
            'type': 'column', 'center': _point(center, 'center'),
            'section': {'section': 'circular', 'diameter': diameter},
            'height': height, 'bottom_offset': bottom_offset,
            'axis_rotation_degrees': 0.})

    def beam_segment(self, *, key, start, end, width, height, top_offset=0., slant_angle_degrees=0., arc=None, story=None, layer=0, material='concrete'):
        self._v2()
        self._positive(width=width, height=height)
        geom = {
            'type': 'beam', 'start': _point(start, 'start'), 'end': _point(end, 'end'),
            'width': width, 'height': height, 'top_offset': top_offset,
            'slant_angle_degrees': slant_angle_degrees}
        if arc is not None:
            geom['arc'] = _arc(arc)
        return self._geometry(key, story, layer, material, geom)

    def beam_arc(self, *, key, start, end, radius, clockwise=False, large_arc=False, width, height, top_offset=0., story=None, layer=0, material='concrete'):
        """Create a curved horizontal beam (Beam.arc)."""
        return self.beam_segment(
            key=key, start=start, end=end, width=width, height=height,
            top_offset=top_offset, slant_angle_degrees=0.,
            arc={'radius': radius, 'clockwise': clockwise, 'large_arc': large_arc},
            story=story, layer=layer, material=material)

    def roof_rectangle(self, *, key, origin, width, depth, pitch_degrees, thickness=0.2, rise_left=True, pivot_offset=0., story=None, layer=0, material='timber'):
        x, y = origin
        self._positive(width=width, depth=depth, thickness=thickness)
        return self.roof_polygon(key=key, outline=[(x, y), (x + width, y), (x + width, y + depth), (x, y + depth)],
                                 pivot_start=(x, y + depth / 2), pivot_end=(x + width, y + depth / 2),
                                 rise_left=rise_left, pitch_degrees=pitch_degrees, thickness=thickness,
                                 pivot_offset=pivot_offset, story=story, layer=layer, material=material)

    def roof_polygon(self, *, key, outline, pivot_start, pivot_end, rise_left, pitch_degrees, thickness=0.2, pivot_offset=0., holes=(), story=None, layer=0, material='timber'):
        self._v2()
        self._positive(thickness=thickness)
        if not _finite(pitch_degrees) or not _finite(pivot_offset):
            raise ValueError('pitch and pivot offset must be finite')
        return self._geometry(key, story, layer, material, {
            'type': 'roof', 'outline': _points(outline), 'holes': [_points(h) for h in holes],
            'pivot_start': _point(pivot_start, 'pivot_start'),
            'pivot_end': _point(pivot_end, 'pivot_end'), 'rise_left': bool(rise_left),
            'pitch_degrees': pitch_degrees, 'thickness': thickness,
            'pivot_offset': pivot_offset})

    def curtain_wall_segment(self, *, key, start, end, height, bottom_offset=0., column_count=3, row_count=2, story=None, layer=0, material='concrete', frame_material=None, panel_material=None):
        self._v2()
        self._positive(height=height)
        frame = {'width_m': 0.06, 'depth_m': 0.15}
        spec = {
            'start': _point(start, 'start'), 'end': _point(end, 'end'),
            'bottom_offset': bottom_offset, 'height': height,
            'column_count': column_count, 'row_count': row_count,
            'boundary_frame': frame, 'mullion': {'width_m': 0.05, 'depth_m': 0.12},
            'transom': {'width_m': 0.05, 'depth_m': 0.12}, 'panel_thickness_m': 0.006}
        if frame_material is not None:
            spec['frame_surface'] = self._surface_id_for(frame_material)
        if panel_material is not None:
            spec['panel_surface'] = self._surface_id_for(panel_material)
        return self._geometry(key, story, layer, material,
                              {'type': 'curtain_wall', 'spec': spec})

    def curtain_wall_arc(self, *, key, start, end, radius, clockwise=False, large_arc=False,
                         height, bottom_offset=0., column_count=8, row_count=1,
                         frame_material='black_iron', panel_material='glass',
                         story=None, layer=0, material='concrete'):
        """True circular-arc curtain wall; frame and glass use separate surfaces."""
        self._v2()
        self._positive(height=height, radius=radius)
        spec = {
            'start': _point(start, 'start'), 'end': _point(end, 'end'),
            'bottom_offset': bottom_offset, 'height': height,
            'column_count': column_count, 'row_count': row_count,
            'boundary_frame': {'width_m': 0.06, 'depth_m': 0.15},
            'mullion': {'width_m': 0.05, 'depth_m': 0.12},
            'transom': {'width_m': 0.05, 'depth_m': 0.12},
            'panel_thickness_m': 0.006,
            'arc': {'radius': float(radius), 'clockwise': bool(clockwise),
                    'large_arc': bool(large_arc)}}
        if frame_material is not None:
            spec['frame_surface'] = self._surface_id_for(frame_material)
        if panel_material is not None:
            spec['panel_surface'] = self._surface_id_for(panel_material)
        return self._geometry(key, story, layer, material,
                              {'type': 'curtain_wall', 'spec': spec})

    def stair_straight(self, *, key, start, end, width, total_rise, risers=18, slab_thickness=0.1, handrail_height=1.0, story=None, layer=0, material='concrete'):
        self._v2()
        self._positive(width=width, total_rise=total_rise)
        if not isinstance(risers, int) or not 1 <= risers <= 256:
            raise ValueError('risers must be an integer between 1 and 256')
        return self._geometry(key, story, layer, material, {
            'type': 'stair', 'start': _point(start, 'start'), 'end': _point(end, 'end'),
            'width': width, 'total_rise': total_rise, 'risers': risers,
            'slab_thickness': slab_thickness, 'handrail_height': handrail_height})

    def _stair_turn(self, kind, *, key, start, end, width, total_rise, risers=18,
                    slab_thickness=0.1, handrail_height=1.0, story=None,
                    layer=0, material='concrete'):
        """Native two-flight stair. start/end are opposite bounding-rectangle
        corners (axis-aligned), width is the flight width."""
        self._v2()
        self._positive(width=width, total_rise=total_rise,
                       slab_thickness=slab_thickness, handrail_height=handrail_height)
        if not isinstance(risers, int) or isinstance(risers, bool) or not 1 <= risers <= 256:
            raise ValueError('risers must be an integer between 1 and 256')
        return self._geometry(key, story, layer, material, {
            'type': 'stair', 'kind': kind,
            'start': _point(start, 'start'), 'end': _point(end, 'end'),
            'width': width, 'total_rise': total_rise, 'risers': risers,
            'slab_thickness': slab_thickness, 'handrail_height': handrail_height})

    def stair_u_turn(self, *, key, start, end, width, total_rise, risers=18,
                     slab_thickness=0.1, handrail_height=1.0, story=None,
                     layer=0, material='concrete'):
        """Native U-shaped two-flight stair (180 degree return)."""
        return self._stair_turn('u_turn', key=key, start=start, end=end,
                                width=width, total_rise=total_rise, risers=risers,
                                slab_thickness=slab_thickness,
                                handrail_height=handrail_height,
                                story=story, layer=layer, material=material)

    def stair_l_turn(self, *, key, start, end, width, total_rise, risers=18,
                     slab_thickness=0.1, handrail_height=1.0, story=None,
                     layer=0, material='concrete'):
        """Native L-shaped two-flight stair (90 degree return)."""
        return self._stair_turn('l_turn', key=key, start=start, end=end,
                                width=width, total_rise=total_rise, risers=risers,
                                slab_thickness=slab_thickness,
                                handrail_height=handrail_height,
                                story=story, layer=layer, material=material)

    def gsm_place(self, *, key, library_path, object_name=None, position=(0., 0.),
                  rotation_degrees=0., parameters=None, story=None, layer=0,
                  material='concrete', bottom_offset=0.):
        """Place a standard HSF object folder (or library root object) natively.

        The folder is read by the Rust HSF reader; no converter or Archicad
        installation is used, and the definition is frozen into the project.
        """
        self._v2()
        try:
            library_path = os.fspath(library_path)
        except TypeError:
            raise ValueError('library_path must be an absolute path')
        if not isinstance(library_path, str) or not library_path.strip():
            raise ValueError('library_path must be a non-empty path string')
        if not os.path.isabs(library_path):
            raise ValueError('library_path must be an absolute path')
        if object_name is None:
            object_name = os.path.basename(os.path.normpath(library_path))
        if not isinstance(object_name, str) or not object_name.strip():
            raise ValueError('object_name must be a non-empty string')
        if not _finite(rotation_degrees) or not _finite(bottom_offset):
            raise ValueError('rotation_degrees and bottom_offset must be finite')
        if parameters is None:
            parameters = {}
        if not isinstance(parameters, dict):
            raise ValueError('parameters must be a name -> number mapping')
        clean_parameters = {}
        for name, value in parameters.items():
            if not isinstance(name, str) or not name:
                raise ValueError('parameter names must be non-empty strings')
            if isinstance(value, bool) or not _finite(value):
                raise ValueError(f'parameter {name!r} must be a finite number')
            clean_parameters[name] = float(value)
        instance = {
            'library_path': library_path,
            'object_name': object_name,
            'parameters': clean_parameters,
            'position': _point(position, 'position'),
            'rotation_degrees': float(rotation_degrees),
            'bottom_offset': float(bottom_offset),
        }
        return self._geometry(key, story, layer, material, {
            'type': 'gsm_object', 'instance': instance})

    def ramp_straight(self, *, key, start, end, width, total_rise, bottom_offset=0.,
                      slab_thickness=0.18, side_wall_height=0.,
                      side_wall_thickness=0.10, story=None, layer=0,
                      material='white_plaster'):
        """Create one native straight Ramp (optionally with integral side walls)."""
        self._v2()
        self._positive(width=width, slab_thickness=slab_thickness,
                       side_wall_thickness=side_wall_thickness)
        if not all(_finite(value) for value in
                   (total_rise, bottom_offset, side_wall_height)):
            raise ValueError('ramp rise and offsets must be finite')
        if total_rise < 0. or bottom_offset < -100. or bottom_offset > 100.:
            raise ValueError('total_rise must be >= 0 and bottom_offset within -100..100')
        if side_wall_height < 0. or side_wall_height > 5.:
            raise ValueError('side_wall_height must be within 0..5 m')
        if total_rise > 0. and total_rise + 1e-9 < slab_thickness:
            raise ValueError('positive total_rise must be at least slab_thickness')
        return self._geometry(key, story, layer, material, {
            'type': 'ramp', 'start': _point(start, 'start'), 'end': _point(end, 'end'),
            'width': float(width), 'bottom_offset': float(bottom_offset),
            'total_rise': float(total_rise), 'slab_thickness': float(slab_thickness),
            'side_wall_height': float(side_wall_height),
            'side_wall_thickness': float(side_wall_thickness)})

    def railing_segment(self, *, key, start, end, height=1.0, bottom_offset=0., post_spacing=1.0, post_width=0.06, post_depth=0.06, rail_width=0.06, rail_height=0.05, rail_top_heights=(), story=None, layer=0, material='white_plaster'):
        """Create a native straight Railing segment along start -> end."""
        self._v2()
        self._positive(height=height, post_spacing=post_spacing, post_width=post_width,
                       post_depth=post_depth, rail_width=rail_width, rail_height=rail_height)
        if not _finite(bottom_offset):
            raise ValueError('bottom_offset must be finite')
        top_heights = [float(h) for h in rail_top_heights]
        if any(not _finite(h) or h <= 0 for h in top_heights):
            raise ValueError('rail_top_heights entries must be finite and positive')
        return self._geometry(key, story, layer, material, {
            'type': 'railing', 'spec': {
                'start': _point(start, 'start'), 'end': _point(end, 'end'),
                'bottom_offset': float(bottom_offset),
                'height': float(height),
                'post_spacing': float(post_spacing),
                'post_width': float(post_width),
                'post_depth': float(post_depth),
                'rail_width': float(rail_width),
                'rail_height': float(rail_height),
                'rail_top_heights': top_heights,
            }})

    def zone_polygon(self, *, key, outline, space_name, purpose='', height=3.0, bottom_offset=0., holes=(), story=None, layer=0, material='concrete'):
        self._v2()
        self._positive(height=height)
        if not isinstance(space_name, str) or not space_name.strip() or len(space_name) > 256:
            raise ValueError('space_name must be a non-empty string of at most 256 characters')
        return self._geometry(key, story, layer, material, {
            'type': 'zone', 'space_name': space_name, 'purpose': purpose,
            'outline': _points(outline), 'holes': [_points(h) for h in holes],
            'height': height, 'bottom_offset': bottom_offset})

    # -- structural grid and exact intersection lookup ---------------------
    def grid_line(self, *, key, start, end, marker=None, label=None,
                  marker_start=True, marker_end=True, radius_m=0.3,
                  text_height_m=0.25, line_pattern='dash_dot',
                  line_rgb=(40, 40, 40), line_width_mm=0.13,
                  story=None, layer=0, material='plaster'):
        """Create one native GridElement. ``marker`` is an alias for ``label``."""
        self._v2()
        if label is None:
            label = marker
        elif marker is not None and str(marker) != str(label):
            raise ValueError('marker is an alias of label; pass only one value')
        if not isinstance(label, str) or not label.strip():
            raise ValueError('grid label must be a non-empty string')
        if len(label) > 32 or len(label.encode()) > 128 or any(
                ord(ch) < 32 or ch in '\u2028\u2029' for ch in label):
            raise ValueError('grid label must be a single visible line of at most 32 characters and 128 UTF-8 bytes')
        self._positive(radius_m=radius_m, text_height_m=text_height_m)
        if not isinstance(marker_start, bool) or not isinstance(marker_end, bool):
            raise ValueError('marker_start and marker_end must be bool')
        if line_pattern not in ('solid', 'dash_dot'):
            raise ValueError("line_pattern must be 'solid' or 'dash_dot'")
        if not _finite(line_width_mm) or not 0. <= line_width_mm <= 100.:
            raise ValueError('line_width_mm must be finite and within 0..=100')
        try:
            rgb = list(line_rgb)
        except TypeError:
            raise ValueError('line_rgb must contain three integers 0..255')
        if len(rgb) != 3 or any(not isinstance(v, int) or isinstance(v, bool) or not 0 <= v <= 255 for v in rgb):
            raise ValueError('line_rgb must contain three integers 0..255')
        spec = {
            'start': _point(start, 'start'), 'end': _point(end, 'end'),
            'label': label, 'marker_start': marker_start, 'marker_end': marker_end,
            'radius_m': float(radius_m), 'text_height_m': float(text_height_m),
            'line_pattern': line_pattern,
        }
        return self._geometry(key, story, layer, material, {
            'type': 'grid_element', 'spec': spec,
            'style': {'line_rgb': rgb, 'line_width_mm': float(line_width_mm)}})

    def grid_orthogonal(self, *, xs, ys, x_labels=None, y_labels=None, margin=1.5,
                        key_prefix='grid', line_pattern='dash_dot',
                        line_rgb=(40, 40, 40), line_width_mm=0.13,
                        radius_m=0.3, text_height_m=0.25,
                        marker_start=True, marker_end=True,
                        story=None, layer=0, material='plaster'):
        """Create orthogonal X/Y GridElements; return ``grid.point(x_label, y_label)``."""
        xs = tuple(float(v) for v in xs)
        ys = tuple(float(v) for v in ys)
        if not xs or not ys:
            raise ValueError('orthogonal grid requires at least one X and one Y value')
        if any(not _finite(v) for v in xs + ys):
            raise ValueError('grid coordinates must be finite')
        if len(set(xs)) != len(xs) or len(set(ys)) != len(ys):
            raise ValueError('grid coordinates must be unique')
        if not _finite(margin) or margin < 0.:
            raise ValueError('grid margin must be finite and non-negative')
        x_labels = list(x_labels) if x_labels is not None else [self._grid_label(i) for i in range(len(xs))]
        y_labels = list(y_labels) if y_labels is not None else [str(i + 1) for i in range(len(ys))]
        if len(x_labels) != len(xs) or len(y_labels) != len(ys):
            raise ValueError('grid label counts must match xs and ys')
        x_labels = [str(v) for v in x_labels]
        y_labels = [str(v) for v in y_labels]
        if len(set(x_labels)) != len(x_labels) or len(set(y_labels)) != len(y_labels):
            raise ValueError('grid labels must be unique within each direction')
        if not isinstance(key_prefix, str) or not re.fullmatch(r'[A-Za-z][A-Za-z0-9_-]{0,40}', key_prefix):
            raise ValueError('key_prefix must start with a letter and be at most 41 characters')
        xmin, xmax, ymin, ymax = min(xs), max(xs), min(ys), max(ys)
        for index, (x, label) in enumerate(zip(xs, x_labels)):
            self.grid_line(
                key=f'{key_prefix}_x_{index + 1}', start=(x, ymin - margin),
                end=(x, ymax + margin), label=label,
                marker_start=marker_start, marker_end=marker_end,
                radius_m=radius_m, text_height_m=text_height_m,
                line_pattern=line_pattern, line_rgb=line_rgb,
                line_width_mm=line_width_mm, story=story, layer=layer,
                material=material)
        for index, (y, label) in enumerate(zip(ys, y_labels)):
            self.grid_line(
                key=f'{key_prefix}_y_{index + 1}', start=(xmin - margin, y),
                end=(xmax + margin, y), label=label,
                marker_start=marker_start, marker_end=marker_end,
                radius_m=radius_m, text_height_m=text_height_m,
                line_pattern=line_pattern, line_rgb=line_rgb,
                line_width_mm=line_width_mm, story=story, layer=layer,
                material=material)
        return GridOrthogonal(xs, ys, x_labels, y_labels)

    @staticmethod
    def _grid_label(index):
        """A, B, ... Z, AA, AB ... for default X-axis labels."""
        label = ''
        value = index + 1
        while value:
            value, remainder = divmod(value - 1, 26)
            label = chr(65 + remainder) + label
        return label

    # -- controlled re-run -------------------------------------------------
    def set_base_run(self, run_id, preserve_user_modified=False, remove_obsolete=False):
        if not isinstance(run_id, str) or not re.fullmatch(r'[0-9a-f]{64}', run_id):
            raise ValueError('base run_id must be 64 lowercase hexadecimal characters')
        self._v2()
        self.base_run_id = run_id
        self.update_policy = {'conflict': 'preserve_user_modified' if preserve_user_modified else 'reject_user_modified',
                              'remove_obsolete': bool(remove_obsolete)}
        return self

    def declare_assumption(self, text):
        if not isinstance(text, str) or len(text.encode()) > 512 or len(self.assumptions) >= 16:
            raise ValueError('Assumptions exceed the bounded declaration limit')
        self.assumptions.append(text)

    def artifact(self):
        if not self.creates and not (self.base_run_id and self.update_policy and self.update_policy.get('remove_obsolete')):
            raise ValueError('Script must produce at least one element')
        # Surface declarations are always emitted first and use the shared
        # upsert_surface edit, including in v2 controlled re-runs.
        return {'version': 1, 'creates': self.creates,
                'edits': list(self._surface_definitions.values())}
