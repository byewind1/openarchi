import importlib.util
from pathlib import Path
import unittest

spec = importlib.util.spec_from_file_location('gsm_compare', Path(__file__).with_name('gsm_reference_compare.py'))
compare = importlib.util.module_from_spec(spec)
spec.loader.exec_module(compare)


class ReferenceGeometryChecks(unittest.TestCase):
    def test_plane_rounding_buckets_match_but_distinct_planes_stay_separate(self):
        a={(0., 0.13052619, 0.99144486, 1.): .13}
        b={(0., 0.13052620, 0.99144486, 1.): .13}
        self.assertEqual(compare.plane_area_error(a,b),0.)
        displaced={(0., 0.13052620, 0.99144486, 1.001): .13}
        self.assertAlmostEqual(compare.plane_area_error(a,displaced),.13)

    def test_holes_reduce_area_and_do_not_become_surface(self):
        outer = [(0., 0., 0.), (3., 0., 0.), (3., 3., 0.), (0., 3., 0.)]
        inner = [(1., 1., 0.), (1., 2., 0.), (2., 2., 0.), (2., 1., 0.)]
        face = [outer, inner]
        self.assertAlmostEqual(compare.metrics([face])['area'], 8.)
        self.assertAlmostEqual(compare.face_distance((1.5, 1.5, 0.), face), .5)
        self.assertEqual(compare.face_distance((1., 1., 0.), face), 0.)

    def test_interior_triangulation_vertex_is_not_a_geometry_error(self):
        p = [(0., 0., 0.), (2., 0., 0.), (2., 2., 0.), (0., 2., 0.)]
        reference = {'units': 'meter', 'items': [{'vertices': [dict(zip(('x','y','z'), v)) for v in p], 'polygons': [{'vertexIndices': [1,2,3,4]}]}]}
        triangles = [[(1.,1.,0.), a, b] for a, b in zip(p, p[1:]+p[:1])]
        result = compare.compare(reference, {'triangles_m': triangles}, .001)
        self.assertEqual(result['status'], 'pass')
        self.assertGreater(result['vertex_error_m'], 1.)
        self.assertEqual(result['surface_error_m'], 0.)
        wrong = compare.compare(reference, {'triangles_m': triangles[:-1]}, .001)
        self.assertEqual(wrong['status'], 'fail')


if __name__ == '__main__':
    unittest.main()
