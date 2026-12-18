"""M2 SDK v2.3 acceptance: orthogonal grid, intersection columns and a native ramp."""


def build(ctx, proposal):
    grid = proposal.grid.orthogonal(
        xs=[0.0, 4.0, 8.0, 12.0, 16.0], ys=[0.0, 2.5, 5.0, 7.5, 10.0],
        x_labels=['A', 'B', 'C', 'D', 'E'], y_labels=['1', '2', '3', '4', '5'],
        margin=1.5, key_prefix='m2grid', line_pattern='dash_dot',
        radius_m=0.32, text_height_m=0.26, line_width_mm=0.15)
    assert grid.point('B', '3') == (4.0, 5.0), grid.point('B', '3')
    assert grid.point('E', '5') == (16.0, 10.0)
    for x_label in ('A', 'B', 'C', 'D', 'E'):
        for y_label in ('1', '2', '3', '4', '5'):
            proposal.column.circular(
                key=f'grid_post_{x_label}_{y_label}',
                center=grid.point(x_label, y_label), diameter=0.36, height=3.2,
                bottom_offset=0.0, story=0,
                material='black_iron' if x_label in ('A', 'E') else 'white_plaster')
    proposal.wall.segment(
        key='axis_wall_A1_E1', start=grid.point('A', '1'),
        end=grid.point('E', '1'), thickness=0.2, height=2.8,
        bottom_offset=0.0, story=0, material='white_plaster')
    proposal.ramp.straight(
        key='sdk_ramp', start=(0.0, 12.0), end=(8.0, 12.0), width=1.4,
        total_rise=1.0, bottom_offset=0.1, slab_thickness=0.18,
        side_wall_height=0.5, side_wall_thickness=0.1, story=0,
        material='greenery')
    proposal.beam.segment(
        key='axis_beam', start=grid.point('A', '5'),
        end=grid.point('E', '5'), width=0.18, height=0.22,
        top_offset=2.9, story=0, material='black_iron')
    proposal.grid.line(
        key='diag_grid', start=(0.0, -1.0), end=(16.0, 9.0), marker='S',
        marker_start=True, marker_end=True, radius_m=0.3, text_height_m=0.25,
        line_pattern='solid', line_width_mm=0.13, story=0, material='plaster')
    proposal.declare_assumption(
        'M2 SDK grid/ramp acceptance: member sizes are test assumptions, not a compliance claim.')
