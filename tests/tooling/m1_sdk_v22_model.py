"""M1 SDK v2.2 acceptance model: all new primitives + 145+ creates."""

MATERIALS = [
    'concrete', 'plaster', 'timber', 'greenery', 'paving', 'glass', 'road',
    'soil', 'metal', 'fabric', 'black_iron', 'aluminium', 'white_plaster',
]


def build(ctx, proposal):
    p = ctx.parameters
    material_shift = int(p.get('material_shift', 0))
    arc_offset = float(p.get('arc_bottom_offset', 0.18))
    hero_material = p.get('hero_material', 'white_plaster')

    # A circular deck authored as four exact quarter arcs (no sampled polygons).
    proposal.slab.polygon(
        key='radial_deck',
        outline=[(8.0, 0.0), (16.0, 8.0), (8.0, 16.0), (0.0, 8.0)],
        arcs=[{'radius': 8.0, 'clockwise': False, 'large_arc': False}] * 4,
        thickness=0.25, top_offset=0.0, story=0, material='white_plaster')

    # Exactly one sample of every built-in surface.
    for i, material in enumerate(MATERIALS):
        proposal.column.circular(
            key=f'mat_{i:02d}', center=(2.2 + i * 0.8, 1.2),
            diameter=0.32, height=1.4, bottom_offset=0.0, story=0,
            material=MATERIALS[(i + material_shift) % len(MATERIALS)])

    # 12 x 10 pilotis: keeps the real proposal above 140 elements.
    for row in range(10):
        for col in range(12):
            proposal.column.circular(
                key=f'pilotis_{row:02d}_{col:02d}',
                center=(2.2 + col * 1.0, 2.4 + row * 0.9),
                diameter=0.38, height=1.6, bottom_offset=0.0, story=0,
                material='plaster')

    # 180-degree arc wall via wall.arc, with re-runnable bottom_offset.
    proposal.wall.arc(
        key='arc_wall_north', start=(3.0, 11.0), end=(13.0, 11.0), radius=5.0,
        clockwise=False, large_arc=False, thickness=0.25, height=3.0,
        bottom_offset=arc_offset, story=0, material=hero_material)
    # 180-degree arc wall via wall.segment(..., arc=..., bottom_offset=...).
    proposal.wall.segment(
        key='arc_wall_south', start=(3.0, 5.0), end=(13.0, 5.0),
        thickness=0.22, height=2.7, bottom_offset=0.0, story=0,
        material='greenery',
        arc={'radius': 5.0, 'clockwise': True, 'large_arc': False})
    # Straight wall with the re-run wall bottom offset.
    proposal.wall.segment(
        key='offset_wall', start=(0.9, 4.0), end=(0.9, 12.0),
        thickness=0.16, height=2.4, bottom_offset=arc_offset, story=0,
        material='black_iron')

    # Native double door hosted in a straight wall.
    proposal.wall.segment(
        key='door_host', start=(5.2, 1.6), end=(10.8, 1.6),
        thickness=0.2, height=2.7, bottom_offset=0.0, story=0,
        material='white_plaster')
    proposal.opening.door(
        key='double_door', host='door_host', width=1.6, height=2.1, sill=0.0,
        center_offset=2.8, door_style='double', story=0, material='timber')

    # Window with the default single-leaf joinery.
    proposal.wall.segment(
        key='window_host', start=(4.5, 14.0), end=(11.5, 14.0),
        thickness=0.2, height=2.7, bottom_offset=0.0, story=0,
        material='white_plaster')
    proposal.opening.window(
        key='picture_window', host='window_host', width=1.6, height=1.4, sill=0.9,
        center_offset=3.5, story=0, material='glass')

    proposal.railing.segment(
        key='roof_railing', start=(1.5, 15.2), end=(14.5, 15.2), height=1.1,
        bottom_offset=0.0, post_spacing=1.3, post_width=0.06, post_depth=0.06,
        rail_width=0.06, rail_height=0.05, rail_top_heights=[0.55], story=0,
        material='black_iron')
    proposal.beam.arc(
        key='curved_beam', start=(3.0, 4.0), end=(13.0, 4.0), radius=5.0,
        clockwise=False, large_arc=False, width=0.22, height=0.25,
        top_offset=2.8, story=0, material='black_iron')
    proposal.beam.segment(
        key='straight_beam', start=(1.0, 15.6), end=(15.0, 15.6), width=0.25,
        height=0.25, top_offset=2.9, story=0, material='aluminium')
    proposal.opening.void(
        key='sky_void', position=(8.0, 8.0, 2.6), width=1.4, height=1.4,
        depth=0.3, rotation_degrees=0.0, orientation='horizontal',
        shape='rectangular', story=0, material='glass')
    proposal.opening.corner_window(
        key='corner_glazing', corner=(14.0, 6.0), wing1_angle_degrees=0.0,
        wing2_angle_degrees=90.0, wing1_length_m=2.0, wing2_length_m=2.0,
        height_m=1.8, sill_height_m=0.8, frame_width_m=0.06,
        frame_depth_m=0.14, glass_thickness_m=0.02, corner_post=True,
        story=0, material='black_iron')
    proposal.zone.polygon(
        key='pavilion_zone', space_name='M1 SDK v2.2 展厅',
        purpose='SDK acceptance space', outline=[(1.0, 1.0), (15.0, 1.0),
                                                (15.0, 15.0), (1.0, 15.0)],
        height=3.0, bottom_offset=0.0, story=0, material='plaster')
    proposal.declare_assumption(
        'M1 SDK v2.2 acceptance pavilion: dimensions are test assumptions, not a compliance claim.')
