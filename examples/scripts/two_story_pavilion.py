"""Parameterised two-storey pavilion: walls, slabs, openings, roof, stair and zones.

All dimensions are explicit design assumptions; no code, compliance or structural
conclusion is inferred. Re-run with the same parameters to keep stable element IDs.
"""
def build(ctx, proposal):
    p = ctx.parameters
    length = float(p.get('length_m', 12.0))
    width = float(p.get('width_m', 8.0))
    storey = float(p.get('storey_height_m', 3.2))
    wall = float(p.get('wall_thickness_m', 0.2))
    window_width = float(p.get('window_width_m', 1.5))
    window_height = float(p.get('window_height_m', 1.4))
    sill = float(p.get('window_sill_m', 0.9))
    if not 3.0 <= length <= 80.0 or not 3.0 <= width <= 80.0:
        raise ValueError('length_m and width_m must be between 3 and 80')
    if not 2.4 <= storey <= 8.0:
        raise ValueError('storey_height_m must be between 2.4 and 8.0')

    for floor in range(2):
        walls = proposal.wall.rectangle(key=f'l{floor}_outer', origin=(0.0, 0.0),
                                        width=length, depth=width, thickness=wall,
                                        height=storey, story=floor)
        proposal.wall.segment(key=f'l{floor}_partition',
                              start=(length * 0.5, width * 0.15),
                              end=(length * 0.5, width * 0.85),
                              thickness=wall * 0.75, height=storey, story=floor)
        proposal.slab.rectangle(key=f'l{floor}_floor', origin=(0.0, 0.0),
                                width=length, depth=width, thickness=0.25, story=floor)
        south = walls[0]
        for index, offset in enumerate((0.25, 0.75)):
            proposal.opening.window(key=f'l{floor}_window_{index + 1}', host=south,
                                    width=window_width, height=window_height,
                                    sill=sill, offset=length * offset,
                                    story=floor)
        if floor == 0:
            proposal.opening.door(key='l0_entrance', host=south, width=1.0,
                                  height=2.1, sill=0.0, offset=length * 0.5,
                                  story=floor)
        proposal.zone.polygon(key=f'l{floor}_space', space_name=f'{floor + 1}F 空间',
                              purpose='Open pavilion space',
                              outline=[(0.35, 0.35), (length - 0.35, 0.35),
                                       (length - 0.35, width - 0.35), (0.35, width - 0.35)],
                              height=storey - 0.3, story=floor)

    proposal.roof.rectangle(key='roof', origin=(-0.4, -0.4),
                            width=length + 0.8, depth=width + 0.8,
                            pitch_degrees=18.0, thickness=0.25, story=2)
    proposal.stair.straight(key='stair', start=(length * 0.72, width * 0.2),
                            end=(length * 0.72, width * 0.2 + 4.8), width=1.1,
                            total_rise=storey, risers=18, story=0)
    proposal.declare_assumption('两层概念建筑；层高、墙厚、窗洞与楼梯尺寸为设计假设，未推断结构或合规结论。')
