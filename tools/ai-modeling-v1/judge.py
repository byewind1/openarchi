"""Read-only analytic task judge; never imports production model/generation code.

The caller supplies actual persisted JSON and the frozen baseline. Passing this
judge establishes model requirements only, not real-AI provenance or native UX.
"""
import argparse
import json
import math
from copy import deepcopy
from pathlib import Path
from spec import expected

LENGTH_ABS = .0001
LENGTH_REL = 1e-12
ENVELOPE_KEYS = {"_openarchi_document_id", "_openarchi_save_id"}


def close(a, b):
    return (isinstance(a, (int, float)) and not isinstance(a, bool)
            and math.isfinite(a) and abs(a - b) <= LENGTH_ABS + LENGTH_REL * abs(b))


def measure_close(a, b):
    return (isinstance(a, (int, float)) and not isinstance(a, bool)
            and math.isfinite(a) and abs(a - b) <= 1e-8 + 1e-10 * abs(b))


def ring_area(points):
    return abs(sum(a["x"] * b["y"] - b["x"] * a["y"] for a, b in zip(points, points[1:] + points[:1]))) / 2


def equal(a, b):
    if isinstance(b, dict):
        return isinstance(a, dict) and set(a) == set(b) and all(equal(a[k], v) for k, v in b.items())
    if isinstance(b, list):
        return isinstance(a, list) and len(a) == len(b) and all(equal(x, y) for x, y in zip(a, b))
    if isinstance(b, (int, float)) and not isinstance(b, bool):
        return close(a, b)
    return type(a) is type(b) and a == b


def ring_equal(actual, wanted):
    """Closed rectangular ring semantics independent of start vertex/winding."""
    if not isinstance(actual, list) or len(actual) != len(wanted):
        return False
    return any(all(equal(actual[(i + shift) % len(actual)], p) for i, p in enumerate(order))
               for order in (wanted, list(reversed(wanted))) for shift in range(len(actual)))


def slab_data(element):
    contour = element.get("slab_contour")
    if contour is None:
        shape = element["shape"]
        lo, hi = shape["min"], shape["max"]
        return [{"x": lo["x"], "y": lo["y"]}, {"x": hi["x"], "y": lo["y"]},
                {"x": hi["x"], "y": hi["y"]}, {"x": lo["x"], "y": hi["y"]}], [], 0.
    assert not any(contour.get("arcs", [])), "unexpected curved slab boundary"
    assert all(not any(h.get("arcs", [])) and not h.get("holes") for h in contour.get("holes", [])), "unexpected curved/nested hole"
    assert all(close(e.get("angle_degrees", 90), 90) for e in contour.get("edge_settings", [])), "unexpected sloped slab edge"
    return contour["points"], [h["points"] for h in contour.get("holes", [])], contour.get("elevation", 0.)


def centre(host, offset):
    start, end = host["start"], host["end"]
    length = math.hypot(end["x"] - start["x"], end["y"] - start["y"])
    assert length > 0, "zero host length"
    return {axis: start[axis] + (end[axis] - start[axis]) * offset / length for axis in ("x", "y")}


def assess(project, stage, actual, baseline=None, previous=None, derived=None):
    spec = expected(project, stage)
    failures = []
    checks = {}

    def check(name, fn):
        try:
            assert fn(), name
            checks[name] = True
        except (AssertionError, KeyError, TypeError, ValueError, ZeroDivisionError, StopIteration) as error:
            checks[name] = False
            failures.append({"check": name, "reason": str(error) or type(error).__name__})

    items = actual.get("elements", [])
    byname = {e.get("name"): e for e in items}
    byid = {e.get("id"): e for e in items}
    check("unique_names_and_ids", lambda: len(byname) == len(byid) == len(items))
    check("finite_values", lambda: finite(actual))
    check("exact_role_set", lambda: set(byname) == set(spec["elements"]))
    check("stories", lambda: len(actual["stories"]) == len(spec["stories"]) and
          all(s["id"] == i and close(s["elevation"], z) for i, (s, z) in enumerate(zip(sorted(actual["stories"], key=lambda s: s["id"]), spec["stories"]))))
    for role, desired in spec["elements"].items():
        def element_check(role=role, desired=desired):
            element = byname[role]
            shape, wanted = element["shape"], desired["shape"]
            assert element["story"] == desired["story"] and element["layer"] == 0 and element["material"] == "Concrete"
            assert shape["kind"] == wanted["kind"]
            if shape["kind"] == "Wall":
                assert close(shape["height"], wanted["height"]) and close(shape["thickness"], .2)
                assert (equal(shape["start"], wanted["start"]) and equal(shape["end"], wanted["end"])) or (equal(shape["start"], wanted["end"]) and equal(shape["end"], wanted["start"]))
                assert not element.get("wall_contour"), "custom wall contour not allowed"
                settings = element.get("wall_settings") or {}
                geometry = settings.get("geometry", {})
                assert close(geometry.get("bottom_offset", 0), 0) and close(geometry.get("reference_offset", 0), 0)
                assert geometry.get("reference_line", "Center") == "Center"
            elif shape["kind"] == "Slab":
                outline, holes, elevation = slab_data(element)
                assert close(shape["thickness"], .2) and close(elevation, desired["elevation"])
                assert ring_equal(outline, desired["outline"]) and len(holes) == len(desired["holes"])
                assert all(ring_equal(a, b) for a, b in zip(holes, desired["holes"]))
            elif shape["kind"] == "Opening":
                assert shape["opening"] == wanted["opening"]
                host = byname[desired["host_role"]]
                assert shape["host_wall"] == host["id"] and host["story"] == element["story"]
                assert all(close(shape[k], wanted[k]) for k in ("width", "height", "sill"))
                idealhost = spec["elements"][desired["host_role"]]["shape"]
                assert equal(centre(host["shape"], shape["offset"]), centre(idealhost, wanted["offset"]))
            elif shape["kind"] == "Stair":
                assert equal(shape, wanted)
            else:
                return False
            return True
        check(role, element_check)

    if project == "P3":
        def clearance():
            stair = byname["P3.L0.stair"]["shape"]["spec"]
            _, holes, _ = slab_data(byname["P3.L1.slab"])
            assert len(holes) == 1
            hole = holes[0]
            xmin, xmax = min(p["x"] for p in hole), max(p["x"] for p in hole)
            ymin, ymax = min(p["y"] for p in hole), max(p["y"] for p in hole)
            margin = min(stair["start"]["x"] - xmin,
                         stair["start"]["y"] - ymin,
                         ymax - stair["start"]["y"] - stair["width"])
            return (margin >= .1 - LENGTH_ABS and close(xmax, stair["end"]["x"])
                    and 9.8 - xmax >= 1 - LENGTH_ABS
                    and close(stair["total_rise"], actual["stories"][1]["elevation"]))
        check("hole_stair_clearance_and_landing", clearance)
        if derived is not None:
            def actual_projection():
                element = byname["P3.L0.stair"]
                stair = element["shape"]["spec"]
                rows = derived["elements"]
                bounds = next(e for e in rows if e["id"] == element["id"])["bounds"]
                assert equal(bounds["min"][:2], [stair["start"]["x"], stair["start"]["y"]])
                assert equal(bounds["max"][:2], [stair["end"]["x"], stair["end"]["y"] + stair["width"]])
                _, holes, _ = slab_data(byname["P3.L1.slab"])
                hole = holes[0]
                assert bounds["min"][0] >= min(p["x"] for p in hole) + .1 - LENGTH_ABS
                assert bounds["min"][1] >= min(p["y"] for p in hole) + .1 - LENGTH_ABS
                assert bounds["max"][1] <= max(p["y"] for p in hole) - .1 + LENGTH_ABS
                assert close(bounds["max"][0], max(p["x"] for p in hole))
                return True
            check("actual_derived_stair_projection", actual_projection)
    if derived is not None:
        def world_z():
            rows = {e["id"]: e for e in derived["elements"]}
            for role, desired in spec["elements"].items():
                element = byname[role]
                shape = desired["shape"]
                z = spec["stories"][desired["story"]]
                if shape["kind"] == "Wall":
                    lo, hi = z, z + shape["height"]
                elif shape["kind"] == "Slab":
                    hi = z + desired["elevation"]
                    lo = hi - shape["thickness"]
                elif shape["kind"] == "Opening":
                    lo = z + shape["sill"]
                    hi = lo + shape["height"]
                else:
                    stair = shape["spec"]
                    run = math.hypot(stair["end"]["x"] - stair["start"]["x"], stair["end"]["y"] - stair["start"]["y"])
                    lo = z - stair["slab_thickness"] * math.hypot(run, stair["total_rise"]) / run
                    hi = z + stair["total_rise"] + stair["handrail_height"]
                bounds = rows[element["id"]]["bounds"]
                assert close(bounds["min"][2], lo) and close(bounds["max"][2], hi), role
            return True
        check("actual_world_elevations", world_z)
        if any("quantities" in row for row in derived["elements"]):
            def quantities():
                rows = {e["id"]: e for e in derived["elements"]}
                for role, desired in spec["elements"].items():
                    shape = desired["shape"]
                    if shape["kind"] not in {"Slab", "Opening"}:
                        continue
                    quantity = rows[byname[role]["id"]]["quantities"]
                    nominal = quantity["nominal"]
                    assert nominal["unit"] == "area_m2", role
                    if shape["kind"] == "Slab":
                        area = ring_area(desired["outline"]) - sum(ring_area(h) for h in desired["holes"])
                        assert measure_close(nominal["value"], area), role + " net area"
                        assert measure_close(quantity["material_volume_m3"], area * shape["thickness"]), role + " material volume"
                    else:
                        area = shape["width"] * shape["height"]
                        thickness = spec["elements"][desired["host_role"]]["shape"]["thickness"]
                        assert measure_close(nominal["value"], area), role + " opening area"
                        assert measure_close(quantity["void_volume_m3"], area * thickness), role + " hosted void volume"
                return True
            check("actual_net_area_material_and_hosted_void_volumes", quantities)
    if baseline is not None:
        def protected():
            # Identity/metadata must survive. Only declared geometry and P2
            # L1 elevation may change. Save nonce is the sole file whitelist.
            oldroles = {e["name"]: e for e in baseline["elements"]}
            assert set(oldroles) <= set(byname)
            for role, old in oldroles.items():
                new = byname[role]
                assert new["id"] == old["id"], "recreated role instead of editing"
                for key in set(old) | set(new):
                    if key not in {"shape", "slab_contour"}:
                        assert new.get(key) == old.get(key), (role, key)
            for key in set(baseline) | set(actual):
                if key in {"elements", "_openarchi_save_id"} or (key == "_openarchi_document_id" and key not in baseline):
                    continue
                if key == "next_id" and not baseline["elements"]:
                    assert actual[key] == baseline[key] + len(spec["elements"])
                    continue
                if key == "stories" and project == "P2" and stage >= 1:
                    target = deepcopy(baseline[key])
                    next(s for s in target if s["id"] == 1)["elevation"] = 3.3
                    assert actual[key] == target
                else:
                    assert actual.get(key) == baseline.get(key), key
            # Exact preservation of elements outside the declared influence.
            if previous is not None:
                oldspec = expected(project, previous)["elements"]
                for role in oldroles:
                    if oldspec.get(role) == spec["elements"].get(role):
                        assert byname[role] == oldroles[role], "unrelated element modified: " + role
            return True
        check("preservation_and_identity", protected)
    return {"success": all(checks.values()), "checks": checks, "failures": failures,
            "scope": "persisted model constraints only; AI trace/native acceptance separate"}


def finite(value):
    if isinstance(value, float):
        return math.isfinite(value)
    if isinstance(value, dict):
        return all(finite(v) for v in value.values())
    if isinstance(value, list):
        return all(finite(v) for v in value)
    return True


if __name__ == "__main__":
    parser = argparse.ArgumentParser()
    parser.add_argument("project", choices=["P1", "P2", "P3"])
    parser.add_argument("stage", type=int, choices=range(4))
    parser.add_argument("file", type=Path)
    parser.add_argument("--baseline", type=Path)
    parser.add_argument("--previous", type=int)
    args = parser.parse_args()
    result = assess(args.project, args.stage, json.loads(args.file.read_text()),
                    json.loads(args.baseline.read_text()) if args.baseline else None, args.previous)
    print(json.dumps(result, ensure_ascii=False, indent=2))
    raise SystemExit(0 if result["success"] else 1)
