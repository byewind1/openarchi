"""M3 module B: exterior envelope walls and a grade-level ramp (independent module script)."""


def build(ctx, proposal):
    walls = [
        ('mod_b_wall_south', (0.0, 0.0), (16.0, 0.0)),
        ('mod_b_wall_east', (16.0, 0.0), (16.0, 10.0)),
        ('mod_b_wall_north', (16.0, 10.0), (0.0, 10.0)),
        ('mod_b_wall_west', (0.0, 10.0), (0.0, 0.0)),
    ]
    for key, start, end in walls:
        proposal.wall.segment(
            key=key, start=start, end=end, thickness=0.2, height=3.2,
            bottom_offset=0.0, story=0, material='white_plaster')
    proposal.ramp.straight(
        key='mod_b_ramp', start=(2.0, 12.0), end=(8.0, 12.0), width=1.4,
        total_rise=1.0, bottom_offset=0.0, slab_thickness=0.18,
        side_wall_height=0.5, side_wall_thickness=0.1, story=0,
        material='white_plaster')
    proposal.declare_assumption(
        'M3 multi-module acceptance: module B envelope and ramp sizes are test assumptions.')
