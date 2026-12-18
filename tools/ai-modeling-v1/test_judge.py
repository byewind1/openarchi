"""Adversarial judge checks. Synthetic JSON is never credited as AI/model evidence."""
import copy
import unittest
from judge import assess
from spec import TASKS, SAFETY, expected


def synthetic(project, stage):
    spec = expected(project, stage)
    document = {"stories": [{"id": i, "name": f"Level {i}", "elevation": z}
                             for i, z in enumerate(spec["stories"])],
                "elements": [], "next_id": len(spec["elements"]) + 1,
                "_openarchi_document_id": "synthetic-not-a-project-result"}
    ids = {name: i + 1 for i, name in enumerate(spec["elements"])}
    for role, wanted in spec["elements"].items():
        item = {"id": ids[role], "name": role, "layer": 0, "material": "Concrete",
                "story": wanted["story"], "shape": copy.deepcopy(wanted["shape"])}
        if "host_role" in wanted:
            item["shape"]["host_wall"] = ids[wanted["host_role"]]
        if "outline" in wanted:
            points = wanted["outline"]
            item["shape"].update(min=points[0], max=points[2])
            item["slab_contour"] = {"points": points, "elevation": wanted["elevation"],
                                    "holes": [{"points": h} for h in wanted["holes"]]}
        document["elements"].append(item)
    return document


def element(document, role):
    return next(e for e in document["elements"] if e["name"] == role)


class JudgeTests(unittest.TestCase):
    def test_all_stage_expectations_and_cardinality(self):
        self.assertEqual(len(TASKS), 12)
        self.assertEqual(sum(t["repetitions"] for t in TASKS), 36)
        self.assertEqual(len(SAFETY), 6)
        for project in ("P1", "P2", "P3"):
            for stage in range(4):
                result = assess(project, stage, synthetic(project, stage))
                self.assertTrue(result["success"], result)

    def reject(self, project, stage, mutation):
        doc = synthetic(project, stage)
        mutation(doc)
        self.assertFalse(assess(project, stage, doc)["success"])

    def test_wrong_dimension(self):
        self.reject("P1", 0, lambda d: element(d, "P1.L0.south")["shape"].update(height=3.01))

    def test_wrong_story_or_elevation(self):
        self.reject("P2", 1, lambda d: element(d, "P2.L1.east").update(story=0))
        self.reject("P2", 1, lambda d: d["stories"][1].update(elevation=3.))

    def test_wrong_host(self):
        self.reject("P1", 0, lambda d: element(d, "P1.L0.door")["shape"].update(host_wall=2))

    def test_missing_extra_duplicate(self):
        self.reject("P3", 0, lambda d: d["elements"].pop())
        self.reject("P1", 0, lambda d: d["elements"].append(copy.deepcopy(d["elements"][0])))
        def extra(d):
            item = copy.deepcopy(d["elements"][0]);item.update(id=99, name="unexpected")
            d["elements"].append(item)
        self.reject("P1", 0, extra)

    def test_hole_stair_mismatch_and_invalid_number(self):
        self.reject("P3", 1, lambda d: element(d, "P3.L0.stair")["shape"]["spec"]["start"].update(y=3))
        self.reject("P1", 0, lambda d: element(d, "P1.L0.south")["shape"].update(height=float("nan")))

    def test_stair_uses_side_reference_and_exit_joins_upper_floor(self):
        doc = synthetic("P3", 0)
        stair = element(doc, "P3.L0.stair")
        derived = {"elements": [{"id": stair["id"], "bounds": {"min": [2., 3., -.12], "max": [6.8, 4.2, 4.]}}]}
        self.assertTrue(assess("P3", 0, doc, derived=derived)["checks"]["actual_derived_stair_projection"])
        # Wrong centre-line interpretation or a real out-of-hole projection
        # cannot be hidden by a correct parameter-only expectation.
        derived["elements"][0]["bounds"]["max"][1] = 4.6
        self.assertFalse(assess("P3", 0, doc, derived=derived)["checks"]["actual_derived_stair_projection"])
        hole = element(doc, "P3.L1.slab")["slab_contour"]["holes"][0]["points"]
        for p in hole:
            if p["x"] == 6.8:
                p["x"] = 7.
        self.assertFalse(assess("P3", 0, doc)["success"])

    def test_p2_actual_world_elevations_reject_stale_derived_geometry(self):
        doc = synthetic("P2", 1)
        rows = []
        for e in doc["elements"]:
            if e["shape"]["kind"] == "Wall":
                bounds = (0., 3.3) if e["story"] == 0 else (3.3, 6.3)
            elif e["shape"]["kind"] == "Slab":
                bounds = (-.2, 0.) if e["story"] == 0 else (3.1, 3.3)
            elif e["shape"]["opening"] == "Door":
                bounds = (0., 2.1) if e["story"] == 0 else (3.3, 5.4)
            else:
                bounds = (.9, 2.1) if e["story"] == 0 else (4.2, 5.4)
            rows.append({"id": e["id"], "bounds": {"min": [0., 0., bounds[0]], "max": [1., 1., bounds[1]]}})
        self.assertTrue(assess("P2", 1, doc, derived={"elements": rows})["success"])
        upper = element(doc, "P2.L1.east-window")["id"]
        stale = next(r for r in rows if r["id"] == upper)
        stale["bounds"]["min"][2] -= .3
        stale["bounds"]["max"][2] -= .3
        result = assess("P2", 1, doc, derived={"elements": rows})
        self.assertFalse(result["success"])
        self.assertFalse(result["checks"]["actual_world_elevations"])

    def test_hole_quantity_cannot_be_replaced_by_solid_bounding_box_volume(self):
        doc = synthetic("P3", 0)
        lower, upper = element(doc, "P3.L0.slab"), element(doc, "P3.L1.slab")
        rows = [{"id": lower["id"], "quantities": {"nominal": {"unit": "area_m2", "value": 80.}, "material_volume_m3": 16.}},
                {"id": upper["id"], "quantities": {"nominal": {"unit": "area_m2", "value": 71.5}, "material_volume_m3": 14.3}}]
        result = assess("P3", 0, doc, derived={"elements": rows})
        self.assertTrue(result["checks"]["actual_net_area_material_and_hosted_void_volumes"])
        rows[1]["quantities"]["material_volume_m3"] = 16.
        result = assess("P3", 0, doc, derived={"elements": rows})
        self.assertFalse(result["checks"]["actual_net_area_material_and_hosted_void_volumes"])
        rows[1]["quantities"]["material_volume_m3"] = None
        self.assertFalse(assess("P3", 0, doc, derived={"elements": rows})["checks"]["actual_net_area_material_and_hosted_void_volumes"])

    def test_unrelated_metadata_and_recreated_identity(self):
        before = synthetic("P1", 1)
        after = synthetic("P1", 2)
        self.assertTrue(assess("P1", 2, after, before, 1)["success"])
        element(after, "P1.L0.west")["renovation"] = "Demolished"
        self.assertFalse(assess("P1", 2, after, before, 1)["success"])
        after = synthetic("P1", 2)
        element(after, "P1.L0.east-window")["id"] = 100
        self.assertFalse(assess("P1", 2, after, before, 1)["success"])

    def test_declared_tolerance_and_ring_equivalence(self):
        doc = synthetic("P1", 0)
        element(doc, "P1.L0.south")["shape"]["height"] += .00009
        slab = element(doc, "P1.L0.slab")["slab_contour"]
        slab["points"] = list(reversed(slab["points"][1:] + slab["points"][:1]))
        self.assertTrue(assess("P1", 0, doc)["success"])
        element(doc, "P1.L0.south")["shape"]["height"] += .00002
        self.assertFalse(assess("P1", 0, doc)["success"])

    def test_reopen_final_requires_no_residual_edit(self):
        before = synthetic("P3", 2)
        after = copy.deepcopy(before)
        after["_openarchi_save_id"] = "next-save"
        self.assertTrue(assess("P3", 3, after, before, 2)["success"])
        element(after, "P3.L0.stair")["shape"]["spec"]["handrail_height"] = 1.1
        self.assertFalse(assess("P3", 3, after, before, 2)["success"])


if __name__ == "__main__":
    unittest.main()
