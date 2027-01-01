//! Indexed shell parameter drafts. Confirmation/cancellation and full topology
//! validation stay in the shared element-properties/model transaction.
use super::*;
use crate::morph::MorphSpec;

fn caption(language: UiLanguage, en: &'static str, zh: &'static str) -> &'static str {
    if language == UiLanguage::SimplifiedChinese {
        zh
    } else {
        en
    }
}
impl AtelierApp {
    pub(super) fn morph_fields(
        ui: &mut Ui,
        language: UiLanguage,
        spec: &mut MorphSpec,
        namespace: &str,
        id: u64,
        placeholder: bool,
    ) {
        let label = |en, zh| caption(language, en, zh);
        ui.label(label("Geometry", "几何"));
        ui.label(label("Closed indexed triangle shell", "闭合三角面壳"));
        ui.end_row();
        ui.label(label("Vertex coordinates", "顶点坐标"));
        ui.label(label(
            "XY: project metres · Z: metres relative to Home Story",
            "XY：项目米坐标 · Z：相对归属楼层的米值",
        ));
        ui.end_row();
        ui.label(label("Vertices / faces", "顶点数 / 面数"));
        ui.label(format!("{} / {}", spec.vertices.len(), spec.faces.len()));
        ui.end_row();
        if placeholder {
            ui.label(language.translate("Placeholder shape"));
            ui.label(language.translate(
                "Editing shape is a bounding-box placeholder; display and data keep the real geometry",
            ));
            ui.end_row();
        }
        ui.collapsing(label("Vertex XYZ table", "顶点 XYZ 表"), |ui| {
            ScrollArea::vertical()
                .id_salt(("morph_vertices_scroll", namespace, id))
                .max_height(280.)
                .show(ui, |ui| {
                    Grid::new(("morph_vertices", namespace, id))
                        .num_columns(4)
                        .show(ui, |ui| {
                            for heading in [
                                label("Index (zero-based)", "索引（从0开始）"),
                                "X (m)",
                                "Y (m)",
                                label("Z (m, relative)", "Z（米，相对楼层）"),
                            ] {
                                ui.label(heading);
                            }
                            ui.end_row();
                            for (index, point) in spec.vertices.iter_mut().enumerate() {
                                ui.label(index.to_string());
                                for value in point {
                                    ui.add(DragValue::new(value).speed(0.01).suffix(" m"));
                                }
                                ui.end_row();
                            }
                        });
                });
        });
        ui.end_row();
        ui.collapsing(
            label("Triangle vertex-index table", "三角面顶点索引表"),
            |ui| {
                ScrollArea::vertical()
                    .id_salt(("morph_faces_scroll", namespace, id))
                    .max_height(280.)
                    .show(ui, |ui| {
                        Grid::new(("morph_faces", namespace, id))
                            .num_columns(4)
                            .show(ui, |ui| {
                                for heading in [label("Face index", "面索引"), "A", "B", "C"] {
                                    ui.label(heading);
                                }
                                ui.end_row();
                                for (index, face) in spec.faces.iter_mut().enumerate() {
                                    ui.label(index.to_string());
                                    for vertex in face {
                                        ui.add(DragValue::new(vertex).speed(0.1));
                                    }
                                    ui.end_row();
                                }
                            });
                    });
            },
        );
        ui.end_row();
        ui.label(label("Topology", "拓扑"));
        ui.label(label(
            "Outward winding; edits are validated on Apply",
            "面朝向须一致向外；应用时校验修改",
        ));
        ui.end_row();
    }
}
