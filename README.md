# OpenArchi

一个开源、原生桌面的建筑设计工作台，探索让建筑师与 AI 在同一份可编辑模型上共同工作。

![OpenArchi 二维平面与三维透视分屏工作台](docs/images/workbench-plan-3d-split.png)

*二维平面与三维透视同屏联动：左侧工具箱、顶部信息框与右侧导航器/属性协同工作。*

![场地 CAD 底图与三维概念体量推敲](docs/images/site-massing-cad-3d.png)

*DWG/DXF 场地底图与三维概念体量同源参照，直接在三维中推敲体量轮廓与周边关系。*

## 下载与启动

[OpenArchi 0.2.1 · Agent-first toolbox 下载页](https://github.com/byewind1/openarchi/releases/tag/v0.2.1)

| 平台 | 安装包 |
| --- | --- |
| Windows x64 | [免安装 ZIP](https://github.com/byewind1/openarchi/releases/download/v0.2.1/OpenArchi-0.2.1-Windows-x64.zip) |
| macOS · M 系列 | [Apple Silicon ZIP](https://github.com/byewind1/openarchi/releases/download/v0.2.1/OpenArchi-0.2.1-macOS-arm64.zip) |
| macOS · Intel | [Intel ZIP](https://github.com/byewind1/openarchi/releases/download/v0.2.1/OpenArchi-0.2.1-macOS-intel.zip) |

Windows：解压后运行 `OpenArchi.exe`（需自备[微软 Visual C++ v14 x64 运行库](https://learn.microsoft.com/en-us/cpp/windows/latest-supported-vc-redist/)）。macOS：解压后将 `OpenArchi.app` 拖到“应用程序”，需要 macOS 12 或更新版本。请选择与处理器对应的安装包。

macOS 包使用本地 ad-hoc 签名，未做 Apple 公证；Windows 包未使用发行者证书签名。系统可能提示无法验证开发者，请先核对下载来源与 [SHA-256 校验文件](https://github.com/byewind1/openarchi/releases/download/v0.2.1/SHA256SUMS.txt)，再依据系统提示决定是否允许运行。组织设备可能有额外限制。

## 现在可以做什么（0.2.1）

### 1. 底图工作表与 CAD 整理

- **DWG/DXF 导入与预览**：支持快速导入与显式放置，确认比例和原点后进入工作表，在二维与三维中引用同一份底图。
- **范围裁剪与分解编组**：支持对 CAD 底图设置裁剪框，也支持将底图分解为可编辑二维图元（默认编组，可解组、删除与范围裁剪）。
- **独立工作表与图纸管理**：新建、管理独立工作表并配合描图参照查看。

### 2. 概念体量与建筑建模工具

- **概念体量深化编辑**：支持轮廓编辑、弧线边与节点编辑、三维推拉面、高度参数直接调整及分面材质指定。
- **核心建筑构件与分屏联动**：支持墙、楼板、柱、梁、屋顶、楼梯、门、窗与空间区域（Zone），二维平面与三维透视派生自同一份模型状态。
- **三维剖切（3D Cutaway）**：在三维视图中设置剖切面实时查看内部空间与构件关系。
- **扩展工具箱**：新增文字、直线、圆弧、圆、填充、热点、静态标注（线性尺寸、标高、半径、角度、标签）、水平直段栏杆、三次 Bézier 样条、当前层二维轴线与闭合三角网格自由形体。

### 3. 材质、本地对象与统一编辑体验

- **项目材质库与统一选择器**：支持墙体、楼板边缘、体量与对象的材质切换，以及本地材质库管理。
- **GSM 对象工具与参数面板**：支持加载用户本地图库对象，查看与调节对象参数及分部位材质（外部图库与转换器需用户自备，未随包附带）。
- **日常高效操作**：统一绘制交互与精确数值输入/回退、测量工具、属性吸取、选中对象统一属性入口（macOS 为 `Cmd+T`）、编组/解组、显示顺序调整、对象与图片缩放及右键上下文菜单。
- **矢量成果输出**：支持矢量 SVG / PDF 与图像输出（内置 OFL 字体嵌入，不依赖系统字体），并完整覆盖撤销、重做、保存重开与异常恢复。

### 4. 人与 AI 共同工作的共享命令（CLI / MCP / 脚本提案）

- **同一套应用服务**：人工界面、CLI（`scripts/openarchi-cli.py`）与 MCP（`scripts/openarchi-mcp.py`）共用有类型、可校验、可回读、可撤销的模型命令，通过 `search_commands` / `describe_command` 读取当前能力。
- **脚本提案预览与原生确认**：通过 `scripts/openarchi-script.py` 提交概念体量脚本提案后，可在二维与三维中先预览效果，再由人工在应用内显式确认或取消，并保留可撤销历史与来源追踪。

## 导入 DWG 底图

1. 打开“图纸管理器”→“放置外部图纸…”，选择 DWG/DXF 文件；确认预览后进入工作表。
2. 导入 DWG 时，在“DWG 转换器”选择你自行安装的 `dwg2dxf` 可执行程序；也可用 `OPENARCHI_DWG2DXF` 环境变量指定。ASCII DXF 可直接读取。
3. 检查预览、单位和比例，确认后放置；可按需设置裁剪范围、分解编组或在“CAD 参照设置”中控制位置、标高及二维/三维可见性。
4. 保存项目；迁移文件时一并保留同名 `.assets` 文件夹。

转换器、商业 CAD 组件、外部图库和额外字体均未随包提供。转换器需支持本项目调用的 `-v1 -o OUTPUT INPUT` 参数并支持 `--version`；不是任意 DWG 转换软件都能直接接入。代理实体、复杂填充、特殊文字和部分图元可能遗漏或简化，请将关键轮廓与原图核对。底图是参照，不会自动变成 BIM 构件。

## 当前边界

- 项目仍是早期软件，交互和格式支持持续完善，尚不能替代成熟 BIM 软件用于生产交付。**重要项目请保留独立备份**。
- 0.2.1 新增工具箱重点覆盖参数化创建、属性修改与 CLI/MCP 回读，不承诺全部新工具的完整鼠标手势编辑；标注为显式坐标静态标注，不自动随构件关联更新；自由形体仅支持单个连通闭合三角网格，暂不支持布尔编辑或凹形裁框；相机、灯具、幕墙与图片导入草稿不在本版交付范围。
- 原生项目格式随所用功能独立版本化，与软件的 `0.2.1` 版本号不同。可读取已支持的旧格式；带新功能的文件可能无法由旧程序读取，不提供向旧格式无损降级承诺。**不宣称已实现 Archicad、IFC 或 PLN 文件的完整兼容**。
- 本版不承诺各平台 Agent 接入能力完全相同。当前外部 CLI/MCP 适配器依赖 Unix IPC 和独立 Python 环境；Windows 桌面建模与该接入能力边界分别验证。

[0.2.1 更新说明](docs/更新说明-0.2.1.md) · [工具箱参数与 CLI 试用说明](docs/releases/2026-11-28-工具箱源码试用说明.md) · [0.2.0 更新说明](docs/更新说明-0.2.0.md) · [构建与贡献](CONTRIBUTING.md) · [许可证](LICENSE) · [第三方声明](THIRD_PARTY_NOTICES.md)

## 反馈与愿景

请在 [GitHub Issues](https://github.com/byewind1/openarchi/issues) 提交问题，附系统版本、处理器、操作步骤和脱敏示例，避免上传私人项目或凭据。

我们希望让设计意图、参考资料和模型留在同一个工作空间：AI 帮助理解与执行，人始终能够判断、修改和决定，每次探索都能在之后继续。
