"""P1 modern facade primitives: custom surface, true-arc dual-material curtain wall, wall Void."""


def build(ctx, proposal):
    params = ctx.parameters
    dark = tuple(params.get('dark_color', [32, 68, 42]))
    transparency = int(params.get('dark_transparency', 0))
    arc_height = float(params.get('arc_height', 2.9))

    # Emitted as an upsert_surface edit before all creates, including controlled re-runs.
    proposal.surface.define(name='savoye_dark_green', color=dark, transparency=transparency)

    proposal.slab_rectangle(
        key='plinth', origin=(-0.5, -0.5), width=13.5, depth=6.0,
        thickness=0.15, top_offset=0.0, story=0, material='paving')

    # The dark ink-green solid wall, the centrepiece custom RGB surface.
    proposal.wall_segment(
        key='dark_green_wall', start=(0.0, 0.0), end=(2.5, 0.0),
        thickness=0.30, height=3.6, bottom_offset=0.0, story=0,
        material='savoye_dark_green')
    proposal.wall_segment(
        key='dark_green_return', start=(0.0, 0.0), end=(0.0, 5.5),
        thickness=0.30, height=3.6, bottom_offset=0.0, story=0,
        material='savoye_dark_green')

    # A true semicircular curtain wall, eight tangential mullions, one row of glass.
    # Clockwise from the left endpoint to the right endpoint arches toward +Y.
    proposal.curtain_wall.arc(
        key='true_arc_glazing', start=(2.5, 0.0), end=(8.5, 0.0),
        radius=3.0, clockwise=True, large_arc=False,
        height=arc_height, bottom_offset=0.12, column_count=8, row_count=1,
        frame_material='black_iron', panel_material='glass', story=0,
        material='glass')

    # White portal wall at the arc's right end; clean frameless Void through-cut.
    proposal.wall_segment(
        key='portal_wall', start=(8.5, 0.0), end=(12.5, 0.0),
        thickness=0.30, height=3.2, bottom_offset=0.0, story=0,
        material='white_plaster')
    proposal.opening.wall_void(
        key='portal_void', host='portal_wall', width=2.3, height=1.8,
        sill=0.70, center_offset=2.0, story=0, material='white_plaster')

    # Literal scenery behind the hole: a green backdrop wall and a timber pillar.
    # Seeing these through the cut proves the Void is truly frameless/open.
    proposal.wall_segment(
        key='green_backdrop', start=(8.0, 2.5), end=(13.0, 2.5),
        thickness=0.25, height=2.8, bottom_offset=0.0, story=0,
        material='greenery')
    proposal.column.circular(
        key='timber_behind_void', center=(10.5, 1.7), diameter=1.0,
        height=2.3, bottom_offset=0.0, story=0, material='timber')
