"""Small controlled architectural annex for the public 南庭之家 acceptance copy."""
def build(ctx, proposal):
    p = ctx.parameters
    x, y = p.get('origin_m', [40.0, 40.0])
    width = float(p.get('width_m', 5.0))
    depth = float(p.get('depth_m', 4.0))
    height = float(p.get('height_m', 3.0))
    thickness = float(p.get('wall_thickness_m', 0.2))
    walls = proposal.wall.rectangle(key='annex', origin=(x, y), width=width, depth=depth,
                                    thickness=thickness, height=height)
    proposal.slab.rectangle(key='annex_slab', origin=(x, y), width=width, depth=depth,
                            thickness=0.25)
    proposal.opening.window(key='annex_window', host=walls[0], width=1.2, height=1.2,
                            sill=0.9, offset=width * 0.5)
    proposal.declare_assumption('附楼为受控验收增改，尺寸为设计假设，不推断结构或合规结论。')
