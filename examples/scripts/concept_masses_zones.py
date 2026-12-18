"""Concept masses plus explicit editable Zones for a controlled acceptance copy."""
def build(ctx, proposal):
    p = ctx.parameters
    x, y = p.get('origin_m', [0.0, 0.0])
    count = int(p.get('count', 3))
    spacing = float(p.get('spacing_m', 14.0))
    width = float(p.get('width_m', 10.0))
    depth = float(p.get('depth_m', 8.0))
    height = float(p.get('height_m', 6.0))
    if not 1 <= count <= 6:
        raise ValueError('count must be between 1 and 6')
    for index in range(count):
        bx = x + index * spacing
        proposal.mass.rectangle(key=f'block_{index + 1}', origin=(bx, y),
                                width=width, depth=depth, height=height)
        proposal.zone.polygon(key=f'space_{index + 1}', space_name=f'概念空间 {index + 1}',
                              purpose='Concept space',
                              outline=[(bx + 0.4, y + 0.4), (bx + width - 0.4, y + 0.4),
                                       (bx + width - 0.4, y + depth - 0.4), (bx + 0.4, y + depth - 0.4)],
                              height=height - 0.6)
    proposal.declare_assumption('体量高度与空间边界为公开示例参数，不是测量或合规结论。')
