# OpenArchi

一个开源、原生桌面的建筑设计工作台，探索让建筑师与 AI 在同一份可编辑模型上共同工作。

![OpenArchi v0.5.1 AI 协作实机建模演示](docs/images/ai-collab-fallingwater-v051.jpg)

*AI 协作实时建模演示（v0.5.1）：外部 Agent 通过 MCP 协议在独立设计分支上持续深化复杂多标高建筑模型（含 354 个原生构件与参数化对象），并与桌面端实时联动审阅。*

![OpenArchi 0.3.0 透视着色与硬阴影](docs/images/savoye-perspective-v030.png)

*原生透视着色与硬阴影：同一份模型同时驱动二维平面、三维透视与矢量出图。*

![OpenArchi 0.3.0 A3 平面尺寸与建筑图签](docs/images/savoye-plan-dims-titleblock-v030.png)

*A3 建筑平面出图：轴网尺寸、空间面积与建筑图签随矢量 PDF/SVG 一并输出。*

![OpenArchi 0.3.0 OpenBrep HSF、U/L 折返梯与透视阴影拼板](docs/images/p2-shadows-stairs-sheet-v030.png)

*OpenBrep HSF 免转码外挂、U/L 折返楼梯、坡道与 2×2 透视硬阴影拼板。*

![OpenArchi 二维平面与三维透视分屏工作台](docs/images/workbench-plan-3d-split.png)

*二维平面与三维透视同屏联动：左侧工具箱、顶部信息框与右侧导航器/属性协同工作。*

![场地 CAD 底图与三维概念体量推敲](docs/images/site-massing-cad-3d.png)

*DWG/DXF 场地底图与三维概念体量同源参照，直接在三维中推敲体量轮廓与周边关系。*

## 快速上手

### 下载与安装

当前预发布版为 **v0.6.0-rc.4**（pre-release）。前往 [Releases](https://github.com/byewind1/openarchi/releases) 下载对应安装包，并对照同名 `.sha256` 文件校验：

| 平台 | 安装包 |
| --- | --- |
| macOS · Apple Silicon（M 系列） | `OpenArchi-0.6.0-rc.4-macOS-arm64.zip` |
| macOS · Intel | `OpenArchi-0.6.0-rc.4-macOS-intel.zip` |
| Windows x64 | `OpenArchi-0.6.0-rc.4-Windows-x64.zip` |

Windows：解压后运行 `OpenArchi.exe`（需自备[微软 Visual C++ v14 x64 运行库](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist/)）。包未使用发行者证书签名，SmartScreen 可能提示，请先核对下载来源与校验文件，再选择「仍要运行」。macOS：解压后将 `OpenArchi.app` 拖到「应用程序」，需要 macOS 12 或更新版本；包为本地 ad-hoc 签名、未做 Apple 公证，首次打开被拦截时可在「系统设置 → 隐私与安全性」选择「仍要打开」，或执行 `xattr -cr /Applications/OpenArchi.app` 后重开。组织设备可能有额外限制。

安装后可在「关于 OpenArchi」中确认版本显示为 `0.6.0-rc.4`。

### 最小上手路径

1. 启动后新建项目，在二维平面用墙、楼板、多段线等工具绘制基础构件，`F2` 切换平面、`F3` 切换三维透视。
2. 需要参照时，用「图纸管理器 → 放置外部图纸…」导入 DWG/DXF（需自备 `dwg2dxf` 转换器）。
3. 需要交付时，使用精确 HLR 矢量出图与 A3 布局导出 PDF/SVG；需要核对模型时，可运行只读几何体检与视觉回读。
4. 需要让 AI 或脚本接入时，见 [CLI / MCP / 脚本共享命令说明](skills/openarchi-automation/SKILL.md)（当前外部适配器依赖 Unix IPC 与独立 Python 环境）。

从源码构建或参与贡献见 [构建与贡献](CONTRIBUTING.md)。

### 反馈

这是预发布版本，完整更新与已知限制见 [0.6.0-rc.4 更新说明](docs/更新说明-0.6.0-rc.4.md)。欢迎在 [GitHub Issues](https://github.com/byewind1/openarchi/issues) 反馈，附系统版本、处理器、复现步骤与脱敏示例，避免上传私人项目或凭据。

## 能力概览

### 1. 精确 HLR 矢量出图与 A3 交付

- **精确隐藏线消除（HLR）**：平面、立面、剖面与 3D 文档支持精确矢量 HLR，自动提取圆柱、圆弧墙等曲面轮廓边。
- **多来源 A3 布局与矢量清单**：A3 图纸可组合平面、立面、剖面、3D 文档与实时重算的构件清单表格，支持多来源布局与版面裁剪。
- **轴网尺寸与建筑图签**：`publish_pdf` 可选轴网尺寸标注与 A3 建筑图签；折返楼梯平面输出真实 L/U 轮廓。
- **矢量成果输出**：支持矢量 SVG / PDF 与图像输出（内置 OFL 字体嵌入，不依赖系统字体），并完整覆盖撤销、重做、保存重开与异常恢复。

### 2. 建模深化与 OpenBrep HSF 外挂

- **OpenBrep HSF 免转码直读**：`proposal.gsm.place` 直接读取本地 HSF 对象目录（`paramlist.xml` + GDL 脚本），原生支持 `TUBE_`、`DEFINE MATERIAL` 与 `PROJECT2` 顶视投影，不依赖外部转换器或运行中的 Archicad；写入项目后自包含、可脱离源目录重开与出图。
- **原生 L/U 折返楼梯**：新增 `StairKind::Straight | UTurn | LTurn`，U/L 折返梯生成闭合实体网格、真实平面轮廓与斜向扶手；直线梯保持既有平面输出不变。
- **原生 Ramp 与轴网**：新增原生坡道构件与轴网点划线样式，补齐 Ramp 在裁剪视图、框选与拾取中的全路径裁剪。
- **概念体量与建筑构件**：支持墙、楼板、柱、梁、屋顶、楼梯、门、窗、幕墙、栏杆、空间区域（Zone）与自由形体；新增双材质真圆弧幕墙、宿主墙无框 `Void` 洞口与自定义表面。
- **三维剖切与日常编辑**：三维剖切（3D Cutaway）、统一绘制精确输入与回退、测量工具、属性吸取、编组/解组、显示顺序、对象与图片缩放、右键上下文菜单、GSM 对象参数与分部位材质。

### 3. 只读体检、视觉回读与设计审阅

- **只读视觉回读**：`render_view_snapshot` 支持线稿/着色、透视硬阴影、2×2 拼板、裁剪放大，以及 plan / axon_3d / elevation / section 等视图，输出 PNG 供人工或 Agent 审阅，不写模型。
- **只读几何体检**：`audit_model_geometry` 基于真实派生几何做确定性体检并给出 error/warning 清单；`highlight_findings` 可在不写模型的前提下高亮问题构件。
- **R2 建筑审阅**：`query_design_reviews` 冻结审阅记录，列出新增/删除/修改/未变构件与真实字段差异，支持脚本运行绑定与受控修改。
- **脚本建模 v2.3**：脚本提案可先预览再由人工确认，支持受控重算、稳定键复用与完整撤销/重做历史；v59–v61 文档兼容读取，新特性按需升级到 v62/v63。

### 4. 人与 AI 共同工作的共享命令（CLI / MCP / 脚本提案）

- **同一套应用服务**：人工界面、CLI（`scripts/openarchi-cli.py`）、MCP（`scripts/openarchi-mcp.py`）与脚本提案（`scripts/openarchi-script.py`）共用有类型、可校验、可回读、可撤销的模型命令。
- **按需 MCP 发现**：`get_native_schema` 只返回紧凑目录，重型命令通过 `describe_command` 按需获取完整 schema；`render_view_snapshot`、`audit_model_geometry`、`highlight_elements`、`export_ifc` 等只读命令无需写授权。
- **原生只读 IFC4 导出**：`export_ifc` 输出确定性的 IFC4 STEP-21 文件并附结构自校验结果，导出失败不落盘；作为单向只读导出，不提供 IFC 回读。
- **Journal v2 与协作保护**：操作日志采用内容寻址去重存储并兼容旧 v1；新增写授权状态横幅与 Unicode 路径保存。

## 导入 DWG 底图

1. 打开“图纸管理器”→“放置外部图纸…”，选择 DWG/DXF 文件；确认预览后进入工作表。
2. 导入 DWG 时，在“DWG 转换器”选择你自行安装的 `dwg2dxf` 可执行程序；也可用 `OPENARCHI_DWG2DXF` 环境变量指定。ASCII DXF 可直接读取。
3. 检查预览、单位和比例，确认后放置；可按需设置裁剪范围、分解编组或在“CAD 参照设置”中控制位置、标高及二维/三维可见性。
4. 保存项目；迁移文件时一并保留同名 `.assets` 文件夹。

转换器、商业 CAD 组件、外部图库和额外字体均未随包提供。转换器需支持本项目调用的 `-v1 -o OUTPUT INPUT` 参数并支持 `--version`；不是任意 DWG 转换软件都能直接接入。代理实体、复杂填充、特殊文字和部分图元可能遗漏或简化，请将关键轮廓与原图核对。底图是参照，不会自动变成 BIM 构件。

## 当前边界

- 项目仍是早期软件，交互和格式支持持续完善，尚不能替代成熟 BIM 软件用于生产交付。**重要项目请保留独立备份**。
- 0.6.0-rc.4 的 IFC 导入通过用户自行安装的外部 `openbim-ifc` 进程完成（未随包提供），IFC4 导出仍为只读单向导出；兼容范围有限，复杂构件与代理图元可能简化或跳过，不宣称完整 IFC 兼容。SKP 导入同样不随包提供外部转换器；HLR 与 A3 出图覆盖当前支持的构件类型。
- 原生项目格式随所用功能独立版本化，与软件的 `0.6.0-rc.4` 版本号不同。可读取已支持的旧格式；带新功能的文件可能无法由旧程序读取，不提供向旧格式无损降级承诺。**不宣称已实现 Archicad、IFC 或 PLN 文件的完整兼容**。
- 本版不承诺各平台 Agent 接入能力完全相同。当前外部 CLI/MCP 适配器依赖 Unix IPC 和独立 Python 环境；Windows 桌面建模与该接入能力边界分别验证。

[0.6.0-rc.4 更新说明](docs/更新说明-0.6.0-rc.4.md) · [0.6.0-rc.3 更新说明](docs/更新说明-0.6.0-rc.3.md) · [0.6.0-rc.2 更新说明](docs/更新说明-0.6.0-rc.2.md) · [0.6.0-rc.1 更新说明](docs/更新说明-0.6.0-rc.1.md) · [0.5.1 更新说明](docs/更新说明-0.5.1.md) · [0.5.0 更新说明](docs/更新说明-0.5.0.md) · [0.3.0 更新说明](docs/更新说明-0.3.0.md) · [0.2.1 更新说明](docs/更新说明-0.2.1.md) · [工具箱参数与 CLI 试用说明](docs/releases/2026-11-28-工具箱源码试用说明.md) · [0.2.0 更新说明](docs/更新说明-0.2.0.md) · [构建与贡献](CONTRIBUTING.md) · [许可证](LICENSE) · [第三方声明](THIRD_PARTY_NOTICES.md)

## 反馈与愿景

请在 [GitHub Issues](https://github.com/byewind1/openarchi/issues) 提交问题，附系统版本、处理器、操作步骤和脱敏示例，避免上传私人项目或凭据。

我们希望让设计意图、参考资料和模型留在同一个工作空间：AI 帮助理解与执行，人始终能够判断、修改和决定，每次探索都能在之后继续。
