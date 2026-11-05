# 完成清单

用户目标拆成的逐项清单，验收以它为准。规则：

- 每次合并工单后更新本文件：勾选完成项，写上工单号；工单遗留的缺口记进 D 节，并指定负责工单。
- 一项只有在代码合并、测试通过、证据可查（工单的 Resolution 评论）时才勾选。
- 明确不做的项写成 `[-]`，并写明理由和决定出处。
- 目标达成 = A、B、C 节全部是 `[x]` 或 `[-]`，D 节为空，E 节全部通过。

状态：`[x]` 完成，`[~]` 进行中或部分完成，`[ ]` 未开始，`[-]` 明确不做。

## A. 用户原始要求逐句

- [x] 用 wayfinder 流程推进：地图 #1，研究、拷问、任务工单（R8.1）
- [x] 深度研究，要求落到文档：`docs/requirements.md`、`docs/research/`、`docs/design/`、`docs/adr/`
- [x] Rust 引擎，原生 Vulkan 和浏览器 WebGPU（R1）— #10 #23 #27
- [x] 先实现基于 archetype 的 ECS，按实体 id 和行区间多线程，系统顺序执行（R2）— #8 #17
- [x] 模块化，外围模块可热插拔且互不影响；模块开发范式（POD 组件等）（R3.1–R3.3）— #9 #18 #19，`docs/guides/module-authoring.md`
- [x] 插件是一组模块的集合（R3.4）— #18
- [x] RHI 与 Vulkan、WebGPU 后端（R4）— #10 #23
- [x] 跨平台 API（R1.3）— #11
- [x] RenderGraph（R5.1）— #12
- [x] 延迟渲染（R5.2）— #13 #24
- [x] GPU 驱动渲染，完整实现（R5.3）— #24 #26 #28
- [x] Vulkan 全面 bindless（R5.5）— #28 #30
- [x] 虚拟几何体（R5.4）— #14 #20 #24 #26
- [~] 面向 Agent：每个功能都有 MCP 能力，渐进式暴露，可查文档（R6）— #15 #22；物理高级功能的能力见 #51
- [~] 尽可能提供 C 接口，为脚本语言做准备（R7）— #16 #21；物理高级功能的 C 接口见 #51
- [~] 参考 Jolt 实现物理，采用相同的优化和性能策略（R9.1）— 见 C 节
- [~] Jolt 的全部能力都要实现（R9.0）— 见 C 节
- [x] 全程自主决策（R8.3）

## B. 需求编号

| 需求 | 状态 | 工单 |
|---|---|---|
| R1.1–R1.3 | [x] | #10 #11 #23 #27 |
| R2.1–R2.4 | [x] | #8 #17（Miri Tree Borrows 验证） |
| R3.1–R3.4 | [x] | #9 #18 #19 |
| R4.1–R4.3 | [x] | #10 #23 |
| R5.1–R5.5 | [x] | #12 #13 #14 #20 #24 #25 #26 #28 #30 |
| R6.1、R6.4 | [~] | #15 #22 #40；高级物理功能 #51 |
| R6.2、R6.3 | [x] | #15（四个静态工具，BM25 文档查询） |
| R7.1、R7.2 | [~] | #16 #21 #40；高级物理功能 #51 |
| R8.1–R8.3 | [x] | 地图 #1 |
| R9.0 | [~] | 见 C 节 |
| R9.1 | [~] | 分层 broadphase、对象层过滤、岛屿与大岛拆分、warm starting、接触缓存、休眠、CCD、多线程分阶段、SIMD 数学 [x]（#36 #38 #39）；帧临时分配（预热后缓冲不再增长）[x]（#38 #39） |
| R9.2 | [x] | #40 |
| R9.3 | [x] | #39（1 线程与 8 线程逐位一致） |
| R9.4 | [~] | 刚体部分 #40；其余 #51 |

## C. Jolt 能力（R9.0）

分类对应 `docs/research/jolt-feature-inventory.md` 的章节，切片编号对应其第 11 节。每个切片都要镜像该节列出的 Jolt 单元测试。

### C1 数学与几何（P0）
- [x] glam 上的 SIMD 数学、双精度位置、跨平台确定性特性 — #34
- [x] AABox、OrientedBox、Plane、射线测试、ClosestPoint、GJK、EPA、ConvexHullBuilder（3D/2D）、ClipPoly — #34

### C2 形状（P1 P2 P4 P5，inventory §1）
- [x] Sphere、Box、Capsule、TaperedCapsule、Cylinder、TaperedCylinder、Triangle、ConvexHull — #34
- [x] Scaled、RotatedTranslated、OffsetCenterOfMass、StaticCompound、MutableCompound、Empty、Plane — #35
- [x] Mesh（与 Jolt 字节一致的 AABB 树与三角形编码）、HeightField — #37
- [x] 用户形状与可注册的碰撞分派表 — #35
- [x] 子形状 ID、缩放规则、质量属性、材质 — #34 #35
- [x] SoftBodyShape（软体的查询视图）— #47
- [x] 形状的二进制保存/恢复（全部形状，含 ID 映射）— #42
- [x] StaticCompound 的半精度节点 — #50

### C3 碰撞查询（P3 P6，inventory §2）
- [x] CastRay、CollidePoint、CollideShape、CastShape（窄相，基于刚体）— #35 #36 #38
- [x] broadphase 查询：射线、AABox、球、点、OBB、AABox 投射 — #36
- [x] 收集器（all、closest、closest-per-body、any、提前退出）、各类过滤器、碰撞组 — #35 #36
- [x] TransformedShape、collect_transformed_shapes — #36
- [x] 复合形状拆成叶子形状的逐叶碰撞（CollideShapeVsShapePerLeaf）— #50

### C4 刚体与步进（P6 P7 P8，inventory §3 §4 §10.5）
- [x] BodyManager、BodyInterface、创建设置、运动类型、允许的自由度、质量覆盖 — #36 #38
- [x] 力、冲量、阻尼、速度钳制、陀螺力、MoveKinematic、运动类型切换、步进监听器 — #38
- [x] 接触缓存、流形归约、推测接触、带 warm starting 的顺序冲量、摩擦与恢复、位置求解 — #38
- [x] ContactListener、ContactSettings、组合函数、EstimateCollisionResponse、SimShapeFilter — #38
- [x] 分层 quad-tree broadphase、对象层与 broadphase 层 — #36

### C5 岛屿、休眠、传感器、多线程、CCD（P9 P10，inventory §3.3 §3.4 §4.3 §10.4）
- [x] IslandBuilder、LargeIslandSplitter、整岛休眠、激活监听器、ActivateBodiesInAABox — #39
- [x] 传感器（静态、运动学、检测静态物体）、kinematic 与非动态物体碰撞 — #39
- [x] rayon 多线程步进，wasm32 单线程 — #39
- [x] LinearCast CCD、增强内部边消除、InternalEdgeRemovingCollector — #39
- [x] 合并接触结果时的哈希插入改为并行（性能）— #50

### C6 约束（P11 P12，inventory §5）
- [x] 框架：ConstraintManager、约束部件、优先级、步数覆盖、启用/禁用、SpringSettings 三种模式、MotorSettings 四种状态、GetTotalLambda* — #41
- [x] Point、Distance、Fixed、Hinge、Slider — #41
- [x] Cone、SwingTwist（cone/pyramid）、SixDOF、Path + Hermite、Gear、RackAndPinion、Pulley — #41
- [x] 约束参与岛屿划分和大岛拆分；约束 setup 与 find collisions 并行重叠 — #41

### C7 确定性、状态、序列化（P13，inventory §10.2 §10.3）
- [x] StateRecorder（过滤器、校验模式、分段恢复），刚体、接触、约束、软体顶点的 Save/RestoreState — #42
- [x] 形状、材质、组过滤器、约束设置（含 Path）、刚体与软体设置、PhysicsScene 的二进制保存/恢复 — #42
- [x] 跨运行确定性测试（PhysicsDeterminismTests，1 与 16 线程逐步一致）— #42
- [x] 回滚（存档、前进、恢复、重跑逐位一致）— #42

- [x] Jolt ObjectStream（文本 `.tof`、二进制 `.bof`）读写全部可序列化设置类型，能加载 Jolt 样例资产 — #52

### C8 浮力（P14，inventory §10.1）
- [x] 逐形状浸没体积、ApplyBuoyancyImpulse（两种变体）— #42

### C9 角色（P15，inventory §6）
- [x] CharacterVirtual 全部能力，刚体版 Character — #43
- [x] 角色的 SaveState/RestoreState — #42

### C10 载具（P16，inventory §7）
- [x] VehicleConstraint 与步进监听器、车轮、悬挂、碰撞检测器（射线、球、圆柱）— #44
- [x] WheeledVehicleController（引擎、自动/手动变速器、离合、差速器含限滑、防倾杆、轮胎摩擦曲线）— #44
- [x] Motorcycle、Tracked — #44

### C11 骨骼与布娃娃（P17，inventory §9）
- [x] Skeleton、SkeletonPose、SkeletalAnimation、SkeletonMapper — #45
- [x] RagdollSettings（Stabilize、DisableParentChildCollisions、保存/恢复）、Ragdoll（姿态、运动学或马达驱动）— #45

### C12 软体（P18 P19，inventory §8）
- [x] 共享设置（全部约束类型、并行分组）、XPBD 子步求解、休眠 — #46
- [x] 软体与刚体碰撞（全部形状的 CollideSoftBodyVertices、碰撞平面、摩擦、恢复、双向耦合、顶点半径）— #47
- [x] SoftBodyContactListener、传感器、蒙皮（SkinVertices、back stop）、状态保存/恢复、软体查询 — #47
- [x] 软体参与岛屿和 CCD — #47

### C13 调试绘制与工具（P20，inventory §10.7）
- [x] DebugRenderer 映射到 luna 渲染器；刚体、约束、骨骼、载具、软体的绘制；录制与回放 — #48

### C14 头发（P21，inventory §10.9）
- [x] GPU 上的 Cosserat 头发，跑在 luna-rhi compute 上（wgpu、Vulkan；与 Jolt CPU compute 后端对照）— #49

### C15 物理的 Agent 与 C 接口（R9.4）
- [x] 刚体：ECS 模块、11 个 `physics.*` 能力、`luna_physics_*` C 接口、demo — #40
- [ ] 约束、角色、软体、载具、布娃娃、头发的能力、C 接口和 demo 场景 — #51（状态保存/恢复见下，#42）
- [x] `physics.shape_cast`、`physics.get_body`；创建后修改 `RigidBody` 能生效；可配置的层、自由度、碰撞组 — #50
- [x] `physics.save_state`、`physics.restore_state`，`luna_physics_save_state`、`luna_physics_restore_state` — #42
- [x] `physics.debug_draw`、`luna_physics_set_debug_draw` — #48

## D. 遗留缺口

工单的 Resolution 中记录、尚未关闭的缺口。负责工单关闭时从这里删除。

| 缺口 | 来源 | 负责 |
|---|---|---|
| 高级物理功能没有 MCP 能力和 C 接口（布娃娃也没有 ECS 组件） | #41 #43 #45 #46 #47 | #51 |
| 头发没有 ECS 集成、MCP 能力和 C 接口，运行中状态不能保存/恢复 | #49 | #51 |
| 头发的浏览器（WebGPU）路径只编译未实跑（随头发 demo 场景一起进浏览器冒烟） | #49 | #51 |
| `physics.debug_draw` 只绘制物理世界（刚体、约束、接触、宽相）；角色、布娃娃、骨骼姿态、头发不是 ECS 对象，只能直接调用各自的 `draw` | #48 | #51 |
| 渲染器模块禁用而物理调试绘制开着时，`DebugDraw` 的逐帧条目只由渲染系统清空，会一直累积 | #48 | #51 |
| 物理调试绘制缺 Jolt 的 `MeshShape::sDrawTriangleGroups`、`Shape::sDrawSubmergedVolumes`，以及内部边移除收集器和高度场遍历的编译期调试绘制 | #53 | 待定 |
| 调试覆盖层不画阴影、文字不做深度测试、创建或销毁批次时重传全部批次 | #48 | #53 |
| 没有网格实例的场景在 wgpu 上校验失败 | #48 | #53 |
| 碰撞层只在模块加载时读取，没有运行时修改的能力；碰撞组过滤器只能从 Rust 注册；`LunaPhysicsBodyDesc` 缺少自由度、碰撞组、步数覆盖字段 | #50 | #51 |
| 用户约束、载具约束（含控制器设置）、路径约束的设置不能序列化（`from_physics_world` 跳过路径约束）；Jolt 能序列化 VehicleConstraintSettings | #42 #44 | #51 |
| 载具在落地时有约 1e-5 rad 的侧倾、Jolt 没有，9 秒后横向差 1.2 cm；原因未证实（疑为 FMA） | #44 | #51 |
| `fix_invalid_scales` 只报告不修复 | #42 | #51 |
| ObjectStream：构建后的 Mesh、HeightField、用户形状只能读不能写；刚体形状从构建后的形状写出（凸包丢失输入点顺序和容差）；类型集合封闭，外部无法注册；头发设置未覆盖 | #52 | #51 |
| 对照 Jolt 的探针程序（joltprobe、sbprobe、ragprobe、osprobe）只在临时目录，不在仓库，参考值无法复现 | #38–#52 | #51 |
| Mesh、HeightField、Plane 的浸没体积为 0 | #42 | #51 |

已知且接受的偏差（不算缺口）：
- CCD 只处理直线运动，高速旋转的物体仍可能穿透，Jolt 也一样。
- 40×40 布料在测地距离恰好相等时，LRA 约束的顺序和 Jolt 不同，因为 Jolt 的构建用了 FMA。
- 排序中键值相等的元素，顺序可能和 Jolt 不同。
- 软体的查询视图（SoftBodyShape）在每次更新后刷新，`vertices_mut()` 直接改的位置要到下次更新才能被查询看到。
- 头发：模拟子集用固定种子 xorshift 选取（Jolt 用 mt19937）；头皮最近三角形用暴力搜索；网格耦合场景 1 秒后与 Jolt 相差 2.8e-3（定点舍入放大）。
- Gear、RackAndPinion 读取搭档铰链/滑块刚体的位姿取自步进开始时，而不是实时值；搭档固定时与 Jolt 一致。
- 布娃娃样例的验收里，运动学、软关键帧、骨架映射和堆叠测试经 ObjectStream 加载 Jolt 的 `Human.tof` 及动画资产；约束类型、二进制存档和动力驱动测试仍用代码生成的人体（Jolt 的 `RagdollLoader::sCreate`）和程序生成的走路动画；`RagdollSettings` 的二进制保存总是包含形状和碰撞组过滤器。
- ObjectStream 写刚体时由已构建的形状反推形状设置：凸包按构建后的顶点写出、不保留 hull tolerance，复合形状子形状位置经质心换算可能差最后一位；已构建的网格、高度场和用户形状无法写出（读取正常）。

明确不做：
- [-] 软件光栅化（64 位原子）。设计上是可选层级，"never required"，见 `docs/design/virtual-geometry-runtime.md`。
- [-] 虚拟几何体流式加载。v1 全部常驻，资产格式保留了以后做流式的可能，同上文档。

## E. 最终验收

- [ ] `cargo test --workspace` 全绿
- [ ] luna-physics 五种特性配置全绿（default、double-precision、cross-platform-deterministic、object-layer-u32、全部）
- [ ] `cargo clippy --workspace --all-targets -D warnings`、`cargo fmt --check`
- [ ] wasm32 构建：luna-demo、luna-physics、luna-physics-module、hot-counter 及头发 crate
- [ ] luna-ecs 在 Miri（Tree Borrows）下通过
- [ ] Vulkan 在 Khronos 校验层下无报错；bindless 与 portable 图像逐像素一致
- [ ] 原生 demo（wgpu、Vulkan）和 Chrome WebGPU demo 实跑，全程通过 MCP 驱动，有截图，包括物理
- [ ] C 冒烟程序通过（`-Wall -Wextra -Werror`）
- [ ] 文档与代码一致：requirements、design、README、GLOSSARY、demo.md
- [ ] 地图 #1 的全部子工单关闭，本清单 A–D 节全部完成
