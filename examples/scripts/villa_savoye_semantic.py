"""Villa Savoye — one-pass architectural semantic benchmark (SDK v0.3.0).

Five points of a new architecture expressed with native semantic assemblies:
piloti (independent circular column net + recessed curved glass service core),
free ground plan (pilotis), free facade (continuous ribbon windows), the long
horizontal window band, and the roof garden with a sculptural windbreak. The
21.5 x 19.0 m white box rides a 5 x 5 / 4750 mm column grid; an L-shaped living
floor wraps an open-air hanging garden, closed by a parapet and a guarded ramp
/stair roof hatch. All dimensions are design assumptions, not compliance or
structural conclusions. Re-run with identical parameters for stable ids.
"""
import os


def build(ctx, proposal):
    p = ctx.parameters
    W, D = 21.5, 19.0
    GH, UH = 3.2, 2.8
    sill = float(p.get('sill_m', 1.0))
    win_h = float(p.get('window_height_m', 1.4))
    xs = [1.25, 6.0, 10.75, 15.5, 20.25]
    ys = [0.0, 4.75, 9.5, 14.25, 19.0]
    grid = proposal.grid.orthogonal(xs=xs, ys=ys, x_labels=['A', 'B', 'C', 'D', 'E'],
                                    y_labels=['1', '2', '3', '4', '5'], key_prefix='sv_grid',
                                    margin=1.6, story=0)

    # Ground: raised plinth, the independent 5 x 5 pilotis net, and the
    # recessed curved service core (curved glass skin + solid inner screen).
    proposal.slab.rectangle(key='ground_slab', origin=(0.0, 0.0), width=W, depth=D,
                            thickness=0.15, top_offset=0.18, story=0, material='paving')
    proposal.column.grid(key_prefix='sv_col0', grid=grid, diameter=0.35, top_to_slab=3.20,
                         slab_thickness=0.15, bottom_offset=0.18, story=0,
                         material='white_plaster', skip={('C', '5'), ('A', '2')})
    proposal.curtain_wall.arc(key='sv_core_glass', start=(8.15, 18.0), end=(13.35, 18.0),
                              radius=2.6, clockwise=False, large_arc=True, height=3.0,
                              bottom_offset=0.18, column_count=8, row_count=1,
                              frame_material='black_iron', panel_material='glass', story=0)
    proposal.wall.arc(key='sv_core_wall', start=(8.55, 18.0), end=(12.95, 18.0), radius=2.2,
                      large_arc=True, thickness=0.15, height=3.0, bottom_offset=0.18,
                      story=0, material='white_plaster')

    # Upper floor plate (top at 3.2 m) over the whole white box.
    proposal.slab.rectangle(key='floor1_slab', origin=(0.0, 0.0), width=W, depth=D,
                            thickness=0.15, top_offset=0.0, story=1, material='concrete')

    # L-shaped free facade: a continuous high ribbon window band on the south,
    # west and east; the north-east garden segment is a frameless open view.
    proposal.facade.ribbon_window(key_prefix='l1_south', start=(0.0, 0.0), end=(W, 0.0),
                                  wall_thickness=0.30, wall_height=UH, sill=sill,
                                  window_height=win_h, bays=3, glazed=True, align='outer',
                                  story=1)
    proposal.facade.ribbon_window(key_prefix='l1_west', start=(0.0, 12.0), end=(0.0, 0.0),
                                  wall_thickness=0.30, wall_height=UH, sill=sill,
                                  window_height=win_h, bays=2, glazed=True, align='outer',
                                  story=1)
    proposal.facade.ribbon_window(
        key_prefix='l1_east', start=(W, 0.0), end=(W, D), wall_thickness=0.30,
        wall_height=UH, sill=sill, window_height=win_h, align='outer', story=1,
        bays=[{'offset': 3.0, 'width': 5.5, 'glazed': True},
              {'offset': 9.0, 'width': 5.5, 'glazed': True},
              {'offset': 15.5, 'width': 6.5, 'glazed': False}])
    proposal.facade.ribbon_window(key_prefix='l1_north', start=(W, D), end=(13.0, D),
                                  wall_thickness=0.30, wall_height=UH, sill=sill,
                                  window_height=win_h, bays=2, glazed=True, align='outer',
                                  story=1)
    proposal.facade.ribbon_window(key_prefix='l1_notch_e', start=(13.0, D), end=(13.0, 12.0),
                                  wall_thickness=0.30, wall_height=UH, sill=sill,
                                  window_height=win_h, bays=1, glazed=True, align='outer',
                                  story=1)
    proposal.facade.ribbon_window(key_prefix='l1_notch_s', start=(13.0, 12.0), end=(0.0, 12.0),
                                  wall_thickness=0.30, wall_height=UH, sill=sill,
                                  window_height=win_h, bays=2, glazed=True, align='outer',
                                  story=1)
    # Interior partition chain dividing the wing (align='outer' ride on a face).
    proposal.wall.chain(key_prefix='l1_part', points=[(13.0, 0.6), (13.0, 11.4)],
                        thickness=0.15, height=UH, closed=False, align='center', story=1)

    # Roof over the L footprint only: the north-west notch stays an open hanging garden.
    l_outline = [(0.0, 0.0), (W, 0.0), (W, D), (13.0, D), (13.0, 12.0), (0.0, 12.0)]
    hatch = [(16.7, 16.5), (18.5, 16.5), (18.5, 18.3), (16.7, 18.3)]
    proposal.slab.polygon(key='roof_slab', outline=l_outline, holes=[hatch],
                          thickness=0.20, top_offset=2.8, story=1, material='concrete')
    proposal.slab.parapet(key_prefix='roof_parapet', outline=l_outline, height=0.90,
                          thickness=0.25, align='outer', bottom_offset=2.8,
                          gaps=[(2, 0.45, 1.2)], story=1)

    # Terrace (hanging garden) safety rails on the two open slab edges.
    proposal.railing.segment(key='rail_garden_w', start=(0.05, 12.1), end=(0.05, 18.95),
                             height=1.0, bottom_offset=0.0, story=1)
    proposal.railing.segment(key='rail_garden_n', start=(0.05, 18.95), end=(12.95, 18.95),
                             height=1.0, bottom_offset=0.0, story=1)
    # Roof-hatch guard rails around the ramp opening (entry left open to south).
    proposal.railing.segment(key='rail_hatch_n', start=(16.7, 18.3), end=(18.5, 18.3),
                             height=1.0, bottom_offset=2.8, story=1)
    proposal.railing.segment(key='rail_hatch_e', start=(18.5, 16.5), end=(18.5, 18.3),
                             height=1.0, bottom_offset=2.8, story=1)
    proposal.railing.segment(key='rail_hatch_w', start=(16.7, 16.5), end=(16.7, 18.3),
                             height=1.0, bottom_offset=2.8, story=1)

    # Tight double-run ramps: ground -> first floor -> roof (flush half-landing).
    proposal.ramp.u_turn(key='ramp_up', start=(1.0, 1.0), end=(3.3, 6.0), width=1.1,
                         total_rise=GH, slab_thickness=0.18, story=0)
    proposal.ramp.u_turn(key='ramp_roof', start=(15.5, 12.5), end=(17.8, 17.5), width=1.1,
                         total_rise=2.8, slab_thickness=0.04, story=1)

    # Spiral stair: read-only external HSF mount when provided, else native fallback.
    ext = os.environ.get('OPENARCHI_HSF_SAMPLE_DIR')
    if ext and os.path.isdir(ext):
        proposal.gsm.place(key='spiral_stair', library_path=os.path.abspath(ext),
                           position=(18.2, 2.6), rotation_degrees=0.0, bottom_offset=0.18,
                           story=0, material='metal')
    else:
        proposal.stair.u_turn(key='spiral_stair', start=(16.8, 1.2), end=(19.2, 4.4),
                              width=1.1, total_rise=GH, risers=18, story=0)

    # Rooftop sculpture: twin arcs framing a central glazed panel.
    proposal.wall.arc(key='wind_arc_w', start=(6.0, 1.2), end=(10.5, 1.2), radius=7.0,
                      large_arc=False, thickness=0.12, height=1.6, bottom_offset=2.8,
                      story=1, material='white_plaster')
    proposal.wall.arc(key='wind_arc_e', start=(13.0, 1.2), end=(17.5, 1.2), radius=7.0,
                      large_arc=False, thickness=0.12, height=1.6, bottom_offset=2.8,
                      story=1, material='white_plaster')
    mid = proposal.wall.segment(key='wind_mid', start=(10.5, 1.2), end=(13.0, 1.2),
                                thickness=0.12, height=1.6, bottom_offset=2.8, story=1,
                                material='white_plaster')
    proposal.opening.window(key='wind_window', host=mid, width=1.6, height=1.2, sill=3.1,
                            center_offset=1.25, story=1)

    # Named spaces use the true 2.8 m clear height (zones hidden by default in 3D).
    proposal.zone.room(key='sv_living', outline=[(1.0, 1.0), (12.0, 1.0), (12.0, 11.0),
                                                (1.0, 11.0)], space_name='起居厅',
                       purpose='living', height=UH, story=1)
    proposal.zone.room(key='sv_wing', outline=[(14.0, 13.0), (21.0, 13.0), (21.0, 18.0),
                                              (14.0, 18.0)], space_name='主卧', purpose='bedroom',
                       height=UH, story=1)
    proposal.zone.room(key='sv_garden', outline=[(0.6, 12.6), (12.4, 12.6), (12.4, 18.4),
                                                (0.6, 18.4)], space_name='空中花园',
                       purpose='terrace', height=UH, story=1)
    proposal.declare_assumption(
        '萨伏伊别墅语意重建：柱网 4750 mm、层高与带形窗尺寸为设计假设，未推断结构或合规结论。')
