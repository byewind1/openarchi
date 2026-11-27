"""Independent numerical checks against explicitly supplied private SDK evidence.

No resources are bundled, modified, or evaluated by this script. Vertex-set
distance is diagnostic: a legitimate triangulation may add interior points.
Acceptance checks vertex-to-surface distance in both directions, signed face
areas (including holes), per-plane areas, volume and bounds. This is a finite
numerical check, not a general continuous Hausdorff-distance proof.
"""
import argparse
from collections import defaultdict
import hashlib
import json
import math
from pathlib import Path


def read_reference(path):
    data = json.loads(Path(path).read_text())
    assert data['ok'], data
    if 'originalResult' in data['data']:
        assert data['data']['resultComplete'] and not data['data']['outcomeUnknown']
        data = data['data']['originalResult']
    assert data['ok'] and not data['data']['hasMore']
    return data['data']


def sub(a, b):
    return tuple(x-y for x, y in zip(a, b))


def dot(a, b):
    return sum(x*y for x, y in zip(a, b))


def cross(a, b):
    return (a[1]*b[2]-a[2]*b[1], a[2]*b[0]-a[0]*b[2], a[0]*b[1]-a[1]*b[0])


def norm(a):
    return math.sqrt(dot(a, a))


def metrics(faces):
    planes = defaultdict(float)
    volume = area = 0.0
    vertices = set()
    for face in faces:
        rings = face_rings(face)
        for ring in rings:
            vertices.update(ring)
        # Newell's signed area vector handles concave planar polygons without
        # counting the overlapping outside area of an unsigned triangle fan.
        n = [0., 0., 0.]
        for ring in rings:
            for a, b in zip(ring, ring[1:]+ring[:1]):
                n[0] += (a[1]-b[1])*(a[2]+b[2])
                n[1] += (a[2]-b[2])*(a[0]+b[0])
                n[2] += (a[0]-b[0])*(a[1]+b[1])
        length = norm(n)
        if length < 1e-14:
            continue
        normal = tuple(v/length for v in n)
        origin = rings[0][0]
        assert all(abs(dot(normal, sub(p, origin))) < 1e-7 for ring in rings for p in ring)
        key = tuple(round(v, 8) for v in (*normal, dot(normal, origin)))
        planes[key] += length/2
        area += length/2
        for ring in rings:
            for j in range(1, len(ring)-1):
                volume += dot(ring[0], cross(ring[j], ring[j+1]))/6
    bounds = [[f(p[i] for p in vertices) for i in range(3)] for f in (min, max)]
    return {'vertices': vertices, 'planes': planes, 'volume': volume, 'area': area, 'bounds': bounds}


def face_rings(face):
    return [face] if isinstance(face[0][0], (int, float)) else face


def segment_distance(p, a, b):
    direction = sub(b, a)
    length = dot(direction, direction)
    t = max(0., min(1., dot(sub(p, a), direction)/length)) if length else 0.
    return norm(sub(p, tuple(x+t*d for x, d in zip(a, direction))))


def ring_location(p, ring):
    """-1 outside, 0 on the edge, +1 inside; orientation independent."""
    inside = False
    for a, b in zip(ring, ring[1:]+ring[:1]):
        if segment_distance(p, a, b) < 1e-10:
            return 0
        if (a[1] > p[1]) != (b[1] > p[1]):
            x = a[0]+(p[1]-a[1])*(b[0]-a[0])/(b[1]-a[1])
            if p[0] < x:
                inside = not inside
    return 1 if inside else -1


def face_distance(p, face):
    rings = face_rings(face)
    outer = rings[0]
    n = (0., 0., 0.)
    for a, b in zip(outer, outer[1:]+outer[:1]):
        c = cross(a, b)
        n = tuple(x+y for x, y in zip(n, c))
    length = norm(n)
    if length < 1e-14:
        return min(segment_distance(p, a, b) for ring in rings for a, b in zip(ring, ring[1:]+ring[:1]))
    n = tuple(x/length for x in n)
    height = dot(n, sub(p, outer[0]))
    q = tuple(x-height*y for x, y in zip(p, n))
    axis = max(range(3), key=lambda i: abs(n[i]))
    project = lambda v: tuple(x for i, x in enumerate(v) if i != axis)
    q2 = project(q)
    locations = [ring_location(q2, [project(v) for v in ring]) for ring in rings]
    if locations[0] >= 0 and all(x <= 0 for x in locations[1:]):
        return abs(height)
    return min(segment_distance(p, a, b) for ring in rings for a, b in zip(ring, ring[1:]+ring[:1]))


def plane_area_error(first, second):
    # Independently computed normals may straddle a decimal rounding bucket.
    # Match the actual plane equations before comparing accumulated face area.
    groups = []
    for plane, side, area in sorted([(k, 0, v) for k, v in first.items()]
                                    + [(k, 1, v) for k, v in second.items()]):
        match = next((g for g in groups if max(abs(a-b) for a, b in zip(plane, g[0])) <= 1e-7), None)
        if match is None:
            match = [plane, 0., 0.]
            groups.append(match)
        match[side+1] += area
    return max((abs(g[1]-g[2]) for g in groups), default=0.)


def compare(reference, evaluation, tolerance, area_tolerance=1e-8, volume_tolerance=1e-8):
    assert reference['units'] == 'meter'
    faces = []
    for body in reference['items']:
        vertices = [tuple(p[k] for k in ('x', 'y', 'z')) for p in body['vertices']]
        for polygon in body['polygons']:
            rings = [[]]
            for index in polygon['vertexIndices']:
                if index == 0:
                    assert rings[-1], 'Empty reference ring'
                    rings.append([])
                else:
                    assert 1 <= index <= len(vertices)
                    rings[-1].append(vertices[index-1])
            assert all(len(ring) >= 3 for ring in rings)
            faces.append(rings)
    a = metrics(faces)
    triangles = [[tuple(p) for p in t] for t in evaluation['triangles_m']]
    b = metrics(triangles)
    assert len(a['vertices']) * len(b['vertices']) <= 4_000_000, 'Use spatial indexing for larger references'
    vertex_error = max(max(min(math.dist(p, q) for q in other) for p in points)
                       for points, other in [(a['vertices'], b['vertices']), (b['vertices'], a['vertices'])])
    surface_error = max(max(min(face_distance(p, face) for face in other) for p in points)
                        for points, other in [(a['vertices'], triangles), (b['vertices'], faces)])
    bounds_error = max(abs(x-y) for x, y in zip(sum(a['bounds'], []), sum(b['bounds'], [])))
    plane_error = plane_area_error(a['planes'], b['planes'])
    result = {'status': 'pass' if surface_error <= tolerance and bounds_error <= tolerance
              and abs(a['volume']-b['volume']) < volume_tolerance and abs(a['area']-b['area']) < area_tolerance
              and plane_error < area_tolerance else 'fail',
              'length_tolerance_m': tolerance, 'area_tolerance_m2': area_tolerance, 'volume_tolerance_m3': volume_tolerance,
              'vertex_error_m': vertex_error, 'bounds_error_m': bounds_error,
              'surface_error_m': surface_error,
              'plane_area_error_m2': plane_error,
              'archicad': {k: a[k] for k in ('area', 'volume', 'bounds')},
              'openarchi': {k: b[k] for k in ('area', 'volume', 'bounds')},
              'appearance': 'unverified; this compares geometry only'}
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reference')
    parser.add_argument('evaluation')
    parser.add_argument('--key', default='evaluation')
    parser.add_argument('--tolerance-m', type=float, default=0.001)
    parser.add_argument('--area-tolerance-m2', type=float, default=1e-8)
    parser.add_argument('--volume-tolerance-m3', type=float, default=1e-8)
    parser.add_argument('--output', required=True)
    args = parser.parse_args()
    assert 0 < args.tolerance_m <= 0.001
    assert 0 < args.area_tolerance_m2 <= 1e-6 and 0 < args.volume_tolerance_m3 <= 1e-6
    report = compare(read_reference(args.reference), json.loads(Path(args.evaluation).read_text())[args.key], args.tolerance_m, args.area_tolerance_m2, args.volume_tolerance_m3)
    report['inputs'] = [{'path': p, 'sha256': hashlib.sha256(Path(p).read_bytes()).hexdigest()}
                        for p in (args.reference, args.evaluation)]
    Path(args.output).write_text(json.dumps(report, ensure_ascii=False, indent=2))
    print(json.dumps({k:report[k] for k in ('status', 'vertex_error_m', 'surface_error_m', 'plane_area_error_m2')}))
    raise SystemExit(0 if report['status'] == 'pass' else 1)


if __name__ == '__main__':
    main()
