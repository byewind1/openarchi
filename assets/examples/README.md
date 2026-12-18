# 公开示例资产

- `site-study/site-study.openarchi.json`：由 `examples/site_study.rs` 从空项目生成的原创合成示例，仅含数学场地线和四个概念体量，不使用真实项目或外部资产。打开时请一并保留同名 `.assets` 目录。
- `nanting-villa.openarchi.json`：随包默认启动示例，为公开衍生示例，包含 130 个可编辑构件、六个方案选项与概念条件检查图；不含原始图片、外部来源仓或私人文件系统路径。设计检查仅代表演示假设，不是规范合规或审批成果。
- `archive/`：历史公开夹具，用于旧格式与基线行为对照（`nanting-villa-zones-20261108.openarchi.json` 为旧版公开场景，`nanting-villa-checks-20261112-native19.openarchi.json` 为对应的检查图快照）。不得用历史夹具替代当前默认启动验收。
- `nanting-villa-public-review.json`：公开示例的审阅摘要与文件哈希记录。

默认加载独立内存副本；首次保存另选路径，不自动覆盖随包底稿。离线整理工具 `scripts/curate-nanting-example.py` 仅用于显式提供来源、公开种子与新输出路径的维护场景，正常构建只读取已提交的示例资产。
