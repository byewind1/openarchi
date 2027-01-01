---
name: openarchi-automation
description: Operate a running OpenArchi instance over its CLI/socket or MCP: query the model, patch masses and Zones with exact request contracts, run the mandatory prepare/commit/readback transaction loop, read reviews and task updates, and recover unknown operations by their original identity. Use whenever any agent needs to read or modify an OpenArchi project programmatically.
---
# OpenArchi automation: agent-facing CLI/MCP contract handbook

本技能是 OpenArchi 自动化接口的**权威操作手册**，随源码版本化维护（`skills/openarchi-automation/`），打包进应用 Resources，任何 Agent 通过全局技能入口随时可调用。每次新增/修改自动化能力（IPC 方法、CLI 命令、MCP 工具）必须在同一变更中更新本技能并补一条可执行示例；契约以 `src/automation_ipc.rs`/`src/automation_registry.rs`/`src/spatial_edit.rs` 与 `tests/` 为准，本文与之冲突时以源码为准并立即修正本文。

## 用它做什么

对正在运行的 OpenArchi 实例做读取、检查与受控写入：模型查询、体量/Zone 修改、自动化历史、设计审阅、保存/撤销。入口是仓库根 `scripts/openarchi-cli.py`（Unix socket 直连）或包内 `Contents/Resources/OpenArchiMCP/tools/mcp-adapter`（HTTP MCP）。**所有写入走"保存不可变请求 → prepare 预览 → confirm 原子提交 → 独立回读"**，无旁路。

## 硬规则（AX-S1 起必须遵守，违反会卡死流程）

1. **遇 `WRITE_NOT_AUTHORIZED` 立即停手，用一句话向用户请求授权。** 严禁使用 `osascript`、AppleScript 或任何鼠标/键盘自动化去模拟点击应用界面；请用户在主窗口顶部横幅点击「允许当前项目」，或在 `MCP 设置…` 勾选「允许 AI 修改当前项目」。授权只能由用户在原生界面明确授予，读 `get_context` 永不续权。
2. **楼板/洞口偏移语义不能叠错。** `slab.rectangle` / `slab.polygon` 的 `top_offset`（旧名 `elevation`，向后兼容）是**相对所属楼层顶面偏移**：首层传 0，二层也传 0，不要叠加楼层标高。`opening.door` / `opening.window` 的 `center_offset`（旧名 `offset`，向后兼容）是**窗/门中心沿墙起点距离，不是左边缘**；合法中心偏移区间为 `[w/2, L-w/2]`（w=洞口宽，L=墙长）。同时传新旧名且数值冲突会抛 `ValueError`。
3. **`save_project` 只传纯文件名，用回传路径核验。** `filename` 必须是文件名本身，不带目录或路径：非空、≤128 UTF-8 字节、不以 `.` 开头、不含 `/`、`\`、`..` 或控制字符；可安全使用中文等 Unicode 文件名。文件只能保存到当前允许的 MCP 项目保存目录。保存成功返回 `result.filename` 与 `result.path`，以回传的 `path` 为准，不要自行拼接或猜测路径。
4. **建模后必须先体检清零、再出图自检。** 每次提交后先跑 `audit_model_geometry` 把全部 `error` 清零，再用 `render_view_snapshot` 自检三维与平面（`line` 与 `shaded` 双模式对照原图）。每轮创建/修改后，至少检查一张 `axon_3d` 和一张 `plan`；立面/剖面按需要检查。严禁使用 `osascript`、`screencapture`、鼠标/键盘自动化或截屏来“看”模型。`audit_model_geometry` 与 `render_view_snapshot` 都是纯只读命令，无需写授权、无需 `--receipt`；只写各自输出，零模型写入、零 revision 变化、零恢复写盘、零窗口抢焦点。

## 一、连接与发现

```bash
# 1) 找到运行实例的 socket：/tmp/oa-mcp-*/ipc/app.sock（多个时逐个试 get_target）
python3 scripts/openarchi-cli.py --socket /tmp/oa-mcp-XXXX/ipc/app.sock target
# 2) 上下文：revision、selection、写授权、design_process 摘要
python3 scripts/openarchi-cli.py --socket $SOCK context --params target.json   # params = get_target 返回的 target 对象本体
```

- `target` 参数到处复用：`{"document_session_id":N,"instance_id":"…","project_id":"…"}`（64 位 hex，不是 BIMOM instanceId，不是 Tapir 端口）。
- `get_context` 返回：`revision`、`selection`（元素 id 数组）、`active_design_option`、`write_authorization{status,enabled,authorized_revision}`、`design_process.reviews{review_count,latest_review,read_tool}`、`document_file.path`、`dirty`、`undo_available`。
- **写授权只能在应用界面授予**（主窗口顶部「AI 只读 / AI 可写」状态芯片点开 `MCP 设置…`，勾选 Allow AI to modify this project；只读拒绝时顶部横幅也可点「允许当前项目」）；`read_only`=未授予；`authorized`=已授权且与当前 revision 匹配；`interaction_blocked`=界面输入进行中（实时安全门，等输入结束重试即可）。CLI 永不自动开权；`authorized_revision` 过期后需重新授予（读刷新不续权）。遇到 `WRITE_NOT_AUTHORIZED` 按上方硬规则 1 立即向用户一句话请求授权，严禁模拟点击。
- **工作模式（AI 协作/手动编辑）只是界面显示密度**（2026-11-29 维护者修正）：切换模式不暂停、不改变已授权的 Agent 写入；两种模式下 MCP/CLI 操作模型完全等价。`paused_by_user` 状态仅保留给宿主内部暂停，不再由模式切换触发。

## 二、读：query_model（当前模型投影）

`query_model` 参数（`deny_unknown_fields`，多字段/错字段名即 `INVALID_REQUEST`）：

```json
{"target":{...},"expected_revision":N,
 "design_scope":{"type":"option","id":1},          // tagged 枚举：{"type":"all"|"main"} 或 {"type":"option","id":N}
 "ids":[24,25],                                     // 可选；省略=按 scope 全量分页
 "kind":null,"story":null,"region":null,            // kind ∈ ELEMENT_KINDS（"Concept mass"/"Zone"/…）
 "fields":["id","name","spatial_edit","quantities"],
 "limit":10,"cursor":null}
```

- **fields 白名单（多余字段 → `INVALID_PROJECTION`）**：`id, kind, story, name, shape, slab_contour, wall_contour, wall_surfaces, opening_joinery, spatial_edit, gsm_object, design_option, worksheet, annotation, spline, grid_element, layer, material, bounds, quantities, validation`
- `spatial_edit` 投影给出可编辑字段与单位：`{"operation":"patch_spatial","type":"concept_mass","height":12.0,"bottom_offset":0.0,"fields":[…],"units":{"height":"m",…}}`——**写入前必读**，高度以这里的实测值为准（名称里的 "H12m" 是创建时旧标签，不是事实）。

## 三、写：patch_spatial（体量/Zone 参数修改）

一次事务改多个对象；只改显式给出的参数，其余全部保留。

```json
{"target":{...},"expected_revision":N,
 "change":{"version":1,"creates":[],
   "edits":[
     {"operation":"patch_spatial","target":{"kind":"existing","value":24},
      "patch":{"type":"concept_mass","height":42.0}},
     {"operation":"patch_spatial","target":{"kind":"existing","value":25},
      "patch":{"type":"concept_mass","height":35.0}}]}}
```

- `Reference` 写法：`{"kind":"existing","value":<id>}`；临时对象用 `{"kind":"temporary","value":"<name>"}`。
- `SpatialPatch` 按类型 tagged：`{"type":"concept_mass","height":M,"bottom_offset":M,"name":"…","footprint":{…}}`；Zone 多一个 `purpose`。省略字段=保留原值。
- 高度单位米；语义为"设定为该值"——**增量请先读当前值再算绝对值**（教训：读数与提交之间模型可能被手动改过，prepare 响应里的 `before.height_m` 才是权威，不符就取消重prepare）。
- 概念体量轮廓编辑走 `footprint`（insert_node/move_node/offset_edge/fillet/chamfer 等，全局环索引，外环先于孔）；多面体拒绝轮廓编辑、形变体保持逐节点偏移。

## 四、事务：prepare → confirm → 回读（强制闭环）

```bash
# prepare：--receipt 落盘不可变请求记录（凭据）
python3 scripts/openarchi-cli.py --socket $SOCK prepare --receipt req.json --params change.json
# 响应含 preview_id（形如 <instance>-<session>-<n>）、changes[]（每对象 before/after）、expires_in_seconds
# 先核对 changes[].spatial_parameters.before 与查询一致；不符 → cancel 后重 prepare
# confirm
python3 scripts/openarchi-cli.py --socket $SOCK commit --receipt commit.json --params commit.json
# commit.json = {"target":{...},"preview_id":"…","request_id":"<新64hex>"}
# 独立回读：context 取新 revision → query_model 验证实际值
```

- **请求/身份落盘**：发送前把 `params` 与 `request_id` 存文件；结果未知（`OPERATION_OUTCOME_UNKNOWN`/超时）只按原 `request_id` 查 `get_operation`，**不重放、不换编号**。
- 取消预览：`cancel` 参数为 `{"target":{…},"preview_id":"…"}`（不是 request_id——2026-11-29 实测 `{"target","request_id"}` 报 `INVALID_REQUEST`）；预览过期会自动失效。
- 撤销：`undo` 参数 = `{"target":{…},"request_id":"<原request_id>","original_target":null}`；仅当它是栈顶事务时成功（否则 `UNDO_CONFLICT`）。
- 保存：`save_project`/`reopen_project` 参数为 `{"target":{…},"expected_revision":N,"filename":"纯文件名.json"}`（只传文件名，不带路径；中文等安全 Unicode 名允许；成功响应回传 `result.filename` 与 `result.path`，以 `path` 为权威保存位置；仅允许当前 MCP 项目保存目录，`INVALID_FILENAME` 会附清晰 `message` 与允许目录）。

## 五、其他常用方法（同一 socket）

| 方法 | 参数要点 | 说明 |
|---|---|---|
| `query_task_updates` | `{target,expected_revision,offset,limit(1..4)}` | 任务作用域更新历史；`effect`/`source_status` 给现状判定 |
| `query_design_reviews` | `{target,expected_revision,offset,limit(1..20)}` 或带 `review_id` 取详情 | 冻结审阅（简报/真实差异/反馈）；Agent 续作前必读。详情 `elements[].change` 为 `added/removed/modified/unchanged` 并给出真实字段变化，`summary` 计 `+N/~M/-K/={U}`，可选 `script_run_id` 绑定脚本运行；支持 Wall/Slab/Opening/Column/Beam/Roof/CurtainWall/Stair 冻结构件。摘要页严守 16 KiB。对象任务的 `review_element_patch` 只允许对冻结成员执行 `outline/height/thickness/width` 白名单内的一次有界修改。 |
| `prepare_task_update` | `draft{instruction,expected_result,sources[],claims[],statements[],expected_comparison,elements[]}` | 任务候选成员的受限修改（与任务当前 fingerprint 绑定） |
| `query_schedule` | 带 `name` 返回实时表格，缺省返回定义列表 | 清单永远是实时重算；可作为 A3 布局来源（`kind=schedule`） |
| `get_operation` | `{target,request_id,original_target?}` | 原操作状态回查（未知结果的唯一合法恢复路径） |

### 出图：模型清单布局与 PDF 套图

`prepare_publication_change` 复用同一 prepare/confirm 事务闭环，`edit` 为带类型枚举（`create_layout`/`update_layout`/`refresh_layout`/`create_set` 等）。布局来源 `source` 支持 `{"kind":"saved_view","view_id":N}`、`{"kind":"viewpoint","viewpoint_kind":"section","id":N,"scale":100}` 与 `{"kind":"schedule","schedule_name":"墙明细","page_index":1}`（`page_index` 为 1-based，可省略表示第 1 页；每页固定 40 行，超出时表格底部与 `PageReceipt.warnings` 明确分页，超页拒绝；清单页按纸面 1:1 排版，页脚为 `表 · A3 · OpenArchi` 或 `表 · 第 k / N 页 · A3 · OpenArchi`，不显示建筑比例 `1:1`）。

```json
{"target":{...},"expected_revision":N,"expected_context_revision":"<context_revision>",
 "edit":{"action":"create_layout","name":"A-401 墙明细","view_id":0,"update_mode":"automatic",
         "source":{"kind":"schedule","schedule_name":"墙明细"}}}
```

`query_publication {target,expected_revision}` 读取视图/布局/发布集及 `current`/`stale`/`missing` 状态；Manual 布局源变化只报 stale 并保留旧快照，显式 `refresh_layout` 后更新。`publish_pdf {target,expected_revision,set_id,output_dir,request_id}` 后台渲染不可变 A3 矢量 PDF；结果不明只按原 `request_id` 调 `get_publication_result`。新增可选 `auto_grid_dimensions` 与 `title_block`（见 P4 章节），省略时保持既有 PDF 逐字节不变。通过 `set_schedules` 删除或改名仍被布局引用的清单会被原子拒绝，错误信息指出引用它的布局名称。

### 只读视觉回读：render_view_snapshot

`render_view_snapshot` 独立发现（`describe_command {target…, "command":"render_view_snapshot"}` 取完整 schema），不会把 schema 塞进聚合 `get_native_schema`。读取 `target/expected_revision` 后，用 `view.kind` 选择视图；可选 `max_width`（320..=2000，默认 1200）与 `output_path`（绝对 `.png`，父目录必须已存在；拒绝符号链接/`..` 穿越，临时文件名短哈希 `.tmp` 原子替换）：

```json
{"target":{...},"expected_revision":N,
 "view":{"kind":"plan","story":0,"crop_m":null,"scale":null},
 "output_path":"/abs/existing-dir/plan.png"}
```

- `plan`：`story` 指定楼层；`crop_m`/`scale` 省略或 `null` 时按模型包围盒自动适配 A3。
- `axon_3d`：`origin_m`/`view_direction` 可省略（默认模型包围盒中心与 `[-1,-1,-0.8]`）；`crop_m`/`scale` 可省略；经 HLR 正交消隐渲染。
- `elevation`：`{"kind":"elevation","side":"south"|"north"|"east"|"west","scale":null}`，自动按可见模型包围盒外扩 2 m 生成对应方向正立面（south 看向 +Y、north 看向 -Y、east 看向 -X、west 看向 +X），含 HLR 与楼层标高线。
- `section`：`{"kind":"section","start":{"x":…,"y":…},"end":{"x":…,"y":…},"look_side":"left"|"right","depth_m":…,"z_min_m":…,"z_max_m":…,"scale":null}`，含闭合剖切填充、HLR 与标高线。
- `render_style`（可选，缺省 `line`）：`line` 是原有 HLR 线稿；`shaded` 在同 crop/scale 下叠加按 `Project.surfaces` 真实 RGB 与 transparency 的 Z-buffer 太阳漫反射填色、透明混合与细线稿，用于 `axon_3d` 与 `elevation`。`plan`/`section` 传 `shaded` 会明确返回 `INVALID_VIEW_SNAPSHOT`（不会静默忽略）；需要看平面/剖面时保持 `line`。
- `perspective_3d`（P2）：`{"kind":"perspective_3d","eye_m":[x,y,z],"target_m":[x,y,z],"fov_deg":52}`，可选 `up_m`（默认 `[0,0,1]`）；垂直视场角 1..179 度，eye 与 target 必须不同。`line` 是投影线框（不声称透视 HLR 消隐）；`shaded` 是与 axon/elevation 相同的 z-buffer 填色。
- `shaded` 硬化阴影（P2）：`perspective_3d`、`axon_3d`、`elevation` 的 shaded 填色都叠加确定性定向太阳硬阴影图（Shadow Map，1024²，`sun_direction` 默认 `[0.36,-0.48,0.80]` 指向太阳）。可选 `sun_direction:[x,y,z]`（有限非零）与 `shadows:false`（只关闭阴影图、保留漫反射）；受遮挡面明显变暗。
- `sheet`（P2）：`{"kind":"sheet","cells":[{"view":{…},"render_style":"shaded","label":"A · …"}, …4 个…]}`，严格 4 格（2×2，先左→右再上→下）。每格可选 `render_style`（`plan`/`section` 缺省 `line`，其余继承请求 `render_style`）与 `label`（缺省自动 `A · <kind>`），合成 2×2 带标签拼板与细分隔线。`view_kind:"sheet"`、`scale:null`。
- `cutaway_axon`（P5-A）：`{"kind":"cutaway_axon","story":N,"cut_offset_m":1.2,"floor_offset_m":-0.25,"view_direction":null}`，把某层 `[floor_offset_m, cut_offset_m]` 实心封顶水平带裁切后按正交轴测出图（`shaded` 带太阳+阴影，或 `line` 正交线网）；`cut_offset_m` 合法 `0.1..=5.0`（默认 1.2）、`floor_offset_m` 默认 -0.25。
- `arch_review`（P5-A）：`{"kind":"arch_review","story":N,"cut_offset_m":1.2}`，一次性合成带标签 2×2 审图板：西南 shaded 透视 + 该层 shaded 剖切轴测 + 该层 line 平面（**保留 Zone 标签与淡彩**）+ 南立面 shaded。看整体即可判断「形体 / 剖切 / 平面 / 立面」四要素，无需逐张切换。
- `show_zones`（P5-A，可选，默认 `false`）：控制 `axon_3d`/`cutaway_axon`/`elevation`/`section`/`perspective_3d` 是否绘制 Zone 实心体；默认 `false` 避免房间实体遮挡室内或投影出「假屋顶」阴影。`plan` 始终保留 Zone 标签与淡彩（不受该开关影响）。
- `crop`（P2）：请求级可选 `[x0,y0,x1,y1]`，归一化 0..1（原点左上，`x0<x1`、`y0<y1`）的像素空间局部放大参数；渲染完成后裁剪并放大回原输出尺寸。它与 `plan/axon` 的模型空间 `crop_m` 不同，不改 HLR/投影。
- GSM `DEFINE MATERIAL` 的实际颜色（Evaluation.custom_materials，合成 SurfaceId `0x40000000+`）现已在 shaded 快速视图与 3D 渲染里按面解析：OpenBrep 旋转楼梯的暖木踏步与蓝灰金属柱/扶手在 shaded 中双色可辨。
- 结构轴网：`GridElement` 在 `plan` 里画细点划轴线与两端圆圈轴号；`elevation`/`section` 里把沿视线方向的轴投影成竖点划线，上下圆圈轴号放在 crop 内，并与楼层标高线/右侧标高文字自动避让；显式 crop 不会被自动扩边。

成功 `result` 返回 `{status:"rendered", path, width, height, bytes, sha256, view_kind, render_style, scale, crop, warnings}`（`perspective_3d`/`sheet` 的 `scale` 为 `null`）；PNG 写入后用返回的 `path` 读取审阅。典型拒绝：`TARGET_MISMATCH`/`REVISION_CONFLICT`/`INVALID_VIEW_SNAPSHOT`/`INVALID_OUTPUT_PATH`/`SNAPSHOT_BUSY`。CLI 示例：`python3 scripts/openarchi-cli.py --socket $SOCK --timeout 60 call render_view_snapshot --params snap.json`（已在 `READ_ONLY` 白名单，无需写授权，也不需要 `--receipt`，始终只读）。

### 只读几何体检：audit_model_geometry

`audit_model_geometry` 与 `render_view_snapshot` 一样走独立 `describe_command` 发现（`describe_command {instance_id, project_id, document_session_id, "command":"audit_model_geometry"}` 取完整 schema），只把命令名加入 `command_names()`，请求 schema 绝不进入聚合 `get_native_schema`。它基于项目真实 `DerivedGeometry` / `display_bounds` / `plan_paths` / `wall_solid::vertical_range` / `Opening` 做确定性几何体检：**无需写授权、无需 `--receipt`，零模型写入、零 revision/dirty/undo/selection 变化、零恢复写盘、零窗口抢焦点**。CLI 已加入 `READ_ONLY` 白名单并提供 `audit` 别名；MCP 工具 `audit_model_geometry` 带 `readOnlyHint: true`，其 `inputSchema` 与 `describe_command.input_schema` 完全一致。

请求（`deny_unknown_fields`）：

```json
{"target":{...},"expected_revision":N,"story":null,"max_findings":100,"highlight_findings":false,"profile":"standard"}
```

- `profile`（可选，`"standard"`｜`"core"`，缺省即 `standard`）：`standard` 跑全部 **12** 条规则；`core` 只保留原有 6 条（`OVERLAPPING_ELEMENTS`/`CIRCULATION_WALL_CLASH`/`COLUMN_BLOCKS_OPENING`/`BELOW_STORY_BASE`/`FLOATING_ELEMENT`/`FRAGMENT_WALL`），用于早期方案的高容错检查。
- `story`（可选）：只返回归属该楼层或跨及该楼层的发现（`story` 不属于当前项目 → `INVALID_AUDIT_REQUEST`）。
- `max_findings`（可选，`1..=200`，默认 `100`）：截断上限；`truncated=true` 时 `summary` 仍统计全部过滤后的发现数。
- `highlight_findings`（P2，可选，默认 `false`）：true 时 host 在返回结果后把返回 findings 的 `element_ids` 去重并通过既有只读 `Editor::set_selection` 高亮（下一 host poll 生效），**仍无写授权/无 `--receipt`/无 revision、dirty、undo 变化**；`get_context.selection` / `context_revision` 会反映新选中。也可直接调用只读 `highlight_elements {target,expected_revision,element_ids:[…1..=256 唯一已存在…]}`（CLI READ_ONLY、MCP 独立工具、`describe_command` 可取完整 schema；未知 id 返回 `INVALID_HIGHLIGHT_REQUEST` 且不改选区）。

响应：

```json
{"status":"ok"|"issues_found","revision":N,"audited_elements":M,
 "summary":{"error_count":0,"warning_count":0,"by_code":{"FRAGMENT_WALL":1}},
  "findings":[{"code":"FRAGMENT_WALL","severity":"warning","element_ids":[10],
   "element_names":["Wall 010"],"story":0,"location_m":[30.04,1.0,1.4],
   "measured_value":0.08,"threshold_or_expected":0.15,
   "message":"…","fix_hint":"Extend Wall 10 by at least 0.070 m …"}],
 "truncated":false}
```

发现按 `severity`（`error` 先于 `warning`）、`code`、`element_ids` 升序确定性排序。`measured_value` 单位：`OVERLAPPING_ELEMENTS` 为重叠比（0..1），其余为米。

| code | severity | 判定（阈值） | `measured_value` |
|---|---|---|---|
| `OVERLAPPING_ELEMENTS` | error | 同类型 `Wall`/`Column`/`Slab`/`Ramp`/`Stair`/`Beam`/`Roof` 之间 3D 包围盒重叠且 XY 轮廓交集面积 ≥ 较小构件轮廓面积的 `0.50`（如方柱套圆柱、重复同位柱/墙/板/坡道）；宿主墙与门窗洞口、垂直 L/T 墙角正常搭接不误报 | 重叠比 |
| `CIRCULATION_WALL_CLASH` | error | `Ramp`/`Stair` 3D 实体横向切入 `Wall` 超过 `0.05 m` 且垂直 Z 重叠超过 `0.10 m`，且穿越区域未被该墙上的 `Door`/`Window` 洞口净空完整覆盖；正常贴墙侧靠（交集面积为 0）不误报 | 横向穿入深度 (m) |
| `COLUMN_BLOCKS_OPENING` | error | `Column` 3D 包围盒与 `Door`/`Window` 洞口净空间在 X、Y、Z 三轴交叠均 `> 0.02 m`（`element_ids` 依次为柱、洞口、宿主墙） | 三轴最小交叠量 (m) |
| `BELOW_STORY_BASE` | error | `Ramp`/`Stair`/`Wall`/`Column`/`CurtainWall` 的派生 `z_min` 低于其理论允许底面超过 `0.02 m`。`Wall`/`Column`/`CurtainWall` 的允许面 = `story_elevation + authored_bottom_offset`（显式负 `bottom_offset` 视为有意）；**坡道负 `bottom_offset`（负起坡刺穿地坪）不是允许量，会被报错**；`Stair` 无 `bottom_offset` 字段，其理论斜板底 = `story_elevation - slab_thickness * hypot(run,total_rise) / run`，正常斜板下垂不误报，**低于该理论斜板底 >0.02 m 的异常刺穿仍报错**。正常 `Slab`/`Beam` 从 `top_offset` 向下挤出，绝不误报 | 低于理论允许面的深度 (m) |
| `FLOATING_ELEMENT` | warning | 非最底层（`story_elevation > min_story_elevation + 0.05`）的 `Wall`/`Column`/`Ramp`/`Stair`/`CurtainWall`，其 `z_min` 下方 `0.05 m` 垂直容差内没有 XY 投影交叠的承托实体（`Slab`/`Beam`/`Wall`/`Column`/`Roof`/`Ramp`/`ConceptMass` 的顶面）；底层构件与有柱/墙承托的悬挑楼板不误报 | 悬空高度差 (m) |
| `FRAGMENT_WALL` | warning | 直墙长度或弧墙参考弧长 `< 0.15 m` 的疑似意外碎片墙 | 墙长 (m) |
| `BEAM_PROTRUDES_WALL` | error | 横梁穿越墙/幕墙，端头探出外皮 `0.020..=0.500 m`（>0.5 m 视为有意悬挑，停在墙芯内忽略）；或梁顶高出上覆楼板/屋面顶 `>0.02 m` 且 XY 重叠 `>0.02 m²`（梁穿刺楼面） | 探出/穿刺深度 (m) |
| `COLUMN_EMBEDDED_IN_WALL` | warning | 柱/墙 Z 重叠 `>0.10 m` 且柱轮廓与墙精确交集面积 / 柱面积在 `0.05..=0.90`（贴面 `<0.05`、完全包在墙内 `>0.90`、柱占洞口净空均除外） | 嵌入比 |
| `RAMP_LANDING_STEP` | error | 同层坡道端点相距 `<0.25 m` 而行走顶面高差 `>0.03 m`；或坡道端点距楼板轮廓 `<0.25 m` 而楼板顶面高差在 `0.05..=0.45 m`（跨层远离楼板的坡道除外） | 高差 (m) |
| `WALL_ENDPOINT_GAP` | warning | 同层墙实体的端头与相邻墙之间有真实 `0.005..=0.12 m` 空气缝、Z 重叠 `>0.10 m` 且无洞口或第三墙/柱桥接（L/T 零缝搭接除外）——用 `wall.chain` 共享端点可根除 | 缝隙 (m) |
| `CURTAIN_BEAM_Z_CLASH` | error | 横向幕墙/梁对 XY 实体重叠 `>0.02 m²` 且 Z 重叠 `>0.02 m`（梁沿幕墙平面、顶/窗台接触 `<=0.02 m` 除外） | Z 重叠 (m) |
| `ROOF_EDGE_UNPROTECTED` | warning | 顶面 `>= 最低层标高+2.0 m` 的楼板（无更大同层上覆板/屋面覆盖该边）的外轮廓或面积 `>=4.0 m²` 的洞口边，被连续暴露 `>3.0 m` 而 `0.40 m` 内无「脚 `<=` 板顶+0.10 m、顶 `>=` 板顶+0.60 m」的墙/栏杆/幕墙——`slab.parapet` 会按环外皮精确生成女儿墙并可留 `<=1.6 m` 楼梯/坡道口 | 连续暴露长度 (m) |

每条 finding 都带确定性非空 `fix_hint`（含量化修复建议）。`profile=standard` 的完整 12 条规则在对话、CLI 与 MCP 三端完全一致。

CLI（无需写授权与 `--receipt`；`audit` 别名与 `call audit_model_geometry` 等价）：

```bash
python3 scripts/openarchi-cli.py --socket $SOCK --timeout 60 call audit_model_geometry --params audit.json
python3 scripts/openarchi-cli.py --socket $SOCK --timeout 60 audit --params audit.json
```

MCP stdio：`tools/call` `{"name":"audit_model_geometry","arguments":{"target":{...},"expected_revision":N,"story":null,"max_findings":100}}`；返回 `structuredContent` 与 CLI `result` 完全一致。典型拒绝：`TARGET_MISMATCH`/`REVISION_CONFLICT`/`INVALID_AUDIT_REQUEST`（`max_findings` 越界或 `story` 不存在）/`AUDIT_BUSY`（同实例已有一次体检在跑，取同一 revision 重试即可）/`AUDIT_TIMEOUT`。

### 看图推断建模四步工作法（Agent 建房必走）

1. **读图产出简报**：先从图纸/参考图读并写下结构轴网（X/Y 轴号与坐标）、悬挑方向与出挑尺寸、层高模数、表面色表（`material` → 颜色/用途）与功能分区简报，再动脚本；不先建几何。
2. **分模块脚本**：超过 120 个构件的复杂建筑按「结构轴网、外围护与洞口、室内与交通核、屋顶雕塑」拆成多个独立模块脚本，每个模块首次提交得到自己的 `run_id`；后续修改只用该模块自己的 `run_id` 作为 `base_run_id`（需要删减旧输出时加 `--remove-obsolete`），各模块互不干扰，其它模块构件 ID 与内容 100% 零改动。
3. **体检清零**：每次 `commit` 后立刻跑 `audit_model_geometry`，把全部 `error` 清零（`status=="ok"`）；`warning` 逐条确认是有意设计还是需修复，不要把 error 留给视觉复核。
4. **双模式回读迭代**：再跑 `render_view_snapshot` 的 `line` 与 `shaded`（`axon_3d` 与 `elevation`）对照原图逐轮精修，禁止使用 `osascript`/`screencapture` 截屏。

错误码速查：`TARGET_MISMATCH`（target 不属于本实例）· `REVISION_CONFLICT`（重取 context）· `CONTEXT_CONFLICT`（选择/故事变了，取 `expected_context_revision`）· `WRITE_NOT_AUTHORIZED`/`WRITE_AUTHORIZATION_SUSPENDED`（写授权未授予/被暂停；前者按上方硬规则 1 立即一句话请用户授权，**严禁 `osascript`/鼠标自动化**）· `USER_INTERACTION_ACTIVE`（等界面空闲）· `INVALID_PROJECTION`/`INVALID_REQUEST`（字段白名单/参数形状——对照本文）· `INVALID_FILENAME`（仅传纯文件名，看 `message` 中的允许目录）· `UNDO_CONFLICT`。

## 六、批量与脚本

重复性批量操作优先 `script` 子命令（`scripts/openarchi-script.py`，单进程串联多次调用，减少往返）；同 socket 的 `call METHOD` 可调用目录内全部能力（以 `get_native_schema.commands` 列表枚举为准）。

脚本 v2（`Source.version=2`，单次最多 256 个构件；普通出站入站帧仍限 64 KiB，只有 `prepare_script` 命令放宽至 256 KiB，CLI、`openarchi-script.py` 与 Python runner 已同步）在 v1 `proposal.mass` 之外提供 Python SDK **0.5.0**（高层建筑语意装配器与治理支持见文末 P5-D1 与 P7-D 章节；`script capabilities` 的 `sdk_version` 为 `'0.5.0'`）：
- 材质开放全部 13 种内置表面：`concrete`、`plaster`、`timber`、`greenery`、`paving`、`glass`、`road`、`soil`、`metal`、`fabric`、`black_iron`、`aluminium`、`white_plaster`；此外 `proposal.surface.define(name=..., color=(r,g,b), transparency=0)` 先在 `edits` 最前写入 `upsert_surface`，同批及后续受控重算的所有构件 `material=` 可直接引用该自定义名（如 `savoye_dark_green`）。
- 构件能力：`proposal.stair.u_turn` / `proposal.stair.l_turn`（P2 原生 L/U 折返梯，见下）、`proposal.gsm.place`（P2 原生 HSF 直读，见下）、`proposal.wall.segment`（支持 `bottom_offset` 墙底抬高与可选 `arc`）、`proposal.wall.arc`、`proposal.wall.rectangle`、`proposal.slab.rectangle/polygon`（支持可选 `arcs` 弧边）、`proposal.opening.door`（支持 `door_style='single'|'double'`）、`proposal.opening.window`、`proposal.opening.void`（独立无框 `VoidOpening`）、`proposal.opening.wall_void`（宿主墙内无框净洞口 `OpeningKind::Void`）、`proposal.opening.corner_window`、`proposal.column.rectangular/circular`、`proposal.beam.segment/arc`、`proposal.roof.rectangle/polygon`、`proposal.curtain_wall.segment`（可选 `frame_material` / `panel_material`）、`proposal.curtain_wall.arc`（真圆弧框玻双材质）、`proposal.stair.straight`、`proposal.ramp.straight`、`proposal.railing.segment`、`proposal.zone.polygon`、`proposal.grid.line`。
- M2 原生坡道：`proposal.ramp.straight(key=..., start=(x,y), end=(x,y), width=…, total_rise=…, bottom_offset=0.0, slab_thickness=0.18, side_wall_height=0.0, side_wall_thickness=0.10, story=…, layer=0, material='white_plaster')`。`start/end` 是板顶中心线两端；起点底面恰在 story elevation + bottom_offset，终点顶面到达 + total_rise（0 表示水平平台，正 rise 必须不小于 slab_thickness），可选两侧实心矮墙。几何是一个闭合连续 U 形截面，不会把起坡刺入楼面。清单 `kind='Ramp'`（不是 Roof），含 Ramp 的文档才升 v61，旧 v60 字节保持不变。
- 结构轴网 SDK：`proposal.grid.line(key=..., start=..., end=..., marker='A', line_pattern='dash_dot', radius_m=0.3, text_height_m=0.25, …)`；`marker` 是 `label` 的别名。`grid = proposal.grid.orthogonal(xs=[0,4,8], ys=[0,2.5,5], x_labels=['A','B','C'], y_labels=['1','2','3'], margin=1.5)` 一次生成 X/Y 轴并返回查找对象：`x,y = grid.point('B','3')` 可直接作为柱/墙起终点坐标（`grid.x('B')`/`grid.y('3')` 也可用）。`line_pattern='solid'|'dash_dot'`；默认 `dash_dot` 打印细点划线。
- 真曲面出图（M1 起）：圆柱与圆弧墙已在 `render_view_snapshot`、立面/剖面/3D 文档及 PDF HLR 中自动提取精确视向轮廓边，**严禁在圆柱内塞入方形柱芯凑轮廓线**。
- 示例：`examples/scripts/two_story_pavilion.py`。SDK v2.1+ 语义防呆：板用 `top_offset`（别名 `elevation`）表达**相对所属楼层顶面**的偏移（首层 0、二层也 0，不叠楼层标高），门窗用 `center_offset`（别名 `offset`）表达**洞口中心**沿墙起点距离（不是左边缘）；新旧名同时传且值冲突会报 `ValueError`，详见各方法 docstring。

受控重算：`proposal.set_base_run(run_id, preserve_user_modified=False, remove_obsolete=False)`，或在 `script build` 时加 `--base-run RUN_ID [--preserve-user-modified] [--remove-obsolete]`。重算把仍未被手改、未锁定的构件降级为保留原 ID 的 `update`（材质变化同步通过 `UseSurface` 更新），并把同批门窗宿主重映射到原墙 ID。默认遇到手改构件原子拒绝 `SCRIPT_USER_MODIFIED_CONFLICT`（附 `keys`）；`preserve_user_modified` 下逐字节保留并在记录 `skipped_user_modified` 声明。`remove_obsolete` 只删除仍未改动且未锁定的旧输出；手改构件绝不自动删除。

`script build` 仍只生成离线提案，`prepare/commit/undo` 流程不变；提交后 `inspect_script` 的 provenance 返回 `skipped_user_modified`、`removed_keys` 与逐 key 状态。v2 脚本记录触发文档格式 v60（v1 记录仍为 v44，旧工程字节不变）；含原生 Ramp 的文档才触发 v61（纯 Ramp 升 v61，旧 v60 文档导出字节不变）；错误码还包括 `SCRIPT_BASE_RUN_NOT_FOUND`、`SCRIPT_BASE_ELEMENT_MISSING`、`SCRIPT_V2_UNSUPPORTED_GEOMETRY`、`SCRIPT_V2_EXCEEDS_256_ELEMENTS`、`SCRIPT_REMOVE_NOT_OWNED`。

## 维护纪律（写进 AGENTS.md，随开发同步）

1. **同一变更内更新**：改 `automation_ipc.rs`/`automation_registry.rs`/`spatial_edit.rs`/CLI/MCP 适配器的变更，必须同步更新本 SKILL.md 的对应契约与示例，并跑一次真实 socket 冒烟验证示例可用；只改文档不算验证。
2. **冲突时以源码为准**并立即修正本文；发现文档与实际行为不符是缺陷，按缺陷修复，不在本文里记录"历史行为"。
3. **示例必须可复制执行**：所有 JSON 是完整可发的请求；新增方法给出最小成功 + 一个典型拒绝示例。
4. 打包：本技能随 `package-macos.sh` 进入 `Contents/Resources/OpenArchiMCP/skills/`，包内副本与仓库副本同源。

方向二验收补充（2026-12-16）：`query_design_reviews` 的 `elements[].change` 支持 `added/removed/modified/unchanged` 与真实字段差异，摘要含 `+N/~M/-K/={U}`；脚本 v2 记录与含 `script_run_id` 或建筑快照的审阅使用文档格式 60。脚本案例如 `examples/scripts/two_story_pavilion.py`、`concept_masses_zones.py`、`annex_pavilion.py`；重算仍只生成离线提案，必须走 prepare/commit。

## P1（2026-12-17）：按需发现、自定义表面、双材质真弧幕墙、墙 Void

### 聚合 `get_native_schema` 是紧凑目录，不再返回全量 $defs
`get_native_schema` 的顶层历史键名仍保留（`commands`、`version`、各能力版本、`schema`、`*_schema` 等），但 `schema` 仅是 `NativeBatch` v1 的核心公共字段摘要（`version`、`creates[].name/story/layer/material/geometry`、`edits` 指引），不含 34 种构件的 `$defs`；`discovered_schema` 与 `prepare_output_schema` 也被延迟（`x-openarchi-schema-catalog: describe_command`）。`schema_mode="catalog"`、`schema_discovery.command="describe_command"` 和 `workflow` 列出按需发现入口。2026-12-17 实测 `serde_json::to_vec` 紧凑目录 **32,102 bytes**（旧 130,579），CLI stdout 34,899 bytes。历史 `--presentation full` 使用内部 `get_native_schema_full` 兼容旧全量视图，它不在 `commands` 中，不是普通建模 API。

**按需发现示例**：先取 target，然后：

```bash
python3 scripts/openarchi-cli.py --socket $SOCK target > target.json
python3 scripts/openarchi-cli.py --socket $SOCK describe --params d.json
# d.json = {"instance_id":"…","project_id":"…","document_session_id":N,"command":"curtain_wall"}
```

`describe_command` 可查 `wall`、`slab`、`column`、`beam`、`roof`、`stair`、`opening`、`curtain_wall`、`upsert_surface`、`use_surface`、`set_schedules` 等所有命令，返回完整 `input_schema`/`parameters_schema`（含 `$defs`）与 `semantics`。不要从聚合 `schema` 猜构件字段；每次只读需要的 variant 完整 schema。MCP `--presentation compact`（默认）的 `tools/list` 中 `prepare_native_change.inputSchema` 只是通用外框（`change: {"type":"object"}`，约 822 bytes，无 `$defs`），工具描述明确要求先 `describe_command`；`--presentation full` 恢复旧 57 KB 全量 `prepare_native_change` schema（`$defs` 完整）。两种模式都保留 `publication` 等既有按需发现。

**帧预算**：普通入站帧上限仍 65,536 bytes（普通查询 128 KiB 出站护栏也不变），仅 method 为 `prepare_script` 的帧上限为 **262,144 bytes**；CLI、`openarchi-script.py` 的 `build.json`/`prepare.json` 读取，以及 `tools/python-sdk/openarchi/runner.py` 的 build.json 检查均为 262,144。拿普通方法发 70,000 bytes 的 JSON 会得 `INVALID_FRAME`/`CLI_INPUT_ERROR`；`prepare_script` 70,000 bytes 会被读入（若参数无效则是 `INVALID_REQUEST`，不是帧拒绝）；262,145 bytes 才被帧层拒绝。

### `operation=upsert_surface`（`prepare_native_change` / `prepare_script` 的 edits）
```json
{"version":1,"creates":[{"name":"ink_wall","story":0,"layer":0,"material":"savoye_dark_green","geometry":{"type":"wall","start":{"x":0,"y":0},"end":{"x":4,"y":0},"thickness":0.25,"height":3.0}}],
 "edits":[{"operation":"upsert_surface","name":"savoye_dark_green","color":[32,68,42],"transparency":0}]}
```
- 按名（trim + 不区分大小写）幂等：同名保留 SurfaceId 并更新 RGB/透明度；不存在才在 `Project.surfaces` 分配新 id。name 需 1–256 UTF-8 bytes，`color` 为 3 个 0..255，transparency 为 0..95；错误整批原子拒绝。同名重复 upsert 不会新建 surface。保留原 surface 的 texture/imported 引用。`surface_change` 返回 before/after；共享 `SetSurfaces` 事务，Undo/Redo 完整。
- `Create.material` 字段现在是**字符串**：接受兼容的 13 个内置 snake_case 名（`concrete`、`white_plaster`、`black_iron` 等）、旧名/别名、项目自定义表面名或十进制 SurfaceId 字符串（如 `"14"`）。若同批先 upsert 自定义名，create 可同批直接引用；同一 batch 的 SetSurfaces 排队在 AddElements 之前。`describe_command({"command":"upsert_surface"})` 取精确 schema；`command_names()` 包含 `upsert_surface`。

### `CurtainWallSpec`：真圆弧 + 框玻双材质
`curtain_wall` geom 的 `spec` 新增全部 `#[serde(default, skip_serializing_if="Option::is_none")]`：`arc: {radius, clockwise, large_arc}`、`frame_surface: SurfaceId`、`panel_surface: SurfaceId`（JSON 可用 canonical 名 `"BlackIron"`/`"Glass"` 或数字 id）。`arc` 表示 start→end 的精确圆弧基线；基线长度/面积按弧长，`column_count` 等分竖梃按弧长切线扫掠，横梃与平面路径沿圆弧分段/边线；HLR、plan、shaded 都使用同一派生网格。`frame_surface` 作用于边界框/竖梃/横梃（black iron 等），`panel_surface` 作用于玻璃面板（决定 shaded RGB 与 alpha）；各自省略时回退 `element.material`。三维 view render 使用这两色；`view_snapshot` shaded 对玻璃应用 surface transparency。
```json
{"type":"curtain_wall","spec":{ ...原有 boundary_frame/mullion/transom/panel_thickness_m,
 "arc":{"radius":3.0,"clockwise":true,"large_arc":false},
 "frame_surface":"BlackIron","panel_surface":"Glass"}}
```
Python：`proposal.curtain_wall.arc(key, start,end,radius, clockwise=False, large_arc=False, height, bottom_offset=0..., column_count=8,row_count=1, frame_material='black_iron', panel_material='glass', …)`；`curtain_wall.segment(..., frame_material=None, panel_material=None)`。可先 `surface.define` 再传其名称。`arc` 不含门/窗扇或自定义分圆模式。

### 宿主墙真无框洞口 `OpeningKind::Void`
原生 `opening` geometry：`{"type":"opening","host":{"kind":"existing","value":墙id},"opening":"void","width":2.3,"height":1.8,"sill":0.70,"offset":2.0}`（`offset` 是中心沿墙起点距离）。Python `proposal.opening.wall_void(key=..., host='wall_key', width=..., height=..., sill=..., center_offset=..., story=None, layer=0, material='white_plaster')`。Void 在宿主墙实体切出完整贯通矩形、无 frame/leaf/glazing（`opening_joinery::generate` 对 Void 返回空，`pane=None`），`query_model` kind 为 `"Void"`，`ELEMENT_KINDS` 已加入 `Void`；Door/Window 清单按 kind 过滤不会统计它，要统计它需显式 `kinds=["Void"]`。与既有独立 `void_opening` 几何不同，不要混名。

### 存储格式 v62
仅当 CurtainWall 的 `arc`/`frame_surface`/`panel_surface` 任一存在，或任何 Opening 为 `OpeningKind::Void`，`JsonAdapter::export` 才写 `schema_version=62`；v62 导入时若没有这些字段则拒绝，v61 文档带这些字段也拒绝。旧 v44–v61 文档的 version 推断/字节不变（实测前阶段生成的真实 v59/v60/v61 正文逐字节一致，只有既有 import 会剥离的两个 `_openarchi_*` 保存信封字段除外）；仅自定义 surfaces 或普通 Door/Window/直幕墙不触发 v62（自己仍是旧号）。v62 保存→重开等值并保留 Undo/Redo。


## P2（2026-12-17）：OpenBrep HSF 外挂直读 + L/U 折返梯 + look 拼板阴影 + 体检高亮

### `proposal.gsm.place` — 免转换器原生 HSF 目录直读（SDK 0.2.5）
```python
proposal.gsm.place(key='spiral', library_path='/absolute/path/to/hsf/旋转楼梯',
                   object_name='旋转楼梯', position=(1.6, 1.8), rotation_degrees=0.0,
                   parameters={'height': 3.2, 'num_steps': 14}, story=None, layer=0,
                   material='concrete', bottom_offset=0.0)
```
- `library_path` 必须是绝对路径，可为单个 HSF 对象目录（`paramlist.xml` + `scripts/{1d,2d,3d,vl,ui,pr}.gdl`）或含多个 HSF 对象的库根；`object_name` 省略时只有唯一对象才自动选择，否则报 `HSF_OBJECT_NAME_REQUIRED`。只读源目录、零外部转换器/零 Archicad 进程；不支持时回显明确 `HSF_*` 错误。
- `parameters={name: finite_number}` 覆盖默认参数（名称大小写不敏感，`Stair` 的 `DEFINE MATERIAL` 颜色保留在评估结果里）；`position` 是放置平面点（米），`rotation_degrees` 绕 Z，`bottom_offset` 相对所属楼层。`material` 只是元素回退表面，HSF 自己 `DEFINE MATERIAL` 的面颜色优先。
- 写入项目的是冻结 `GsmObject { spec: Bundle(definition+source identity+macros) }`：`.openarchi.json` 自带 `Definition`（paramlist 参数/脚本/bundle/源 hash），脱离外部 HSF 目录仍能评估、出图与重开；源目录从未被修改、不入库。`proposal` 需 v2 脚本（`_v2`）；受控重算用同一 stable key + `set_base_run(run_id)` 会把已有构件降级为同 ID `update`（重算参数、保留身份），默认遇手改拒绝；支持 Undo/Redo 与存盘重开。原生等价输入为 `prepare_native_change` 的 geometry `{"type":"gsm_object","instance":{"library_path":…,"object_name":…,"parameters":…,"position":{"x":…,"y":…},"rotation_degrees":…,"bottom_offset":…}}`（旧 `definition_id` / `bundle` 输入仍兼容）。写入非 straight 的 L/U 折返梯后文档到 v63。

### 原生 L/U 折返楼梯（`StairKind`）
- Rust `src/stairs.rs` `StairKind::Straight | UTurn | LTurn`，`StairSpec.kind` 有 `#[serde(default)]` 且 straight 序列化不写 `kind`（旧直跑字节 100% 不变；仅非 straight 才升文档 v63；读入 v63 会正确降到旧链）。
- SDK：`proposal.stair.u_turn(key=..., start=(x,y), end=(x,y), width=…, total_rise=…, risers=18, slab_thickness=0.10, handrail_height=1.0, story=…, layer=0, material='concrete')`，`l_turn` 同签名。`start`/`end` 是轴对齐包围矩形对角点（不是直线 flight 的起终点）；`width` 是单跑宽度：U 需 `|dx| >= 2*width` 且 `|dy| >= width+0.30`，L 需两轴均 `>= width+0.30`（不满足时明确 validate 错误）。
- 几何由高度分层（global Z bands）的矩形柱体 union 闭合网格生成（顶部 tread/landing 踏步、`tread_lines`、两条跑各两侧共 4 段 sloped handrails、`plan_outline` 真 L/U 平面轮廓），体积/面积与参数一致；L/U `plan_outline`（非包围盒）驱动 GUI 平面/框选、`render_view_snapshot` plan 与 P4 后的 `src/publication/` 平面捕获；直线梯仍用原 section sweep 并保持既有平面输出零退化。`snapshot.clipped` 支持 marquee/Z 裁剪（`cutaway_view`、`screen_selection`、`ray_hit` 均走同一裁剪）。
- 原生 geometry 是 `{"type":"stair", ..., "kind":"u_turn"|"l_turn"}`，`describe_command("stair")` 取 schema。

### Ramp 全路径裁剪补齐
- `DerivedRamp::clipped`（`cutaway_geometry::clip_mesh` 通用闭壳半空间裁剪，支持凸 marquee 与 Z range；凹 marquee 明确报不允许而非静默凸包）接到 `cutaway_view::view_surface_mesh/cutaway_mesh`、`screen_selection` 的 surfaces/edges、`derived_queries::ray_hit` 与 `render.rs` marquee 填色。M2/M4 遗留的“Ramp 忽略裁剪”不再存在；Ramp 用 `clipped(None,None)` 仍返回原 28 三角的原完整实体。
- `render_view_snapshot` 的 Ramp section 仍可看坡道剖面；native ramp 的 `RampSpec` 语义未变。

### `look` 升级与 `render_view_snapshot`（详见上“只读视觉回读”）
- `perspective_3d {eye_m,target_m,fov_deg[,up_m]}`：真实透视相机（`line` 线框、`shaded` z-buffer 填色）；shaded `perspective_3d/axon_3d/elevation` 均带 1024² 定向太阳硬阴影图（`sun_direction` 可选，`shadows:false` 可关闭对照），玻璃仍按 transparency 透明混合。GSM 的 `custom_materials` 逐面 RGB 进 shaded 与 3D 渲染。
- `sheet` 2×2 带标签拼板（4 格各自 `view/render_style/label`，可分别为 shaded 或 line）与 `crop:[x0,y0,x1,y1]` 归一化局部放大；输出 `view_kind` 为 `sheet`/`perspective_3d`，`scale:null`。旧的 plan/axon/elevation/section 请求 schema/语义与线稿字节兼容（只多可缺省 `crop`/`sun_direction`/`shadows` 字段）。

### 体检高亮（Tapir `highlight_failures` 式）
- `audit_model_geometry` 请求新增可选 `highlight_findings:true`；host 在审计 worker 返回后把 findings 的 `element_ids` 去重，于下一次 host poll 用既有 `Editor::set_selection` 选中（只读、无写授权、无 `--receipt`、不改 revision/dirty/undo、不写盘、不抢焦点）。
- 独立只读命令 `highlight_elements`：请求 `{target, expected_revision, element_ids:[1..=256 个唯一已存在 id]}`；成功返回 `{status:"highlighted", element_ids, count, revision, context_revision}`；空/重复/过多/不存在 id → `INVALID_HIGHLIGHT_REQUEST`。CLI 已在 READ_ONLY（`highlight` 别名），MCP 独立工具 `highlight_elements`（只读提示），两者可用 `describe_command` 取完整 schema。

## P4（2026-12-17）：只读 IFC4 导出 + 出图尺寸/图签 + 折返梯真实平面

### 只读 `export_ifc`（原生 IFC4 STEP-21 文件）
- 纯只读命令：不需要写授权、不需要 `--receipt`，**绝不触发 `WRITE_NOT_AUTHORIZED`**，不改变 revision、`dirty`、selection 或 undo 栈，只新增一个 `.ifc` 输出文件。CLI 已加入 `READ_ONLY`（别名 `export_ifc`，默认超时 120s）；MCP 独立工具 `export_ifc` 带 `readOnlyHint: true`；`describe_command {target…, "command":"export_ifc"}` 返回完整 `input_schema`。
- 请求（`deny_unknown_fields`）：
```json
{"target":{...},"expected_revision":N,
 "output_path":"/abs/existing-dir/model.ifc",
 "file_name":"model.ifc","timestamp":"2026-12-17T10:00:00","include_geometry":true}
```
  - `output_path` 必须是绝对路径：既可为现有普通目录（与可选纯文件名 `file_name` 拼成目标），也可为绝对 `.ifc` 文件。相对路径、包含 `..` 的父目录穿越、符号链接目标、非 `.ifc` 扩展名、父目录不存在或不是普通目录，统一返回 `INVALID_EXPORT_PATH`。
  - `file_name` 只能是不含 `/`、`\`、`..` 或控制字符的纯文件名（≤255 bytes）；`file_name`/`timestamp` 同时写入 `FILE_NAME` 元数据以保持确定性；`include_geometry` 缺省为 `true`（false 时保留空间结构与语义，不写实体网格）。
  - 成功 `result` 返回 `{read_only:true, revision, path, receipt:{file_name,total_entities,type_counts,storey_count,space_count,surface_style_count,validation_passed,warnings,bytes_written}, validation:{total_entities,type_counts,project_count,building_count,storey_count,triangulated_face_set_count,rel_voids_count,rel_fills_count,triangle_count,vertex_count,max_id}}`。导出先在内存完成并通过 `validate_ifc4_text`，再原子安装文件；失败不留下半成品。
- 典型拒绝：`TARGET_MISMATCH` / `REVISION_CONFLICT` / `INVALID_EXPORT_PATH` / `IFC_EXPORT_BUSY` / `IFC_EXPORT_FAILED` / `IFC_EXPORT_TIMEOUT`。
- 映射：`Wall→IFCWALL`、`Slab→IFCSLAB`、`Door/Window→IFCDOOR/IFCWINDOW`（Void→`IFCOPENINGELEMENT`+`IFCRELVOIDSELEMENT`）、`Stair→IFCSTAIR`；GSM 外挂物件的对象名或冻结定义名含 `stair`/`spiral`/`楼梯`（不区分英文大小写）时映射 `IFCSTAIR`，其余保持 `IFCBUILDINGELEMENTPROXY`。GSM 脚本 `DEFINE MATERIAL`（`Evaluation.custom_materials`，合成 SurfaceId `0x40000000+`）会按真实 RGB 与透明度输出 `IFCCOLOURRGB` / `IFCSURFACESTYLERENDERING` / `IFCSURFACESTYLE`。
```bash
python3 scripts/openarchi-cli.py --socket $SOCK --timeout 120 call export_ifc --params export.json
# 典型拒绝：output_path 传相对路径或 "/abs/ok/../escape.ifc" -> INVALID_EXPORT_PATH
```

### `publish_pdf` 可选 `auto_grid_dimensions` 与 `title_block`
```json
{"target":{...},"expected_revision":N,"set_id":1,
 "output_dir":"/abs/existing-dir","request_id":"p4-publish-1",
 "auto_grid_dimensions":true,
 "title_block":{"drawing_number":"A-10","date":"2026-12-17","revision":"Rev A","project_name":"项目名称"}}
```
- 两个字段均可省略；省略（或 `auto_grid_dimensions:false`、`title_block:null`）时走原历史路径，PDF 与发布结果逐字节兼容。`auto_grid_dimensions:true` 在正交轴网外生成两道尺寸：内侧相邻轴间距、外侧总尺寸，数字带白色遮罩。`title_block` 在 A3 右下角生成标准中文图签（项目名称、图名、比例、楼层/来源、图号、日期/版本），多页套图自动追加页号，图纸内容被白色不透明底遮住、页脚仍在其下方。
- 平面捕获现读取原生 `StairSnapshot::plan_outline` 与真实 `tread_lines`；U/L 折返梯显示真实凹口轮廓（不再是 4 点包围矩形），straight 梯保持原输出。Manual 布局仍发布保存快照并报告 stale。结果不明仍只按原 `request_id` 调 `get_publication_result`，不重放。

## P5-D1（2026-12-20）：Python SDK 0.3.0 高层建筑语意装配器 + v64 折返坡道 + Wall `reference_line` + 12 条体检 + 审图视图

SDK 0.3.0 把 v64 原生折返坡道、Wall `reference_line`、12 条几何体检与 `arch_review`/`cutaway_axon` 审图封装成"AI 一看就会用"的高层语意装配器。所有语意调用都在客户端展开为受控 v2 原语（`creates`），与 `set_base_run` 受控重算 100% 兼容——重算只更新几何、保留稳定 key 与元素 ID。`script capabilities` 的 `sdk_version == '0.3.0'`。批量展开的 key 均确定性、符合 `KEY` 正则（`[A-Za-z][A-Za-z0-9_-]{0,63}`），且不突破单脚本 256 构件上限。

### 墙体参考线对齐（`align`）
- `proposal.wall.segment(..., align='center')`、`proposal.wall.arc(..., align='center')`、`proposal.wall.rectangle(..., align='center')` 支持 `'center' | 'inside' | 'outside'`，并接受别名 `'inner' -> inside`、`'outer' -> outside`。
- 归一化为 `inside/outside` 时在 wall geometry 写入 `reference_line`（`Inside` 为 `-thickness/2`、`Outside` 为 `+thickness/2`，沿 `+X` 墙的左侧法向 `(-uy, ux)=+Y`）；`'center'` 不写该键，旧脚本序列化逐字节不变。
- `wall.rectangle(align='outside')` 让四面外皮精准贴齐矩形外框；CCW 环用 `inside` 会把墙体内缩。

### 连续自动闭合墙链 `proposal.wall.chain`
```python
keys = proposal.wall.chain(key_prefix='ext',
    points=[(0,0),(10,0),(10,8),(0,8)], thickness=0.25, height=3.2,
    closed=True, align='outer', bottom_offset=0.0, snap_tol=0.05,
    story=0, material='white_plaster')   # -> ('ext_1','ext_2','ext_3','ext_4')
```
- 相邻墙共享同一端点（永无 5 mm–5 cm 的 `WALL_ENDPOINT_GAP` 微缝）；`closed=True` 时若首尾距离 `0 < d <= snap_tol` 自动把末点吸附到首点。每段 key 为 `{key_prefix}_{i+1}`，返回 `tuple(keys)`。

### 单墙带形窗装配器 `proposal.facade.ribbon_window`
```python
facade = proposal.facade.ribbon_window(
    key_prefix='g_south', start=(0,0), end=(10,0),
    wall_thickness=0.25, wall_height=3.02, sill=0.9, window_height=1.6,
    bays=[{'offset':1.8,'width':3.0,'glazed':True},
          {'offset':5.0,'width':3.0,'glazed':True},
          {'offset':8.2,'width':3.0,'glazed':False}],
    align='outer', bottom_offset=0.18, frame_material='black_iron',
    panel_material='glass', story=0)
# facade.wall / facade.voids / facade.glazing
```
- 只建 **1 道整高宿主墙**（不再拆成下窗台墙 + 过梁 + 0.05 m 假支托梁），再在墙上开 `opening.wall_void`（`sill .. sill+window_height`）。
- 每个 `glazed=True` 跨沿宿主墙**真实中心线**（已加 `align` 法向偏移）放双材质 `curtain_wall.segment`，底顶贴齐 `sill .. sill+window_height`；`glazed=False` 跨只留净洞口（如萨伏伊东侧开敞带窗框），不生成玻璃。
- `bays` 传 `int` 在 `[end_margin, L-end_margin]` 均分并留 0.05 m 窗间垛（自动校验 `>=0.30 m`、`end_margin>=0.25`）；传序列则逐跨覆写 `glazed`/`column_count`/`row_count`。`column_count` 默认 `max(1, round(span_w/bay_width))`。

### 屋面女儿墙 `proposal.slab.parapet`
```python
proposal.slab.parapet(key_prefix='parapet', outline=roof_outline, height=0.9,
    thickness=0.25, align='outer', bottom_offset=2.8,
    gaps=[(0, 4.4, 1.2)], story=1)   # 第 0 条边起 4.4 m 处留 1.2 m 口
```
- 自动把多边形统一为 CCW，`align='outer'` 时主体向内缩进、外皮贴齐 `outline`，满足 `ROOF_EDGE_UNPROTECTED`（`<=1.6 m` 楼梯/坡道口安全）。
- `skip_edges=(1,)` 跳过整条边；`gaps=[(edge, offset, length), …]` 按边留口并拆段；任何剩余段 `<0.25 m` 直接报错以免触发 `FRAGMENT_WALL`。

### 轴网批量布柱 `proposal.column.grid`
```python
grid = proposal.grid.orthogonal(xs=[1,4,7,9], ys=[1,4,7], key_prefix='p5grid', story=0)
proposal.column.grid(key_prefix='col0', grid=grid, diameter=0.40,
    top_to_slab=3.20, slab_thickness=0.15, bottom_offset=0.18, story=0,
    skip={('A','1'), ('B','1')})
```
- `xs/ys` 缺省取全部轴号；`skip` 传 `{(x,y), …}`。传 `diameter` 生成圆柱，传 `width+depth` 生成矩形柱，返回按行列确定性顺序的 `tuple(keys)`（key 形如 `col0_A_2`）。
- 传 `top_to_slab` 时净高 = `top_to_slab - slab_thickness - (story_elevation + bottom_offset)`，必须 `>0`；同时传不同 `height` 与 `top_to_slab` 报歧义错误。

### 原生折返坡道 `proposal.ramp.u_turn` / `proposal.ramp.l_turn`（v64）
```python
proposal.ramp.u_turn(key='ramp_u', start=(1,1), end=(4,6), width=1.2,
    total_rise=3.2, slab_thickness=0.18, landing_depth=None, story=0)
```
- `start/end` 是**轴对齐包络矩形对角点**（不是直线两端）；两跑经半层平台无缝衔接，平台沿飞行轴深度为 `landing_depth`（缺省 = `width`，合法 `0.30..20.00 m`）。
- `UTurn` 允许零净缝紧贴双跑（`u >= 2*width`）；`LTurn` 两轴均需 `> width` 且 `landing_depth >= width`。当前折返坡道是单一实体，**不支持一体化护栏墙**（`side_wall_height` 必须为 0，如需护栏另配 `railing.segment`）。
- 折返坡道序列化写 `kind` 并要求原生文档版本 **v64**（直坡道仍 v61）；`describe_command("ramp")` 可取完整 schema，`ramp` 现已加入 `COMMANDS`（34→35），`get_native_schema.commands` 目录可正常发现。

### 房间净高 `proposal.zone.room`
```python
proposal.zone.room(key='living', outline=[(5,0.5),(9,0.5),(9,7.5),(5,7.5)],
    space_name='Living Room', purpose='living', height=2.8, story=1)
```
- 配合 P5-A「3D/剖面默认隐藏 Zone」策略，**直接写真实净高**（如 `2.8 m`），无需再写 0.04 m 偏方高度。注意 Zone 元素的 `name` 会写成 `space_name`（事务 key 仍用于 provenance）。

### 端到端装配示例（两层现代别墅，`audit profile=standard` 0 error / 0 warning）
`tests/tooling/p5_sdk_v03_scenario.py` + `tests/p5_sdk_v03_semantic_assemblies.rs` 实际跑通：`grid.orthogonal` 4×3 → `column.grid(top_to_slab=3.20, skip=…)` → `wall.chain(closed=True, align='outer')` → `facade.ribbon_window`（两跨玻璃 + 一跨开敞）→ `slab.parapet(gaps=[(0,4.4,1.2)])` → `ramp.u_turn` → `zone.room(height=2.8)`；改 `sill` 走 `set_base_run` 受控重算后墙/柱/坡道核心 ID 完全不变；保存为 v64 后重开逐项一致并支持 Undo/Redo；`render_view_snapshot(view={'kind':'arch_review','story':1})` 一次出四宫格（西南透视 / 1 层剖切 / 1 层带 Zone 标签平面 / 南立面玻璃与开敞带形窗）。

审图工作流建议：`commit` 后先 `audit_model_geometry(profile='standard')` 清零全部 error/warning，再 `render_view_snapshot(arch_review)` 看四宫格整体，必要时补 `cutaway_axon`（看层内剖切）或 `plan`（看 Zone 标签）。以上命令均只读、无需写授权与 `--receipt`。

## P7-D（v0.5.0）：AI-Native 运行时治理、多分支、`<4KB` Brief 与 Control Pack

### 1. `<4KB` 冷启动摘要 `get_design_brief`（只读）
```json
{"method":"get_design_brief","params":{"target":{...},"expected_revision":N,"audit_profile":"standard","max_bytes":4096}}
```
- 典型拒绝：过期 `expected_revision` 返回 `REVISION_CONFLICT`；超预算报 `BRIEF_OVER_BUDGET`。
- CLI 直呼：`openarchi-cli brief --file model.openarchi.json --profile standard`。

### 2. 语意句柄 / Scope 护栏 / 人类锁定（`v65`）
- SDK `0.5.0` 所有构建方法均支持可选 `semantic_key`、`scope`、`manual_lock`，并支持 `proposal.set_allowed_scopes([...])`、`proposal.tag_governance(...)` 与 `proposal.ref_semantic_key(...)`。
- `Reference` 支持 `{"kind":"semantic_key","value":"facade.south_wall"}`；`query_model` 支持 `semantic_keys:[...]` 与 `fields` 中的 `"semantic_key"`、`"scope"`、`"manual_lock"`。
- `set_element_governance`：按 `element_id` 或 `by_semantic_key` 读写 `semantic_key`/`scope`。Automation 强制走 `MutationPolicy::agent_default()`：试图修改 `manual_lock=true` 构件或开关 `manual_lock` 均被拒绝（`ELEMENT_MANUAL_LOCKED` / `LOCK_PERMISSION_DENIED`），越出 `allowed_scopes` 报 `SCOPE_VIOLATION`，全部携带可执行 `fix_hint`。只有桌面检查器（`human_default()`）可直接切换 `Manual lock`。

### 3. 并行设计分支 `manage_branches` 与保存保护
- 支持 `action = fork | switch | list | diff | commit | discard`：在命名分支探索修改、`diff` 预览变化与基线冲突，`commit` 原子合并回主干（若与主干新提交或 `manual_lock` 冲突，返回 `BRANCH_COMMIT_CONFLICT` 与 `fix_hint`）。
- 当处于非 base 分支时，调用 `save_project` 会被明确拒绝 `BRANCH_NOT_BASE`（含 `fix_hint`），避免覆盖主模型文件。

### 4. Control Pack 四通道对齐导出
- `render_view_snapshot` 新增可选 `control_pack: {"output_dir": "/abs/dir", "prefix": "...", "channels": [...]}`（可省略 `output_path`），单次输出像素严格对齐的 `shaded`/`line`/`depth`/`id_mask` PNG 与完整 `legend`（含 `element_id`/`semantic_key`）。
- CLI 直呼：`openarchi-cli control-pack --file model.openarchi.json --view perspective_3d --output-dir /abs/dir`。
