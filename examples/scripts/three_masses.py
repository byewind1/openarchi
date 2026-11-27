"""Editable massing study. Coordinates and dimensions are explicit design assumptions."""
def build(ctx, proposal):
    parameters = ctx.parameters
    x, y = parameters.get('origin_m', [0., 0.])
    count = parameters.get('count', 3)
    if not isinstance(count, int) or not 1 <= count <= 32:
        raise ValueError('count must be between 1 and 32')
    for index in range(count):
        proposal.mass.rectangle(key=f'building_{index+1}',
            origin=(x+index*parameters.get('spacing_m',30.),y),
            width=parameters.get('width_m',18.),depth=parameters.get('depth_m',12.),
            height=parameters.get('height_m',18.))
    proposal.declare_assumption('概念体量；数量、间距和高度为设计假设，未推断楼层或合规结论。')
