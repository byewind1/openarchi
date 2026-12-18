"""M3 module A v2: controlled re-run of module A.

Deletes column col_C3 and changes col_A1 material to white_plaster; every other
module A output stays keyed and unchanged so module B is never touched.
"""


def build(ctx, proposal):
    grid = proposal.grid.orthogonal(
        xs=[0.0, 4.0, 8.0, 12.0, 16.0], ys=[0.0, 2.5, 5.0, 7.5, 10.0],
        x_labels=['A', 'B', 'C', 'D', 'E'], y_labels=['1', '2', '3', '4', '5'],
        margin=1.5, key_prefix='m3grid', line_pattern='dash_dot',
        radius_m=0.32, text_height_m=0.26, line_width_mm=0.15)
    for x_label, y_label, material in [
        ('A', '1', 'white_plaster'), ('E', '1', 'concrete'),
        ('A', '5', 'concrete'), ('E', '5', 'concrete'),
    ]:
        proposal.column.circular(
            key=f'col_{x_label}{y_label}', center=grid.point(x_label, y_label),
            diameter=0.4, height=3.2, bottom_offset=0.0, story=0,
            material=material)
    proposal.declare_assumption(
        'M3 multi-module acceptance: module A v2 deletes col_C3 and recolours col_A1.')
